use std::sync::{Arc, Mutex};

use crate::pages::settings_sync::pause::{Pause, stopped};
use scribe_core::{
    error::CommandError,
    events::CoreEvent,
    settings::{AppSettings, OutputMode, PasteMethod, PillDisplayMode},
};

use super::engine::{After, Change, DictationSettings, Method, PILL_STYLES};
use super::fixtures::{FixtureDictation, SCENES, scene};
use super::model::{DictationModel, after_description, format_hotkey, method_description};
use super::{DictationController, WeakDictation};

/// An engine whose settings read waits until the test lets it go, so a
/// save can be queued behind it.
struct Held {
    go: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
    saved: std::sync::Mutex<Vec<serde_json::Map<String, serde_json::Value>>>,
}

impl super::engine::DictationEngine for Held {
    fn settings(&self) -> Result<DictationSettings, CommandError> {
        let _ = self
            .go
            .lock()
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(10));
        Ok(DictationSettings::default())
    }

    fn save(
        &self,
        patch: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<DictationSettings, CommandError> {
        self.saved.lock().unwrap().push(patch.clone());
        DictationSettings::default().patched(patch)
    }
}

#[test]
fn a_save_still_waiting_when_the_page_closes_is_still_made() {
    let (go, wait) = std::sync::mpsc::channel();
    let engine = Arc::new(Held {
        go: std::sync::Mutex::new(wait),
        saved: std::sync::Mutex::new(Vec::new()),
    });
    let page = DictationController::new(engine.clone());
    // The read runs first and waits; the save is queued behind it.
    page.start();
    page.change(Change::ShowPill(false));
    assert!(!page.model().settings.show_pill, "shown at once");
    // The page closes before the save's turn.
    drop(page);
    go.send(()).unwrap();
    for _ in 0..200 {
        if !engine.saved.lock().unwrap().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        engine.saved.lock().unwrap().first().cloned(),
        Some(
            serde_json::json!({ "showFloatingPill": false })
                .as_object()
                .unwrap()
                .clone()
        ),
        "the save reached the engine"
    );
}

fn settings(output_mode: OutputMode, paste_method: PasteMethod) -> DictationSettings {
    DictationSettings {
        output_mode,
        paste_method,
        ..DictationSettings::default()
    }
}

#[test]
fn after_and_method_read_the_stored_modes_as_today() {
    // Today's `afterDictationOf` and `insertMethodOf`, case by case.
    let cases = [
        (
            OutputMode::AutoPaste,
            PasteMethod::ClipboardPaste,
            After::Insert,
            Method::PasteRestore,
        ),
        (
            OutputMode::AutoPaste,
            PasteMethod::DirectInsert,
            After::Insert,
            Method::Type,
        ),
        (
            OutputMode::CopyAndPaste,
            PasteMethod::ClipboardPaste,
            After::Insert,
            Method::PasteKeep,
        ),
        // The engine ignores the paste method under copy and paste.
        (
            OutputMode::CopyAndPaste,
            PasteMethod::DirectInsert,
            After::Insert,
            Method::PasteKeep,
        ),
        (
            OutputMode::CopyClipboard,
            PasteMethod::DirectInsert,
            After::Copy,
            Method::Type,
        ),
        (
            OutputMode::SaveOnly,
            PasteMethod::ClipboardPaste,
            After::Save,
            Method::PasteRestore,
        ),
    ];
    for (mode, method, after, shown) in cases {
        let s = settings(mode.clone(), method.clone());
        assert_eq!(s.after(), after, "{mode:?} {method:?}");
        assert_eq!(s.method(), shown, "{mode:?} {method:?}");
    }
}

#[test]
fn a_choice_patches_only_what_changed_as_today() {
    let s = DictationSettings::default();
    assert_eq!(s.after(), After::Insert);
    assert_eq!(s.method(), Method::PasteRestore);
    // Copy only and Save only leave the paste method alone.
    let copy = s.with(&Change::After(After::Copy));
    assert_eq!(
        serde_json::Value::Object(s.patch_to(&copy)),
        serde_json::json!({ "outputMode": "copy_clipboard" })
    );
    let typed = settings(OutputMode::AutoPaste, PasteMethod::DirectInsert);
    let saved = typed.with(&Change::After(After::Save));
    assert_eq!(saved.paste_method, PasteMethod::DirectInsert);
    // Back to Insert at cursor keeps the method shown before.
    let back = saved.with(&Change::After(After::Insert));
    assert_eq!(back.method(), Method::Type);
    assert_eq!(back.output_mode, OutputMode::AutoPaste);
    // Paste and keep is copy and paste with the clipboard paste.
    let keep = typed.with(&Change::Method(Method::PasteKeep));
    assert_eq!(
        serde_json::Value::Object(typed.patch_to(&keep)),
        serde_json::json!({ "outputMode": "copy_and_paste", "pasteMethod": "clipboard_paste" })
    );
    // The pill.
    let off = s.with(&Change::ShowPill(false));
    assert_eq!(
        serde_json::Value::Object(s.patch_to(&off)),
        serde_json::json!({ "showFloatingPill": false })
    );
    let dot = s.with(&Change::PillStyle(PillDisplayMode::Dot));
    assert_eq!(
        serde_json::Value::Object(s.patch_to(&dot)),
        serde_json::json!({ "pillDisplayMode": "dot" })
    );
    // The same choice again asks nothing.
    assert!(
        s.patch_to(&s.with(&Change::After(After::Insert)))
            .is_empty()
    );
}

