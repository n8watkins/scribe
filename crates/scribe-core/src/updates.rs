//! Scribe's update policy: which feed a flavor reads, which key it trusts,
//! the version it compares against, and the native updater's shadow run.
//! The mechanism (feed format, download, signature, installer arguments) is
//! `n8-update`, in n8watkins/native-kit, which N8 Tray shares
//! (`docs/NATIVE-PHASE2.md`, step 6).
//!
//! Today the webview still installs updates on Windows through
//! `tauri-plugin-updater`. Beside it, the shadow run downloads and verifies
//! the same update natively and only logs the outcome, so the first releases
//! that carry it prove the native download and signature check on real
//! installs before step 7 lets it install.
//!
//! On macOS and Linux the feed carries no package for them, so `check` only
//! tells the interface a new version is out and it links to the release.

use std::path::Path;
use std::time::Duration;

use n8_update::{Feed, Limits, SignedVersion, Trust};
use serde::Serialize;

use crate::core::Core;
use crate::error::CommandError;
use crate::host::{Flavor, Host};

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
/// The webview updater's stall limit (`App.tsx`, `STALL_MS`).
const STALL: Duration = Duration::from_secs(90);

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
/// turn on; `release.yml` refuses an executable that names these): the
/// update test job (`.github/workflows/updater.yml`) points the native
/// updater at a server on the runner and a key made in the job.
#[cfg(feature = "test-updates")]
mod test_input {
    /// Replaces `https://github.com/n8watkins/scribe/releases`; each flavor
    /// keeps its own path under it. Unset, a test build never checks.
    pub const BASE: &str = "SCRIBE_TEST_UPDATE_BASE";
    /// Replaces the public key.
    pub const KEY: &str = "SCRIBE_TEST_UPDATE_KEY";
    /// Shortens the stall limit, in seconds.
    pub const STALL_SECS: &str = "SCRIBE_TEST_UPDATE_STALL_SECS";
    /// Lowers the size cap, in bytes.
    pub const MAX_BYTES: &str = "SCRIBE_TEST_UPDATE_MAX_BYTES";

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
    public_key: String,
    limits: Limits,
}

fn source(flavor: Flavor, app_version: &str) -> Result<Source, &'static str> {
    if cfg!(feature = "e2e-audio") {
        // The end-to-end build never checks: its own updater config points
        // the plugin at a dead local address, and the native updater stays
        // off entirely.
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
        let mut limits = limits;
        if let Some(seconds) = test_input::var(test_input::STALL_SECS).and_then(|s| s.parse().ok())
        {
            limits.stall = Duration::from_secs(seconds);
        }
        if let Some(bytes) = test_input::var(test_input::MAX_BYTES).and_then(|s| s.parse().ok()) {
            limits.max_bytes = bytes;
        }
        Ok(Source {
            feed: format!("{}{}", base.trim_end_matches('/'), feed_path(flavor)),
            public_key: test_input::var(test_input::KEY).unwrap_or_else(|| PUBLIC_KEY.to_string()),
            limits,
        })
    }
    #[cfg(not(feature = "test-updates"))]
    Ok(Source {
        feed: flavor.update_feed().to_string(),
        public_key: PUBLIC_KEY.to_string(),
        limits,
    })
}

/// What the interface shows about the newest release.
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

fn failure(message: impl Into<String>) -> CommandError {
    CommandError::new("update_check_failed", message)
}

/// Reads this flavor's feed and compares it with the running app's version.
/// Works on every system; on Windows the webview uses the updater plugin
/// for this until step 7.
pub fn check(host: &dyn Host) -> Result<UpdateCheckResult, CommandError> {
    let current = host.app_version();
    let source = source(host.flavor(), &current).map_err(failure)?;
    let feed = Feed::fetch(&source.feed, &source.limits).map_err(|error| {
        failure(format!(
            "Could not read the latest release from GitHub. {error}"
        ))
    })?;
    result_from_feed(&feed, &current)
}

fn result_from_feed(feed: &Feed, current: &str) -> Result<UpdateCheckResult, CommandError> {
    let current_version = n8_update::parse_version(current)
        .map_err(|error| failure(format!("This copy's version is not readable. {error}")))?;
    Ok(UpdateCheckResult {
        current_version: current.to_string(),
        latest_version: feed.version.to_string(),
        update_available: n8_update::is_newer(&feed.version, &current_version),
        release_url: RELEASES_PAGE_URL.to_string(),
        release_notes: feed
            .notes
            .as_deref()
            .map(str::trim)
            .filter(|notes| !notes.is_empty())
            .map(str::to_string),
    })
}

