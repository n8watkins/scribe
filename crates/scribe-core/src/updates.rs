//! Scribe's update policy: which feed a flavor reads, which key it trusts,
//! the version it compares against, when it checks, whether it installs, and
//! what the interface shows. The mechanism (feed format, download, signature,
//! installer arguments, the start counter) is `n8-update`, in
//! n8watkins/native-kit, which N8 Tray shares (`docs/NATIVE-PHASE2.md`,
//! steps 6 and 7).
//!
//! On Windows the native updater installs: it checks this flavor's feed,
//! downloads the setup, verifies it (signed by the built-in key, for the
//! version the feed announces, under this flavor's file name), waits until no
//! dictation is running, then hands the setup to the shell, which stops the
//! engine and starts it with the plugin's arguments (`/S /UPDATE /R /ARGS
//! ...`). If the native path fails before a setup starts, a stable build asks
//! `tauri-plugin-updater` instead ([`PluginFallback`]); Scribe Dev has no
//! fallback, so Dev proves the native path alone. An MSI install never
//! installs over itself: the interface links to the release.
//!
//! Safe mode ([`safe_mode`]): after two starts in a row that never got
//! healthy, the next start checks for a newer version before it builds any
//! window and installs it, even with automatic installs off.
//!
//! On macOS and Linux the engine only checks and tells the interface a new
//! version is out, and only when the feed lists a release for that system
//! ([`UpdateOs`]): Scribe for macOS and Linux is paused (2026-12-13) and the
//! feed lists Windows alone, so they are offered nothing until one comes.
//!
//! The beta channel (`docs/BETA.md`): a stable Windows copy that installs
//! updates itself and has "Get beta versions" on also reads the beta feed,
//! the `beta` pre-release's `latest-beta.json`, and takes whichever of the
//! two feeds names the newer version ([`choose`]). Release candidates are
//! versioned `0.18.0-rc.1`, which SemVer orders before `0.18.0`, so a copy
//! that turns the setting off keeps its candidate until a stable release is
//! newer, and is never offered an older version. A copy with the setting
//! off reads exactly what it read before: the stable feed alone.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use n8_update::{Feed, InstallMode, Installer, Limits, Release, SignedVersion, Trust};
use serde::{Deserialize, Serialize};

pub use n8_update::StartGuard;

use crate::core::Core;
use crate::error::CommandError;
use crate::events::CoreEvent;
use crate::host::{Flavor, Host};
use crate::rebrand::LogPaths;

pub const RELEASES_PAGE_URL: &str = "https://github.com/n8watkins/scribe/releases/latest";

/// Every feed lives under this address, each flavor's at its own path; the
/// test feature swaps the address for a server on this computer and keeps
/// the paths, so a test build still reads only its own flavor's feed.
#[cfg(test)]
const RELEASES_BASE: &str = "https://github.com/n8watkins/scribe/releases";
#[cfg(any(test, feature = "test-updates"))]
const STABLE_FEED_PATH: &str = "/latest/download/latest.json";
#[cfg(any(test, feature = "test-updates"))]
const DEV_FEED_PATH: &str = "/download/dev/latest-dev.json";
#[cfg(any(test, feature = "test-updates"))]
const BETA_FEED_PATH: &str = "/download/beta/latest-beta.json";

/// The beta channel's feed, on the `beta` pre-release that `beta.yml`
/// publishes. A pre-release never becomes GitHub's latest release, so the
/// stable feed (`releases/latest/download/latest.json`) never names it.
pub const BETA_FEED: &str =
    "https://github.com/n8watkins/scribe/releases/download/beta/latest-beta.json";

/// Where a release candidate's notes and setup are.
pub const BETA_RELEASE_URL: &str = "https://github.com/n8watkins/scribe/releases/tag/beta";

/// The minisign public key installed copies trust, the same as
/// `plugins.updater.pubkey` in `app/src-tauri/tauri.conf.json` (a test keeps
/// them equal). Its key ID is [`KEY_ID`].
pub const PUBLIC_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDc1NzhGOUZCMzNCMTY5MjYKUldRbWFiRXorL2w0ZFRPa3UrTndQclVKblJKODJFY1hlVlIwYkhnYTJCVGNoNXduSTBadWJHaHYK";

/// The ID of [`PUBLIC_KEY`]. Every installed copy trusts only this key, so it
/// must never change: a release signed with another key strands every user.
pub const KEY_ID: &str = "7578F9FB33B16926";

/// The Windows target the feed names (`release.yml` writes only this one).
const WINDOWS_TARGET: &str = "windows-x86_64";

/// The setup is about 13 MB; anything near this is not Scribe.
const MAX_SETUP_BYTES: u64 = 256 * 1024 * 1024;
/// The webview updater's stall limit (it was `STALL_MS` in `App.tsx`).
const STALL: Duration = Duration::from_secs(90);

/// How often a running Scribe checks again after the launch check, as the
/// webview's poll did.
const POLL_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

/// Download folders older than this were left by a run that ended
/// mid-download; no download or setup takes this long.
const STALE_DOWNLOADS: Duration = Duration::from_secs(24 * 60 * 60);

/// How often an update waiting for a dictation to end looks again.
const DICTATION_POLL: Duration = Duration::from_millis(250);

/// The log lines' prefixes. The update test job (`updater.yml`) and
/// Diagnostics read them.
const CHECK_LOG: &str = "Update check (native)";
const NATIVE_LOG: &str = "Update install (native)";
const PLUGIN_LOG: &str = "Update install (plugin)";
const SAFE_MODE_LOG: &str = "Safe mode";

/// The file, in the cache folder, that records the last install handed to a
/// setup and how it ended (see [`InstallRecord`]).
pub const INSTALL_RECORD: &str = "update-last-install.json";

/// After this many starts in a row that never got healthy, the next start
/// runs safe mode (decided 2026-11-30).
pub const SAFE_MODE_AFTER: u32 = 2;
/// The start counter, in the cache folder.
pub const START_COUNT_FILE: &str = "start-count";
/// The last version safe mode handed to a setup, in the cache folder, so it
/// tries each version once and can never loop.
pub const SAFE_MODE_MEMO: &str = "safe-mode-tried.txt";

/// The MSI's upgrade code, which the bundler derives from the product name
/// (`spikes/bundle-bridge/RESULTS.md`). Only stable Scribe ships an MSI.
pub const MSI_UPGRADE_CODE: &str = "ADADDFC5-2E78-5900-BB3A-8E41A1CFDD54";

impl Flavor {
    /// The update feed this flavor reads, the same as the updater plugin's
    /// endpoint in its config (`tauri.conf.json` for stable,
    /// `tauri.dev-flavor.conf.json` for Dev; a test keeps them equal).
    pub fn update_feed(self) -> &'static str {
        match self {
            Self::Stable => {
                "https://github.com/n8watkins/scribe/releases/latest/download/latest.json"
            }
            Self::Dev => {
                "https://github.com/n8watkins/scribe/releases/download/dev/latest-dev.json"
            }
        }
    }
}

#[cfg(any(test, feature = "test-updates"))]
fn feed_path(flavor: Flavor) -> &'static str {
    match flavor {
        Flavor::Stable => STABLE_FEED_PATH,
        Flavor::Dev => DEV_FEED_PATH,
    }
}

/// Test builds only (the `test-updates` feature, which release builds never
/// turn on; `release.yml` refuses an executable that names any
/// `SCRIBE_TEST_UPDATE_` variable): the update test job
/// (`.github/workflows/updater.yml`) and the end-to-end job point the native
/// updater at a server on the runner and a key made in the job, and switch
/// on the failures their scenarios need.
#[cfg(feature = "test-updates")]
mod test_input {
    /// Replaces `https://github.com/n8watkins/scribe/releases`; each flavor
    /// keeps its own path under it. Unset, a test build never checks.
    pub const BASE: &str = "SCRIBE_TEST_UPDATE_BASE";
    /// The public key to trust. Unset, a test build never checks: it never
    /// falls back to the real key, so the real key is not in its executable.
    pub const KEY: &str = "SCRIBE_TEST_UPDATE_KEY";
    /// Shortens (or lengthens) the stall limit, in seconds.
    pub const STALL_SECS: &str = "SCRIBE_TEST_UPDATE_STALL_SECS";
    /// Lowers the size cap, in bytes.
    pub const MAX_BYTES: &str = "SCRIBE_TEST_UPDATE_MAX_BYTES";
    /// Makes the native download fail, so the fallback runs.
    pub const FAIL_NATIVE: &str = "SCRIBE_TEST_UPDATE_FAIL_NATIVE";
    /// `<count>@<version>`: a start of that version crashes during setup
    /// while fewer than `count` failed starts came before it.
    pub const FAIL_STARTS: &str = "SCRIBE_TEST_UPDATE_FAIL_STARTS";

    pub fn var(name: &str) -> Option<String> {
        std::env::var(name)
            .ok()
            .filter(|value| !value.trim().is_empty())
    }
}

/// Where this build reads its feed and which key it trusts, or why it does
/// not check at all.
struct Source {
    feed: String,
    /// The beta channel's feed: stable Scribe only. Read only for a copy on
    /// the beta channel ([`reads_beta`]).
    beta_feed: Option<String>,
    public_key: String,
    limits: Limits,
}

fn source(flavor: Flavor, app_version: &str) -> Result<Source, &'static str> {
    if cfg!(all(feature = "e2e-audio", not(feature = "test-updates"))) {
        // The end-to-end build checks only when it is also a test-updates
        // build pointed at the job's own server.
        return Err("update checks are off in the end-to-end test build");
    }
    let limits = Limits {
        max_bytes: MAX_SETUP_BYTES,
        stall: STALL,
        user_agent: format!("Scribe/{app_version}"),
        ..Limits::default()
    };
    #[cfg(feature = "test-updates")]
    {
        let base = test_input::var(test_input::BASE)
            .ok_or("update checks are off in this test build: no test feed is set")?;
        let public_key = test_input::var(test_input::KEY)
            .ok_or("update checks are off in this test build: no test key is set")?;
        let mut limits = limits;
        if let Some(seconds) = test_input::var(test_input::STALL_SECS).and_then(|s| s.parse().ok())
        {
            limits.stall = Duration::from_secs(seconds);
        }
        if let Some(bytes) = test_input::var(test_input::MAX_BYTES).and_then(|s| s.parse().ok()) {
            limits.max_bytes = bytes;
        }
        let base = base.trim_end_matches('/');
        Ok(Source {
            feed: format!("{base}{}", feed_path(flavor)),
            beta_feed: (flavor == Flavor::Stable).then(|| format!("{base}{BETA_FEED_PATH}")),
            public_key,
            limits,
        })
    }
    #[cfg(not(feature = "test-updates"))]
    Ok(Source {
        feed: flavor.update_feed().to_string(),
        beta_feed: (flavor == Flavor::Stable).then(|| BETA_FEED.to_string()),
        public_key: PUBLIC_KEY.to_string(),
        limits,
    })
}

// ---- the beta channel --------------------------------------------------------

/// Which feed named the version a check found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Channel {
    Stable,
    Beta,
}

impl Channel {
    fn release_url(self) -> &'static str {
        match self {
            Self::Stable => RELEASES_PAGE_URL,
            Self::Beta => BETA_RELEASE_URL,
        }
    }
}

/// Whether this copy may be on the beta channel at all, so the interface
/// shows the setting: stable Scribe that installs its updates itself
/// (Windows, the NSIS setup). The beta release carries only that setup, so
/// an MSI copy (whose update would be a second copy) and macOS and Linux
/// (which have no package on it) never read the beta feed.
pub fn beta_channel_offered(flavor: Flavor, manual: Option<ManualReason>) -> bool {
    flavor == Flavor::Stable && manual.is_none()
}

/// Whether a check reads the beta feed as well as the stable one: the copy
/// is offered the channel and its "Get beta versions" setting is on.
fn reads_beta(flavor: Flavor, manual: Option<ManualReason>, opted_in: bool) -> bool {
    opted_in && beta_channel_offered(flavor, manual)
}

/// Whether `version` is a release candidate (`0.18.0-rc.1`), the versions
/// the beta channel publishes. Scribe Dev's numbered pre-releases
/// (`0.16.4-57`) are not.
fn is_release_candidate(version: &str) -> bool {
    n8_update::parse_version(version).is_ok_and(|version| {
        let pre = version.pre.as_str();
        pre.strip_prefix("rc.")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// Whether the copy's own "Get beta versions" setting is on. Unreadable
/// settings count as off: the stable feed alone is what every copy read
/// before the beta channel existed.
fn beta_opted_in(core: &Core) -> bool {
    core.backend()
        .db()
        .ok()
        .and_then(|db| db.get_settings().ok())
        .is_some_and(|settings| settings.beta_updates)
}

/// Whether this copy's checks read the beta feed.
fn core_reads_beta(core: &Core) -> bool {
    reads_beta(
        core.flavor(),
        manual_reason(core.flavor()),
        beta_opted_in(core),
    )
}

/// A feed a check read, and which channel it came from.
struct Found {
    feed: Feed,
    channel: Channel,
}

/// The feed whose version is newer: the beta feed only when it could be
/// read and names a version strictly newer than the stable feed's (so the
/// final `0.18.0` wins over `0.18.0-rc.2`, and a beta feed left behind by
/// a stable release is ignored). A beta feed that cannot be read (there is
/// none before the first candidate) never stops a stable update.
fn choose(stable: Feed, beta: Option<Result<Feed, n8_update::Error>>) -> Found {
    match beta {
        // The beta channel publishes release candidates only; anything else
        // on its feed (a plain or a differently named version) is not one,
        // and is never installed from it.
        Some(Ok(beta)) if !is_release_candidate(&beta.version.to_string()) => {
            log::warn!(
                "{CHECK_LOG}: the beta feed names {}, which is not a release candidate; ignored it and used the stable feed",
                beta.version
            );
            Found {
                feed: stable,
                channel: Channel::Stable,
            }
        }
        Some(Ok(beta)) if n8_update::is_newer(&beta.version, &stable.version) => Found {
            feed: beta,
            channel: Channel::Beta,
        },
        Some(Err(error)) => {
            log::info!(
                "{CHECK_LOG}: the beta feed could not be read ({error}); using the stable feed"
            );
            Found {
                feed: stable,
                channel: Channel::Stable,
            }
        }
        _ => Found {
            feed: stable,
            channel: Channel::Stable,
        },
    }
}

/// Reads the stable feed, and the beta feed too when `beta` is set, and
/// keeps the newer ([`choose`]). The stable feed decides whether the check
/// failed, exactly as before the beta channel: a failure to read it is the
/// error (and the stable build's fallback reads it another way).
fn read_feeds(source: &Source, beta: bool, limits: &Limits) -> Result<Found, n8_update::Error> {
    let stable = Feed::fetch(&source.feed, limits)?;
    let beta = match (&source.beta_feed, beta) {
        (Some(url), true) => Some(Feed::fetch(url, limits)),
        _ => None,
    };
    Ok(choose(stable, beta))
}

/// Test builds only: whether the native download is made to fail.
fn test_fail_native() -> bool {
    #[cfg(feature = "test-updates")]
    {
        test_input::var(test_input::FAIL_NATIVE).is_some()
    }
    #[cfg(not(feature = "test-updates"))]
    false
}

/// Test builds only (`SCRIBE_TEST_UPDATE_FAIL_STARTS=<count>@<version>`):
/// whether this start of `app_version` crashes on purpose during setup, so
/// the update test job can test safe mode. Other builds never do.
pub fn test_fail_start(app_version: &str, failed_before: u32) -> bool {
    #[cfg(feature = "test-updates")]
    if let Some(value) = test_input::var(test_input::FAIL_STARTS) {
        return fail_start_requested(&value, app_version, failed_before);
    }
    let _ = (app_version, failed_before);
    false
}

#[cfg(any(test, feature = "test-updates"))]
fn fail_start_requested(value: &str, app_version: &str, failed_before: u32) -> bool {
    let Some((count, version)) = value.trim().split_once('@') else {
        return false;
    };
    let count: u32 = count.trim().parse().unwrap_or(0);
    version.trim() == app_version && failed_before < count
}

/// What the interface shows about the newest release (the panel's "Check
/// for updates" result).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_url: String,
    /// The release notes the feed carries, when it carries any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_notes: Option<String>,
}

/// The error code of a check in a build that never checks.
const CHECKS_OFF: &str = "update_checks_off";

fn failure(message: impl Into<String>) -> CommandError {
    CommandError::new("update_check_failed", message)
}

/// The system a copy runs on, as the feed's offer to it depends on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateOs {
    Windows,
    Macos,
    Linux,
}

impl UpdateOs {
    pub fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Macos
        } else {
            Self::Linux
        }
    }

    /// The feed entries a release for this system may be listed under, or
    /// `None` on Windows, which is offered every newer version as before.
    /// Scribe for macOS and Linux is paused (2026-12-13) and the feed lists
    /// only `windows-x86_64`, so a paused copy is offered nothing until a
    /// release lists its system again. This build is the last these copies
    /// get, so it accepts every name the Tauri updater and tauri-action
    /// write: per architecture (`darwin-aarch64`, `darwin-x86_64`), the
    /// universal macOS app, and the Linux bundle variants.
    fn feed_targets(self) -> Option<&'static [&'static str]> {
        match self {
            Self::Windows => None,
            Self::Macos => Some(&["darwin-universal", "darwin-aarch64", "darwin-x86_64"]),
            Self::Linux => Some(&["linux-x86_64", "linux-x86_64-appimage", "linux-x86_64-deb"]),
        }
    }
}

