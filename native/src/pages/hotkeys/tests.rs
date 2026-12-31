use std::sync::Arc;

use scribe_core::{
    error::CommandError, events::CoreEvent, hotkeys::HotkeyAction, settings::AppSettings,
};

use super::HotkeysController;
use super::engine::HotkeysEngine;
use super::fixtures::FixtureHotkeys;
use super::model::{
    HotkeysModel, KeyName, Keystroke, Modifier, NOT_REGISTERED, PRESS_KEYS, Recorded, audio_pastes,
    error_text, format_hotkey, hold_hint, name_of_text, toggle_hint,
};
use super::show::key_name;
use scribe_core::settings::{OutputMode, TriggerEdge};

fn stroke(key: KeyName, pressed: bool) -> Keystroke {
    Keystroke {
        key,
        pressed,
        repeat: false,
        ctrl: false,
        shift: false,
        alt: false,
        meta: false,
    }
}

fn key(name: &str) -> KeyName {
    KeyName::Key(name.into())
}

fn loaded(engine: &FixtureHotkeys) -> HotkeysModel {
    let mut model = HotkeysModel::new();
    model.loaded(super::engine::HotkeysEngine::status(engine));
    model
}

#[test]
fn shortcuts_show_as_today() {
    assert_eq!(format_hotkey("Backquote"), "~ (tilde)");
    assert_eq!(format_hotkey("Ctrl+Alt+V"), "Ctrl + Alt + V");
    assert_eq!(format_hotkey("Ctrl+Win"), "Ctrl + Win");
}

#[test]
fn keys_are_named_by_their_us_position() {
    assert_eq!(name_of_text("a"), key("A"));
    assert_eq!(name_of_text("K"), key("K"));
    assert_eq!(name_of_text("7"), key("7"));
    // Shifted, the window reports the symbol; the key is the digit's.
    assert_eq!(name_of_text("!"), key("1"));
    assert_eq!(name_of_text(")"), key("0"));
    // Tilde and backquote are one key, today's `Backquote`.
    assert_eq!(name_of_text("`"), key("Backquote"));
    assert_eq!(name_of_text("~"), key("Backquote"));
    assert_eq!(name_of_text(" "), key("Space"));
    assert_eq!(name_of_text("?"), key("Slash"));
    assert_eq!(name_of_text("é"), KeyName::Unknown);
    assert_eq!(name_of_text(""), KeyName::Unknown);
    use slint::platform::Key;
    let text = |k: Key| slint::SharedString::from(k).to_string();
    assert_eq!(key_name(&text(Key::F9), None), key("F9"));
    assert_eq!(key_name(&text(Key::Return), None), key("Enter"));
    assert_eq!(key_name(&text(Key::Tab), None), key("Tab"));
    assert_eq!(key_name(&text(Key::Backtab), None), key("Tab"));
    assert_eq!(key_name(&text(Key::UpArrow), None), key("ArrowUp"));
    assert_eq!(key_name(&text(Key::Escape), None), KeyName::Escape);
    assert_eq!(
        key_name(&text(Key::ControlR), None),
        KeyName::Modifier(Modifier::Ctrl)
    );
    assert_eq!(
        key_name(&text(Key::Meta), None),
        KeyName::Modifier(Modifier::Super)
    );
    assert_eq!(
        key_name(&text(Key::AltGr), None),
        KeyName::Modifier(Modifier::Alt)
    );
    assert_eq!(key_name("`", None), key("Backquote"));
}