/// How a shadow run ended, for the log and the tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShadowOutcome {
    /// The checks are off in this build, or the setting is off.
    Skipped(String),
    /// The feed names no newer version.
    UpToDate { feed_version: String },
    /// The update downloaded and its signature (with the signed version and
    /// this flavor's file name) checked out; the file was deleted again.
    Verified { version: String },
    /// This version was verified by an earlier start, so it is not
    /// downloaded again.
    AlreadyVerified { version: String },
    /// Reading the feed failed.
    CheckFailed(String),
    /// The update was refused or could not be downloaded.
    Refused { version: String, reason: String },
}

const LOG_PREFIX: &str = "Update check (native)";

/// Download folders older than this are left by a run that ended
/// mid-download (the plugin's install exits Scribe at once); no download or
/// setup takes this long.
const STALE_DOWNLOADS: Duration = Duration::from_secs(24 * 60 * 60);

/// The file, in the cache folder, that remembers the last version the shadow
/// run verified, so each version is downloaded and verified once.
pub const VERIFIED_MEMO: &str = "update-verified.txt";

/// The signed file name's prefix for a flavor: release.yml signs
/// `Scribe_<v>_x64-setup.exe` and `Scribe Dev_<v>_x64-setup.exe` with the
/// same key, so each flavor only takes its own.
pub fn signed_file_prefix(flavor: Flavor) -> String {
    format!("{}_", flavor.product_name())
}

/// Checks, downloads and verifies the newest update natively, logs the
/// outcome and deletes the file. Never starts an installer. `memo` is the
/// file remembering the last verified version (see [`VERIFIED_MEMO`]).
pub fn shadow_run(flavor: Flavor, app_version: &str, memo: &Path) -> ShadowOutcome {
    let outcome = shadow_outcome(flavor, app_version, memo);
    match &outcome {
        ShadowOutcome::Skipped(reason) => log::info!("{LOG_PREFIX}: skipped: {reason}"),
        ShadowOutcome::UpToDate { feed_version } => {
            log::info!("{LOG_PREFIX}: up to date ({app_version}; the feed names {feed_version})")
        }
        ShadowOutcome::Verified { version } => log::info!("{LOG_PREFIX}: {version} verified"),
        ShadowOutcome::AlreadyVerified { version } => {
            log::info!("{LOG_PREFIX}: {version} already verified")
        }
        ShadowOutcome::CheckFailed(reason) => log::warn!("{LOG_PREFIX}: check failed: {reason}"),
        ShadowOutcome::Refused { version, reason } => {
            log::warn!("{LOG_PREFIX}: {version} refused: {reason}")
        }
    }
    outcome
}

fn shadow_outcome(flavor: Flavor, app_version: &str, memo: &Path) -> ShadowOutcome {
    let source = match source(flavor, app_version) {
        Ok(source) => source,
        Err(reason) => return ShadowOutcome::Skipped(reason.to_string()),
    };
    let current = match n8_update::parse_version(app_version) {
        Ok(version) => version,
        Err(error) => return ShadowOutcome::CheckFailed(error.to_string()),
    };
    let feed = match Feed::fetch(&source.feed, &source.limits) {
        Ok(feed) => feed,
        Err(error) => return ShadowOutcome::CheckFailed(error.to_string()),
    };
    if !n8_update::is_newer(&feed.version, &current) {
        return ShadowOutcome::UpToDate {
            feed_version: feed.version.to_string(),
        };
    }
    let version = feed.version.to_string();
    if std::fs::read_to_string(memo).is_ok_and(|verified| verified.trim() == version) {
        return ShadowOutcome::AlreadyVerified { version };
    }
    let refused = |reason: String| ShadowOutcome::Refused {
        version: version.clone(),
        reason,
    };
    let release = match feed.release_for(&[WINDOWS_TARGET]) {
        Ok(release) => release,
        Err(error) => return refused(error.to_string()),
    };
    log::info!("{LOG_PREFIX}: {version} found, downloading");
    let file_name = format!("{}-{version}-setup.exe", flavor.product_name());
    let downloaded = match n8_update::download(&release.url, &source.limits, &file_name, |_| {}) {
        Ok(downloaded) => downloaded,
        Err(error) => return refused(error.to_string()),
    };
    let bytes = downloaded.len();
    // Every release from step 6 on is signed with its version, so the
    // signature must name the version the feed announces, and the file name
    // this flavor's setup is signed under.
    let prefix = signed_file_prefix(flavor);
    let trust = Trust {
        public_key: &source.public_key,
        signed_version: SignedVersion::Required,
        file_prefix: Some(&prefix),
    };
    match downloaded.verify(&release, &trust) {
        Ok(verified) => {
            log::info!(
                "{LOG_PREFIX}: {version} signature checked ({bytes} bytes, {})",
                verified.verified().trusted_comment.replace('\t', " ")
            );
            // Dropping it deletes the file and its folder: this step never
            // installs.
            drop(verified);
            if let Err(error) = std::fs::write(memo, &version) {
                log::warn!("{LOG_PREFIX}: could not remember {version}: {error}");
            }
            ShadowOutcome::Verified { version }
        }
        Err(error) => refused(error.to_string()),
    }
}