/// Whether the feed offers an update to a copy on `os` whose version is
/// older: on Windows always, elsewhere only when the feed's `platforms` map
/// lists a release for that system. A flat feed (one `url` and `signature`,
/// no `platforms` map) answers every target in `n8-update`, so it is told
/// apart by asking it for no target at all, and offers nothing off Windows.
fn offered_to(feed: &Feed, os: UpdateOs) -> bool {
    match os.feed_targets() {
        None => true,
        Some(_) if feed.platform(&[]).is_ok() => false,
        Some(targets) => feed.release_for(targets).is_ok(),
    }
}

fn result_from_feed(
    feed: &Feed,
    channel: Channel,
    current: &str,
    os: UpdateOs,
) -> Result<UpdateCheckResult, CommandError> {
    let current_version = n8_update::parse_version(current)
        .map_err(|error| failure(format!("This copy's version is not readable. {error}")))?;
    Ok(UpdateCheckResult {
        current_version: current.to_string(),
        latest_version: feed.version.to_string(),
        update_available: n8_update::is_newer(&feed.version, &current_version)
            && offered_to(feed, os),
        release_url: channel.release_url().to_string(),
        release_notes: clean_notes(feed.notes.as_deref()),
    })
}

fn clean_notes(notes: Option<&str>) -> Option<String> {
    notes
        .map(str::trim)
        .filter(|notes| !notes.is_empty())
        .map(str::to_string)
}

/// The signed file name's prefix for a flavor: release.yml signs
/// `Scribe_<v>_x64-setup.exe` and `Scribe Dev_<v>_x64-setup.exe` with the
/// same key, so each flavor only takes its own.
pub fn signed_file_prefix(flavor: Flavor) -> String {
    format!("{}_", flavor.product_name())
}

// ---- where this copy came from ---------------------------------------------

/// Why this copy does not install updates itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ManualReason {
    /// Installed from the MSI package, which an update through the feed (an
    /// NSIS setup) would not replace: it would add a second copy.
    Msi,
    /// macOS or Linux: the feed has no package for them.
    Platform,
}

/// Whether this copy installs updates itself (`None`) or why not. Read once
/// per process.
pub fn manual_reason(flavor: Flavor) -> Option<ManualReason> {
    static REASON: OnceLock<Option<ManualReason>> = OnceLock::new();
    *REASON.get_or_init(|| {
        if !cfg!(windows) {
            return Some(ManualReason::Platform);
        }
        let Ok(exe) = std::env::current_exe() else {
            return None;
        };
        let program_files: Vec<PathBuf> = ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"]
            .iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .collect();
        let msi_registered = flavor == Flavor::Stable && msi_upgrade_code_registered();
        let reason = windows_manual_reason(&exe, &program_files, msi_registered);
        if reason.is_some() {
            log::info!(
                "{NATIVE_LOG}: this copy was installed from the MSI package ({}), so it links to the release instead of installing updates",
                if msi_registered {
                    "its upgrade code is registered"
                } else {
                    "it runs from Program Files"
                }
            );
        }
        reason
    })
}

/// The MSI rule on Windows: Scribe under a Program Files folder (where only
/// the per-machine MSI puts it; the NSIS setup installs per user), or the
/// MSI's upgrade code registered.
fn windows_manual_reason(
    exe: &Path,
    program_files: &[PathBuf],
    msi_registered: bool,
) -> Option<ManualReason> {
    let exe = exe.to_string_lossy().to_lowercase().replace('/', "\\");
    let under = program_files.iter().any(|folder| {
        let folder = folder.to_string_lossy().to_lowercase().replace('/', "\\");
        let folder = folder.trim_end_matches('\\');
        !folder.is_empty() && exe.starts_with(&format!("{folder}\\"))
    });
    (under || msi_registered).then_some(ManualReason::Msi)
}

/// A GUID in Windows Installer's packed form, as the `UpgradeCodes` keys
/// name it: the first three groups reversed, each byte of the last two
/// with its two digits swapped.
#[cfg(any(windows, test))]
fn packed_guid(guid: &str) -> Option<String> {
    let groups: Vec<&str> = guid.trim_matches(['{', '}']).split('-').collect();
    if groups.len() != 5
        || groups
            .iter()
            .any(|g| !g.chars().all(|c| c.is_ascii_hexdigit()))
    {
        return None;
    }
    let mut packed = String::with_capacity(32);
    for group in &groups[..3] {
        packed.extend(group.chars().rev());
    }
    for group in &groups[3..] {
        let chars: Vec<char> = group.chars().collect();
        for pair in chars.chunks(2) {
            packed.extend(pair.iter().rev());
        }
    }
    (packed.len() == 32).then(|| packed.to_ascii_uppercase())
}

#[cfg(windows)]
fn msi_upgrade_code_registered() -> bool {
    use windows_registry::{CURRENT_USER, LOCAL_MACHINE};
    let Some(packed) = packed_guid(MSI_UPGRADE_CODE) else {
        return false;
    };
    let machine = [
        r"SOFTWARE\Classes\Installer\UpgradeCodes",
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Installer\UpgradeCodes",
    ];
    machine
        .iter()
        .any(|base| LOCAL_MACHINE.open(format!(r"{base}\{packed}")).is_ok())
        || CURRENT_USER
            .open(format!(
                r"Software\Microsoft\Installer\UpgradeCodes\{packed}"
            ))
            .is_ok()
}

#[cfg(not(windows))]
fn msi_upgrade_code_registered() -> bool {
    false
}

// ---- what the interface shows ------------------------------------------------

/// The `scribe:update-state` payload: everything the overlay, the chip, the
/// notification and the Updates panel show.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSnapshot {
    pub current_version: String,
    /// Whether this copy installs updates itself (Windows, not the MSI).
    pub install_in_app: bool,
    /// Why not, when it does not.
    pub manual_reason: Option<ManualReason>,
    /// Whether this copy may take beta versions, so the interface shows
    /// "Get beta versions" ([`beta_channel_offered`]).
    pub beta_channel: bool,
    /// When the last check answered, in milliseconds since 1970.
    pub last_checked: Option<i64>,
    /// The newest release, when it is newer than this copy.
    pub available: Option<AvailableUpdate>,
    pub activity: UpdateActivity,
}

/// A release newer than this copy.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AvailableUpdate {
    pub version: String,
    pub notes: Option<String>,
    pub release_url: String,
    /// The engine told the user about it (a notification); the interface
    /// shows its toast once for such a version.
    pub announced: bool,
}

/// What the updater is doing. `automatic` is an install nobody clicked (the
/// launch install), which the interface shows on its full-window screen.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum UpdateActivity {
    #[default]
    Idle,
    /// Downloading and checking the setup; `percent` is unknown until the
    /// server says the size.
    #[serde(rename_all = "camelCase")]
    Downloading {
        version: Option<String>,
        percent: Option<f64>,
        automatic: bool,
    },
    /// Ready, waiting for the dictation in progress to end.
    #[serde(rename_all = "camelCase")]
    Waiting { version: String, automatic: bool },
    /// Scribe is stopping to start the setup.
    #[serde(rename_all = "camelCase")]
    Installing { version: String, automatic: bool },
    /// The install did not happen.
    #[serde(rename_all = "camelCase")]
    Failed {
        version: Option<String>,
        message: String,
        automatic: bool,
    },
}

// ---- the updater -------------------------------------------------------------

/// The plugin, as the stable build's fallback: the shell runs
/// `tauri-plugin-updater`'s check and install from Rust when the native path
/// fails before a setup starts.
pub trait PluginFallback: Send + Sync {
    /// The plugin's check: the newer version and its notes, if any.
    fn check(&self) -> Result<Option<(String, Option<String>)>, String>;

    /// The plugin's check, download and install. `steps` hears the version,
    /// the progress, checks the download, and is asked right before the
    /// install (it waits for any dictation to end). On success the plugin
    /// ends the process; an `Ok` return means it found nothing newer.
    fn install(&self, steps: &dyn FallbackSteps) -> Result<(), FallbackError>;
}

/// How a plugin install failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FallbackError {
    /// The check, the download or the install failed.
    Failed(String),
    /// The download did not pass the native path's own checks
    /// ([`FallbackSteps::verify`]): it is never installed.
    Refused(String),
}

/// The engine's side of a plugin install.
pub trait FallbackSteps {
    fn found(&self, version: &str, notes: Option<&str>);
    fn progress(&self, percent: Option<f64>);
    /// Checks the plugin's download as the native path checks its own: the
    /// trusted key, signed for `version`, under this flavor's file name.
    /// The plugin checks only the first two.
    fn verify(&self, bytes: &[u8], signature: &str, version: &str) -> Result<(), String>;
    /// Waits for any dictation to end and closes the dictation worker to new
    /// ones, records the install, and shows it. Called right before the
    /// plugin starts the setup.
    fn ready_to_install(&self, version: &str);
    /// The plugin's install failed before it stopped Scribe: no setup ran,
    /// so the record goes (a later launch may try again) and dictation
    /// opens again.
    fn not_started(&self);
}

/// The exit code the engine asks the shell to exit with for an update's
/// setup. Only an exit with this code may start the setup: a quit, a
/// Restart Manager close or a sign-out never becomes an update.
pub const UPDATE_EXIT_CODE: i32 = 75;

/// A verified setup the engine handed to the shell to start once the engine
/// has stopped.
pub struct PendingInstall {
    installer: Installer,
    /// The running version, for the record.
    from: String,
    version: String,
    record: PathBuf,
}

impl PendingInstall {
    pub fn version(&self) -> &str {
        &self.version
    }
}

/// The engine's update state, held by the [`Core`]. Cheap to clone.
#[derive(Clone, Default)]
pub struct Updater(Arc<Shared>);

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    /// One install at a time; cleared by [`Ticket`] on every path.
    installing: AtomicBool,
    /// The setup the shell starts on its way out.
    pending: Mutex<Option<PendingInstall>>,
    /// Tells the install thread the shell refused the exit (a dictation
    /// started); dropped when the shell takes the pending setup.
    exit_answer: Mutex<Option<mpsc::Sender<()>>>,
    /// The shell let the exit with [`UPDATE_EXIT_CODE`] go ahead: its exit
    /// path may start the pending setup.
    exiting_for_update: AtomicBool,
    /// The shell is exiting (for any reason), so an exit asked for an
    /// update would never reach its exit path.
    exiting: AtomicBool,
    fallback: OnceLock<Arc<dyn PluginFallback>>,
}

#[derive(Default)]
struct State {
    last_checked: Option<i64>,
    available: Option<AvailableUpdate>,
    activity: UpdateActivity,
    /// The version the last notification was about, so each is sent once.
    announced: Option<String>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Takes the value out, releasing the lock at once.
fn take<T>(mutex: &Mutex<Option<T>>) -> Option<T> {
    lock(mutex).take()
}

impl Updater {
    /// The stable shell registers the plugin here; Scribe Dev never does.
    pub fn set_fallback(&self, fallback: Arc<dyn PluginFallback>) {
        if self.0.fallback.set(fallback).is_err() {
            log::warn!("The update fallback was set twice; kept the first");
        }
    }

    fn fallback(&self, flavor: Flavor) -> Option<&Arc<dyn PluginFallback>> {
        // Dev proves the native path alone, whatever the shell registered.
        (flavor == Flavor::Stable)
            .then(|| self.0.fallback.get())
            .flatten()
    }

    /// What the interface shows.
    pub fn snapshot(&self, host: &dyn Host) -> UpdateSnapshot {
        // The host is asked before the lock is taken (never call the host
        // while holding an engine lock).
        let reason = manual_reason(host.flavor());
        let current_version = host.app_version();
        let state = lock(&self.0.state);
        UpdateSnapshot {
            current_version,
            install_in_app: reason.is_none(),
            manual_reason: reason,
            beta_channel: beta_channel_offered(host.flavor(), reason),
            last_checked: state.last_checked,
            available: state.available.clone(),
            activity: state.activity.clone(),
        }
    }

    fn change(&self, host: &dyn Host, change: impl FnOnce(&mut State)) {
        change(&mut lock(&self.0.state));
        // The lock is released before the host is called.
        host.emit(CoreEvent::UpdateState(self.snapshot(host)));
    }

    fn set_activity(&self, host: &dyn Host, activity: UpdateActivity) {
        self.change(host, |state| state.activity = activity);
    }

    /// Whether a setup waits for the shell to start it.
    pub fn has_pending_install(&self) -> bool {
        lock(&self.0.pending).is_some()
    }

    /// The setup to start, taken by the shell's exit path (before it stops
    /// the engine). Only an exit the shell let through for the update
    /// ([`exit_requested`]) gets it; any other exit (a quit, a sign-out)
    /// drops a setup that was waiting, and its record, so the next start
    /// checks again. Taking it tells the install thread the hand-off is done.
    pub fn take_pending_install(&self) -> Option<PendingInstall> {
        self.0.exiting.store(true, Ordering::SeqCst);
        let pending = take(&self.0.pending);
        if pending.is_some() {
            lock(&self.0.exit_answer).take();
        }
        if self.0.exiting_for_update.load(Ordering::SeqCst) {
            return pending;
        }
        if let Some(dropped) = pending {
            log::info!(
                "{NATIVE_LOG}: Scribe is closing for another reason; {} installs at a later start",
                dropped.version
            );
            // Its record was never written (exit_requested writes it), so
            // the last install's record stays.
        }
        None
    }

