//! The tray menu's items and what each does, as `app/src-tauri/src/tray.rs`
//! has them, with no toolkit in it: the Windows tray (`tray`) builds its
//! menu from [`MENU`] and runs [`perform`], and the tests here run the same
//! code on every system.
#![forbid(unsafe_code)]

use scribe_core::{
    core::Core,
    dictation_worker::{self, Intent},
    host::Host,
    settings_store,
};

use crate::host::NativeHost;

/// One thing the tray menu does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAction {
    StartDictation,
    StopDictation,
    PasteLastTranscript,
    OpenScribe,
    OpenHistory,
    Settings,
    /// The check item: the user asked for this state.
    LaunchAtStartup,
    Quit,
}

/// A line of the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Item(TrayAction),
    Separator,
}

/// The menu, top to bottom, as the Tauri tray builds it.
pub const MENU: [Entry; 10] = [
    Entry::Item(TrayAction::StartDictation),
    Entry::Item(TrayAction::StopDictation),
    Entry::Item(TrayAction::PasteLastTranscript),
    Entry::Item(TrayAction::OpenScribe),
    Entry::Item(TrayAction::OpenHistory),
    Entry::Item(TrayAction::Settings),
    Entry::Separator,
    Entry::Item(TrayAction::LaunchAtStartup),
    Entry::Separator,
    Entry::Item(TrayAction::Quit),
];

/// The same words as the switch in Settings > General.
pub const LAUNCH_AT_STARTUP_LABEL: &str = "Launch at startup";

impl TrayAction {
    /// The item's words, as the Tauri tray's.
    pub fn label(self) -> &'static str {
        match self {
            TrayAction::StartDictation => "Start Dictation",
            TrayAction::StopDictation => "Stop Dictation",
            TrayAction::PasteLastTranscript => "Paste Last Transcript",
            TrayAction::OpenScribe => "Open Scribe",
            TrayAction::OpenHistory => "Open History",
            TrayAction::Settings => "Settings",
            TrayAction::LaunchAtStartup => LAUNCH_AT_STARTUP_LABEL,
            TrayAction::Quit => "Quit",
        }
    }

    /// Whether the item is a check item (its tick shows a setting).
    pub fn checkable(self) -> bool {
        self == TrayAction::LaunchAtStartup
    }
}

/// The tooltip: "Scribe - Idle" plus, when known, the model line. Windows
/// cuts tooltips at 127 characters, so the model line is trimmed to fit.
pub fn tooltip_text(app_name: &str, label: &str, engine: Option<&str>) -> String {
    let first = format!("{app_name} - {label}");
    match engine {
        Some(engine) => {
            let room = 127usize.saturating_sub(first.chars().count() + 1);
            let engine: String = engine.chars().take(room).collect();
            format!("{first}\n{engine}")
        }
        None => first,
    }
}

/// Does what the menu item says. `checked` is the check item's state after
/// the click (the menu flips it itself), so what the user asked for.
/// Dictation actions go to the dictation worker; nothing here blocks the UI
/// thread: the setting is written on a thread of its own, returned so a
/// test can wait for it.
pub fn perform(
    action: TrayAction,
    host: &NativeHost,
    checked: bool,
) -> Option<std::thread::JoinHandle<()>> {
    let core = host.cell().get();
    match action {
        TrayAction::StartDictation => submit(core.as_ref(), Intent::StartFromTray),
        TrayAction::StopDictation => submit(core.as_ref(), Intent::Stop),
        TrayAction::PasteLastTranscript => submit(core.as_ref(), Intent::PasteLast),
        TrayAction::OpenScribe => open(host, None),
        TrayAction::OpenHistory => open(host, Some("history")),
        TrayAction::Settings => open(host, Some("settings")),
        TrayAction::LaunchAtStartup => match core {
            Some(core) => return set_launch_at_startup(core, checked),
            None => log::warn!("Could not reach the settings: the engine is not running yet"),
        },
        TrayAction::Quit => host.exit(0),
    }
    None
}

