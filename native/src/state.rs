//! What the shell shows of the engine, kept up to date from the engine's
//! events and tray calls. Plain data with no toolkit in it: the host writes
//! it from any thread, and the window reads it on the UI thread when told
//! that it changed.
#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use scribe_core::{app_state::AppStatus, events::CoreEvent};

use crate::on_screen::{Shown, Told};

/// The engine state on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    /// The dictation state's word, as the tray shows it ("Idle", "Recording").
    pub status: String,
    /// The current error's message, or empty.
    pub error: String,
    /// The speech model's name, or "No model".
    pub model: String,
    /// The speech engine's line, as the tray tooltip shows it.
    pub engine: String,
    /// The words heard so far in the dictation under way, or empty.
    pub live_text: String,
    /// The text of the last dictation, or empty.
    pub last_transcript: String,
    /// The stored "Launch at startup", which the tray menu's check mark
    /// shows (`Host::sync_settings`).
    pub launch_at_startup: bool,
    /// What all-day listening is doing, and the calls. `None` until there is
    /// something of either to show.
    pub listening: Option<Shown>,
}

impl View {
    /// The same for the tray, which has nothing of a question alone.
    pub fn marked(&self) -> Option<&Shown> {
        self.listening.as_ref().filter(|shown| shown.has_a_mark())
    }
}

impl Default for View {
    fn default() -> Self {
        Self {
            status: status_label(&AppStatus::Idle).to_string(),
            error: String::new(),
            model: "No model".to_string(),
            engine: String::new(),
            live_text: String::new(),
            last_transcript: String::new(),
            launch_at_startup: false,
            listening: None,
        }
    }
}

/// The tray's word for a status (`app/src-tauri/src/tray.rs`).
pub fn status_label(status: &AppStatus) -> &'static str {
    match status {
        AppStatus::Idle => "Idle",
        AppStatus::Recording => "Recording",
        AppStatus::Stopping => "Stopping",
        AppStatus::Transcribing => "Transcribing",
        AppStatus::Pasting => "Pasting",
        AppStatus::Ready => "Ready",
        AppStatus::Error => "Error",
        AppStatus::Paused => "Paused",
    }
}

type Changed = Arc<dyn Fn() + Send + Sync>;
type Listener = Arc<dyn Fn(&CoreEvent) + Send + Sync>;

/// The shared [`View`], who to tell when it changes, and who else hears
/// the engine's events (the pill).
#[derive(Default)]
pub struct ShellState {
    view: Mutex<View>,
    told: Mutex<Told>,
    changed: Mutex<Vec<Changed>>,
    listeners: Mutex<Vec<Listener>>,
    /// Whether this copy keeps the sign-in entry, decided once at start
    /// (`NativeHost::with_sign_in`), so the window can tell without asking
    /// the system again.
    sign_in_allowed: AtomicBool,
    /// The name assistants find this copy by, set once as the engine
    /// starts, so the Assistants page hands out the name its pipe has.
    assistant_copy: OnceLock<String>,
}

impl ShellState {
    pub fn new() -> Self {
        Self::default()
    }

    /// The name assistants find this copy by; `None` until the engine
    /// started.
    pub fn assistant_copy(&self) -> Option<String> {
        self.assistant_copy.get().cloned()
    }

    pub(crate) fn set_assistant_copy(&self, name: String) {
        let _ = self.assistant_copy.set(name);
    }

    /// Whether this copy keeps the sign-in entry (and so may re-read
    /// Windows' Startup apps switch).
    pub fn sign_in_allowed(&self) -> bool {
        self.sign_in_allowed.load(Ordering::SeqCst)
    }

    pub(crate) fn set_sign_in_allowed(&self, allowed: bool) {
        self.sign_in_allowed.store(allowed, Ordering::SeqCst);
    }

    /// The state right now.
    pub fn view(&self) -> View {
        self.lock().clone()
    }

    /// Calls `changed` after every change of the view, on the thread that
    /// made it and with nothing locked. Each window and the tray add one.
    pub fn on_change(&self, changed: impl Fn() + Send + Sync + 'static) {
        lock(&self.changed).push(Arc::new(changed));
    }