    /// The shell refused the exit for the setup because a dictation started
    /// meanwhile: the install thread takes the setup back and waits again.
    fn refuse_exit(&self) {
        if let Some(answer) = lock(&self.0.exit_answer).as_ref() {
            let _ = answer.send(());
        }
    }
}

/// Whether a dictation is running: recording, transcribing or pasting, or
/// any dictation command queued or running on the dictation worker (a
/// dictation's paste and save run in its stop job, partly while the status
/// reads Ready).
fn dictation_busy(core: &Core) -> bool {
    core.dictation_worker().has_work()
        || core
            .backend()
            .app_state()
            .map(|machine| crate::dictation_state::is_busy(machine.status()))
            .unwrap_or(false)
}

/// Whether the status says a dictation is under way.
fn status_busy(core: &Core) -> bool {
    core.backend()
        .app_state()
        .map(|machine| crate::dictation_state::is_busy(machine.status()))
        .unwrap_or(false)
}

/// Waits until no dictation runs, then closes the dictation worker to new
/// dictations and pastes (with a notice), so none starts between here and
/// the setup. A dictation that starts while closing reopens it and is
/// waited for too.
fn close_for_update(core: &Core, version: &str, automatic: bool) {
    loop {
        wait_for_dictation(core, version, automatic);
        if core.dictation_worker().close_for_update() {
            if !status_busy(core) {
                return;
            }
            core.dictation_worker().reopen();
        }
    }
}

/// Asked by the shell for every exit request, with its code (`None` when
/// the last window closed). An exit with [`UPDATE_EXIT_CODE`] for a pending
/// setup goes ahead only when no dictation runs and the dictation worker is
/// closed to new ones; otherwise the shell refuses it (`true`) and the
/// engine waits for the dictation again. Any other exit just goes ahead.
pub fn exit_requested(core: &Core, code: Option<i32>) -> bool {
    let updater = core.updates();
    if code != Some(UPDATE_EXIT_CODE) || !updater.has_pending_install() {
        updater.0.exiting.store(true, Ordering::SeqCst);
        return false;
    }
    // Closed first, then checked, as close_for_update does: a dictation
    // that starts after this is refused; one under way reopens it.
    if core.dictation_worker().close_for_update() {
        if !status_busy(core) {
            updater.0.exiting_for_update.store(true, Ordering::SeqCst);
            updater.0.exiting.store(true, Ordering::SeqCst);
            // Recorded only now that the setup will start, so a setup
            // dropped before this never replaces the last install's record.
            if let Some(pending) = lock(&updater.0.pending).as_ref() {
                write_record(
                    &pending.record,
                    &InstallRecord::new(
                        &pending.from,
                        &pending.version,
                        InstallPath::Native,
                        false,
                    ),
                );
            }
            return false;
        }
        core.dictation_worker().reopen();
    }
    log::info!("{NATIVE_LOG}: a dictation started before Scribe could exit for the setup; waiting for it to end");
    updater.refuse_exit();
    true
}

/// Starts the setup the engine handed over, as the shell's last act: the
/// engine has stopped. On success the shell must exit at once. On failure
/// nothing was started, the record says so (so the next start does not try
/// the same native install again), and the shell starts Scribe again.
pub fn launch_pending(pending: PendingInstall) -> Result<(), String> {
    launch_pending_logged(pending, LogPaths::Full)
}

/// The line that says a setup starts. With [`LogPaths::Full`] the setup's
/// full path and its parameters (the Tauri shell's line, unchanged); with
/// [`LogPaths::ByKind`] its file name only, and no parameters, which carry
/// this copy's command line and with it its data folder (the native shell).
fn setup_line(
    prefix: &str,
    version: &str,
    path: &Path,
    parameters: &str,
    log_paths: LogPaths,
) -> String {
    match log_paths {
        LogPaths::Full => format!(
            "{prefix}: starting the {version} setup: \"{}\" {parameters}",
            path.display()
        ),
        LogPaths::ByKind => format!(
            "{prefix}: starting the {version} setup: \"{}\"",
            path.file_name()
                .map(|name| name.to_string_lossy())
                .unwrap_or_default()
        ),
    }
}

/// [`launch_pending`], with the setup named as `log_paths` says.
pub fn launch_pending_logged(pending: PendingInstall, log_paths: LogPaths) -> Result<(), String> {
    let PendingInstall {
        installer,
        version,
        record,
        ..
    } = pending;
    log::info!(
        "{}",
        setup_line(
            NATIVE_LOG,
            &version,
            installer.path(),
            &installer.parameters(),
            log_paths
        )
    );
    match installer.launch() {
        Ok(_) => {
            log::info!("{NATIVE_LOG}: the {version} setup started; Scribe exits for it");
            Ok(())
        }
        Err(error) => {
            mark_record(&record, Outcome::NotFinished);
            Err(error.to_string())
        }
    }
}

/// One install in progress. Dropped unfinished (a panic included), it shows
/// the install failed; dropped any way, it lets the next install start.
struct Ticket {
    core: Core,
    automatic: bool,
    version: Option<String>,
    armed: bool,
}

impl Ticket {
    fn begin(core: &Core, automatic: bool) -> Option<Self> {
        if core.updates().0.installing.swap(true, Ordering::SeqCst) {
            return None;
        }
        Some(Self {
            core: core.clone(),
            automatic,
            version: None,
            armed: true,
        })
    }

    fn show(&self, activity: UpdateActivity) {
        self.core
            .updates()
            .set_activity(self.core.host().as_ref(), activity);
    }

    fn progress(&self, percent: Option<f64>) {
        self.show(UpdateActivity::Downloading {
            version: self.version.clone(),
            percent,
            automatic: self.automatic,
        });
    }

    /// Nothing to install: back to idle.
    fn finish(mut self) {
        self.armed = false;
        self.show(UpdateActivity::Idle);
    }

    /// The install did not happen; the interface says why.
    fn fail(mut self, message: String) {
        self.armed = false;
        self.show(UpdateActivity::Failed {
            version: self.version.clone(),
            message,
            automatic: self.automatic,
        });
    }

    /// The setup is the shell's (or the plugin's) now; the process ends.
    fn handed_off(mut self) {
        self.armed = false;
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if self.armed {
            // It may have closed dictation for the setup (the plugin's
            // ready_to_install) before it stopped: open it again.
            self.core.dictation_worker().reopen();
            log::warn!("{NATIVE_LOG}: the update stopped unexpectedly");
            self.show(UpdateActivity::Failed {
                version: self.version.clone(),
                message: "The update stopped unexpectedly.".into(),
                automatic: self.automatic,
            });
        }
        self.core
            .updates()
            .0
            .installing
            .store(false, Ordering::SeqCst);
    }
}

/// Starts an install on a thread of its own, as the Updates panel's button
/// asks. Does nothing while another install runs.
pub fn start_install(core: &Core) -> Result<(), CommandError> {
    if let Some(reason) = manual_reason(core.flavor()) {
        return Err(CommandError::new(
            "update_install_unavailable",
            match reason {
                ManualReason::Msi => "This copy was installed from the MSI package. Download the new version from the release page.",
                ManualReason::Platform => "Updates install from inside Scribe on Windows only. Download the new version from the release page.",
            },
        ));
    }
    let Some(ticket) = Ticket::begin(core, false) else {
        log::info!("{NATIVE_LOG}: an install is already running");
        return Ok(());
    };
    let spawned = std::thread::Builder::new()
        .name("update-install".into())
        .spawn(move || install(ticket, None));
    spawned.map(|_| ()).map_err(|error| {
        CommandError::new(
            "update_install_failed",
            format!("Could not start the update. {error}"),
        )
    })
}

/// The native install, then the fallback if it fails for a reason the
/// plugin might get past. `known_failure` skips the native path when the
/// launch check already failed to read the feed.
fn install(mut ticket: Ticket, known_failure: Option<NativeFailure>) {
    let core = ticket.core.clone();
    let prepared = match known_failure {
        Some(failure) => Err(failure),
        None => prepare_native(&mut ticket),
    };
    match prepared {
        // Nothing to install now; the chip still offers what the check found.
        Ok(Prepared::Nothing) => ticket.finish(),
        Ok(Prepared::Ready(installer)) => hand_off_native(&core, ticket, *installer),
        Err(NativeFailure::Refused(reason)) => refuse(ticket, reason),
        Err(NativeFailure::Transport(reason)) => fall_back(&core, ticket, reason),
    }
}

enum Prepared {
    /// Up to date, or not installing on purpose: this version was already
    /// handed to a setup that did not finish, so the launch install leaves
    /// it to the user (General > Updates) instead of trying again at every
    /// start.
    Nothing,
    Ready(Box<Installer>),
}

/// Why the native path produced no setup.
#[derive(Debug, Clone, PartialEq, Eq)]
enum NativeFailure {
    /// Reading the feed or downloading failed: the plugin, which reads the
    /// same feed another way, may get through (stable only).
    Transport(String),
    /// The update was refused (its signature, its version, its file): no
    /// path installs it, the plugin least of all.
    Refused(String),
}

impl NativeFailure {
    /// Only a failure to get the bytes may fall back; anything that judged
    /// the bytes, or that n8-update adds later, is a refusal.
    fn from_error(error: n8_update::Error) -> Self {
        use n8_update::Error;
        let reason = error.to_string();
        match error {
            Error::Http(_)
            | Error::Stalled { .. }
            | Error::Incomplete { .. }
            | Error::TooLarge { .. }
            | Error::Io(_)
            | Error::InvalidFeed(_) => Self::Transport(reason),
            _ => Self::Refused(reason),
        }
    }
}

/// Shows a refused update as failed, with the release page as the way out;
/// never asks the plugin.
fn refuse(ticket: Ticket, reason: String) {
    let version = ticket
        .version
        .clone()
        .unwrap_or_else(|| "The update".into());
    log::warn!("{NATIVE_LOG}: {version} refused: {reason}; not installing it");
    let page = release_page_for(&version);
    ticket.fail(format!(
        "Scribe {version} was not installed because it could not be verified ({reason}). Download it from the release page: {page}"
    ));
}

/// The page a user downloads `version` from by hand: the beta release for
/// a release candidate (only the beta channel offers one), otherwise the
/// latest release.
fn release_page_for(version: &str) -> &'static str {
    if is_release_candidate(version) {
        BETA_RELEASE_URL
    } else {
        RELEASES_PAGE_URL
    }
}

/// Checks, downloads and verifies natively.
fn prepare_native(ticket: &mut Ticket) -> Result<Prepared, NativeFailure> {
    let core = ticket.core.clone();
    let host = core.host().as_ref();
    let current = host.app_version();
    ticket.progress(None);
    let source =
        source(host.flavor(), &current).map_err(|reason| NativeFailure::Refused(reason.into()))?;
    let current_version = n8_update::parse_version(&current).map_err(NativeFailure::from_error)?;
    let Found { feed, channel } = read_feeds(&source, core_reads_beta(&core), &source.limits)
        .map_err(NativeFailure::from_error)?;
    let newer = n8_update::is_newer(&feed.version, &current_version);
    remember_check(&core, &feed, channel, newer, false);
    if !newer {
        log::info!(
            "{NATIVE_LOG}: up to date ({current}; the feed names {})",
            feed.version
        );
        return Ok(Prepared::Nothing);
    }
    let version = feed.version.to_string();
    ticket.version = Some(version.clone());
    let record = core.paths().cache_dir().join(INSTALL_RECORD);
    if ticket.automatic {
        if let Some(path) = unfinished_attempt(&record, &current, &version) {
            let reason = format!(
                "the last install of {version} ({}) did not finish",
                path.describe()
            );
            if path == InstallPath::Native && core.updates().fallback(core.flavor()).is_some() {
                // The plugin may still install it (stable), and a manual
                // install tries the native path again.
                return Err(NativeFailure::Transport(reason));
            }
            log::warn!(
                "{NATIVE_LOG}: not installing {version} automatically again: {reason}; it can be installed from General"
            );
            return Ok(Prepared::Nothing);
        }
    }
    let release = feed
        .release_for(&[WINDOWS_TARGET])
        .map_err(NativeFailure::from_error)?;
    log::info!("{NATIVE_LOG}: {version} found, downloading");
    if test_fail_native() {
        return Err(NativeFailure::Transport(
            "the test switch made the native download fail".into(),
        ));
    }
    let installer = download_and_verify(
        host.flavor(),
        &current,
        &release,
        &source,
        restart_args(),
        |percent| ticket.progress(percent),
    )
    .map_err(NativeFailure::from_error)?;
    Ok(Prepared::Ready(Box::new(installer)))
}

/// This launch's arguments, for the copy the setup starts again (so a copy
/// started at sign-in comes back with `--minimized`).
fn restart_args() -> Vec<OsString> {
    std::env::args_os().skip(1).collect()
}

/// Downloads `release`'s setup, checks it was signed by the trusted key for
/// the announced version under this flavor's file name, and that it
/// installs a version newer than `current`; returns it ready to start
/// quietly (the config's `installMode`), restarted with `restart`.
fn download_and_verify(
    flavor: Flavor,
    current: &str,
    release: &Release,
    source: &Source,
    restart: Vec<OsString>,
    mut progress: impl FnMut(Option<f64>),
) -> Result<Installer, n8_update::Error> {
    let version = release.version.to_string();
    let file_name = format!("{}-{version}-setup.exe", flavor.product_name());
    // What was last shown: one event per whole percent, not per chunk.
    let mut shown: Option<Option<u8>> = None;
    let downloaded = n8_update::download(&release.url, &source.limits, &file_name, |p| {
        let percent = percent(p.downloaded, p.total);
        let whole = percent.map(|p| p as u8);
        if shown != Some(whole) {
            shown = Some(whole);
            progress(percent);
        }
    })?;
    let bytes = downloaded.len();
    let prefix = signed_file_prefix(flavor);
    let trust = Trust {
        public_key: &source.public_key,
        signed_version: SignedVersion::Required,
        file_prefix: Some(&prefix),
    };
    let verified = downloaded.verify(release, &trust)?;
    log::info!(
        "{NATIVE_LOG}: {version} verified ({bytes} bytes, {})",
        verified.verified().trusted_comment.replace('\t', " ")
    );
    Ok(Installer::nsis(verified, InstallMode::Quiet, current)?.restart_with(restart))
}

