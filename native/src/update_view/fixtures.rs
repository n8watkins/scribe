//! Every state of the update screens as a model fed with a made-up engine
//! state: what the golden pictures draw, what the Windows proof shows and
//! what the web comparison sets today's screens to. No network, no engine,
//! no clock: "last checked" is a fixed time in a fixed zone.
#![forbid(unsafe_code)]

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Mutex;

use chrono::{FixedOffset, TimeZone, Utc};
use scribe_core::error::CommandError;
use scribe_core::updates::{
    AvailableUpdate, ManualReason, UpdateActivity, UpdateCheckResult, UpdateSnapshot,
};

use super::{UpdateEngine, UpdateModel, UpdateSetting, UpdateSettings, lock};

/// Which screen a scene shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The Updates card of General.
    Panel,
    /// The full-window update screen.
    Overlay,
    /// The "What's new" line.
    Banner,
}

/// One state of one screen.
#[derive(Debug, Clone)]
pub struct Scene {
    pub name: &'static str,
    pub kind: Kind,
    pub model: UpdateModel,
}

/// The version the fixtures run.
pub const CURRENT: &str = "0.19.0";
/// The version they are offered.
pub const NEWER: &str = "0.20.0";
/// A beta version.
pub const BETA: &str = "0.20.0-rc.1";

/// A section of a changelog, as release-kit writes one.
pub const NOTES: &str = "### Features\n\n\
- Scribe installs updates with its own updater, and waits for a dictation in progress to finish before it restarts.\n\
- **Get beta versions** in General, under Updates, lets you try the next version early.\n\
- The Updates card shows the new version's notes with the `Install` button.\n\n\
### Bug fixes\n\n\
- A version that cannot start twice in a row is replaced by the next fixed one on its own.\n\
- Copies installed from the MSI package link to the [release](https://github.com/n8watkins/scribe/releases) instead of installing over themselves.";

/// Notes with every inline mark in a list: **bold**, `code` (one piece and
/// one over two words), links (one word and two), a hyphen the line may
/// break at, and a word wider than a whole line. Every link is one the real
/// engine opens (`scribe_desktop::open::release_link`).
pub const RICH_NOTES: &str = "### Features in `0.20`\n\n\
- **Get beta versions** in General lets you try the next version early, and `Check now` asks at once.\n\
- The card links to the [release page](https://github.com/n8watkins/scribe/releases) and to [GitHub](https://github.com/n8watkins/scribe/blob/main/README.md).\n\
- The setup's checksum 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08 is checked before it runs.";

/// Marks wider than a whole line, which keep their style as they wrap: a
/// backticked 64-character checksum (a code chip over three lines, one
/// left edge, one right edge) and a long **bold** name; and a no-break
/// space ("10\u{a0}MB") the line never breaks at.
pub const LONG_NOTES: &str = "- The 10\u{a0}MB setup's SHA-256 is `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855`, and **SCRIBE_PASTE_DELAY_MILLISECONDS_FOR_REMOTE_DESKTOPS** is read at start.";

/// One long paragraph with marks inside it, and text that must not be read
/// as markup.
pub const PARAGRAPH_NOTES: &str = "Dictation into a window that closes while you speak no longer loses the last sentence: **Scribe keeps what it heard** and pastes it into the window that takes its place, or copies it when there is none. Set `paste delay` in the settings file if your apps need more time, and see the [troubleshooting guide](https://github.com/n8watkins/scribe/blob/main/docs/README.md) for the built-in checks. Stars like 2 * 3 * 4, a **lone mark, an `unclosed tick, <b>tags</b> and [a link](http://example.com) stay as written.";

/// The notes of a short release, one paragraph.
pub const SHORT_NOTES: &str = "Security fixes and faster model loading.";

/// 12:03:41 UTC on 2026-12-08, in milliseconds.
pub fn checked_at() -> i64 {
    Utc.with_ymd_and_hms(2026, 12, 8, 12, 3, 41)
        .single()
        .map(|t| t.timestamp_millis())
        .unwrap_or_default()
}

/// A snapshot of a Windows copy that installs updates itself.
pub fn snapshot() -> UpdateSnapshot {
    UpdateSnapshot {
        current_version: CURRENT.to_string(),
        install_in_app: true,
        manual_reason: None,
        beta_channel: false,
        last_checked: Some(checked_at()),
        available: None,
        activity: UpdateActivity::Idle,
    }
}

