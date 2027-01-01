//! The tray menu's items and what each does, as `app/src-tauri/src/tray.rs`
//! has them, with no toolkit in it: the Windows tray (`tray`) builds its
//! menu from [`MENU`] and runs [`perform`], and the tests here run the same
//! code on every system. Once all-day listening is set up, its own lines
//! ([`listening_menu`]) stand above dictation's.
#![forbid(unsafe_code)]

use std::time::Duration;

use scribe_core::{
    ambient::{
        pages::{DELETE_LAST_ROUTE, Stay},
        shown,
    },
    core::Core,
    dictation_worker::{self, Intent},
    host::Host,
    settings_store,
};

use crate::host::NativeHost;
use crate::mark_window::{self, Clicked};
use crate::on_screen::{Main, Shown};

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
    /// What the state offers first.
    Main(Main),
    PauseFor15Minutes,
    PauseForAnHour,
    PauseForGuest,
    /// "Don't ask if I'm still here", for so long.
    DontAsk(Stay),
    /// Only opens the Timeline's question, never deletes by itself.
    DeleteLastMinutes,
    OpenTimeline,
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

/// A line of all-day listening's part of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    /// Words nobody can click.
    Words(String),
    Item {
        action: TrayAction,
        enabled: bool,
    },
    More {
        words: &'static str,
        lines: Vec<Line>,
    },
    Separator,
}

/// All-day listening's part, above dictation's own items. Its shape stays
/// the same while the state changes: only words and what can be clicked do.
/// Without listening it is there for a recorded call, and has nothing to
/// pause.
pub fn listening_menu(shown: &Shown) -> Vec<Line> {
    let item = |action, enabled| Line::Item { action, enabled };
    if shown.main == Main::OpenTimeline {
        return vec![
            Line::Words(shown.text.clone()),
            item(TrayAction::OpenTimeline, true),
            Line::Separator,
        ];
    }
    // Off there is nothing to pause, and a question that keeps the microphone
    // closed comes first.
    let may_pause = matches!(
        shown.main,
        Main::Listening(shown::Main::Pause | shown::Main::Resume | shown::Main::KeepListening)
    );
    // A guest ends the recording of a call too: nobody asked them.
    let may_meet = may_pause || shown.main == Main::StopRecording;
    let mut more = vec![
        item(TrayAction::PauseFor15Minutes, may_pause),
        item(TrayAction::PauseForAnHour, may_pause),
        item(TrayAction::PauseForGuest, may_meet),
    ];
    if shown.asks_when_away {
        // Turned off, nobody is asked anyway.
        let is_on = shown.main != Main::Listening(shown::Main::TurnOn);
        let stays = [Stay::OneHour, Stay::TwoHours, Stay::UntilLocked];
        more.push(Line::Separator);
        more.push(Line::Words(DONT_ASK.into()));
        more.extend(stays.map(|stay| item(TrayAction::DontAsk(stay), is_on)));
    }
    let mut lines = vec![
        Line::Words(shown.text.clone()),
        item(TrayAction::Main(shown.main), true),
    ];
    if shown.is_set_up {
        lines.push(Line::More {
            words: "Listening Options",
            lines: more,
        });
    }
    lines.extend([
        item(TrayAction::DeleteLastMinutes, true),
        item(TrayAction::OpenTimeline, true),
        Line::Separator,
    ]);
    lines
}

/// Above the three choices of how long.
const DONT_ASK: &str = "Don't ask if I'm still here";

const TIMELINE: &str = "timeline";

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
            TrayAction::Main(Main::Listening(offers)) => match offers {
                shown::Main::TurnOn => "Turn On Listening",
                shown::Main::Pause => "Pause Listening",
                shown::Main::Resume => "Resume Listening",
                shown::Main::Answer => "Answer in Scribe",
                shown::Main::KeepListening => "Keep Listening",
            },
            TrayAction::Main(Main::StopRecording) => "Stop Recording the Call",
            TrayAction::PauseFor15Minutes => "Pause for 15 minutes",
            TrayAction::PauseForAnHour => "Pause for 1 hour",
            TrayAction::PauseForGuest => "Pause for a guest",
            TrayAction::DontAsk(Stay::OneHour) => "For 1 hour",
            TrayAction::DontAsk(Stay::TwoHours) => "For 2 hours",
            TrayAction::DontAsk(Stay::UntilLocked) => "Until I lock the PC",
            TrayAction::DeleteLastMinutes => "Delete the last 10 minutes...",
            TrayAction::OpenTimeline | TrayAction::Main(Main::OpenTimeline) => "Open Timeline",
        }
    }

    /// Whether the item is a check item (its tick shows a setting).
    pub fn checkable(self) -> bool {
        self == TrayAction::LaunchAtStartup
    }
}