/// How much of a download has arrived, in percent, once the size is known.
pub fn percent(downloaded: u64, total: Option<u64>) -> Option<f64> {
    total
        .filter(|total| *total > 0)
        .map(|total| (downloaded.min(total) as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
}

/// Waits until no dictation runs, showing it. The download may run during a
/// dictation; only the install waits (decided 2026-11-30).
fn wait_for_dictation(core: &Core, version: &str, automatic: bool) {
    let mut waited = false;
    while dictation_busy(core) {
        if !waited {
            waited = true;
            log::info!("Update install: {version} waits for the dictation to end");
            core.updates().set_activity(
                core.host().as_ref(),
                UpdateActivity::Waiting {
                    version: version.to_string(),
                    automatic,
                },
            );
        }
        std::thread::sleep(DICTATION_POLL);
    }
    if waited {
        log::info!("Update install: the dictation ended; installing {version}");
    }
}

/// Hands the verified setup to the shell: once no dictation runs, the
/// engine records the install and asks the shell to exit; the shell stops
/// the engine and starts the setup ([`launch_pending`]). If a dictation
/// started meanwhile, the shell refuses the exit and this waits again. It
/// never gives up on the shell: an exit that comes late must still find the
/// setup.
fn hand_off_native(core: &Core, ticket: Ticket, installer: Installer) {
    let version = ticket.version.clone().unwrap_or_default();
    let updater = core.updates().clone();
    let record = core.paths().cache_dir().join(INSTALL_RECORD);
    let mut installer = installer;
    loop {
        wait_for_dictation(core, &version, ticket.automatic);
        ticket.show(UpdateActivity::Installing {
            version: version.clone(),
            automatic: ticket.automatic,
        });
        // The record is written by the shell's exit_requested, once the
        // exit for the setup is accepted.
        let (answer, refused) = mpsc::channel();
        *lock(&updater.0.exit_answer) = Some(answer);
        *lock(&updater.0.pending) = Some(PendingInstall {
            installer,
            from: core.host().app_version(),
            version: version.clone(),
            record: record.clone(),
        });
        if updater.0.exiting.load(Ordering::SeqCst) {
            // A quit (or a sign-out) is already under way: it would never
            // reach the exit path that starts the setup.
            log::warn!(
                "{NATIVE_LOG}: Scribe is already closing, so {version} was not handed to its setup; it installs at a later start"
            );
            take(&updater.0.pending);
            return ticket.handed_off();
        }
        log::info!("{NATIVE_LOG}: {version} is ready; Scribe stops to start the setup");
        core.host().exit(UPDATE_EXIT_CODE);
        match refused.recv() {
            Ok(()) => match take(&updater.0.pending) {
                Some(back) => {
                    lock(&updater.0.exit_answer).take();
                    installer = back.installer;
                }
                // The shell took it after all: the process is ending.
                None => return ticket.handed_off(),
            },
            // The shell took the setup: the process is ending.
            Err(_) => return ticket.handed_off(),
        }
    }
}

/// The native path could not get the update (the network, the server): the
/// stable build asks the plugin; Scribe Dev has no fallback.
///
/// The interface shows a failure only when an update is known to exist and
/// getting or installing it failed, or the user asked for the install. An
/// automatic install that never learned of an update (an offline launch)
/// goes quietly back to idle.
fn fall_back(core: &Core, ticket: Ticket, reason: String) {
    let Some(fallback) = core.updates().fallback(core.flavor()).cloned() else {
        log::warn!("{NATIVE_LOG} failed: {reason}");
        return settle(
            ticket,
            format!("The update could not be installed: {reason}."),
        );
    };
    log::warn!("{NATIVE_LOG} failed: {reason}; using the plugin");
    let steps = Steps {
        ticket: &ticket,
        version: Mutex::new(ticket.version.clone()),
        previous_record: Mutex::new(None),
    };
    let outcome = fallback.install(&steps);
    let version = lock(&steps.version).clone();
    drop(steps);
    let mut ticket = ticket;
    ticket.version = version;
    match outcome {
        Ok(()) => {
            log::info!("{PLUGIN_LOG}: the plugin found no newer version");
            settle(
                ticket,
                format!(
                    "The update could not be installed: {reason}. The backup updater found nothing to install."
                ),
            );
        }
        Err(FallbackError::Refused(why)) => {
            let version = ticket
                .version
                .clone()
                .unwrap_or_else(|| "The update".into());
            log::warn!("{PLUGIN_LOG}: {version} refused: {why}; not installing it");
            let page = release_page_for(&version);
            ticket.fail(format!(
                "Scribe {version} was not installed because it could not be verified ({why}). Download it from the release page: {page}"
            ));
        }
        Err(FallbackError::Failed(error)) => {
            log::warn!("{PLUGIN_LOG} failed: {error}");
            settle(
                ticket,
                format!(
                    "The update could not be installed: {reason}. The backup updater failed too: {error}."
                ),
            );
        }
    }
}

/// Ends an install that could not get its update: failed when an update is
/// known (or the user asked), else back to idle with the reason in the log.
fn settle(ticket: Ticket, message: String) {
    if ticket.version.is_some() || !ticket.automatic {
        ticket.fail(message);
    } else {
        log::info!("{NATIVE_LOG}: no update was found to install; nothing to show");
        ticket.finish();
    }
}

struct Steps<'a> {
    ticket: &'a Ticket,
    version: Mutex<Option<String>>,
    /// The record file as it was before `ready_to_install` wrote the plugin's
    /// (`Some(None)`: there was none), so a setup that never started puts
    /// the last install's record back.
    previous_record: Mutex<Option<Option<Vec<u8>>>>,
}

/// Checks a download as the native path does: signed by `public_key`, for
/// `version`, under a file name starting `prefix`.
fn check_signed_download(
    bytes: &[u8],
    signature: &str,
    public_key: &str,
    version: &str,
    prefix: &str,
) -> Result<(), String> {
    let verified = n8_update::verify(
        bytes,
        signature,
        public_key,
        version,
        SignedVersion::Required,
    )
    .map_err(|error| error.to_string())?;
    match verified.signed_file.as_deref() {
        Some(file) if file.starts_with(prefix) => Ok(()),
        file => Err(format!(
            "the update was signed as {file:?}, not a file starting {prefix:?}"
        )),
    }
}

impl FallbackSteps for Steps<'_> {
    fn found(&self, version: &str, notes: Option<&str>) {
        log::info!("{PLUGIN_LOG}: {version} found, downloading");
        *lock(&self.version) = Some(version.to_string());
        let core = &self.ticket.core;
        let notes = clean_notes(notes);
        core.updates().change(core.host().as_ref(), |state| {
            let announced = state.announced.as_deref() == Some(version);
            state.available = Some(AvailableUpdate {
                version: version.to_string(),
                notes,
                release_url: RELEASES_PAGE_URL.to_string(),
                announced,
            });
            state.activity = UpdateActivity::Downloading {
                version: Some(version.to_string()),
                percent: None,
                automatic: self.ticket.automatic,
            };
        });
    }

    fn progress(&self, percent: Option<f64>) {
        self.ticket.show(UpdateActivity::Downloading {
            version: lock(&self.version).clone(),
            percent,
            automatic: self.ticket.automatic,
        });
    }

    fn ready_to_install(&self, version: &str) {
        let core = &self.ticket.core;
        // The plugin's install ends the process at once: no dictation may be
        // under way or start from here on.
        close_for_update(core, version, self.ticket.automatic);
        self.ticket.show(UpdateActivity::Installing {
            version: version.to_string(),
            automatic: self.ticket.automatic,
        });
        let record = core.paths().cache_dir().join(INSTALL_RECORD);
        *lock(&self.previous_record) = Some(std::fs::read(&record).ok());
        write_record(
            &record,
            &InstallRecord::new(
                &core.host().app_version(),
                version,
                InstallPath::Plugin,
                false,
            ),
        );
        log::info!("{PLUGIN_LOG}: starting the {version} setup; Scribe exits for it");
    }

    fn verify(&self, bytes: &[u8], signature: &str, version: &str) -> Result<(), String> {
        let host = self.ticket.core.host();
        let source = source(host.flavor(), &host.app_version()).map_err(str::to_string)?;
        check_signed_download(
            bytes,
            signature,
            &source.public_key,
            version,
            &signed_file_prefix(host.flavor()),
        )
    }

    fn not_started(&self) {
        let core = &self.ticket.core;
        log::warn!("{PLUGIN_LOG}: the setup did not start; nothing was installed");
        // The last install's record comes back as it was.
        let record = core.paths().cache_dir().join(INSTALL_RECORD);
        match take(&self.previous_record) {
            Some(Some(previous)) => {
                let _ = std::fs::write(&record, previous);
            }
            Some(None) => {
                let _ = std::fs::remove_file(&record);
            }
            None => {}
        }
        core.dictation_worker().reopen();
    }
}

// ---- checking ------------------------------------------------------------------

/// Keeps what a check found for the interface, and returns the version to
/// announce when it is new to this session and `announce` is set.
fn remember_check(
    core: &Core,
    feed: &Feed,
    channel: Channel,
    newer: bool,
    announce: bool,
) -> Option<String> {
    let version = feed.version.to_string();
    let notes = clean_notes(feed.notes.as_deref());
    remember(core, newer.then_some((version, notes, channel)), announce)
}

fn remember(
    core: &Core,
    newer: Option<(String, Option<String>, Channel)>,
    announce: bool,
) -> Option<String> {
    let mut to_announce = None;
    core.updates().change(core.host().as_ref(), |state| {
        state.last_checked = Some(Utc::now().timestamp_millis());
        state.available = newer.map(|(version, notes, channel)| {
            let first = state.announced.as_deref() != Some(version.as_str());
            if announce && first {
                state.announced = Some(version.clone());
                to_announce = Some(version.clone());
            }
            AvailableUpdate {
                announced: state.announced.as_deref() == Some(version.as_str()),
                version,
                notes,
                release_url: channel.release_url().to_string(),
            }
        });
    });
    to_announce
}

/// Tells the user a new version is out, once per version: the interface's
/// chip and toast follow the state, this is the system notification that
/// reaches them when Scribe waits in the tray.
fn announce(core: &Core, version: &str) {
    let body = if manual_reason(core.flavor()).is_none() {
        format!("Version {version} is ready to install. Open Scribe, then General, to update.")
    } else {
        format!("Version {version} is out. Open Scribe, then General, to download it.")
    };
    if let Err(error) = core.host().notify("Scribe update available", &body) {
        log::warn!("Could not announce the update: {error}");
    }
}

/// A check the interface asked for: `background` is the window's focus
/// check (it honors "Automatically check for updates" and announces a new
/// version), otherwise the panel's "Check for updates" button. On a stable
/// Windows build whose native check fails, the plugin is asked instead.
pub fn check_now(core: &Core, background: bool) -> Result<UpdateCheckResult, CommandError> {
    if background {
        let enabled = core
            .backend()
            .db()?
            .get_settings()?
            .auto_update_check_enabled;
        if !enabled {
            return Err(CommandError::new(
                "update_check_off",
                "Automatic update checks are off.",
            ));
        }
    }
    let host = core.host().as_ref();
    let current = host.app_version();
    // A build that never checks (the end-to-end build, a test build with no
    // test feed) says so; it is not a failure for the plugin to cover.
    let source =
        source(host.flavor(), &current).map_err(|reason| CommandError::new(CHECKS_OFF, reason))?;
    let native =
        read_feeds(&source, core_reads_beta(core), &source.limits).map_err(|e| e.to_string());
    match native {
        Ok(Found { feed, channel }) => {
            let result = result_from_feed(&feed, channel, &current, UpdateOs::current())?;
            if let Some(version) =
                remember_check(core, &feed, channel, result.update_available, background)
            {
                announce(core, &version);
            }
            Ok(result)
        }
        Err(reason) => {
            let Some(fallback) = core.updates().fallback(core.flavor()).cloned() else {
                log::warn!("{CHECK_LOG}: check failed: {reason}");
                return Err(failure(format!(
                    "Could not read the latest release from GitHub. {reason}"
                )));
            };
            log::warn!("{CHECK_LOG}: check failed: {reason}; asking the plugin");
            let found = fallback.check().map_err(|error| {
                failure(format!(
                    "Could not read the latest release from GitHub. {reason}; the backup updater: {error}"
                ))
            })?;
            let result = UpdateCheckResult {
                current_version: current.clone(),
                latest_version: found
                    .as_ref()
                    .map(|(version, _)| version.clone())
                    .unwrap_or_else(|| current.clone()),
                update_available: found.is_some(),
                release_url: RELEASES_PAGE_URL.to_string(),
                release_notes: found
                    .as_ref()
                    .and_then(|(_, notes)| clean_notes(notes.as_deref())),
            };
            // The plugin reads the stable feed its config names.
            let newer = found
                .map(|(version, notes)| (version, clean_notes(notes.as_deref()), Channel::Stable));
            if let Some(version) = remember(core, newer, background) {
                announce(core, &version);
            }
            Ok(result)
        }
    }
}

/// Starts the updater's own thread at launch (not in a self-test run): it
/// removes download folders an earlier run left, logs how the last install
/// ended, runs the launch check, installs what it finds when automatic
/// installs are on (Windows, not the MSI), and checks again every six hours.
pub fn spawn(core: &Core) {
    let core = core.clone();
    let spawned = std::thread::Builder::new()
        .name("updates".into())
        .spawn(move || {
            if cfg!(windows) {
                let removed = n8_update::cleanup_stale(STALE_DOWNLOADS);
                if removed > 0 {
                    log::info!("{CHECK_LOG}: removed {removed} old download folder(s)");
                }
            }
            confirm_last_install(&core);
            // A panic in the launch install (the panic hook logs it) must
            // not end this thread, which runs the six-hourly checks.
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| launch_check(&core)))
                .is_err()
            {
                log::error!("{CHECK_LOG}: the launch check stopped unexpectedly");
            }
            loop {
                std::thread::sleep(POLL_EVERY);
                match settings(&core) {
                    Some((true, _)) => {
                        let _ = check_now(&core, true);
                    }
                    _ => log::info!("{CHECK_LOG}: skipped: automatic update checks are off"),
                }
            }
        });
    if let Err(error) = spawned {
        log::warn!("{CHECK_LOG}: could not start: {error}");
    }
}

/// "Automatically check for updates" and "Install updates automatically".
fn settings(core: &Core) -> Option<(bool, bool)> {
    let db = core.backend().db().ok()?;
    let settings = db.get_settings().ok()?;
    Some((
        settings.auto_update_check_enabled,
        settings.auto_install_updates,
    ))
}

fn launch_check(core: &Core) {
    let Some((check_on, install_on)) = settings(core) else {
        log::warn!("{CHECK_LOG}: skipped: the settings could not be read");
        return;
    };
    if !check_on {
        log::info!("{CHECK_LOG}: skipped: automatic update checks are off");
        return;
    }
    let installs = install_on && manual_reason(core.flavor()).is_none();
    match check_now(core, true) {
        Ok(result) if result.update_available => {
            log::info!(
                "{CHECK_LOG}: {} available ({})",
                result.latest_version,
                if installs {
                    "installing it"
                } else if manual_reason(core.flavor()).is_some() {
                    "this copy does not install updates itself"
                } else {
                    "automatic installs are off"
                }
            );
            if installs {
                if let Some(ticket) = Ticket::begin(core, true) {
                    install(ticket, None);
                }
            }
        }
        Ok(result) => log::info!(
            "{CHECK_LOG}: up to date ({}; the feed names {})",
            result.current_version,
            result.latest_version
        ),
        Err(error) if error.code == CHECKS_OFF => {
            log::info!("{CHECK_LOG}: skipped: {}", error.message)
        }
        Err(error) => {
            log::warn!("{CHECK_LOG}: check failed: {}", error.message);
            // Whether an update is out is unknown: the install path (the
            // plugin, on stable) finds out, as it would have installed.
            if installs && core.updates().fallback(core.flavor()).is_some() {
                if let Some(ticket) = Ticket::begin(core, true) {
                    install(ticket, Some(NativeFailure::Transport(error.message)));
                }
            }
        }
    }
}

// ---- the install record ------------------------------------------------------------

/// Which path handed an install to a setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InstallPath {
    Native,
    Plugin,
}

impl InstallPath {
    fn describe(self) -> &'static str {
        match self {
            Self::Native => "the native updater",
            Self::Plugin => "the plugin, as the fallback",
        }
    }

    fn log_name(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Plugin => "plugin",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Outcome {
    /// Handed to a setup; the next start finds out how it ended.
    Pending,
    /// The next start ran the new version.
    Installed,
    /// The next start still ran the old version.
    NotFinished,
}

/// The last install handed to a setup, so the new version can log which
/// path installed it, Diagnostics can show it, and a setup that did not
/// finish is not retried in a loop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstallRecord {
    from: String,
    to: String,
    path: InstallPath,
    #[serde(default)]
    safe_mode: bool,
    at: DateTime<Utc>,
    outcome: Outcome,
}

impl InstallRecord {
    fn new(from: &str, to: &str, path: InstallPath, safe_mode: bool) -> Self {
        Self {
            from: from.to_string(),
            to: to.to_string(),
            path,
            safe_mode,
            at: Utc::now(),
            outcome: Outcome::Pending,
        }
    }

    fn describe(&self) -> String {
        format!(
            "{} to {} by {}{}",
            self.from,
            self.to,
            self.path.describe(),
            if self.safe_mode { " in safe mode" } else { "" }
        )
    }
}

fn read_record(path: &Path) -> Option<InstallRecord> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn write_record(path: &Path, record: &InstallRecord) {
    let written = serde_json::to_vec_pretty(record)
        .map_err(|e| e.to_string())
        .and_then(|json| {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(path, json).map_err(|e| e.to_string())
        });
    if let Err(error) = written {
        log::warn!("Could not record the update install: {error}");
    }
}

fn mark_record(path: &Path, outcome: Outcome) {
    if let Some(mut record) = read_record(path) {
        record.outcome = outcome;
        write_record(path, &record);
    }
}

/// Settles the record left by the last install, once, at the start after
/// it: the new version logs which path installed it.
fn confirm_last_install(core: &Core) {
    let path = core.paths().cache_dir().join(INSTALL_RECORD);
    if let Some(record) = settle_record(&path, &core.host().app_version()) {
        match record.outcome {
            Outcome::Installed => log::info!(
                "Update installed ({}): {} to {}{}",
                record.path.log_name(),
                record.from,
                record.to,
                if record.safe_mode {
                    ", in safe mode"
                } else {
                    ""
                }
            ),
            _ => log::warn!(
                "Update install ({}) of {} did not finish; this copy is still {}",
                record.path.log_name(),
                record.to,
                record.from
            ),
        }
    }
}

/// The record's outcome once this start knows it, written back; `None`
/// when there is nothing to settle.
fn settle_record(path: &Path, current: &str) -> Option<InstallRecord> {
    let mut record = read_record(path)?;
    if record.outcome != Outcome::Pending {
        return None;
    }
    let same = |a: &str, b: &str| matches!((n8_update::parse_version(a), n8_update::parse_version(b)), (Ok(a), Ok(b)) if a == b);
    record.outcome = if same(&record.to, current) {
        Outcome::Installed
    } else if same(&record.from, current) {
        Outcome::NotFinished
    } else {
        // Installed by hand since: nothing to say about that install.
        return None;
    };
    write_record(path, &record);
    Some(record)
}