/// `snapshot` with `version` on offer.
pub fn offering(version: &str, notes: Option<&str>) -> UpdateSnapshot {
    UpdateSnapshot {
        available: Some(AvailableUpdate {
            version: version.to_string(),
            notes: notes.map(str::to_string),
            release_url: format!("https://github.com/n8watkins/scribe/releases/tag/v{version}"),
            announced: true,
        }),
        ..snapshot()
    }
}

fn model(snapshot: UpdateSnapshot) -> UpdateModel {
    let mut model = UpdateModel::new();
    // The fixtures run in UTC, whatever zone the machine is in.
    model.set_utc_offset(FixedOffset::east_opt(0).expect("UTC is a zone"));
    model.set_settings(UpdateSettings::default());
    model.set_snapshot(snapshot);
    model
}

fn with_activity(mut snapshot: UpdateSnapshot, activity: UpdateActivity) -> UpdateSnapshot {
    snapshot.activity = activity;
    snapshot
}

fn scene(name: &'static str, kind: Kind, model: UpdateModel) -> Scene {
    Scene { name, kind, model }
}

/// A click on Install, seen while the engine downloads.
fn clicked(snapshot: UpdateSnapshot, then: UpdateActivity) -> UpdateModel {
    let mut m = model(snapshot.clone());
    assert!(m.begin_install(), "the fixture's install can start");
    m.set_snapshot(with_activity(snapshot, then));
    m
}

fn downloading(percent: Option<f64>, automatic: bool) -> UpdateActivity {
    UpdateActivity::Downloading {
        version: Some(NEWER.to_string()),
        percent,
        automatic,
    }
}