/// The window gives each pressed key's place (winit's `PhysicalKey`, from
/// the scan code on Windows): the page names the key by it, whatever the
/// layout types, as today's page names it by `KeyboardEvent.code`.
#[test]
fn keys_are_named_by_their_place_whatever_the_layout() {
    use super::show::code_of;
    use slint::platform::Key;
    use slint::winit_030::winit::keyboard::{KeyCode, NativeKeyCode, PhysicalKey};
    let text = |k: Key| slint::SharedString::from(k).to_string();
    let code = |c: KeyCode| code_of(&PhysicalKey::Code(c));
    // AZERTY's 1 key types "&" (or "1" with Shift): it is still `1`.
    assert_eq!(key_name("&", code(KeyCode::Digit1).as_deref()), key("1"));
    // AZERTY's A key is where QWERTY's Q is: named by its place, `Q`.
    assert_eq!(key_name("a", code(KeyCode::KeyQ).as_deref()), key("Q"));
    // German "#" sits where the US backslash is.
    assert_eq!(
        key_name("#", code(KeyCode::Backslash).as_deref()),
        key("Backslash")
    );
    // A key the US layout lacks, and AltGr's characters.
    assert_eq!(
        key_name("<", code(KeyCode::IntlBackslash).as_deref()),
        key("IntlBackslash")
    );
    assert_eq!(key_name("@", code(KeyCode::KeyQ).as_deref()), key("Q"));
    // The number pad is itself, not the digits row.
    assert_eq!(
        key_name("1", code(KeyCode::Numpad1).as_deref()),
        key("Numpad1")
    );
    assert_eq!(
        key_name(&text(Key::Return), code(KeyCode::NumpadEnter).as_deref()),
        key("NumpadEnter")
    );
    assert_eq!(key_name("f", code(KeyCode::F9).as_deref()), key("F9"));
    // Modifiers and Escape by their text, which no layout changes.
    assert_eq!(
        key_name(&text(Key::AltGr), code(KeyCode::AltRight).as_deref()),
        KeyName::Modifier(Modifier::Alt)
    );
    assert_eq!(
        key_name(&text(Key::Escape), code(KeyCode::Escape).as_deref()),
        KeyName::Escape
    );
    // A key winit cannot place falls back to its text.
    let unplaced = code_of(&PhysicalKey::Unidentified(NativeKeyCode::Windows(0xE0)));
    assert_eq!(unplaced, None);
    assert_eq!(key_name("7", unplaced.as_deref()), key("7"));
    // The places named above are ones the engine accepts (not
    // `IntlBackslash`, which the engine refuses as invalid, as today's).
    for c in [
        KeyCode::Numpad0,
        KeyCode::Numpad9,
        KeyCode::NumpadAdd,
        KeyCode::NumpadEnter,
        KeyCode::Backslash,
        KeyCode::Digit1,
        KeyCode::KeyQ,
    ] {
        let KeyName::Key(name) = key_name("", code(c).as_deref()) else {
            panic!("{c:?} is not a key");
        };
        let shortcut = format!("Ctrl+Alt+{name}");
        scribe_core::hotkeys::parse_shortcut(&shortcut)
            .unwrap_or_else(|e| panic!("{shortcut}: {}", e.message));
    }
}

#[test]
fn every_named_key_is_one_the_engine_accepts() {
    // A key the page records must parse, or saving it says it is invalid.
    for name in [
        "A",
        "Z",
        "0",
        "9",
        "Space",
        "Backquote",
        "Minus",
        "Equal",
        "BracketLeft",
        "BracketRight",
        "Backslash",
        "Semicolon",
        "Quote",
        "Comma",
        "Period",
        "Slash",
        "Enter",
        "Tab",
        "Backspace",
        "Delete",
        "Insert",
        "Home",
        "End",
        "PageUp",
        "PageDown",
        "ArrowUp",
        "ArrowDown",
        "ArrowLeft",
        "ArrowRight",
        "F1",
        "F12",
        "F24",
    ] {
        let shortcut = format!("Ctrl+Shift+Alt+Super+{name}");
        scribe_core::hotkeys::parse_shortcut(&shortcut)
            .unwrap_or_else(|e| panic!("{shortcut}: {}", e.message));
    }
}