/// The path of an install of `version` from `current` that was handed to a
/// setup and did not finish.
fn unfinished_attempt(path: &Path, current: &str, version: &str) -> Option<InstallPath> {
    let record = read_record(path)?;
    (record.outcome == Outcome::NotFinished && record.from == current && record.to == version)
        .then_some(record.path)
}

/// Diagnostics' line about the last update: which path installed it.
pub fn last_install_summary(cache_dir: &Path) -> Option<String> {
    let record = read_record(&cache_dir.join(INSTALL_RECORD))?;
    let when = record.at.format("%Y-%m-%d %H:%M UTC");
    Some(match record.outcome {
        Outcome::Installed => format!("Last update: {} ({when})", record.describe()),
        Outcome::NotFinished => format!(
            "Last update attempt: {}, did not finish ({when})",
            record.describe()
        ),
        Outcome::Pending => format!(
            "Last update attempt: {}, handed to the setup ({when})",
            record.describe()
        ),
    })
}

// ---- safe mode -----------------------------------------------------------------

/// How safe mode ended.
pub enum SafeMode {
    /// Not on this system, or this copy does not install updates itself.
    Off(String),
    /// The feed names no newer version.
    UpToDate,
    /// Safe mode already handed this version to a setup once.
    AlreadyTried(String),
    /// The check, the download or the signature failed.
    Failed(String),
    /// A newer, verified setup, ready to start.
    Install(Box<SafeModeInstall>),
}

/// A setup safe mode found, for [`start_safe_mode_install`].
pub struct SafeModeInstall {
    installer: Installer,
    version: String,
}

impl SafeModeInstall {
    pub fn version(&self) -> &str {
        &self.version
    }
}

/// Safe mode's limits: it runs before Scribe shows anything, so it gives up
/// quickly on a slow or silent server, and the feed and the download share
/// one deadline.
const SAFE_MODE_CONNECT: Duration = Duration::from_secs(10);
const SAFE_MODE_STALL: Duration = Duration::from_secs(15);
const SAFE_MODE_TOTAL: Duration = Duration::from_secs(60);

/// Safe mode's check, before the shell builds anything: the newest version,
/// downloaded and verified, unless it is not newer or safe mode already
/// tried it ([`start_safe_mode_install`] keeps the memo). Ignores both
/// update settings: a copy that cannot start must be repairable by
/// publishing a fixed release (`docs/NATIVE-PHASE2.md`, "How a broken
/// updater is recovered"). `on_checking` runs right before the network is
/// asked, so the user hears what the wait is for.
pub fn safe_mode(
    flavor: Flavor,
    app_version: &str,
    cache_dir: &Path,
    on_checking: impl FnOnce(),
) -> SafeMode {
    if let Some(reason) = manual_reason(flavor) {
        return SafeMode::Off(match reason {
            ManualReason::Msi => "this copy was installed from the MSI package".into(),
            ManualReason::Platform => "Scribe installs updates itself on Windows only".into(),
        });
    }
    let source = match source(flavor, app_version) {
        Ok(source) => source,
        Err(reason) => return SafeMode::Off(reason.into()),
    };
    on_checking();
    let began = Instant::now();
    let limits = Limits {
        connect: SAFE_MODE_CONNECT,
        stall: SAFE_MODE_STALL,
        total: SAFE_MODE_TOTAL,
        ..source.limits.clone()
    };
    // Safe mode runs before the settings are read, so it cannot ask for
    // "Get beta versions": a copy that runs a release candidate (which only
    // the beta channel installs) also reads the beta feed, so a candidate
    // that cannot start is repaired by the next candidate or by the final
    // release, whichever is newer. Every other copy reads the stable feed
    // alone, as before.
    let beta = safe_mode_reads_beta(flavor, app_version);
    let release = match safe_mode_release(&source, beta, app_version, &limits) {
        Ok(Some(release)) => release,
        Ok(None) => return SafeMode::UpToDate,
        Err(error) => return SafeMode::Failed(error.to_string()),
    };
    let version = release.version.to_string();
    let memo = cache_dir.join(SAFE_MODE_MEMO);
    if std::fs::read_to_string(&memo).is_ok_and(|tried| tried.trim() == version) {
        return SafeMode::AlreadyTried(version);
    }
    let left = SAFE_MODE_TOTAL.saturating_sub(began.elapsed());
    if left.is_zero() {
        return SafeMode::Failed("no time was left for the download".into());
    }
    let source = Source {
        limits: Limits {
            total: left,
            ..limits
        },
        ..source
    };
    match download_and_verify(
        flavor,
        app_version,
        &release,
        &source,
        restart_args(),
        |_| {},
    ) {
        Ok(installer) => SafeMode::Install(Box::new(SafeModeInstall { installer, version })),
        Err(error) => SafeMode::Failed(error.to_string()),
    }
}

/// Whether safe mode reads the beta feed too: stable Scribe running a
/// release candidate, whatever "Get beta versions" says (safe mode cannot
/// read the settings, and a candidate that cannot start is repaired only by
/// a newer candidate or the final release; `docs/BETA.md`).
fn safe_mode_reads_beta(flavor: Flavor, app_version: &str) -> bool {
    beta_channel_offered(flavor, None) && is_release_candidate(app_version)
}

/// Safe mode's release: what `n8_update::check` returns for the stable
/// feed (the NSIS entry first), read from the newer of the feeds
/// ([`read_feeds`]).
fn safe_mode_release(
    source: &Source,
    beta: bool,
    current: &str,
    limits: &Limits,
) -> Result<Option<Release>, n8_update::Error> {
    let current = n8_update::parse_version(current)?;
    let Found { feed, .. } = read_feeds(source, beta, limits)?;
    if !n8_update::is_newer(&feed.version, &current) {
        return Ok(None);
    }
    let nsis = format!("{WINDOWS_TARGET}-nsis");
    feed.release_for(&[nsis.as_str(), WINDOWS_TARGET]).map(Some)
}

/// Runs safe mode for a start that came after `failed_before` failed ones,
/// and logs what happened. Returns the setup to start, if there is one.
pub fn run_safe_mode(
    flavor: Flavor,
    app_version: &str,
    cache_dir: &Path,
    failed_before: u32,
    on_checking: impl FnOnce(),
) -> Option<SafeModeInstall> {
    if failed_before < SAFE_MODE_AFTER {
        return None;
    }
    log::warn!(
        "{SAFE_MODE_LOG}: the last {failed_before} starts of Scribe {app_version} failed; checking for an update before starting"
    );
    let began = Instant::now();
    let outcome = safe_mode(flavor, app_version, cache_dir, on_checking);
    log::info!(
        "{SAFE_MODE_LOG}: the check took {:.1} s",
        began.elapsed().as_secs_f64()
    );
    match outcome {
        SafeMode::Off(reason) => log::info!("{SAFE_MODE_LOG}: off ({reason}); starting normally"),
        SafeMode::UpToDate => log::info!("{SAFE_MODE_LOG}: no newer version; starting normally"),
        SafeMode::AlreadyTried(version) => {
            log::info!("{SAFE_MODE_LOG}: {version} was already tried once; starting normally")
        }
        SafeMode::Failed(reason) => {
            log::warn!("{SAFE_MODE_LOG}: no update installed ({reason}); starting normally")
        }
        SafeMode::Install(install) => {
            log::info!("{SAFE_MODE_LOG}: installing {}", install.version);
            return Some(*install);
        }
    }
    None
}

/// Starts safe mode's setup (no engine runs yet). On success the shell must
/// exit at once. When it does not start, no setup ran: the memo and the
/// record are removed, so a later failed start may try this version again.
pub fn start_safe_mode_install(
    cache_dir: &Path,
    app_version: &str,
    install: SafeModeInstall,
) -> Result<(), String> {
    start_safe_mode_install_logged(cache_dir, app_version, install, LogPaths::Full)
}