fn submit(core: Option<&Core>, intent: Intent) {
    match core {
        Some(core) => dictation_worker::submit(core, intent),
        None => log::error!(
            "Dictation worker is not reachable yet: the engine is not ready; dropped {intent:?}"
        ),
    }
}

fn open(host: &NativeHost, route: Option<&str>) {
    if let Err(error) = host.open_dashboard(route) {
        log::warn!("The window could not be opened. {}", error.message);
    }
}

/// Sets "Launch at startup" to what the user ticked, through the function
/// the General page's switch calls (`settings_store::set_launch_at_startup`);
/// when that fails, the tick goes back to the stored value. Only the
/// installed copy writes the sign-in entry (`host::sign_in_for_this_copy`);
/// in any other copy `NativeHost::set_launch_at_login` refuses, so ticking
/// it on goes back.
fn set_launch_at_startup(core: Core, wanted: bool) -> Option<std::thread::JoinHandle<()>> {
    let spawned = std::thread::Builder::new()
        .name("launch-at-startup".into())
        .spawn(move || {
            if let Err(error) = settings_store::set_launch_at_startup(&core, wanted) {
                log::warn!("Could not change launch at startup. {}", error.message);
                match core.backend().db().and_then(|db| db.get_settings()) {
                    Ok(settings) => core.host().sync_settings(&settings),
                    Err(error) => log::warn!("Could not read the settings. {}", error.message),
                }
            }
        });
    match spawned {
        Ok(handle) => Some(handle),
        Err(error) => {
            log::warn!("Could not change launch at startup. {error}");
            None
        }
    }
}

/// Copies Windows' Startup apps switch into "Launch at startup" (and so the
/// tray's tick and General's switch), as the Tauri tray does before its menu
/// opens and its window does when it comes to the front
/// (`settings_store::sync_launch_at_startup`, which never writes the entry).
/// Only in the installed copy on Windows (`host::may_keep_sign_in`): any
/// other copy never reads the entry (outside Windows, or with no engine yet,
/// it returns `None` without starting anything). The check and the read run
/// on a thread of their own, returned so a test can wait for it.
pub fn follow_windows_switch(core: Option<Core>) -> Option<std::thread::JoinHandle<()>> {
    if !cfg!(windows) {
        return None;
    }
    let core = core?;
    std::thread::Builder::new()
        .name("launch-at-startup".into())
        .spawn(move || {
            // A registry read of the install folders, so not on the UI thread.
            if !crate::host::may_keep_sign_in(core.host().flavor()) {
                return;
            }
            if let Err(error) = settings_store::sync_launch_at_startup(&core) {
                log::warn!(
                    "Could not follow Windows' Startup apps switch. {}",
                    error.message
                );
            }
        })
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_is_the_tauri_trays() {
        let words: Vec<&str> = MENU
            .iter()
            .map(|entry| match entry {
                Entry::Item(action) => action.label(),
                Entry::Separator => "-",
            })
            .collect();
        assert_eq!(
            words,
            [
                "Start Dictation",
                "Stop Dictation",
                "Paste Last Transcript",
                "Open Scribe",
                "Open History",
                "Settings",
                "-",
                "Launch at startup",
                "-",
                "Quit",
            ]
        );
        let items = MENU
            .iter()
            .filter(|entry| matches!(entry, Entry::Item(_)))
            .count();
        assert_eq!(items, 8);
        assert!(TrayAction::LaunchAtStartup.checkable());
        assert!(!TrayAction::Quit.checkable());
    }

    #[test]
    fn tooltip_shows_status_then_model() {
        assert_eq!(tooltip_text("Scribe", "Idle", None), "Scribe - Idle");
        assert_eq!(
            tooltip_text("Scribe", "Idle", Some("Parakeet v3 · loaded · 0.9 GB")),
            "Scribe - Idle\nParakeet v3 · loaded · 0.9 GB"
        );
    }

    #[test]
    fn tooltip_fits_the_windows_limit() {
        let long = "x".repeat(300);
        assert_eq!(
            tooltip_text("Scribe Dev", "Transcribing", Some(&long))
                .chars()
                .count(),
            127
        );
    }
}