/// Every state, in the order of the pictures.
pub fn scenes() -> Vec<Scene> {
    let failure = "The download was interrupted. Check your connection and try again.";
    let mut up_to_date = model(snapshot());
    assert!(up_to_date.begin_check());
    up_to_date.finish_check(Ok(UpdateCheckResult {
        current_version: CURRENT.to_string(),
        latest_version: CURRENT.to_string(),
        update_available: false,
        release_url: "https://github.com/n8watkins/scribe/releases".to_string(),
        release_notes: None,
    }));
    let mut checking = model(snapshot());
    assert!(checking.begin_check());
    let mut check_failed = model(snapshot());
    assert!(check_failed.begin_check());
    check_failed.finish_check(Err(scribe_core::error::CommandError::new(
        "update_check_failed",
        "Could not reach GitHub. Check your connection and try again.",
    )));
    let mut checks_off = model(snapshot());
    checks_off.set_settings(UpdateSettings {
        auto_check: false,
        ..UpdateSettings::default()
    });
    let mut beta_offered = model(UpdateSnapshot {
        beta_channel: true,
        ..snapshot()
    });
    beta_offered.set_settings(UpdateSettings::default());
    let mut beta_on = model(UpdateSnapshot {
        beta_channel: true,
        ..offering(BETA, Some(SHORT_NOTES))
    });
    beta_on.set_settings(UpdateSettings {
        beta: true,
        ..UpdateSettings::default()
    });
    let msi = model(UpdateSnapshot {
        install_in_app: false,
        manual_reason: Some(ManualReason::Msi),
        ..offering(NEWER, Some(SHORT_NOTES))
    });
    let mut whats_new = model(snapshot());
    whats_new.set_whats_new_with(CURRENT, NOTES);
    let automatic = |activity| model(with_activity(offering(NEWER, Some(NOTES)), activity));

    vec![
        scene(
            "panel-idle",
            Kind::Panel,
            model(UpdateSnapshot {
                last_checked: None,
                ..snapshot()
            }),
        ),
        scene("panel-checking", Kind::Panel, checking),
        scene("panel-up-to-date", Kind::Panel, up_to_date),
        scene(
            "panel-available",
            Kind::Panel,
            model(offering(NEWER, Some(NOTES))),
        ),
        scene(
            "panel-notes-rich",
            Kind::Panel,
            model(offering(NEWER, Some(RICH_NOTES))),
        ),
        scene(
            "panel-notes-long",
            Kind::Panel,
            model(offering(NEWER, Some(LONG_NOTES))),
        ),
        scene(
            "panel-notes-paragraph",
            Kind::Panel,
            model(offering(NEWER, Some(PARAGRAPH_NOTES))),
        ),
        scene(
            "panel-available-short",
            Kind::Panel,
            model(offering(NEWER, Some(SHORT_NOTES))),
        ),
        scene(
            "panel-available-bare",
            Kind::Panel,
            model(offering(NEWER, None)),
        ),
        scene(
            "panel-downloading",
            Kind::Panel,
            clicked(
                offering(NEWER, Some(SHORT_NOTES)),
                downloading(Some(42.0), false),
            ),
        ),
        scene(
            "panel-waiting",
            Kind::Panel,
            model(with_activity(
                offering(NEWER, Some(SHORT_NOTES)),
                UpdateActivity::Waiting {
                    version: NEWER.to_string(),
                    automatic: false,
                },
            )),
        ),
        scene(
            "panel-installing",
            Kind::Panel,
            model(with_activity(
                offering(NEWER, Some(SHORT_NOTES)),
                UpdateActivity::Installing {
                    version: NEWER.to_string(),
                    automatic: false,
                },
            )),
        ),
        scene(
            "panel-failed",
            Kind::Panel,
            model(with_activity(
                offering(NEWER, Some(SHORT_NOTES)),
                UpdateActivity::Failed {
                    version: Some(NEWER.to_string()),
                    message: failure.to_string(),
                    automatic: false,
                },
            )),
        ),
        scene("panel-check-failed", Kind::Panel, check_failed),
        scene("panel-checks-off", Kind::Panel, checks_off),
        scene("panel-beta-offered", Kind::Panel, beta_offered),
        scene("panel-beta-on", Kind::Panel, beta_on),
        scene("panel-msi", Kind::Panel, msi),
        scene(
            "overlay-preparing",
            Kind::Overlay,
            model(with_activity(
                offering(NEWER, None),
                UpdateActivity::Waiting {
                    version: NEWER.to_string(),
                    automatic: true,
                },
            )),
        ),
        scene(
            "overlay-downloading",
            Kind::Overlay,
            automatic(downloading(Some(42.0), true)),
        ),
        scene(
            "overlay-downloading-unsized",
            Kind::Overlay,
            model(with_activity(
                offering(NEWER, None),
                downloading(None, true),
            )),
        ),
        scene(
            "overlay-restarting",
            Kind::Overlay,
            automatic(UpdateActivity::Installing {
                version: NEWER.to_string(),
                automatic: true,
            }),
        ),
        scene(
            "overlay-failed",
            Kind::Overlay,
            automatic(UpdateActivity::Failed {
                version: Some(NEWER.to_string()),
                message: failure.to_string(),
                automatic: true,
            }),
        ),
        scene("banner-whats-new", Kind::Banner, whats_new),
    ]
}

/// The scene called `name`.
pub fn scene_named(name: &str) -> Option<Scene> {
    scenes().into_iter().find(|s| s.name == name)
}

/// The engine's update state a proof asks for by name: `idle` (nothing on
/// offer), `available` (a newer release with its notes),
/// `overlay-failed-again` (a second automatic install that failed for
/// another reason: "Continue" dismisses one failure only), or the state of
/// any scene (`overlay-failed`, `panel-msi`, ...).
pub fn engine_state(name: &str) -> Option<UpdateSnapshot> {
    match name {
        "idle" => Some(snapshot()),
        "available" => Some(offering(NEWER, Some(NOTES))),
        "overlay-failed-again" => Some(with_activity(
            offering(NEWER, Some(NOTES)),
            UpdateActivity::Failed {
                version: Some(NEWER.to_string()),
                message: "The update's signature could not be checked.".to_string(),
                automatic: true,
            },
        )),
        _ => scene_named(name)?.model.snapshot().cloned(),
    }
}