#[test]
fn a_combination_is_recorded_as_today() {
    let engine = FixtureHotkeys::new(None);
    let mut model = loaded(&engine);
    assert!(model.start_capture(HotkeyAction::PasteLastTranscript));
    let row = |m: &HotkeysModel| m.rows()[2].clone();
    assert_eq!(row(&model).bind_text, PRESS_KEYS);
    assert_eq!(
        row(&model).bind_name,
        "Capturing new keys for Paste last transcript. Press Escape to cancel"
    );
    assert_eq!(row(&model).bind_hint, "Esc to cancel");
    // Every other button, Reset and the trigger choices wait.
    assert!(
        model
            .rows()
            .iter()
            .filter(|r| !r.capturing)
            .all(|r| !r.bind_enabled)
    );
    assert!(!model.reset_enabled());
    assert!(model.rows().iter().all(|r| !r.triggers_enabled));
    // A second recording cannot start.
    assert!(!model.start_capture(HotkeyAction::OpenDashboard));

    let mut ctrl = stroke(KeyName::Modifier(Modifier::Ctrl), true);
    assert_eq!(model.key(&ctrl), Recorded::Held);
    assert_eq!(row(&model).bind_text, "Ctrl ...");
    ctrl.ctrl = true;
    let alt = Keystroke {
        ctrl: true,
        alt: true,
        ..stroke(KeyName::Modifier(Modifier::Alt), true)
    };
    assert_eq!(model.key(&alt), Recorded::Held);
    assert_eq!(row(&model).bind_text, "Ctrl + Alt ...");
    let k = Keystroke {
        ctrl: true,
        alt: true,
        ..stroke(key("K"), true)
    };
    assert_eq!(
        model.key(&k),
        Recorded::Done(HotkeyAction::PasteLastTranscript, "Ctrl+Alt+K".into())
    );
    assert_eq!(model.capturing(), None);
}

#[test]
fn modifiers_alone_are_recorded_when_one_is_released() {
    let mut model = HotkeysModel::new();
    model.start_capture(HotkeyAction::HoldToTalk);
    // Pressed Shift then Ctrl; shown in today's order.
    model.key(&stroke(KeyName::Modifier(Modifier::Shift), true));
    model.key(&stroke(KeyName::Modifier(Modifier::Ctrl), true));
    // A key released that is not a modifier changes nothing.
    assert_eq!(model.key(&stroke(key("Space"), false)), Recorded::Nothing);
    assert_eq!(
        model.key(&stroke(KeyName::Modifier(Modifier::Shift), false)),
        Recorded::Done(HotkeyAction::HoldToTalk, "Ctrl+Shift".into())
    );
}

#[test]
fn escape_ends_a_recording_and_other_keys_do_not() {
    let mut model = HotkeysModel::new();
    model.start_capture(HotkeyAction::OpenDashboard);
    // A repeat of the key that started it (a held Enter) does nothing.
    let repeat = Keystroke {
        repeat: true,
        ..stroke(key("Enter"), true)
    };
    assert_eq!(model.key(&repeat), Recorded::Nothing);
    // A key the page cannot name does nothing.
    assert_eq!(
        model.key(&stroke(KeyName::Unknown, true)),
        Recorded::Nothing
    );
    assert_eq!(model.capturing(), Some(HotkeyAction::OpenDashboard));
    let escape = Keystroke {
        ctrl: true,
        ..stroke(KeyName::Escape, true)
    };
    assert_eq!(model.key(&escape), Recorded::Cancelled);
    assert_eq!(model.capturing(), None);
    // Tab, Enter and Space are keys like any other while recording.
    model.start_capture(HotkeyAction::OpenDashboard);
    assert_eq!(
        model.key(&stroke(key("Tab"), true)),
        Recorded::Done(HotkeyAction::OpenDashboard, "Tab".into())
    );
}

#[test]
fn rows_say_what_today_says() {
    let engine = FixtureHotkeys::new(None);
    let model = loaded(&engine);
    let rows = model.rows();
    let labels: Vec<_> = rows.iter().map(|r| r.label).collect();
    assert_eq!(
        labels,
        [
            "Hold to talk",
            "Toggle dictation",
            "Paste last transcript",
            "Paste last audio",
            "Paste last note",
            "Open Scribe",
            "Discard recording",
            "Transform selection",
            "All-day listening",
            "Delete the last 10 minutes"
        ]
    );
    assert_eq!(rows[0].line, "Hold to record, release to transcribe");
    assert_eq!(rows[0].trigger, None);
    assert_eq!(
        rows[1].line, "Acts on release. While you talk: Q saves a note. Press again for text.",
        "the settings, which say whether A works, are not read yet"
    );
    assert_eq!(rows[1].bind_text, "~ (tilde)");
    assert_eq!(
        rows[1].bind_name,
        "Toggle dictation: ~ (tilde). Click to change."
    );
    assert_eq!(
        rows[7].line,
        "Off while Local AI is off. Turn on Local AI to use it."
    );
    assert!(!rows[7].failed && !rows[7].line_is_error);
    assert!(model.hold_note());
    // Q and A switch what records however it was started.
    assert_eq!(
        toggle_hint(Some(TriggerEdge::Press), Some(true)),
        "Acts on press. While you talk: Q saves a note, A pastes the audio. Press again for text."
    );
    assert_eq!(
        toggle_hint(Some(TriggerEdge::Release), None),
        "Acts on release"
    );
    assert_eq!(toggle_hint(Some(TriggerEdge::Press), None), "Acts on press");

    // Before the status, the stored hotkeys, nothing marked failed.
    let mut model = HotkeysModel::new();
    assert!(model.pending());
    model.stored = Some(engine.stored_hotkeys());
    model.loaded(Err(CommandError::new("x", "The status could not be read.")));
    assert!(!model.pending());
    assert_eq!(
        model.status_error.as_deref(),
        Some("The status could not be read.")
    );
    assert_eq!(model.rows().len(), 10);
    assert!(model.rows().iter().all(|r| !r.failed));
}