/// The tooltip: "Scribe - Idle", then what all-day listening is doing once
/// that is set up, then the model line when known. Windows cuts tooltips at
/// 127 characters, so the last line is trimmed to fit, or left out.
pub fn tooltip_text(
    app_name: &str,
    label: &str,
    listening: Option<&str>,
    engine: Option<&str>,
) -> String {
    let mut text = format!("{app_name} - {label}");
    for line in [listening, engine].into_iter().flatten() {
        let room = 127usize.saturating_sub(text.chars().count() + 1);
        if room > 0 {
            text.push('\n');
            text.extend(line.chars().take(room));
        }
    }
    text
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
        TrayAction::Main(main) => main_clicked(host, main),
        TrayAction::PauseFor15Minutes => pause_for(core.as_ref(), 15),
        TrayAction::PauseForAnHour => pause_for(core.as_ref(), 60),
        TrayAction::PauseForGuest => {
            if let Some(core) = core {
                core.listening().someone_is_here();
            }
        }
        TrayAction::DontAsk(stay) => {
            if let Some(core) = core {
                core.listening().stay(Some(stay));
            }
        }
        TrayAction::DeleteLastMinutes => open(host, Some(DELETE_LAST_ROUTE)),
        TrayAction::OpenTimeline => open(host, Some(TIMELINE)),
    }
    None
}

/// A click on the mark on the screen.
pub fn mark_clicked(host: &NativeHost, clicked: Clicked) {
    match clicked {
        Clicked::Main(main) => main_clicked(host, main),
        Clicked::OpenRecording => open(host, Some(TIMELINE)),
        Clicked::Stop { call, app } => {
            if let Some(core) = host.cell().get() {
                mark_window::stop_recording(&core, call, app);
            }
        }
    }
}

/// The first item of all-day listening, and a click on its mark: does what
/// the state offered. Where only an answer helps, it opens the question.
fn main_clicked(host: &NativeHost, main: Main) {
    let core = host.cell().get();
    match main {
        Main::Listening(offered) => {
            if let Some(core) = core {
                core.listening().click(offered);
            }
            if offered == shown::Main::Answer {
                open(host, Some(TIMELINE));
            }
        }
        Main::StopRecording => {
            // It may have ended by itself meanwhile.
            let recording = host.state().view().listening.and_then(|now| now.recording);
            if let (Some(core), Some(call)) = (core, recording) {
                mark_window::stop_recording(&core, call.id, call.app);
            }
        }
        Main::OpenTimeline => open(host, Some(TIMELINE)),
    }
}