    /// Calls `listener` with every engine event, on the thread that sent it
    /// and with nothing locked, after the view took it in. For what follows
    /// events the view does not keep (the pill's microphone level).
    pub fn on_event(&self, listener: impl Fn(&CoreEvent) + Send + Sync + 'static) {
        lock(&self.listeners).push(Arc::new(listener));
    }

    /// Takes in an engine event and hands it on to every listener. Most
    /// events change nothing in the view (the microphone level arrives 25
    /// times a second) and tell no follower of the view.
    pub fn apply(&self, event: &CoreEvent) {
        self.take_in(event);
        let listeners = lock(&self.listeners).clone();
        for listener in listeners {
            listener(event);
        }
    }

    fn take_in(&self, event: &CoreEvent) {
        self.update(|view| match event {
            CoreEvent::AppState(snapshot) => {
                view.status = status_label(&snapshot.status).to_string();
                view.error = snapshot
                    .error
                    .as_ref()
                    .map(|error| error.message.clone())
                    .unwrap_or_default();
            }
            CoreEvent::EngineStatus(status) => {
                view.model = status
                    .model_name
                    .clone()
                    .unwrap_or_else(|| "No model".to_string());
                view.engine = status.summary();
            }
            CoreEvent::RecordingStarted(_) => view.live_text.clear(),
            CoreEvent::PartialTranscript(partial) => view.live_text = partial.text.clone(),
            CoreEvent::DictationTranscribed(result) => {
                view.last_transcript = result.transcript.text.clone();
                view.live_text.clear();
            }
            CoreEvent::DictationEmpty(_) => view.live_text.clear(),
            CoreEvent::Listening(_) | CoreEvent::Calls(_) => {
                if let Some(shown) = lock(&self.told).take_in(event) {
                    view.listening = shown;
                }
            }
            _ => {}
        });
    }

    /// What was told last of listening and of calls, for who follows the
    /// events only from now on.
    pub fn told(&self) -> [CoreEvent; 2] {
        lock(&self.told).events()
    }

    /// The tray's status word (`Host::update_tray_status`).
    pub fn set_status(&self, status: &AppStatus) {
        self.update(|view| view.status = status_label(status).to_string());
    }

    /// The tray tooltip's speech-model line (`Host::update_engine_summary`).
    pub fn set_engine_summary(&self, summary: String) {
        self.update(|view| view.engine = summary);
    }

    /// The last dictation's text, read from the database at startup.
    pub fn set_last_transcript(&self, text: String) {
        self.update(|view| view.last_transcript = text);
    }

    /// The stored "Launch at startup" (`Host::sync_settings`, and the
    /// settings read at startup).
    pub fn set_launch_at_startup(&self, enabled: bool) {
        self.update(|view| view.launch_at_startup = enabled);
    }