/// A pastes the recording where the text would go, if it is kept
/// (`send_voice::can_send`). History off changes nothing.
#[test]
fn audio_is_pasted_only_where_a_kept_recording_can_go() {
    assert!(audio_pastes(&AppSettings::default()));
    for (output_mode, pastes) in [
        (OutputMode::AutoPaste, true),
        (OutputMode::CopyAndPaste, true),
        (OutputMode::CopyClipboard, false),
        (OutputMode::SaveOnly, false),
    ] {
        for save_audio_clips in [true, false] {
            for history_enabled in [true, false] {
                let settings = AppSettings {
                    output_mode: output_mode.clone(),
                    save_audio_clips,
                    history_enabled,
                    ..AppSettings::default()
                };
                assert_eq!(
                    audio_pastes(&settings),
                    pastes && save_audio_clips,
                    "{output_mode:?}, {save_audio_clips}"
                );
            }
        }
    }
}

/// Hold to talk names A with the keys Windows is known to give it with, while
/// A pastes the audio, and never Q, which Windows keeps with Ctrl+Win.
#[test]
fn hold_to_talk_names_a_only_where_it_works() {
    let plain = "Hold to record, release to transcribe";
    let with_a = "Hold to record, release to transcribe. While you talk: A pastes the audio.";
    assert_eq!(hold_hint("Ctrl+Win", Some(true)), with_a);
    for (keys, letters) in [
        ("Ctrl+Win", Some(false)),
        ("Ctrl+Win", None),
        ("Ctrl+Shift", Some(true)),
        ("Ctrl+Win+Space", Some(true)),
        ("F8", Some(true)),
    ] {
        assert_eq!(hold_hint(keys, letters), plain, "{keys} {letters:?}");
    }
}

/// The lines follow the settings while the page is open, and no row but
/// Toggle dictation and Hold to talk names a letter.
#[test]
fn the_dictation_rows_name_the_letters() {
    let engine = Arc::new(FixtureHotkeys::new(None));
    let page = HotkeysController::new(engine.clone());
    page.start();
    page.wait_idle();
    let line = |page: &HotkeysController| page.model().rows()[1].line.clone();
    let both = "Acts on release. While you talk: Q saves a note, A pastes the audio. Press again for text.";
    let only_q = "Acts on release. While you talk: Q saves a note. Press again for text.";
    assert_eq!(line(&page), both);
    let rows = page.model().rows();
    assert_eq!(rows[0].line, hold_hint("Ctrl+Win", Some(true)));
    for row in &rows[2..] {
        assert!(
            !row.line.contains(" Q ") && !row.line.contains(" A "),
            "{row:?}"
        );
    }
    let settings = engine.edit_settings(|s| s.save_audio_clips = false);
    page.on_event(&CoreEvent::SettingsChanged(settings));
    assert_eq!(line(&page), only_q);
    assert_eq!(page.model().rows()[0].line, hold_hint("Ctrl+Win", None));
    let settings = engine.edit_settings(|s| s.save_audio_clips = true);
    page.on_event(&CoreEvent::SettingsChanged(settings));
    assert_eq!(line(&page), both);

    // A copy without hotkeys takes no letters.
    let mut model = page.model();
    model.hotkeys_off = true;
    assert_eq!(model.rows()[1].line, "Acts on release");

    // Settings that cannot be read: nothing that might not be true.
    let engine = Arc::new(FixtureHotkeys::new(None));
    engine.fail_next("The settings could not be read.");
    let page = HotkeysController::new(engine);
    page.start();
    page.wait_idle();
    assert_eq!(line(&page), only_q);
}