/// Starts the shadow run on a thread of its own at launch, on Windows only
/// (where the webview's updater installs). The thread first removes download
/// folders an earlier run left (the plugin's install exits Scribe at once,
/// even mid-download), then, when automatic update checks are on, reads the
/// same feed the plugin reads and verifies a newer version once.
pub fn spawn_shadow_run(core: &Core, auto_check_enabled: bool) {
    if !cfg!(windows) {
        return;
    }
    let flavor = core.flavor();
    let app_version = core.host().app_version();
    let memo = core.paths().cache_dir().join(VERIFIED_MEMO);
    let spawned = std::thread::Builder::new()
        .name("update-shadow".into())
        .spawn(move || {
            let removed = n8_update::cleanup_stale(STALE_DOWNLOADS);
            if removed > 0 {
                log::info!("{LOG_PREFIX}: removed {removed} old download folder(s)");
            }
            if !auto_check_enabled {
                log::info!("{LOG_PREFIX}: skipped: automatic update checks are off");
                return;
            }
            shadow_run(flavor, &app_version, &memo);
        });
    if let Err(error) = spawned {
        log::warn!("{LOG_PREFIX}: could not start: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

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
            "0.16.3",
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
            !result_from_feed(&latest, "0.16.3")
                .unwrap()
                .update_available
        );
        assert!(
            !result_from_feed(&latest, "0.17.0")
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
            result_from_feed(&dev, "0.16.4-57")
                .unwrap()
                .update_available
        );
        assert!(
            !result_from_feed(&dev, "0.16.4-70")
                .unwrap()
                .update_available
        );
        assert!(!result_from_feed(&dev, "0.16.4").unwrap().update_available);
        assert!(result_from_feed(&dev, "0.16.3").unwrap().update_available);
    }

    #[test]
    fn an_unreadable_running_version_is_an_error() {
        let latest = feed(r#"{"version":"0.16.3","platforms":{}}"#);
        assert!(result_from_feed(&latest, "dev").is_err());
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

    #[cfg(feature = "e2e-audio")]
    #[test]
    fn the_end_to_end_build_never_checks() {
        assert!(source(Flavor::Stable, "0.16.3").is_err());
        assert!(matches!(
            shadow_outcome(Flavor::Dev, "0.16.3", Path::new("unused")),
            ShadowOutcome::Skipped(_)
        ));
    }

    #[cfg(all(feature = "test-updates", not(feature = "e2e-audio")))]
    #[test]
    fn a_test_build_reads_each_flavors_path_under_the_test_base() {
        // One test owns these variables; nothing else in the crate reads them.
        std::env::remove_var(test_input::BASE);
        assert!(matches!(
            shadow_outcome(Flavor::Stable, "0.98.0", Path::new("unused")),
            ShadowOutcome::Skipped(_)
        ));
        std::env::set_var(test_input::BASE, "http://127.0.0.1:47961/");
        std::env::set_var(test_input::STALL_SECS, "5");
        std::env::set_var(test_input::MAX_BYTES, "1024");
        let stable = source(Flavor::Stable, "0.98.0").unwrap();
        assert_eq!(
            stable.feed,
            "http://127.0.0.1:47961/latest/download/latest.json"
        );
        assert_eq!(stable.public_key, PUBLIC_KEY);
        assert_eq!(stable.limits.stall, Duration::from_secs(5));
        assert_eq!(stable.limits.max_bytes, 1024);
        let dev = source(Flavor::Dev, "0.98.0").unwrap();
        assert_eq!(
            dev.feed,
            "http://127.0.0.1:47961/download/dev/latest-dev.json"
        );
        std::env::set_var(test_input::KEY, "dGVzdA==");
        assert_eq!(
            source(Flavor::Dev, "0.98.0").unwrap().public_key,
            "dGVzdA=="
        );
        for name in [
            test_input::BASE,
            test_input::KEY,
            test_input::STALL_SECS,
            test_input::MAX_BYTES,
        ] {
            std::env::remove_var(name);
        }
    }
}