    fn update(&self, change: impl FnOnce(&mut View)) {
        let changed = {
            let mut view = self.lock();
            let before = view.clone();
            change(&mut view);
            *view != before
        };
        if changed {
            let followers = lock(&self.changed).clone();
            for tell in followers {
                tell();
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, View> {
        lock(&self.view)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use scribe_core::app_state::{AppErrorCode, AppErrorInfo, AppStateSnapshot};

    use super::*;

    fn counted() -> (Arc<ShellState>, Arc<AtomicUsize>) {
        let state = Arc::new(ShellState::new());
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        state.on_change(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        });
        (state, count)
    }

    fn app_state(status: AppStatus, error: Option<&str>) -> CoreEvent {
        CoreEvent::AppState(AppStateSnapshot {
            status,
            error: error.map(|message| AppErrorInfo {
                code: AppErrorCode::RecordingFailed,
                message: message.to_string(),
            }),
            updated_at: Default::default(),
        })
    }

    #[test]
    fn it_starts_idle_with_no_model() {
        let view = ShellState::new().view();
        assert_eq!(view.status, "Idle");
        assert_eq!(view.model, "No model");
        assert_eq!(view.last_transcript, "");
    }

    #[test]
    fn a_state_event_sets_the_status_and_the_error() {
        let (state, count) = counted();
        state.apply(&app_state(AppStatus::Recording, None));
        assert_eq!(state.view().status, "Recording");
        assert_eq!(state.view().error, "");
        state.apply(&app_state(AppStatus::Error, Some("No microphone.")));
        assert_eq!(state.view().status, "Error");
        assert_eq!(state.view().error, "No microphone.");
        state.apply(&app_state(AppStatus::Idle, None));
        assert_eq!(state.view().error, "");
        assert_eq!(count.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn nobody_is_told_when_nothing_on_screen_changed() {
        let (state, count) = counted();
        state.apply(&app_state(AppStatus::Idle, None));
        state.set_status(&AppStatus::Idle);
        state.apply(&CoreEvent::HotkeyAction("toggle_dictation".into()));
        assert_eq!(count.load(Ordering::SeqCst), 0);
        state.set_status(&AppStatus::Transcribing);
        state.set_status(&AppStatus::Transcribing);
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn the_tray_calls_reach_the_view() {
        let (state, count) = counted();
        state.set_engine_summary("Whisper Small · not loaded".into());
        state.set_last_transcript("Hello there.".into());
        let view = state.view();
        assert_eq!(view.engine, "Whisper Small · not loaded");
        assert_eq!(view.last_transcript, "Hello there.");
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn listening_is_in_the_view_only_while_it_is_set_up() {
        let (state, count) = counted();
        state.apply(&CoreEvent::Listening(None));
        assert_eq!(count.load(Ordering::SeqCst), 0);
        let shown = scribe_core::ambient::shown::Shown {
            text: "Listening since 9:12 AM".into(),
            ..Default::default()
        };
        state.apply(&CoreEvent::Listening(Some(shown)));
        let view = state.view();
        assert_eq!(view.marked().unwrap().text, "Listening since 9:12 AM");
        state.apply(&CoreEvent::Listening(None));
        assert_eq!(state.view().listening, None);
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    /// Listening and calls are told one after the other, and neither takes the
    /// other away.
    #[test]
    fn a_call_is_in_the_view_with_listening_and_without() {
        let (state, _) = counted();
        let made_up = crate::made_up::listening("recording").unwrap();
        for event in made_up.told.events() {
            state.apply(&event);
        }
        assert_eq!(state.view().listening, Some(made_up.shown));
        state.apply(&CoreEvent::Listening(None));
        let view = state.view();
        assert!(view.marked().unwrap().recording.is_some());
        // A question while listening is off is the card's alone.
        let asks = crate::made_up::listening("call-alone").unwrap();
        for event in asks.told.events() {
            state.apply(&event);
        }
        let view = state.view();
        assert!(view.listening.as_ref().unwrap().question.is_some());
        assert_eq!(view.marked(), None);
        state.apply(&CoreEvent::Calls(Default::default()));
        assert_eq!(state.view().listening, None);
    }

    #[test]
    fn every_follower_is_told_and_every_listener_hears_every_event() {
        let (state, first) = counted();
        let second = Arc::new(AtomicUsize::new(0));
        let seen = second.clone();
        state.on_change(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        });
        let heard = Arc::new(AtomicUsize::new(0));
        let ear = heard.clone();
        state.on_event(move |_| {
            ear.fetch_add(1, Ordering::SeqCst);
        });
        state.set_launch_at_startup(true);
        assert!(state.view().launch_at_startup);
        assert_eq!(
            (first.load(Ordering::SeqCst), second.load(Ordering::SeqCst)),
            (1, 1)
        );
        // A level changes nothing in the view, but the pill hears it.
        state.apply(&CoreEvent::HotkeyAction("toggle_dictation".into()));
        state.apply(&app_state(AppStatus::Recording, None));
        assert_eq!(heard.load(Ordering::SeqCst), 2);
        assert_eq!(first.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn every_status_has_the_trays_word() {
        for (status, word) in [
            (AppStatus::Idle, "Idle"),
            (AppStatus::Recording, "Recording"),
            (AppStatus::Stopping, "Stopping"),
            (AppStatus::Transcribing, "Transcribing"),
            (AppStatus::Pasting, "Pasting"),
            (AppStatus::Ready, "Ready"),
            (AppStatus::Error, "Error"),
            (AppStatus::Paused, "Paused"),
        ] {
            assert_eq!(status_label(&status), word);
        }
    }
}