#[test]
fn a_binding_windows_refused_is_marked() {
    let engine = FixtureHotkeys::new(None);
    engine.refuse("Ctrl+Alt+V");
    let model = loaded(&engine);
    let paste = &model.rows()[2];
    assert!(paste.failed && paste.line_is_error);
    assert_eq!(
        paste.line,
        "Could not register Ctrl+Alt+V. Another app may already be using this shortcut. Choose a different hotkey."
    );
    // With no reason of its own, today's words.
    let mut status = scribe_core::hotkeys::HotkeyStatus::clone(model.status.as_ref().unwrap());
    status.bindings[2].error = None;
    let mut model = HotkeysModel::new();
    model.loaded(Ok(status));
    assert_eq!(model.rows()[2].line, NOT_REGISTERED);
    // A copy started without `--hotkeys` registers none: no row is a
    // failure, and the card says why.
    assert_eq!(model.off_note(), "");
    model.hotkeys_off = true;
    assert!(model.rows().iter().all(|r| !r.failed && !r.line_is_error));
    assert_eq!(
        model.off_note(),
        "Started without --hotkeys: this copy takes no hotkeys."
    );
}

#[test]
fn refusals_say_why_in_todays_words() {
    assert_eq!(
        error_text(&CommandError::hotkey_registration_failed("Ctrl+K")),
        "Could not register the hotkey. Another app may be using it; choose a different shortcut."
    );
    assert_eq!(error_text(&CommandError::new("code_only", "")), "code_only");
}

/// Paste last audio and Paste last note can go without a shortcut: the row
/// says so, is no failure, and has nothing to clear or to press.
#[test]
fn a_shortcut_can_be_cleared_and_set_again() {
    let engine = Arc::new(FixtureHotkeys::new(None));
    let page = HotkeysController::new(engine.clone());
    page.start();
    page.wait_idle();
    let row = |page: &HotkeysController| page.model().rows()[3].clone();
    let can_clear: Vec<_> = page.model().rows().iter().map(|r| r.can_clear).collect();
    assert_eq!(
        can_clear,
        [
            false, false, false, true, true, false, false, false, true, true
        ]
    );
    assert_eq!(row(&page).bind_text, "Ctrl + Alt + A");
    assert_eq!(row(&page).trigger, Some(TriggerEdge::Press));

    page.clear(HotkeyAction::PasteLastAudio);
    assert!(!row(&page).triggers_enabled, "it waits while it is saved");
    page.wait_idle();
    assert_eq!(
        engine.stored_hotkeys().paste_last_audio.as_deref(),
        Some("")
    );
    let cleared = row(&page);
    assert!(cleared.unset && !cleared.can_clear && cleared.bind_enabled);
    assert!(!cleared.failed && !cleared.line_is_error, "{cleared:?}");
    assert_eq!(cleared.bind_text, "Not set");
    assert_eq!(
        cleared.bind_name,
        "Paste last audio: Not set. Click to set."
    );
    assert_eq!(cleared.bind_hint, "click to set");
    assert_eq!(cleared.trigger, None);
    assert!(!page.model().rows()[4].unset, "the other one stays");

    // Its old keys are free for another action, and it takes new ones.
    page.press_bind(HotkeyAction::PasteLastAudio);
    assert_eq!(row(&page).bind_text, PRESS_KEYS);
    page.key(&Keystroke {
        ctrl: true,
        alt: true,
        ..stroke(key("B"), true)
    });
    page.wait_idle();
    assert_eq!(row(&page).bind_text, "Ctrl + Alt + B");
    assert!(row(&page).can_clear);

    // The others cannot be cleared, and nothing is while a row records.
    let calls = engine.calls().len();
    page.clear(HotkeyAction::OpenDashboard);
    page.wait_idle();
    assert_eq!(engine.calls().len(), calls);
    page.press_bind(HotkeyAction::OpenDashboard);
    page.clear(HotkeyAction::PasteLastAudio);
    page.wait_idle();
    assert_eq!(row(&page).bind_text, "Ctrl + Alt + B");
}

