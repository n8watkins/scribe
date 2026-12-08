//! Every state of the update screens as a model fed with a made-up engine
//! state: what the golden pictures draw, what the Windows proof shows and
//! what the web comparison sets today's screens to. No network, no engine,
//! no clock: "last checked" is a fixed time in a fixed zone.
#![forbid(unsafe_code)]

use chrono::{FixedOffset, TimeZone, Utc};
use scribe_core::updates::{
    AvailableUpdate, ManualReason, UpdateActivity, UpdateCheckResult, UpdateSnapshot,
};

use super::{UpdateModel, UpdateSettings};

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