#[test]
fn every_patch_merges_into_the_stored_settings() {
    // The engine rejects a key that is not a setting and a value it cannot
    // read, so every patch the page can send must merge.
    let base = DictationSettings::default();
    let mut changes: Vec<Change> = After::ALL.iter().map(|a| Change::After(*a)).collect();
    changes.extend(Method::ALL.iter().map(|m| Change::Method(*m)));
    changes.extend(PILL_STYLES.iter().map(|s| Change::PillStyle(s.clone())));
    changes.push(Change::ShowPill(false));
    for start in SCENES {
        let from = scene(start).unwrap();
        for change in &changes {
            let next = from.with(change);
            let patch = from.patch_to(&next);
            let stored = AppSettings {
                output_mode: from.output_mode.clone(),
                paste_method: from.paste_method.clone(),
                show_floating_pill: from.show_pill,
                pill_display_mode: from.pill_style.clone(),
                ..AppSettings::default()
            };
            let merged = scribe_core::settings_store::merge_patch(&stored, &patch)
                .unwrap_or_else(|e| panic!("{start} {change:?}: {}", e.message));
            assert_eq!(
                DictationSettings::from_settings(&merged),
                next,
                "{start} {change:?}"
            );
            assert_eq!(from.patched(&patch).unwrap(), next, "{start} {change:?}");
        }
    }
    assert_eq!(base, scene("default").unwrap());
}

#[test]
fn the_words_are_today_s() {
    assert_eq!(format_hotkey("Ctrl+Alt+V"), "Ctrl + Alt + V");
    assert_eq!(format_hotkey("Ctrl+Backquote"), "Ctrl + ~ (tilde)");
    assert_eq!(
        after_description(After::Copy, "Ctrl+Alt+V"),
        "Your words go on the clipboard for you to paste. Ctrl + Alt + V also pastes the last one."
    );
    assert_eq!(
        after_description(After::Save, "Ctrl+Alt+V"),
        "Your words are saved in History only. Paste the last one with Ctrl + Alt + V."
    );
    assert!(
        method_description(Method::PasteRestore)
            .ends_with(" Dictations stay out of Windows clipboard history.")
    );
    let mut model = DictationModel::default();
    assert!(model.shows_method());
    assert_eq!(model.pill_note(), "");
    model.settings.show_pill = false;
    assert_eq!(
        model.pill_note(),
        "Not shown while Show floating pill is off."
    );
    model.settings.output_mode = OutputMode::SaveOnly;
    assert!(!model.shows_method());
}

#[test]
fn a_change_shows_at_once_waits_while_it_saves_and_a_refusal_puts_it_back() {
    let mut model = DictationModel::default();
    let save = model.change(&Change::After(After::Copy)).expect("a save");
    assert_eq!(model.after(), After::Copy);
    assert!(model.saving);
    // Nothing else is asked while one saves, as today's disabled controls.
    assert!(model.change(&Change::ShowPill(false)).is_none());
    // Another window's change does not undo the running save.
    model.follow(DictationSettings::default());
    assert_eq!(model.after(), After::Copy);
    model.saved(save, Err(CommandError::new("db", "The database is busy.")));
    assert!(!model.saving);
    assert_eq!(model.after(), After::Insert);
    assert_eq!(model.error.as_deref(), Some("The database is busy."));
    // Refresh keeps the line; the next save clears it.
    model.follow(DictationSettings::default());
    assert!(model.error.is_some());
    let save = model.change(&Change::ShowPill(false)).unwrap();
    assert!(model.error.is_none());
    let mut stored = model.settings.clone();
    stored.paste_last = "Ctrl+Shift+V".into();
    model.saved(save, Ok(stored.clone()));
    assert_eq!(model.settings, stored);
}

#[test]
fn the_controller_saves_through_the_engine_and_follows_its_events() {
    let engine = Arc::new(FixtureDictation::new(None));
    let page = DictationController::new(engine.clone());
    page.start();
    page.wait_idle();
    assert_eq!(page.model().settings, engine.stored());
    page.change(Change::Method(Method::Type));
    page.wait_idle();
    assert_eq!(page.model().method(), Method::Type);
    assert_eq!(engine.stored().paste_method, PasteMethod::DirectInsert);
    assert!(
        engine
            .calls()
            .contains(&"set pasteMethod=direct_insert".to_string())
    );

    engine.fail_next("The settings could not be saved.");
    page.change(Change::PillStyle(PillDisplayMode::Dot));
    page.wait_idle();
    assert_eq!(
        page.model().settings.pill_style,
        PillDisplayMode::VisualizerWithText
    );
    assert_eq!(
        page.model().error.as_deref(),
        Some("The settings could not be saved.")
    );

    let mut settings = AppSettings::default();
    settings.hotkeys.paste_last_transcript = "Ctrl+Shift+F7".into();
    settings.output_mode = OutputMode::CopyClipboard;
    page.on_event(&CoreEvent::SettingsChanged(settings));
    assert_eq!(page.model().after(), After::Copy);
    assert_eq!(
        page.model().after_description(),
        "Your words go on the clipboard for you to paste. Ctrl + Shift + F7 also pastes the last one."
    );
}