/// A key of theirs that another app holds is said here, on its row.
#[test]
fn a_new_key_another_app_holds_is_marked_on_its_row() {
    let engine = FixtureHotkeys::new(None);
    engine.refuse("Ctrl+Alt+Q");
    let row = loaded(&engine).rows()[4].clone();
    assert!(row.failed && row.line_is_error && row.can_clear);
    assert!(
        row.line.starts_with("Could not register Ctrl+Alt+Q."),
        "{}",
        row.line
    );
}

/// Before all-day listening is set up its two keys are nobody's: the rows say
/// when they work, in no warning color, and the shortcut can be changed and
/// cleared all the same. One another app holds shows once they are Scribe's.
#[test]
fn before_the_setup_the_listening_rows_say_when_they_work() {
    let engine = FixtureHotkeys::new(None);
    engine.refuse("Ctrl+Alt+Backspace");
    let rows = |engine: &FixtureHotkeys| loaded(engine).rows()[8..].to_vec();
    for row in rows(&engine) {
        assert_eq!(row.line, "Works once all-day listening is set up");
        assert!(!row.failed && !row.line_is_error, "{}", row.label);
        assert!(row.bind_enabled && row.can_clear, "{}", row.label);
    }
    let status = engine
        .rebind(HotkeyAction::ToggleListening, "Ctrl+Alt+K")
        .unwrap();
    assert!(!status.bindings[8].registered);
    engine.rebind(HotkeyAction::ToggleListening, "").unwrap();
    assert!(!rows(&engine)[0].can_clear, "it has none now");
    engine
        .rebind(HotkeyAction::ToggleListening, "Ctrl+Alt+K")
        .unwrap();

    engine.set_listening(true);
    let after = rows(&engine);
    let [listening, delete] = &after[..] else {
        panic!("two rows");
    };
    assert_eq!(listening.line, "Turn listening off, and back on");
    assert!(!listening.failed);
    assert!(delete.failed && delete.line_is_error);
    assert!(
        delete
            .line
            .starts_with("Could not register Ctrl+Alt+Backspace."),
        "{}",
        delete.line
    );
}