/// The engine states the proofs show, by name, as JSON in the engine's own
/// form (what today's frontend is fed for the pictures beside the native
/// window, `native/gallery/web/frame-capture.mjs`), with the version whose
/// "What's new" card they show.
pub fn engine_states_json() -> serde_json::Value {
    let names = [
        "idle",
        "available",
        "overlay-preparing",
        "overlay-downloading",
        "overlay-downloading-unsized",
        "overlay-restarting",
        "overlay-failed",
        "overlay-failed-again",
    ];
    let states: serde_json::Map<String, serde_json::Value> = names
        .iter()
        .filter_map(|name| {
            let state = engine_state(name)?;
            Some((name.to_string(), serde_json::to_value(state).ok()?))
        })
        .collect();
    serde_json::json!({ "whatsNew": CURRENT, "states": states })
}

/// An update engine for the proofs (`--frame-proof`, `scripts/frame.ps1`):
/// it answers from the state it is given, never reaches the network, and
/// writes every command it hears, one per line, to its journal file (and
/// keeps them for [`FixtureEngine::calls`]), so a proof can tell that a
/// button reached the engine. It starts idle, with no "What's new" card.
pub struct FixtureEngine {
    snapshot: Mutex<UpdateSnapshot>,
    whats_new: Mutex<Option<String>>,
    settings: Mutex<UpdateSettings>,
    calls: Mutex<Vec<String>>,
    journal: Option<PathBuf>,
}

impl FixtureEngine {
    pub fn new(journal: Option<PathBuf>) -> Self {
        Self {
            snapshot: Mutex::new(snapshot()),
            whats_new: Mutex::new(None),
            settings: Mutex::new(UpdateSettings::default()),
            calls: Mutex::new(Vec::new()),
            journal,
        }
    }

    /// What the engine says from now on (a `CoreEvent::UpdateState` with it
    /// is the caller's to send).
    pub fn set_snapshot(&self, snapshot: UpdateSnapshot) {
        *lock(&self.snapshot) = snapshot;
    }

    /// The version whose "What's new" card is pending, or none.
    pub fn set_whats_new(&self, version: Option<String>) {
        *lock(&self.whats_new) = version;
    }

    /// Every command heard so far, in order.
    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    fn record(&self, call: String) {
        log::info!("Fixture update engine: {call}");
        if let Some(path) = &self.journal {
            let written = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| writeln!(file, "{call}"));
            if let Err(error) = written {
                log::warn!(
                    "The fixture engine could not write {}: {error}",
                    path.display()
                );
            }
        }
        lock(&self.calls).push(call);
    }
}

impl UpdateEngine for FixtureEngine {
    fn snapshot(&self) -> UpdateSnapshot {
        lock(&self.snapshot).clone()
    }

    fn check(&self, background: bool) -> Result<UpdateCheckResult, CommandError> {
        self.record(
            if background {
                "check background"
            } else {
                "check"
            }
            .to_string(),
        );
        let snapshot = self.snapshot();
        let available = snapshot.available.clone();
        Ok(UpdateCheckResult {
            current_version: snapshot.current_version.clone(),
            latest_version: available
                .as_ref()
                .map_or_else(|| snapshot.current_version.clone(), |a| a.version.clone()),
            update_available: available.is_some(),
            release_url: available.as_ref().map_or_else(
                || "https://github.com/n8watkins/scribe/releases".to_string(),
                |a| a.release_url.clone(),
            ),
            release_notes: available.and_then(|a| a.notes),
        })
    }

    fn install(&self) -> Result<(), CommandError> {
        self.record("install".to_string());
        Ok(())
    }

    fn whats_new_pending(&self) -> Result<Option<String>, CommandError> {
        Ok(lock(&self.whats_new).clone())
    }

    fn dismiss_whats_new(&self, version: &str) -> Result<(), CommandError> {
        self.record(format!("dismiss-whats-new {version}"));
        *lock(&self.whats_new) = None;
        Ok(())
    }

    fn open_release_page(&self, url: &str) -> Result<(), CommandError> {
        self.record(format!("open {url}"));
        Ok(())
    }

    fn settings(&self) -> Result<UpdateSettings, CommandError> {
        Ok(*lock(&self.settings))
    }

    fn set_setting(&self, setting: UpdateSetting, value: bool) -> Result<(), CommandError> {
        self.record(format!("set {} {value}", setting.key()));
        let mut settings = lock(&self.settings);
        match setting {
            UpdateSetting::AutoCheck => settings.auto_check = value,
            UpdateSetting::AutoInstall => settings.auto_install = value,
            UpdateSetting::Beta => settings.beta = value,
        }
        Ok(())
    }
}