fn pause_for(core: Option<&Core>, minutes: u64) {
    if let Some(core) = core {
        core.listening()
            .pause_for(Duration::from_secs(minutes * 60));
    }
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
/// installed copy, run plainly, writes the sign-in entry (`host::sign_in_for`);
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
/// Only when `allowed`: this copy keeps the sign-in entry
/// (`NativeHost::sign_in_allowed`, decided once at start, also kept in
/// `ShellState::sign_in_allowed` for the window). Any other copy never
/// reads the entry; then, or with no engine yet, it returns `None` without
/// starting anything. The read runs on a thread of its own, returned so a
/// test can wait for it.
pub fn follow_windows_switch(
    core: Option<Core>,
    allowed: bool,
) -> Option<std::thread::JoinHandle<()>> {
    if !allowed {
        return None;
    }
    let core = core?;
    std::thread::Builder::new()
        .name("launch-at-startup".into())
        .spawn(move || {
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
    use scribe_core::ambient::shown::Main as Offers;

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
        assert_eq!(tooltip_text("Scribe", "Idle", None, None), "Scribe - Idle");
        let model = Some("Parakeet v3 · loaded · 0.9 GB");
        assert_eq!(
            tooltip_text("Scribe", "Idle", None, model),
            "Scribe - Idle\nParakeet v3 · loaded · 0.9 GB"
        );
        let paused = Some("Paused: Discord is using the microphone");
        assert_eq!(
            tooltip_text("Scribe", "Idle", paused, model),
            "Scribe - Idle\nPaused: Discord is using the microphone\nParakeet v3 · loaded · 0.9 GB"
        );
    }

    #[test]
    fn tooltip_fits_the_windows_limit() {
        let long = "x".repeat(300);
        assert_eq!(
            tooltip_text("Scribe Dev", "Transcribing", None, Some(&long))
                .chars()
                .count(),
            127
        );
        let both = tooltip_text("Scribe Dev", "Transcribing", Some(&long), Some("Parakeet"));
        assert_eq!(both.chars().count(), 127);
        assert!(!both.contains("Parakeet"));
    }

    /// The lines as they read, in brackets what can't be clicked.
    fn words(lines: &[Line]) -> Vec<String> {
        let mut words = Vec::new();
        for line in lines {
            match line {
                Line::Words(text) => words.push(format!("({text})")),
                Line::Item { action, enabled } if *enabled => words.push(action.label().into()),
                Line::Item { action, .. } => words.push(format!("({})", action.label())),
                Line::More { words: head, lines } => {
                    words.push(format!("{head} >"));
                    words.extend(self::words(lines).iter().map(|word| format!("  {word}")));
                }
                Line::Separator => words.push("-".into()),
            }
        }
        words
    }

    fn shown(text: &str, main: Main) -> Shown {
        Shown {
            text: text.into(),
            main,
            is_set_up: true,
            ..Shown::default()
        }
    }

    #[test]
    fn listening_has_its_own_lines_above_dictations() {
        let shown = shown("Listening since 9:12 AM", Main::Listening(Offers::Pause));
        assert_eq!(
            words(&listening_menu(&shown)),
            [
                "(Listening since 9:12 AM)",
                "Pause Listening",
                "Listening Options >",
                "  Pause for 15 minutes",
                "  Pause for 1 hour",
                "  Pause for a guest",
                "Delete the last 10 minutes...",
                "Open Timeline",
                "-",
            ]
        );
    }

    /// Only for whom Scribe asks, and not while listening is off.
    #[test]
    fn who_is_asked_can_say_not_to() {
        let asks = |main| Shown {
            asks_when_away: true,
            ..shown("", Main::Listening(main))
        };
        let listening = words(&listening_menu(&asks(Offers::Pause)));
        assert_eq!(
            listening[6..11],
            [
                "  -",
                "  (Don't ask if I'm still here)",
                "  For 1 hour",
                "  For 2 hours",
                "  Until I lock the PC",
            ]
        );
        assert_eq!(listening.len(), 14);
        let off = words(&listening_menu(&asks(Offers::TurnOn)));
        assert_eq!(off[8], "  (For 1 hour)");
    }

    /// The guest alone ends it as Stop does; a pause by the clock would
    /// only be about the room.
    #[test]
    fn a_recorded_call_can_be_stopped_first() {
        let shown = shown("Recording Discord since 7:32 PM", Main::StopRecording);
        assert_eq!(
            words(&listening_menu(&shown)),
            [
                "(Recording Discord since 7:32 PM)",
                "Stop Recording the Call",
                "Listening Options >",
                "  (Pause for 15 minutes)",
                "  (Pause for 1 hour)",
                "  Pause for a guest",
                "Delete the last 10 minutes...",
                "Open Timeline",
                "-",
            ]
        );
    }

    /// Without listening there is nothing to pause.
    #[test]
    fn a_call_recorded_while_listening_is_off_has_its_lines_too() {
        let recording = Shown {
            is_set_up: false,
            ..shown("Recording Discord since 7:32 PM", Main::StopRecording)
        };
        assert_eq!(
            words(&listening_menu(&recording)),
            [
                "(Recording Discord since 7:32 PM)",
                "Stop Recording the Call",
                "Delete the last 10 minutes...",
                "Open Timeline",
                "-",
            ]
        );
        let stuck = Shown {
            is_set_up: false,
            ..shown("Your microphone may still be on.", Main::OpenTimeline)
        };
        assert_eq!(
            words(&listening_menu(&stuck)),
            ["(Your microphone may still be on.)", "Open Timeline", "-"]
        );
    }

    #[test]
    fn the_state_changes_words_and_what_can_be_clicked() {
        for (main, first, pauses) in [
            (Offers::TurnOn, "Turn On Listening", false),
            (Offers::Pause, "Pause Listening", true),
            (Offers::Resume, "Resume Listening", true),
            (Offers::Answer, "Answer in Scribe", false),
            (Offers::KeepListening, "Keep Listening", true),
        ] {
            let lines = words(&listening_menu(&shown("", Main::Listening(main))));
            assert_eq!(lines.len(), 9, "the shape stays");
            assert_eq!(lines[1], first);
            for line in &lines[3..6] {
                assert_eq!(!line.contains('('), pauses, "{main:?}: {line}");
            }
        }
    }
}