/// Waits, with a deadline, for `done` (a background call).
fn until(what: &str, done: impl Fn() -> bool) {
    let start = std::time::Instant::now();
    while !done() {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(10),
            "{what}"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn recording_releases_the_hotkeys_and_every_end_brings_them_back() {
    let engine = Arc::new(FixtureHotkeys::new(None));
    let page = HotkeysController::new(engine.clone());
    page.start();
    page.wait_idle();
    assert!(!engine.suspended());

    // Escape.
    page.press_bind(HotkeyAction::OpenDashboard);
    page.wait_idle();
    assert!(engine.suspended(), "recording releases the hotkeys");
    assert!(page.key(&stroke(KeyName::Escape, true)));
    page.wait_idle();
    assert!(!engine.suspended(), "Escape");

    // The button pressed again.
    page.press_bind(HotkeyAction::OpenDashboard);
    page.press_bind(HotkeyAction::OpenDashboard);
    page.wait_idle();
    assert!(!engine.suspended(), "a second press");
    assert_eq!(page.model().capturing(), None);

    // The focus leaving the button or the window.
    page.press_bind(HotkeyAction::OpenDashboard);
    page.cancel_capture();
    page.wait_idle();
    assert!(!engine.suspended(), "the focus left");

    // A combination accepted: saved, registered.
    page.press_bind(HotkeyAction::OpenDashboard);
    page.key(&Keystroke {
        ctrl: true,
        alt: true,
        ..stroke(key("O"), true)
    });
    page.wait_idle();
    assert!(!engine.suspended(), "a combination saved");
    assert_eq!(engine.stored_hotkeys().open_dashboard, "Ctrl+Alt+O");
    assert!(
        engine
            .calls()
            .contains(&"rebind open_dashboard=Ctrl+Alt+O".to_string())
    );
    assert_eq!(page.model().rows()[5].bind_text, "Ctrl + Alt + O");
    assert!(!page.model().busy);

    // A duplicate is refused before registering: the working set comes
    // back, the row says why in the engine's words.
    page.press_bind(HotkeyAction::OpenDashboard);
    page.key(&Keystroke {
        ctrl: true,
        alt: true,
        ..stroke(key("V"), true)
    });
    page.wait_idle();
    assert!(!engine.suspended(), "a refused combination");
    assert_eq!(engine.stored_hotkeys().open_dashboard, "Ctrl+Alt+O");
    let row = page.model().rows()[5].clone();
    assert!(row.line_is_error);
    assert_eq!(
        row.line,
        "Ctrl+Alt+V is already assigned to PasteLastTranscript. Choose a different hotkey."
    );
    assert_eq!(
        row.bind_text, "Ctrl + Alt + O",
        "the working shortcut stays"
    );

    // A shortcut Windows refuses: rolled back to the working one.
    engine.refuse("Ctrl+Alt+J");
    page.press_bind(HotkeyAction::OpenDashboard);
    assert!(
        page.model().rows()[5].line.starts_with("Show"),
        "a new recording clears the row's error"
    );
    page.key(&Keystroke {
        ctrl: true,
        alt: true,
        ..stroke(key("J"), true)
    });
    page.wait_idle();
    assert!(!engine.suspended());
    assert_eq!(engine.stored_hotkeys().open_dashboard, "Ctrl+Alt+O");
    let row = page.model().rows()[5].clone();
    assert_eq!(
        row.line,
        "Could not register the hotkey. Another app may be using it; choose a different shortcut."
    );
    assert!(!row.failed, "the working shortcut is registered");
    assert_eq!(row.bind_text, "Ctrl + Alt + O");

    // The page (or the window) closing while a row records.
    page.press_bind(HotkeyAction::DiscardDictation);
    page.wait_idle();
    assert!(engine.suspended());
    drop(page);
    until("the page closing brings the hotkeys back", || {
        !engine.suspended()
    });
}

/// An engine call that panics stops only itself: the page's thread goes
/// on, the released hotkeys come back, and later recordings still end with
/// them registered.
#[test]
fn a_panicking_engine_call_never_leaves_the_hotkeys_released() {
    let engine = Arc::new(FixtureHotkeys::new(None));
    let page = HotkeysController::new(engine.clone());
    page.start();
    page.wait_idle();
    let combination = |k: &str| Keystroke {
        ctrl: true,
        alt: true,
        ..stroke(key(k), true)
    };

    engine.panic_next_rebind();
    page.press_bind(HotkeyAction::OpenDashboard);
    page.key(&combination("O"));
    page.wait_idle();
    assert!(!engine.suspended(), "the panic's recovery registers again");
    assert!(!page.model().busy, "nothing waits any more");
    assert_eq!(page.model().capturing(), None);
    assert_eq!(engine.stored_hotkeys().open_dashboard, "Ctrl+Alt+F");
    let reads = engine.calls().iter().filter(|c| *c == "status").count();
    assert!(reads >= 2, "the status is read again");

    // The thread still runs: Escape brings the hotkeys back.
    page.press_bind(HotkeyAction::OpenDashboard);
    page.wait_idle();
    assert!(engine.suspended());
    page.key(&stroke(KeyName::Escape, true));
    page.wait_idle();
    assert!(!engine.suspended(), "Escape after a panic");

    // And a combination still saves.
    page.press_bind(HotkeyAction::OpenDashboard);
    page.key(&combination("O"));
    page.wait_idle();
    assert_eq!(engine.stored_hotkeys().open_dashboard, "Ctrl+Alt+O");

    // A panic, then the page closing while a row records.
    engine.panic_next_rebind();
    page.press_bind(HotkeyAction::DiscardDictation);
    page.key(&combination("D"));
    page.wait_idle();
    assert!(!engine.suspended());
    page.press_bind(HotkeyAction::DiscardDictation);
    page.wait_idle();
    assert!(engine.suspended());
    drop(page);
    until(
        "the page closing after a panic brings the hotkeys back",
        || !engine.suspended(),
    );
}

/// A recording ends and some hotkeys cannot be registered again: the page
/// reads the status, so their rows say why.
#[test]
fn a_failed_return_of_the_hotkeys_shows_on_the_rows() {
    let engine = Arc::new(FixtureHotkeys::new(None));
    let page = HotkeysController::new(engine.clone());
    page.start();
    page.wait_idle();
    page.press_bind(HotkeyAction::OpenDashboard);
    page.wait_idle();
    let paste = engine.stored_hotkeys().paste_last_transcript;
    engine.refuse(&paste);
    page.key(&stroke(KeyName::Escape, true));
    page.wait_idle();
    let row = page
        .model()
        .rows()
        .into_iter()
        .find(|r| r.action == HotkeyAction::PasteLastTranscript)
        .expect("the paste row");
    assert!(row.failed, "the row is marked");
    assert!(row.line_is_error);
    assert!(
        row.line
            .starts_with(&format!("Could not register {paste}.")),
        "the engine's reason: {}",
        row.line
    );
    engine.allow(&paste);
}

/// The status is never read while a row records (every binding would read
/// as unregistered): a Refresh then ends the recording and reads it once
/// the hotkeys are back.
#[test]
fn the_status_is_never_read_while_the_hotkeys_are_released() {
    let engine = Arc::new(FixtureHotkeys::new(None));
    let page = HotkeysController::new(engine.clone());
    page.start();
    page.wait_idle();
    page.press_bind(HotkeyAction::OpenDashboard);
    page.wait_idle();
    assert!(engine.suspended());
    page.refresh();
    page.wait_idle();
    assert_eq!(page.model().capturing(), None, "Refresh ends the recording");
    assert!(!engine.suspended());
    let calls = engine.calls();
    let suspend = calls.iter().rposition(|c| c == "suspend").unwrap();
    let after: Vec<&str> = calls[suspend..].iter().map(String::as_str).collect();
    assert_eq!(after, ["suspend", "resume", "status"]);
    assert!(!page.model().loading);
}

#[test]
fn a_change_queued_before_the_page_closes_still_reaches_the_engine() {
    let engine = Arc::new(FixtureHotkeys::new(None));
    let page = HotkeysController::new(engine.clone());
    page.start();
    page.wait_idle();
    page.set_trigger(HotkeyAction::PasteLastTranscript, TriggerEdge::Release);
    page.press_bind(HotkeyAction::HoldToTalk);
    page.reset();
    drop(page);
    until("the queued trigger change", || {
        engine
            .calls()
            .contains(&"trigger paste_last_transcript=release".to_string())
    });
    // The recording could not start while the trigger saved; nothing is
    // left released.
    until("nothing released", || !engine.suspended());
}

#[test]
fn triggers_reset_and_refresh_reach_the_engine() {
    let engine = Arc::new(FixtureHotkeys::new(None));
    let page = HotkeysController::new(engine.clone());
    page.start();
    page.wait_idle();
    page.set_trigger(HotkeyAction::ToggleDictation, TriggerEdge::Press);
    page.wait_idle();
    assert_eq!(
        page.model().rows()[1].line,
        "Acts on press. While you talk: Q saves a note, A pastes the audio. Press again for text."
    );
    engine.fail_next("The trigger could not be saved.");
    page.set_trigger(HotkeyAction::ToggleDictation, TriggerEdge::Release);
    page.wait_idle();
    let row = page.model().rows()[1].clone();
    assert_eq!(
        row.trigger,
        Some(TriggerEdge::Press),
        "a refusal puts it back"
    );
    assert_eq!(row.line, "The trigger could not be saved.");

    page.press_bind(HotkeyAction::OpenDashboard);
    page.key(&Keystroke {
        ctrl: true,
        alt: true,
        ..stroke(key("O"), true)
    });
    page.wait_idle();
    page.reset();
    page.wait_idle();
    assert_eq!(engine.stored_hotkeys().open_dashboard, "Ctrl+Alt+F");
    assert!(
        page.model().row_errors.is_empty(),
        "reset clears every row's error"
    );

    engine.fail_next("Reset failed.");
    page.reset();
    page.wait_idle();
    assert_eq!(page.model().status_error.as_deref(), Some("Reset failed."));

    let reads = engine.calls().iter().filter(|c| *c == "status").count();
    page.refresh();
    page.wait_idle();
    assert_eq!(
        engine.calls().iter().filter(|c| *c == "status").count(),
        reads + 1
    );
    assert_eq!(page.model().status_error, None);

    // Another window's change moves the stored hotkeys.
    let mut settings = AppSettings::default();
    settings.hotkeys.open_dashboard = "Ctrl+Alt+Q".into();
    page.on_event(&CoreEvent::SettingsChanged(settings));
    assert_eq!(
        page.model()
            .stored
            .as_ref()
            .map(|h| h.open_dashboard.clone()),
        Some("Ctrl+Alt+Q".into())
    );
}