/// An engine that stores in memory and announces every save to the page,
/// as the real engine does (in the order of the saves), and can stop once
/// after a read or a save, with its answer made.
#[derive(Default)]
struct Announcing {
    settings: Mutex<AppSettings>,
    page: Mutex<Option<WeakDictation>>,
    after_read: Pause,
    after_save: Pause,
    /// The next save is refused, storing and announcing nothing.
    refuse_next: Mutex<bool>,
}

impl Announcing {
    fn page() -> (Arc<Announcing>, DictationController) {
        let engine = Arc::new(Announcing::default());
        let page = DictationController::new(engine.clone());
        *engine.page.lock().unwrap() = Some(page.downgrade());
        (engine, page)
    }

    /// A save, this page's or another window's (the tray, the Hotkeys
    /// page): stored and announced.
    fn store(&self, patch: &serde_json::Map<String, serde_json::Value>) -> DictationSettings {
        let mut settings = self.settings.lock().unwrap();
        *settings = scribe_core::settings_store::merge_patch(&settings, patch).unwrap();
        let open = self.page.lock().unwrap().as_ref().and_then(|p| p.upgrade());
        if let Some(page) = open {
            page.on_event(&CoreEvent::SettingsChanged(settings.clone()));
        }
        DictationSettings::from_settings(&settings)
    }

    /// Another window saves `key` = `value`.
    fn other_window_saves(&self, key: &str, value: &str) {
        let mut patch = serde_json::Map::new();
        patch.insert(key.into(), value.into());
        self.store(&patch);
    }

    fn stored(&self) -> DictationSettings {
        DictationSettings::from_settings(&self.settings.lock().unwrap())
    }
}

impl super::engine::DictationEngine for Announcing {
    fn settings(&self) -> Result<DictationSettings, CommandError> {
        let read = self.stored();
        self.after_read.here();
        Ok(read)
    }
    fn save(
        &self,
        patch: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<DictationSettings, CommandError> {
        if std::mem::take(&mut *self.refuse_next.lock().unwrap()) {
            return Err(CommandError::new("db", "The settings could not be saved."));
        }
        let answer = self.store(patch);
        self.after_save.here();
        Ok(answer)
    }
}

/// The page's read (it opened, or Refresh) made before the tray saves
/// Output mode must not put the old mode back when it lands after.
#[test]
fn a_late_read_does_not_undo_another_windows_change() {
    let (engine, page) = Announcing::page();
    let (stop, go) = engine.after_read.arm();
    page.start();
    stopped(&stop);
    engine.other_window_saves("outputMode", "copy_clipboard");
    assert_eq!(page.model().after(), After::Copy, "the event is shown");
    go.send(()).unwrap();
    page.wait_idle();
    assert_eq!(page.model().settings, engine.stored());
    assert_eq!(page.model().after(), After::Copy, "the older read lost");
}

/// A change saved here while another window saves Paste method: this
/// save's answer was made before, so the other window's change is shown.
#[test]
fn a_saves_older_answer_does_not_undo_another_windows_change() {
    let (engine, page) = Announcing::page();
    page.start();
    page.wait_idle();
    let (stop, go) = engine.after_save.arm();
    page.change(Change::ShowPill(false));
    stopped(&stop);
    engine.other_window_saves("pasteMethod", "direct_insert");
    go.send(()).unwrap();
    page.wait_idle();
    assert!(!page.model().saving);
    assert_eq!(page.model().settings, engine.stored());
    assert_eq!(page.model().method(), Method::Type);
    assert!(!page.model().settings.show_pill);
}

/// A change made before the page's first read lands drops that read; when
/// the save is refused and no event came, the page reads again rather than
/// keep showing the defaults.
#[test]
fn a_refused_save_reads_again_when_it_dropped_the_first_read() {
    let (engine, page) = Announcing::page();
    engine.settings.lock().unwrap().output_mode = OutputMode::SaveOnly;
    let (stop, go) = engine.after_read.arm();
    page.start();
    stopped(&stop);
    *engine.refuse_next.lock().unwrap() = true;
    page.change(Change::ShowPill(false));
    go.send(()).unwrap();
    page.wait_idle();
    page.wait_idle();
    assert!(page.model().error.is_some());
    assert_eq!(page.model().settings, engine.stored());
    assert_eq!(page.model().after(), After::Save);
}