/// [`start_safe_mode_install`], with the setup named as `log_paths` says.
pub fn start_safe_mode_install_logged(
    cache_dir: &Path,
    app_version: &str,
    install: SafeModeInstall,
    log_paths: LogPaths,
) -> Result<(), String> {
    let SafeModeInstall { installer, version } = install;
    // The memo goes in right before the setup starts, so safe mode tries
    // each version once and can never loop.
    let memo = cache_dir.join(SAFE_MODE_MEMO);
    std::fs::create_dir_all(cache_dir)
        .and_then(|()| std::fs::write(&memo, format!("{version}\n")))
        .map_err(|error| format!("the safe mode memo was not written: {error}"))?;
    let record = cache_dir.join(INSTALL_RECORD);
    write_record(
        &record,
        &InstallRecord::new(app_version, &version, InstallPath::Native, true),
    );
    log::info!(
        "{}",
        setup_line(
            SAFE_MODE_LOG,
            &version,
            installer.path(),
            &installer.parameters(),
            log_paths
        )
    );
    match installer.launch() {
        Ok(_) => {
            log::info!("{SAFE_MODE_LOG}: the {version} setup started; Scribe exits for it");
            Ok(())
        }
        Err(error) => {
            let _ = std::fs::remove_file(cache_dir.join(SAFE_MODE_MEMO));
            let _ = std::fs::remove_file(&record);
            Err(error.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    #[test]
    fn the_setup_line_names_the_file_only_by_kind_or_keeps_the_full_path() {
        let path = Path::new("/home/someone/temp/n8-update-1/Scribe_0.18.0_x64-setup.exe");
        let parameters = "/P /R /UPDATE /ARGS --data-dir /home/someone/test";
        let by_kind = setup_line(NATIVE_LOG, "0.18.0", path, parameters, LogPaths::ByKind);
        assert_eq!(
            by_kind,
            "Update install (native): starting the 0.18.0 setup: \"Scribe_0.18.0_x64-setup.exe\""
        );
        assert!(!by_kind.contains("someone"));
        // The Tauri shell's line is unchanged.
        assert_eq!(
            setup_line(SAFE_MODE_LOG, "0.18.0", path, parameters, LogPaths::Full),
            format!(
                "Safe mode: starting the 0.18.0 setup: \"{}\" {parameters}",
                path.display()
            )
        );
    }

    fn config(name: &str) -> serde_json::Value {
        let text = match name {
            "tauri.conf.json" => include_str!("../../../app/src-tauri/tauri.conf.json"),
            "tauri.dev-flavor.conf.json" => {
                include_str!("../../../app/src-tauri/tauri.dev-flavor.conf.json")
            }
            _ => unreachable!(),
        };
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn each_flavor_reads_the_feed_its_plugin_config_names() {
        assert_eq!(
            config("tauri.conf.json")["plugins"]["updater"]["endpoints"],
            serde_json::json!([Flavor::Stable.update_feed()])
        );
        assert_eq!(
            config("tauri.dev-flavor.conf.json")["plugins"]["updater"]["endpoints"],
            serde_json::json!([Flavor::Dev.update_feed()])
        );
        for flavor in [Flavor::Stable, Flavor::Dev] {
            assert_eq!(
                format!("{RELEASES_BASE}{}", feed_path(flavor)),
                flavor.update_feed()
            );
        }
        assert_ne!(Flavor::Stable.update_feed(), Flavor::Dev.update_feed());
    }

    /// While the plugin is registered, both updaters must trust the same key.
    #[test]
    fn the_key_is_the_plugins_key() {
        assert_eq!(
            config("tauri.conf.json")["plugins"]["updater"]["pubkey"],
            PUBLIC_KEY
        );
    }

    /// The plugin installs quietly (`/S`); the native updater uses the same
    /// mode, so a fallback install and a native one look the same.
    #[test]
    fn the_install_mode_is_the_plugins() {
        assert_eq!(
            config("tauri.conf.json")["plugins"]["updater"]["windows"]["installMode"],
            "quiet"
        );
    }

    /// The key every installed copy trusts. Changing it strands every user,
    /// so this test must never be edited to make a new key pass.
    #[test]
    fn the_key_id_never_changes() {
        assert_eq!(KEY_ID, "7578F9FB33B16926");
        let text = String::from_utf8(
            base64::engine::general_purpose::STANDARD
                .decode(PUBLIC_KEY)
                .unwrap(),
        )
        .unwrap();
        let mut lines = text.lines();
        assert_eq!(
            lines.next(),
            Some(format!("untrusted comment: minisign public key: {KEY_ID}").as_str())
        );
        // The key itself: "Ed", then the key ID (little-endian), then the key.
        let key = base64::engine::general_purpose::STANDARD
            .decode(lines.next().unwrap())
            .unwrap();
        assert_eq!(&key[..2], b"Ed");
        let id: String = key[2..10]
            .iter()
            .rev()
            .map(|b| format!("{b:02X}"))
            .collect();
        assert_eq!(id, KEY_ID);
    }

    fn feed(json: &str) -> Feed {
        Feed::parse(json.as_bytes()).unwrap()
    }

    #[test]
    fn a_newer_feed_is_an_update_with_its_notes() {
        let result = result_from_feed(
            &feed(r#"{"version":"0.17.0","notes":" Fixes. ","platforms":{}}"#),
            Channel::Stable,
            "0.16.3",
            UpdateOs::Windows,
        )
        .unwrap();
        assert_eq!(
            result,
            UpdateCheckResult {
                current_version: "0.16.3".into(),
                latest_version: "0.17.0".into(),
                update_available: true,
                release_url: RELEASES_PAGE_URL.into(),
                release_notes: Some("Fixes.".into()),
            }
        );
    }

    #[test]
    fn the_same_or_an_older_feed_is_not_an_update() {
        let latest = feed(r#"{"version":"0.16.3","platforms":{}}"#);
        assert!(
            !result_from_feed(&latest, Channel::Stable, "0.16.3", UpdateOs::Windows)
                .unwrap()
                .update_available
        );
        assert!(
            !result_from_feed(&latest, Channel::Stable, "0.17.0", UpdateOs::Windows)
                .unwrap()
                .update_available
        );
    }

    /// Dev versions are numbered pre-releases (`release.yml`), compared as
    /// SemVer, so a Dev copy sees the next Dev build and the plain release.
    #[test]
    fn dev_versions_compare_as_semver() {
        let dev = feed(r#"{"version":"0.16.4-70","platforms":{}}"#);
        assert!(
            result_from_feed(&dev, Channel::Stable, "0.16.4-57", UpdateOs::Windows)
                .unwrap()
                .update_available
        );
        assert!(
            !result_from_feed(&dev, Channel::Stable, "0.16.4-70", UpdateOs::Windows)
                .unwrap()
                .update_available
        );
        assert!(
            !result_from_feed(&dev, Channel::Stable, "0.16.4", UpdateOs::Windows)
                .unwrap()
                .update_available
        );
        assert!(
            result_from_feed(&dev, Channel::Stable, "0.16.3", UpdateOs::Windows)
                .unwrap()
                .update_available
        );
    }

    #[test]
    fn an_unreadable_running_version_is_an_error() {
        let latest = feed(r#"{"version":"0.16.3","platforms":{}}"#);
        assert!(result_from_feed(&latest, Channel::Stable, "dev", UpdateOs::Windows).is_err());
    }

    /// The feed release.yml writes today: Windows' setup alone.
    const WINDOWS_ONLY: &str = r#"{"version":"0.21.0","platforms":{"windows-x86_64":{"url":"https://example.com/s.exe","signature":"s"}}}"#;

    fn offers(json: &str, os: UpdateOs) -> bool {
        result_from_feed(&feed(json), Channel::Stable, "0.20.0", os)
            .unwrap()
            .update_available
    }

    /// Scribe for macOS and Linux is paused: a newer version with no
    /// release for their system is not offered to them.
    #[test]
    fn a_newer_version_without_this_systems_release_is_not_offered() {
        assert!(!offers(WINDOWS_ONLY, UpdateOs::Macos));
        assert!(!offers(WINDOWS_ONLY, UpdateOs::Linux));
        // An empty list offers them nothing either.
        assert!(!offers(
            r#"{"version":"0.21.0","platforms":{}}"#,
            UpdateOs::Macos
        ));
        let result = result_from_feed(
            &feed(WINDOWS_ONLY),
            Channel::Stable,
            "0.20.0",
            UpdateOs::Linux,
        )
        .unwrap();
        // The check still answers: the newest version is named, not offered.
        assert_eq!(result.latest_version, "0.21.0");
    }

    /// The way back: a release that lists the system again is offered.
    #[test]
    fn a_newer_version_with_this_systems_release_is_offered() {
        let both = r#"{"version":"0.21.0","platforms":{
            "windows-x86_64":{"url":"https://example.com/s.exe","signature":"s"},
            "darwin-universal":{"url":"https://example.com/s.app.tar.gz","signature":"s"},
            "linux-x86_64":{"url":"https://example.com/s.AppImage","signature":"s"}}}"#;
        assert!(offers(both, UpdateOs::Macos));
        assert!(offers(both, UpdateOs::Linux));
        // Each system needs its own entry.
        let mac_only = r#"{"version":"0.21.0","platforms":{
            "darwin-universal":{"url":"https://example.com/s.app.tar.gz","signature":"s"}}}"#;
        assert!(offers(mac_only, UpdateOs::Macos));
        assert!(!offers(mac_only, UpdateOs::Linux));
        // Never an older or the same version.
        assert!(
            !result_from_feed(&feed(both), Channel::Stable, "0.21.0", UpdateOs::Macos)
                .unwrap()
                .update_available
        );
    }

    /// The names the Tauri updater and tauri-action write per architecture
    /// and bundle are offered too.
    #[test]
    fn per_architecture_and_bundle_names_are_offered() {
        let entry = |name: &str| {
            format!(
                r#"{{"version":"0.21.0","platforms":{{"{name}":{{"url":"https://example.com/s","signature":"s"}}}}}}"#
            )
        };
        for name in ["darwin-universal", "darwin-aarch64", "darwin-x86_64"] {
            assert!(offers(&entry(name), UpdateOs::Macos), "{name}");
            assert!(
                !offers(&entry(name), UpdateOs::Linux),
                "{name} offered to Linux"
            );
        }
        for name in ["linux-x86_64", "linux-x86_64-appimage", "linux-x86_64-deb"] {
            assert!(offers(&entry(name), UpdateOs::Linux), "{name}");
            assert!(
                !offers(&entry(name), UpdateOs::Macos),
                "{name} offered to macOS"
            );
        }
        // Another architecture is not this one's.
        assert!(!offers(&entry("linux-aarch64"), UpdateOs::Linux));
    }

    /// A flat feed (one `url` and `signature`, no `platforms` map) answers
    /// every target in n8-update, so off Windows it offers nothing; Windows
    /// is offered it as before.
    #[test]
    fn a_flat_feed_without_platforms_is_offered_to_windows_only() {
        let flat = r#"{"version":"0.21.0","url":"https://example.com/s.exe","signature":"s"}"#;
        assert!(!offers(flat, UpdateOs::Macos));
        assert!(!offers(flat, UpdateOs::Linux));
        assert!(offers(flat, UpdateOs::Windows));
    }

    /// Windows is offered every newer version, whatever the feed lists, as
    /// before the pause.
    #[test]
    fn windows_is_offered_every_newer_version_as_before() {
        assert!(offers(WINDOWS_ONLY, UpdateOs::Windows));
        assert!(offers(
            r#"{"version":"0.21.0","platforms":{}}"#,
            UpdateOs::Windows
        ));
        assert!(offers(
            r#"{"version":"0.21.0","platforms":{"linux-x86_64":{"url":"https://example.com/s","signature":"s"}}}"#,
            UpdateOs::Windows
        ));
        assert_eq!(UpdateOs::current() == UpdateOs::Windows, cfg!(windows));
    }

    #[test]
    fn the_result_keeps_the_interfaces_field_names() {
        let value = serde_json::to_value(UpdateCheckResult {
            current_version: "1.0.0".into(),
            latest_version: "1.1.0".into(),
            update_available: true,
            release_url: RELEASES_PAGE_URL.into(),
            release_notes: None,
        })
        .unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "currentVersion": "1.0.0",
                "latestVersion": "1.1.0",
                "updateAvailable": true,
                "releaseUrl": RELEASES_PAGE_URL,
            })
        );
    }

    /// The `scribe:update-state` payload the webview reads (`lib/updates.ts`).
    #[test]
    fn the_snapshot_keeps_the_interfaces_field_names() {
        let value = serde_json::to_value(UpdateSnapshot {
            current_version: "0.98.0".into(),
            install_in_app: false,
            manual_reason: Some(ManualReason::Msi),
            beta_channel: false,
            last_checked: Some(5),
            available: Some(AvailableUpdate {
                version: "0.99.0".into(),
                notes: None,
                release_url: RELEASES_PAGE_URL.into(),
                announced: true,
            }),
            activity: UpdateActivity::Downloading {
                version: Some("0.99.0".into()),
                percent: Some(50.0),
                automatic: true,
            },
        })
        .unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "currentVersion": "0.98.0",
                "installInApp": false,
                "manualReason": "msi",
                "betaChannel": false,
                "lastChecked": 5,
                "available": {
                    "version": "0.99.0",
                    "notes": null,
                    "releaseUrl": RELEASES_PAGE_URL,
                    "announced": true,
                },
                "activity": {
                    "kind": "downloading",
                    "version": "0.99.0",
                    "percent": 50.0,
                    "automatic": true,
                },
            })
        );
        for (activity, json) in [
            (UpdateActivity::Idle, serde_json::json!({"kind": "idle"})),
            (
                UpdateActivity::Waiting {
                    version: "1.0.0".into(),
                    automatic: false,
                },
                serde_json::json!({"kind": "waiting", "version": "1.0.0", "automatic": false}),
            ),
            (
                UpdateActivity::Installing {
                    version: "1.0.0".into(),
                    automatic: true,
                },
                serde_json::json!({"kind": "installing", "version": "1.0.0", "automatic": true}),
            ),
            (
                UpdateActivity::Failed {
                    version: None,
                    message: "No.".into(),
                    automatic: false,
                },
                serde_json::json!({"kind": "failed", "version": null, "message": "No.", "automatic": false}),
            ),
        ] {
            assert_eq!(serde_json::to_value(activity).unwrap(), json);
        }
        assert_eq!(
            serde_json::to_value(ManualReason::Platform).unwrap(),
            "platform"
        );
    }

    #[cfg(not(any(feature = "test-updates", feature = "e2e-audio")))]
    #[test]
    fn a_release_build_reads_the_published_feed_with_the_real_key() {
        for flavor in [Flavor::Stable, Flavor::Dev] {
            let source = source(flavor, "0.16.3").unwrap();
            assert_eq!(source.feed, flavor.update_feed());
            assert_eq!(source.public_key, PUBLIC_KEY);
            assert_eq!(source.limits.max_bytes, MAX_SETUP_BYTES);
            assert_eq!(source.limits.stall, STALL);
            assert_eq!(source.limits.user_agent, "Scribe/0.16.3");
        }
        // The stable feed is the address every copy read before the beta
        // channel; the beta feed is stable Scribe's only.
        let stable = source(Flavor::Stable, "0.16.3").unwrap();
        assert_eq!(
            stable.feed,
            "https://github.com/n8watkins/scribe/releases/latest/download/latest.json"
        );
        assert_eq!(stable.beta_feed.as_deref(), Some(BETA_FEED));
        assert_eq!(source(Flavor::Dev, "0.16.3").unwrap().beta_feed, None);
    }

    /// The beta feed lives on the `beta` pre-release, apart from the stable
    /// feed, and the test build reads it at the same path under its base.
    #[test]
    fn the_beta_feed_is_its_own_file_on_the_beta_release() {
        assert_eq!(format!("{RELEASES_BASE}{BETA_FEED_PATH}"), BETA_FEED);
        assert_ne!(BETA_FEED, Flavor::Stable.update_feed());
        assert_ne!(BETA_FEED, Flavor::Dev.update_feed());
        assert!(BETA_FEED.starts_with(&format!("{RELEASES_BASE}/download/beta/")));
        assert!(BETA_RELEASE_URL.ends_with("/releases/tag/beta"));
    }

    // ---- the beta channel ----

    /// A final release is newer than each of its candidates, a later
    /// candidate is newer than an earlier one (rc.10 after rc.2), and a
    /// candidate is newer than the release before it.
    #[test]
    fn a_release_is_newer_than_its_candidates() {
        let newer = |a: &str, b: &str| {
            n8_update::is_newer(
                &n8_update::parse_version(a).unwrap(),
                &n8_update::parse_version(b).unwrap(),
            )
        };
        assert!(newer("0.18.0", "0.18.0-rc.1"));
        assert!(newer("0.18.0", "0.18.0-rc.12"));
        assert!(newer("0.18.0-rc.2", "0.18.0-rc.1"));
        assert!(newer("0.18.0-rc.10", "0.18.0-rc.2"));
        assert!(newer("0.18.0-rc.1", "0.17.3"));
        assert!(newer("0.18.1", "0.18.0"));
        assert!(!newer("0.18.0-rc.1", "0.18.0"));
        assert!(!newer("0.18.0-rc.1", "0.18.0-rc.1"));
        assert!(!newer("0.17.3", "0.18.0-rc.1"));
    }

    #[test]
    fn release_candidates_are_rc_versions_only() {
        assert!(is_release_candidate("0.18.0-rc.1"));
        assert!(is_release_candidate("1.0.0-rc.12"));
        assert!(!is_release_candidate("0.18.0"));
        // Scribe Dev's numbered pre-releases are not candidates.
        assert!(!is_release_candidate("0.16.4-75"));
        assert!(!is_release_candidate("0.18.0-rc"));
        assert!(!is_release_candidate("0.18.0-rc.x"));
        assert!(!is_release_candidate("0.18.0-beta.1"));
        assert!(!is_release_candidate("not a version"));
    }

    /// Only a stable copy that installs its own updates is offered the
    /// channel, and only one that opted in reads the beta feed.
    #[test]
    fn only_an_opted_in_stable_setup_copy_reads_the_beta_feed() {
        assert!(beta_channel_offered(Flavor::Stable, None));
        assert!(!beta_channel_offered(
            Flavor::Stable,
            Some(ManualReason::Msi)
        ));
        assert!(!beta_channel_offered(
            Flavor::Stable,
            Some(ManualReason::Platform)
        ));
        assert!(!beta_channel_offered(Flavor::Dev, None));
        assert!(reads_beta(Flavor::Stable, None, true));
        // Never opted in, or opted out: the stable feed alone, as before.
        assert!(!reads_beta(Flavor::Stable, None, false));
        assert!(!reads_beta(Flavor::Stable, Some(ManualReason::Msi), true));
        assert!(!reads_beta(
            Flavor::Stable,
            Some(ManualReason::Platform),
            true
        ));
        assert!(!reads_beta(Flavor::Dev, None, true));
    }

    fn chosen(stable: &str, beta: Option<Result<&str, ()>>) -> (String, Channel) {
        let beta = beta.map(|beta| {
            beta.map(|v| feed(&format!(r#"{{"version":"{v}","platforms":{{}}}}"#)))
                .map_err(|()| n8_update::Error::Http("404 Not Found".into()))
        });
        let found = choose(
            feed(&format!(r#"{{"version":"{stable}","platforms":{{}}}}"#)),
            beta,
        );
        (found.feed.version.to_string(), found.channel)
    }

    #[test]
    fn the_newer_feed_wins_and_a_tie_stays_stable() {
        // Not on the beta channel: the stable feed alone.
        assert_eq!(chosen("0.17.0", None), ("0.17.0".into(), Channel::Stable));
        // A candidate newer than the stable release.
        assert_eq!(
            chosen("0.17.0", Some(Ok("0.18.0-rc.1"))),
            ("0.18.0-rc.1".into(), Channel::Beta)
        );
        // The final release is out; the beta feed still names a candidate.
        assert_eq!(
            chosen("0.18.0", Some(Ok("0.18.0-rc.2"))),
            ("0.18.0".into(), Channel::Stable)
        );
        // A stable patch after the last candidate of an older line.
        assert_eq!(
            chosen("0.17.1", Some(Ok("0.17.1-rc.1"))),
            ("0.17.1".into(), Channel::Stable)
        );
        // The same version on both: the stable release.
        assert_eq!(
            chosen("0.18.0", Some(Ok("0.18.0"))),
            ("0.18.0".into(), Channel::Stable)
        );
        // A beta feed that names anything but a release candidate is
        // ignored, however new: the channel publishes candidates only.
        assert_eq!(
            chosen("0.17.0", Some(Ok("0.18.0"))),
            ("0.17.0".into(), Channel::Stable)
        );
        assert_eq!(
            chosen("0.17.0", Some(Ok("0.18.0-beta.1"))),
            ("0.17.0".into(), Channel::Stable)
        );
        assert_eq!(
            chosen("0.17.0", Some(Ok("0.18.1-75"))),
            ("0.17.0".into(), Channel::Stable)
        );
        // No beta feed yet (404) or an unreadable one: the stable feed.
        assert_eq!(
            chosen("0.17.0", Some(Err(()))),
            ("0.17.0".into(), Channel::Stable)
        );
    }

    /// Safe mode reads the beta feed only for stable Scribe running a
    /// candidate, opted in or not; every other copy reads the stable feed.
    #[test]
    fn safe_mode_reads_the_beta_feed_only_on_a_candidate() {
        assert!(safe_mode_reads_beta(Flavor::Stable, "0.18.0-rc.1"));
        assert!(!safe_mode_reads_beta(Flavor::Stable, "0.18.0"));
        assert!(!safe_mode_reads_beta(Flavor::Stable, "0.17.3"));
        assert!(!safe_mode_reads_beta(Flavor::Dev, "0.18.0-rc.1"));
        assert!(!safe_mode_reads_beta(Flavor::Dev, "0.16.4-75"));
    }

    /// A refused candidate points at the beta release; anything else at the
    /// latest release.
    #[test]
    fn a_refused_candidate_links_to_the_beta_release() {
        assert_eq!(release_page_for("0.18.0-rc.2"), BETA_RELEASE_URL);
        assert_eq!(release_page_for("0.18.0"), RELEASES_PAGE_URL);
        assert_eq!(release_page_for("The update"), RELEASES_PAGE_URL);
    }

    /// The rescue: a candidate that cannot start finds the next candidate on
    /// the beta feed (served from this computer, which only a test build may
    /// read), and a stable copy's safe mode would not.
    #[cfg(feature = "test-updates")]
    #[test]
    fn safe_mode_finds_a_newer_candidate_for_a_running_candidate() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let entry = |version: &str| {
            format!(
                r#"{{"version":"{version}","platforms":{{"windows-x86_64":{{"url":"http://127.0.0.1:{port}/files/Scribe_{version}_x64-setup.exe","signature":"c2ln"}}}}}}"#
            )
        };
        let (stable, beta) = (entry("0.98.0"), entry("0.99.0-rc.2"));
        let serving = std::thread::spawn(move || {
            for request in server.incoming_requests() {
                let body = match request.url() {
                    "/latest/download/latest.json" => stable.clone(),
                    "/download/beta/latest-beta.json" => beta.clone(),
                    "/stop" => {
                        let _ = request.respond(tiny_http::Response::empty(200));
                        return;
                    }
                    _ => {
                        let _ = request.respond(tiny_http::Response::empty(404));
                        continue;
                    }
                };
                let _ = request.respond(tiny_http::Response::from_string(body));
            }
        });
        let base = format!("http://127.0.0.1:{port}");
        let source = Source {
            feed: format!("{base}{STABLE_FEED_PATH}"),
            beta_feed: Some(format!("{base}{BETA_FEED_PATH}")),
            public_key: "unused".into(),
            limits: Limits::default(),
        };
        let reads_beta = safe_mode_reads_beta(Flavor::Stable, "0.99.0-rc.1");
        let release = safe_mode_release(&source, reads_beta, "0.99.0-rc.1", &source.limits)
            .unwrap()
            .expect("the next candidate");
        assert_eq!(release.version.to_string(), "0.99.0-rc.2");
        assert!(release.url.ends_with("/Scribe_0.99.0-rc.2_x64-setup.exe"));
        // The stable feed alone has nothing newer for the candidate.
        assert!(
            safe_mode_release(&source, false, "0.99.0-rc.1", &source.limits)
                .unwrap()
                .is_none()
        );
        // A stable copy reads the stable feed alone in safe mode.
        let reads_beta = safe_mode_reads_beta(Flavor::Stable, "0.97.0");
        let release = safe_mode_release(&source, reads_beta, "0.97.0", &source.limits)
            .unwrap()
            .expect("the stable release");
        assert_eq!(release.version.to_string(), "0.98.0");
        let _ = Feed::fetch(&format!("{base}/stop"), &Limits::default());
        serving.join().unwrap();
    }

    /// The scenario the owner runs: a stable copy opts in, takes a
    /// candidate, then the final release. And one that opts out again keeps
    /// its candidate until a stable release is newer: never a downgrade.
    #[test]
    fn opting_in_then_out_never_goes_back_a_version() {
        let update = |running: &str, opted_in: bool, stable: &str, beta: &str| {
            let beta = reads_beta(Flavor::Stable, None, opted_in).then_some(Ok(beta));
            let (offered, _) = chosen(stable, beta);
            let result = result_from_feed(
                &feed(&format!(r#"{{"version":"{offered}","platforms":{{}}}}"#)),
                Channel::Stable,
                running,
                UpdateOs::Windows,
            )
            .unwrap();
            result.update_available.then_some(offered)
        };
        // Opted in on 0.17.0: the candidate, then the next candidate, then
        // the final release.
        assert_eq!(
            update("0.17.0", true, "0.17.0", "0.18.0-rc.1").as_deref(),
            Some("0.18.0-rc.1")
        );
        assert_eq!(
            update("0.18.0-rc.1", true, "0.17.0", "0.18.0-rc.2").as_deref(),
            Some("0.18.0-rc.2")
        );
        assert_eq!(
            update("0.18.0-rc.2", true, "0.18.0", "0.18.0-rc.2").as_deref(),
            Some("0.18.0")
        );
        assert_eq!(update("0.18.0", true, "0.18.0", "0.18.0-rc.2"), None);
        // Opted out on a candidate: nothing while the stable release is
        // older (no downgrade to 0.17.0), and no newer candidate either.
        assert_eq!(update("0.18.0-rc.1", false, "0.17.0", "0.18.0-rc.2"), None);
        // Then the next stable release that is newer.
        assert_eq!(
            update("0.18.0-rc.1", false, "0.18.0", "0.19.0-rc.1").as_deref(),
            Some("0.18.0")
        );
        // Never opted in: the candidates are never offered.
        assert_eq!(update("0.17.0", false, "0.17.0", "0.18.0-rc.1"), None);
        assert_eq!(
            update("0.17.0", false, "0.18.0", "0.19.0-rc.1").as_deref(),
            Some("0.18.0")
        );
    }

    /// The published feeds are HTTPS, and a release build refuses plain
    /// HTTP outright, even on this computer (`n8-update` without its
    /// `loopback-http` feature).
    #[cfg(not(feature = "test-updates"))]
    #[test]
    fn a_build_without_the_test_feature_refuses_http_feeds() {
        let error = Feed::fetch("http://127.0.0.1:9/latest.json", &Limits::default()).unwrap_err();
        assert!(matches!(error, n8_update::Error::InsecureUrl(_)), "{error}");
    }

    /// The names release.yml's signing step gives the setups (the bundler's
    /// names, before GitHub turns the space into a dot), so each flavor
    /// takes only its own though both share the key.
    #[test]
    fn each_flavor_takes_only_its_own_signed_setup() {
        let stable = signed_file_prefix(Flavor::Stable);
        let dev = signed_file_prefix(Flavor::Dev);
        assert_eq!(stable, "Scribe_");
        assert_eq!(dev, "Scribe Dev_");
        assert!("Scribe_0.16.3_x64-setup.exe".starts_with(&stable));
        assert!(!"Scribe Dev_0.16.4-71_x64-setup.exe".starts_with(&stable));
        assert!("Scribe Dev_0.16.4-71_x64-setup.exe".starts_with(&dev));
        assert!(!"Scribe_0.16.3_x64-setup.exe".starts_with(&dev));
    }

    #[cfg(all(feature = "e2e-audio", not(feature = "test-updates")))]
    #[test]
    fn the_end_to_end_build_never_checks() {
        assert!(source(Flavor::Stable, "0.16.3").is_err());
        assert!(source(Flavor::Dev, "0.16.3").is_err());
    }

    #[cfg(feature = "test-updates")]
    #[test]
    fn a_test_build_reads_each_flavors_path_under_the_test_base() {
        // One test owns these variables; nothing else in the crate reads them.
        for name in [test_input::BASE, test_input::KEY] {
            std::env::remove_var(name);
        }
        assert!(source(Flavor::Stable, "0.98.0").is_err());
        std::env::set_var(test_input::BASE, "http://127.0.0.1:47961/");
        // Without a test key a test build never checks: it never falls back
        // to the real key.
        assert!(source(Flavor::Stable, "0.98.0").is_err());
        std::env::set_var(test_input::KEY, "dGVzdA==");
        std::env::set_var(test_input::STALL_SECS, "5");
        std::env::set_var(test_input::MAX_BYTES, "1024");
        let stable = source(Flavor::Stable, "0.98.0").unwrap();
        assert_eq!(
            stable.feed,
            "http://127.0.0.1:47961/latest/download/latest.json"
        );
        assert_eq!(stable.public_key, "dGVzdA==");
        assert_eq!(stable.limits.stall, Duration::from_secs(5));
        assert_eq!(stable.limits.max_bytes, 1024);
        assert_eq!(
            stable.beta_feed.as_deref(),
            Some("http://127.0.0.1:47961/download/beta/latest-beta.json")
        );
        let dev = source(Flavor::Dev, "0.98.0").unwrap();
        assert_eq!(
            dev.feed,
            "http://127.0.0.1:47961/download/dev/latest-dev.json"
        );
        assert_eq!(dev.beta_feed, None);
        assert!(!test_fail_native());
        std::env::set_var(test_input::FAIL_NATIVE, "1");
        assert!(test_fail_native());
        std::env::set_var(test_input::FAIL_STARTS, "2@0.98.0");
        assert!(test_fail_start("0.98.0", 1));
        assert!(!test_fail_start("0.99.0", 0));
        for name in [
            test_input::BASE,
            test_input::KEY,
            test_input::STALL_SECS,
            test_input::MAX_BYTES,
            test_input::FAIL_NATIVE,
            test_input::FAIL_STARTS,
        ] {
            std::env::remove_var(name);
        }
    }

    #[cfg(not(feature = "test-updates"))]
    #[test]
    fn a_release_build_never_fails_on_purpose() {
        assert!(!test_fail_native());
        assert!(!test_fail_start("0.98.0", 0));
    }

    #[test]
    fn a_start_fails_on_purpose_only_for_its_version_and_count() {
        assert!(fail_start_requested("2@0.98.0", "0.98.0", 0));
        assert!(fail_start_requested(" 2 @ 0.98.0 ", "0.98.0", 1));
        assert!(!fail_start_requested("2@0.98.0", "0.98.0", 2));
        assert!(!fail_start_requested("2@0.98.0", "0.99.0", 0));
        assert!(!fail_start_requested("2", "0.98.0", 0));
        assert!(!fail_start_requested("x@0.98.0", "0.98.0", 0));
    }

    #[test]
    fn the_msi_upgrade_code_in_its_packed_form() {
        assert_eq!(
            packed_guid(MSI_UPGRADE_CODE).as_deref(),
            Some("5CFDDADA87E20095BBA3E8141AFCDD45")
        );
        assert_eq!(
            packed_guid("{ADADDFC5-2E78-5900-BB3A-8E41A1CFDD54}").as_deref(),
            Some("5CFDDADA87E20095BBA3E8141AFCDD45")
        );
        assert_eq!(packed_guid("not a guid"), None);
        assert_eq!(packed_guid("ADADDFC5-2E78-5900-BB3A"), None);
    }

    /// The bundler's MSI upgrade code for "Scribe"
    /// (`Uuid::new_v5(NAMESPACE_DNS, "Scribe.exe.app.x64")`), unless the
    /// config pins another.
    #[test]
    fn the_msi_upgrade_code_is_the_bundlers() {
        assert_eq!(
            uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_DNS, b"Scribe.exe.app.x64")
                .to_string()
                .to_uppercase(),
            MSI_UPGRADE_CODE
        );
        assert!(config("tauri.conf.json")["bundle"]["windows"]["wix"]["upgradeCode"].is_null());
    }

    #[test]
    fn an_msi_copy_never_installs_updates_itself() {
        let program_files = [
            PathBuf::from(r"C:\Program Files"),
            PathBuf::from(r"C:\Program Files (x86)\"),
        ];
        let nsis = Path::new(r"C:\Users\Jo Ann\AppData\Local\Scribe\Scribe.exe");
        assert_eq!(windows_manual_reason(nsis, &program_files, false), None);
        assert_eq!(
            windows_manual_reason(nsis, &program_files, true),
            Some(ManualReason::Msi)
        );
        for msi in [
            r"C:\Program Files\Scribe\Scribe.exe",
            r"c:\program files\Scribe\Scribe.exe",
            r"C:\Program Files (x86)\Scribe\Scribe.exe",
        ] {
            assert_eq!(
                windows_manual_reason(Path::new(msi), &program_files, false),
                Some(ManualReason::Msi),
                "{msi}"
            );
        }
        // A folder that only starts like Program Files is not under it.
        assert_eq!(
            windows_manual_reason(
                Path::new(r"C:\Program Files Extra\Scribe.exe"),
                &program_files,
                false
            ),
            None
        );
        assert_eq!(windows_manual_reason(nsis, &[PathBuf::new()], false), None);
    }

    #[test]
    fn macos_and_linux_only_announce() {
        if !cfg!(windows) {
            assert_eq!(manual_reason(Flavor::Stable), Some(ManualReason::Platform));
            assert_eq!(manual_reason(Flavor::Dev), Some(ManualReason::Platform));
        }
    }

    #[test]
    fn the_new_version_settles_the_install_record() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(INSTALL_RECORD);
        assert!(settle_record(&path, "0.99.0").is_none());
        write_record(
            &path,
            &InstallRecord::new("0.98.0", "0.99.0", InstallPath::Native, false),
        );
        let settled = settle_record(&path, "0.99.0").unwrap();
        assert_eq!(settled.outcome, Outcome::Installed);
        assert_eq!(settled.path, InstallPath::Native);
        // Once: the next start has nothing to settle.
        assert!(settle_record(&path, "0.99.0").is_none());
        let summary = last_install_summary(dir.path()).unwrap();
        assert!(
            summary.starts_with("Last update: 0.98.0 to 0.99.0 by the native updater ("),
            "{summary}"
        );
        assert!(unfinished_attempt(&path, "0.98.0", "0.99.0").is_none());
    }

    #[test]
    fn an_install_that_did_not_finish_is_not_retried_automatically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(INSTALL_RECORD);
        write_record(
            &path,
            &InstallRecord::new("0.98.0", "0.99.0", InstallPath::Plugin, false),
        );
        let settled = settle_record(&path, "0.98.0").unwrap();
        assert_eq!(settled.outcome, Outcome::NotFinished);
        assert_eq!(
            unfinished_attempt(&path, "0.98.0", "0.99.0"),
            Some(InstallPath::Plugin)
        );
        // A newer release is a new attempt.
        assert_eq!(unfinished_attempt(&path, "0.98.0", "0.99.1"), None);
        let summary = last_install_summary(dir.path()).unwrap();
        assert!(
            summary.starts_with(
                "Last update attempt: 0.98.0 to 0.99.0 by the plugin, as the fallback, did not finish"
            ),
            "{summary}"
        );
        // A setup that never started marks the record at once.
        write_record(
            &path,
            &InstallRecord::new("0.98.0", "0.99.0", InstallPath::Native, true),
        );
        mark_record(&path, Outcome::NotFinished);
        assert_eq!(
            unfinished_attempt(&path, "0.98.0", "0.99.0"),
            Some(InstallPath::Native)
        );
        assert!(last_install_summary(dir.path())
            .unwrap()
            .contains("by the native updater in safe mode"));
    }

    #[test]
    fn a_version_installed_by_hand_since_is_not_settled() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(INSTALL_RECORD);
        write_record(
            &path,
            &InstallRecord::new("0.98.0", "0.99.0", InstallPath::Native, false),
        );
        assert!(settle_record(&path, "1.2.0").is_none());
        std::fs::write(&path, "not json").unwrap();
        assert!(settle_record(&path, "0.99.0").is_none());
        assert!(last_install_summary(dir.path()).is_none());
    }

    /// The plugin, as a test stands it in: hears the version and progress,
    /// waits at `ready_to_install` like the real one, then fails as a setup
    /// that did not start would (the real one ends the process).
    struct FakeFallback {
        heard: Mutex<Vec<String>>,
        ready_at: Mutex<Option<Instant>>,
    }

    impl PluginFallback for FakeFallback {
        fn check(&self) -> Result<Option<(String, Option<String>)>, String> {
            Ok(Some(("0.99.0".into(), Some("Notes".into()))))
        }

        fn install(&self, steps: &dyn FallbackSteps) -> Result<(), FallbackError> {
            steps.found("0.99.0", Some(" Fixes "));
            steps.progress(Some(50.0));
            lock(&self.heard).push("downloaded".into());
            steps.ready_to_install("0.99.0");
            *lock(&self.ready_at) = Some(Instant::now());
            Err(FallbackError::Failed(
                "the test's setup did not start".into(),
            ))
        }
    }

    fn activities(host: &crate::host::RecordingHost) -> Vec<UpdateActivity> {
        host.events()
            .into_iter()
            .filter_map(|event| match event {
                CoreEvent::UpdateState(snapshot) => Some(snapshot.activity),
                _ => None,
            })
            .collect()
    }

    /// The fallback's install waits for the dictation in progress to end,
    /// records the plugin as the path, and a setup that did not start shows
    /// the failure and frees the next install.
    #[test]
    fn the_fallback_installs_only_once_the_dictation_ends() {
        use crate::app_state::AppEvent;
        let test = crate::core::test_core::TestCore::new();
        let core = test.core.clone();
        let fallback = Arc::new(FakeFallback {
            heard: Mutex::new(Vec::new()),
            ready_at: Mutex::new(None),
        });
        core.updates().set_fallback(fallback.clone());
        core.backend()
            .transition_app_state(AppEvent::StartRecording)
            .unwrap();
        let ended = {
            let core = core.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(600));
                core.backend()
                    .transition_app_state(AppEvent::CancelRecording)
                    .unwrap();
                Instant::now()
            })
        };
        let ticket = Ticket::begin(&core, true).unwrap();
        assert!(
            Ticket::begin(&core, false).is_none(),
            "one install at a time"
        );
        install(
            ticket,
            Some(NativeFailure::Transport(
                "the native download failed".into(),
            )),
        );
        let ended = ended.join().unwrap();
        let ready = lock(&fallback.ready_at).unwrap();
        assert!(
            ready >= ended,
            "the install started before the dictation ended"
        );

        let record = read_record(&core.paths().cache_dir().join(INSTALL_RECORD)).unwrap();
        assert_eq!(record.path, InstallPath::Plugin);
        assert_eq!(record.to, "0.99.0");
        assert_eq!(record.outcome, Outcome::Pending);

        let seen = activities(&test.host);
        let position = |wanted: fn(&UpdateActivity) -> bool| seen.iter().position(wanted);
        let waiting = position(|a| {
            matches!(
                a,
                UpdateActivity::Waiting {
                    automatic: true,
                    ..
                }
            )
        });
        let installing = position(|a| matches!(a, UpdateActivity::Installing { .. }));
        assert!(waiting.is_some() && waiting < installing, "{seen:?}");
        match seen.last().unwrap() {
            UpdateActivity::Failed {
                version, message, ..
            } => {
                assert_eq!(version.as_deref(), Some("0.99.0"));
                assert!(message.contains("the native download failed"), "{message}");
                assert!(
                    message.contains("the test's setup did not start"),
                    "{message}"
                );
            }
            other => panic!("ended {other:?}"),
        }
        let snapshot = core.updates().snapshot(core.host().as_ref());
        assert_eq!(snapshot.available.unwrap().notes.as_deref(), Some("Fixes"));
        assert!(
            Ticket::begin(&core, false).is_some(),
            "the next install may start"
        );
    }

    /// Scribe Dev proves the native path alone: it never uses the plugin.
    #[test]
    fn scribe_dev_has_no_fallback() {
        let updater = Updater::default();
        updater.set_fallback(Arc::new(FakeFallback {
            heard: Mutex::new(Vec::new()),
            ready_at: Mutex::new(None),
        }));
        assert!(updater.fallback(Flavor::Stable).is_some());
        assert!(updater.fallback(Flavor::Dev).is_none());
    }

    /// An install thread that dies (a panic) still shows the failure and
    /// lets the next install start.
    #[test]
    fn an_install_that_panics_frees_the_next_one() {
        let test = crate::core::test_core::TestCore::new();
        let core = test.core.clone();
        let ticket = Ticket::begin(&core, false).unwrap();
        let died = std::thread::spawn(move || {
            let _ticket = ticket;
            panic!("the install thread died");
        })
        .join();
        assert!(died.is_err());
        assert!(matches!(
            activities(&test.host).last(),
            Some(UpdateActivity::Failed { message, .. }) if message == "The update stopped unexpectedly."
        ));
        assert!(Ticket::begin(&core, false).is_some());
    }

    /// Without a setup waiting, the shell's exit is never refused.
    #[test]
    fn an_exit_without_a_setup_is_never_refused() {
        use crate::app_state::AppEvent;
        let test = crate::core::test_core::TestCore::new();
        test.core
            .backend()
            .transition_app_state(AppEvent::StartRecording)
            .unwrap();
        assert!(!exit_requested(&test.core, Some(UPDATE_EXIT_CODE)));
        assert!(test.core.updates().take_pending_install().is_none());
    }

    /// A quit, a sign-out or a Restart Manager close is never refused and
    /// never lets a waiting setup start.
    #[test]
    fn only_the_update_exit_code_may_start_a_setup() {
        let test = crate::core::test_core::TestCore::new();
        let updater = test.core.updates();
        for code in [None, Some(0), Some(1)] {
            assert!(!exit_requested(&test.core, code));
            assert!(!updater.0.exiting_for_update.load(Ordering::SeqCst));
        }
        assert!(updater.0.exiting.load(Ordering::SeqCst));
        assert_ne!(UPDATE_EXIT_CODE, 0);
    }

    /// The plugin, as a test stands it in, finding nothing or failing to
    /// check (offline); it counts how often it is asked.
    struct NoUpdateFallback {
        asked: std::sync::atomic::AtomicUsize,
        offline: bool,
    }

    impl PluginFallback for NoUpdateFallback {
        fn check(&self) -> Result<Option<(String, Option<String>)>, String> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            if self.offline {
                Err("offline".into())
            } else {
                Ok(None)
            }
        }

        fn install(&self, _steps: &dyn FallbackSteps) -> Result<(), FallbackError> {
            self.check().map(|_| ()).map_err(FallbackError::Failed)
        }
    }

    fn no_update(offline: bool) -> Arc<NoUpdateFallback> {
        Arc::new(NoUpdateFallback {
            asked: std::sync::atomic::AtomicUsize::new(0),
            offline,
        })
    }

    /// An offline launch: the launch check failed, the plugin cannot check
    /// either, and no update is known, so nothing is shown.
    #[test]
    fn an_offline_launch_shows_nothing() {
        for offline in [true, false] {
            let test = crate::core::test_core::TestCore::new();
            let fallback = no_update(offline);
            test.core.updates().set_fallback(fallback.clone());
            let ticket = Ticket::begin(&test.core, true).unwrap();
            install(
                ticket,
                Some(NativeFailure::Transport("download failed: offline".into())),
            );
            assert_eq!(fallback.asked.load(Ordering::SeqCst), 1);
            let seen = activities(&test.host);
            assert_eq!(seen.last(), Some(&UpdateActivity::Idle), "{seen:?}");
            assert!(
                !seen
                    .iter()
                    .any(|a| matches!(a, UpdateActivity::Failed { .. })),
                "{seen:?}"
            );
        }
    }

    /// An update known to exist whose download failed, with the plugin
    /// finding nothing, is a failure the user sees.
    #[test]
    fn a_known_update_that_could_not_be_downloaded_is_shown_as_failed() {
        let test = crate::core::test_core::TestCore::new();
        test.core.updates().set_fallback(no_update(false));
        let mut ticket = Ticket::begin(&test.core, true).unwrap();
        ticket.version = Some("0.99.0".into());
        fall_back(
            &test.core,
            ticket,
            "download failed: http status: 404".into(),
        );
        assert!(matches!(
            activities(&test.host).last(),
            Some(UpdateActivity::Failed { version: Some(v), .. }) if v == "0.99.0"
        ));
    }

    /// A refused update is never handed to the plugin.
    #[test]
    fn a_refused_update_never_falls_back() {
        let test = crate::core::test_core::TestCore::new();
        let fallback = no_update(false);
        test.core.updates().set_fallback(fallback.clone());
        let mut ticket = Ticket::begin(&test.core, true).unwrap();
        ticket.version = Some("0.99.0".into());
        let ticket = ticket;
        install(
            ticket,
            Some(NativeFailure::Refused(
                "the signature does not match".into(),
            )),
        );
        assert_eq!(fallback.asked.load(Ordering::SeqCst), 0);
        match activities(&test.host).last() {
            Some(UpdateActivity::Failed { message, .. }) => {
                assert!(message.contains(RELEASES_PAGE_URL), "{message}");
                assert!(
                    message.contains("the signature does not match"),
                    "{message}"
                );
            }
            other => panic!("ended {other:?}"),
        }
    }

    /// Only a failure to get the bytes may fall back; every trust refusal,
    /// and anything unknown, is a refusal.
    #[test]
    fn only_transport_failures_fall_back() {
        use n8_update::Error;
        let transport = [
            Error::Http("404".into()),
            Error::Stalled { seconds: 5 },
            Error::Incomplete {
                expected: 2,
                received: 1,
            },
            Error::TooLarge { limit: 1 },
            Error::Io(std::io::Error::other("disk")),
            Error::InvalidFeed("not json".into()),
        ];
        for error in transport {
            assert!(matches!(
                NativeFailure::from_error(error),
                NativeFailure::Transport(_)
            ),);
        }
        let refused = [
            Error::BadSignature("no".into()),
            Error::InvalidSignatureFormat("no".into()),
            Error::MissingSignedVersion,
            Error::SignedVersionMismatch {
                signed: "1".into(),
                announced: "2".into(),
            },
            Error::WrongFile {
                signed: "a".into(),
                expected_prefix: "b".into(),
            },
            Error::NotNewer {
                offered: "1".into(),
                current: "2".into(),
            },
            Error::NotAnInstaller,
            Error::InsecureUrl("http://x".into()),
        ];
        for error in refused {
            assert!(matches!(
                NativeFailure::from_error(error),
                NativeFailure::Refused(_)
            ));
        }
    }

    /// Once Scribe closes for the setup, a dictation that starts meanwhile
    /// is refused with a notice instead of being cut off by the exit.
    #[test]
    fn a_dictation_started_while_closing_for_the_setup_is_refused() {
        let test = crate::core::test_core::TestCore::new();
        close_for_update(&test.core, "0.99.0", false);
        let refused = test
            .core
            .dictation_worker()
            .call(crate::dictation_worker::DictationCommand::Start {
                request: None,
                allow_auto_stop: true,
            })
            .unwrap_err();
        assert_eq!(refused.code, "closing_for_update");
        assert!(lock(&test.ran).is_empty());
    }

    /// A key pair and a signature in Tauri's form (base64 of minisign's
    /// text), as `tauri signer sign --app-version` writes them.
    fn signed(data: &[u8], file: &str, version: Option<&str>) -> (String, String) {
        use base64::engine::general_purpose::STANDARD;
        let pair = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        let public = STANDARD.encode(pair.pk.to_box().unwrap().to_string());
        let mut comment = format!("timestamp:1796000000\tfile:{file}");
        if let Some(version) = version {
            comment.push_str(&format!("\tversion:{version}"));
        }
        let signature = minisign::sign(
            Some(&pair.pk),
            &pair.sk,
            std::io::Cursor::new(data),
            Some(&comment),
            Some("signature from tauri secret key"),
        )
        .unwrap();
        (public, STANDARD.encode(signature.to_string()))
    }

    /// The plugin's download passes only the native path's checks: the key,
    /// the signed version, and this flavor's file name.
    #[test]
    fn the_plugins_download_is_checked_like_a_native_one() {
        let data = b"MZ a setup";
        let (key, signature) = signed(data, "Scribe_0.99.0_x64-setup.exe", Some("0.99.0"));
        assert_eq!(
            check_signed_download(data, &signature, &key, "0.99.0", "Scribe_"),
            Ok(())
        );
        // Scribe Dev's setup, offered to Scribe.
        let (dev_key, dev) = signed(data, "Scribe Dev_0.99.0_x64-setup.exe", Some("0.99.0"));
        let refused = check_signed_download(data, &dev, &dev_key, "0.99.0", "Scribe_").unwrap_err();
        assert!(
            refused.contains("Scribe Dev_0.99.0_x64-setup.exe"),
            "{refused}"
        );
        // Another version, no version, a changed byte, another key.
        assert!(check_signed_download(data, &signature, &key, "0.99.1", "Scribe_").is_err());
        let (bare_key, bare) = signed(data, "Scribe_0.99.0_x64-setup.exe", None);
        assert!(check_signed_download(data, &bare, &bare_key, "0.99.0", "Scribe_").is_err());
        assert!(
            check_signed_download(b"MZ a setuq", &signature, &key, "0.99.0", "Scribe_").is_err()
        );
        assert!(check_signed_download(data, &signature, &dev_key, "0.99.0", "Scribe_").is_err());
    }

    /// The plugin, as a test stands it in, offering a download the engine
    /// refuses: it is never installed, and the last record stays.
    struct RefusingFallback;

    impl PluginFallback for RefusingFallback {
        fn check(&self) -> Result<Option<(String, Option<String>)>, String> {
            Ok(None)
        }

        fn install(&self, steps: &dyn FallbackSteps) -> Result<(), FallbackError> {
            steps.found("0.99.0", None);
            let data = b"MZ a setup";
            let (_, signature) = signed(data, "Scribe Dev_0.99.0_x64-setup.exe", Some("0.99.0"));
            match steps.verify(data, &signature, "0.99.0") {
                Ok(()) => panic!("a setup signed by another key passed"),
                Err(reason) => {
                    steps.not_started();
                    Err(FallbackError::Refused(reason))
                }
            }
        }
    }

    #[test]
    fn a_download_the_plugin_got_but_the_engine_refuses_is_never_installed() {
        let test = crate::core::test_core::TestCore::new();
        let record = test.core.paths().cache_dir().join(INSTALL_RECORD);
        write_record(
            &record,
            &InstallRecord::new("0.97.0", "0.98.0", InstallPath::Native, false),
        );
        let before = std::fs::read(&record).unwrap();
        test.core.updates().set_fallback(Arc::new(RefusingFallback));
        let ticket = Ticket::begin(&test.core, true).unwrap();
        install(
            ticket,
            Some(NativeFailure::Transport("download failed".into())),
        );
        match activities(&test.host).last() {
            Some(UpdateActivity::Failed { message, .. }) => {
                assert!(message.contains(RELEASES_PAGE_URL), "{message}")
            }
            other => panic!("ended {other:?}"),
        }
        assert_eq!(std::fs::read(&record).unwrap(), before);
    }

    /// A plugin setup that did not start puts the last install's record
    /// back, as it was.
    #[test]
    fn a_plugin_setup_that_did_not_start_keeps_the_last_record() {
        let test = crate::core::test_core::TestCore::new();
        let record = test.core.paths().cache_dir().join(INSTALL_RECORD);
        write_record(
            &record,
            &InstallRecord::new("0.97.0", "0.98.0", InstallPath::Native, false),
        );
        let before = std::fs::read(&record).unwrap();
        let ticket = Ticket::begin(&test.core, false).unwrap();
        let steps = Steps {
            ticket: &ticket,
            version: Mutex::new(None),
            previous_record: Mutex::new(None),
        };
        steps.ready_to_install("0.99.0");
        assert_ne!(std::fs::read(&record).unwrap(), before);
        steps.not_started();
        assert_eq!(std::fs::read(&record).unwrap(), before);
        drop(steps);
        ticket.finish();
    }

    /// An install that stops after it closed dictation for the setup (a
    /// panic between ready_to_install and not_started) opens it again.
    #[test]
    fn an_install_that_dies_after_closing_dictation_opens_it_again() {
        let test = crate::core::test_core::TestCore::new();
        let core = test.core.clone();
        let ticket = Ticket::begin(&core, false).unwrap();
        let died = std::thread::spawn(move || {
            let steps = Steps {
                ticket: &ticket,
                version: Mutex::new(None),
                previous_record: Mutex::new(None),
            };
            steps.ready_to_install("0.99.0");
            panic!("the plugin's install panicked");
        })
        .join();
        assert!(died.is_err());
        let start =
            test.core
                .dictation_worker()
                .call(crate::dictation_worker::DictationCommand::Start {
                    request: None,
                    allow_auto_stop: true,
                });
        assert!(
            !matches!(&start, Err(error) if error.code == "closing_for_update"),
            "{start:?}"
        );
    }

    /// The plugin's own check must require the signed version too, as the
    /// native check does.
    #[test]
    fn the_plugin_requires_the_signed_version() {
        assert_eq!(
            config("tauri.conf.json")["plugins"]["updater"]["requireSignedVersion"],
            true
        );
    }

    /// The plugin's check stands in when the native one fails, and a new
    /// version is announced once.
    #[test]
    fn a_background_check_announces_a_version_once() {
        let test = crate::core::test_core::TestCore::new();
        let core = test.core.clone();
        let newer = || Some(("0.99.0".to_string(), None, Channel::Stable));
        assert_eq!(remember(&core, newer(), true).as_deref(), Some("0.99.0"));
        assert_eq!(remember(&core, newer(), true), None);
        let snapshot = core.updates().snapshot(core.host().as_ref());
        let available = snapshot.available.unwrap();
        assert!(available.announced);
        assert_eq!(available.release_url, RELEASES_PAGE_URL);
        assert!(snapshot.last_checked.is_some());
        // A release candidate links to the beta release.
        let candidate = Some(("1.0.0-rc.1".to_string(), None, Channel::Beta));
        assert_eq!(remember(&core, candidate, false), None);
        assert_eq!(
            core.updates()
                .snapshot(core.host().as_ref())
                .available
                .unwrap()
                .release_url,
            BETA_RELEASE_URL
        );
        // Up to date clears it.
        assert_eq!(remember(&core, None, true), None);
        assert!(core
            .updates()
            .snapshot(core.host().as_ref())
            .available
            .is_none());
    }

    #[test]
    fn download_progress_in_percent() {
        assert_eq!(percent(0, None), None);
        assert_eq!(percent(5, Some(0)), None);
        assert_eq!(percent(50, Some(200)), Some(25.0));
        assert_eq!(percent(300, Some(200)), Some(100.0));
    }

    #[test]
    fn safe_mode_needs_two_failed_starts() {
        let dir = tempfile::tempdir().unwrap();
        for failed_before in 0..SAFE_MODE_AFTER {
            let checked = std::cell::Cell::new(false);
            assert!(
                run_safe_mode(Flavor::Stable, "0.98.0", dir.path(), failed_before, || {
                    checked.set(true)
                })
                .is_none()
            );
            assert!(!checked.get(), "no check before two failed starts");
        }
        assert_eq!(SAFE_MODE_AFTER, 2);
        // Safe mode's whole budget stays well under two minutes, with nothing
        // on screen.
        assert!(SAFE_MODE_TOTAL <= Duration::from_secs(60));
        assert!(SAFE_MODE_STALL < SAFE_MODE_TOTAL && SAFE_MODE_CONNECT < SAFE_MODE_TOTAL);
    }
}
