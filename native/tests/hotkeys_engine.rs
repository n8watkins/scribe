//! The Hotkeys page's real engine (`CoreHotkeys`) on the real engine started
//! headless in a temporary folder, as `main` starts it (a copy without
//! `--hotkeys`, so no global shortcut is grabbed on the machine running the
//! test): the page opens, a row records and is rebound, Escape ends a
//! recording, a trigger is chosen, the defaults come back, a duplicate is
//! refused with the working shortcut kept, and the controller goes while a
//! row records. Every step ends under a deadline that fails the test.
//! Whether Windows really registers, holds and releases a shortcut is left
//! to the Windows proof (`native/scripts/hotkeys.ps1`).

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use scribe_core::{
    core::Core,
    error::CommandError,
    host::Flavor,
    hotkeys::{HotkeyAction, HotkeyRegistrationFailure, HotkeyStatus},
    settings::{AppSettings, HotkeySettings, TriggerEdge},
};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::hotkeys::{
        HotkeysController,
        engine::{CoreHotkeys, HotkeysEngine},
        model::{KeyName, Keystroke, Modifier},
    },
    state::ShellState,
};

/// The real engine, counting what the page asks of it.
struct Counting {
    real: CoreHotkeys,
    suspends: Arc<AtomicUsize>,
    resumes: Arc<AtomicUsize>,
}

impl HotkeysEngine for Counting {
    fn stored(&self) -> Result<AppSettings, CommandError> {
        self.real.stored()
    }
    fn status(&self) -> Result<HotkeyStatus, CommandError> {
        self.real.status()
    }
    fn rebind(&self, action: HotkeyAction, shortcut: &str) -> Result<HotkeyStatus, CommandError> {
        self.real.rebind(action, shortcut)
    }
    fn set_trigger(
        &self,
        action: HotkeyAction,
        trigger: TriggerEdge,
    ) -> Result<HotkeyStatus, CommandError> {
        self.real.set_trigger(action, trigger)
    }
    fn reset(&self) -> Result<HotkeyStatus, CommandError> {
        self.real.reset()
    }
    fn suspend(&self) {
        self.suspends.fetch_add(1, Ordering::SeqCst);
        self.real.suspend();
    }
    fn resume(&self) -> Vec<HotkeyRegistrationFailure> {
        self.resumes.fetch_add(1, Ordering::SeqCst);
        self.real.resume()
    }
    fn hotkeys_enabled(&self) -> bool {
        self.real.hotkeys_enabled()
    }
}

fn stroke(key: KeyName, ctrl: bool, alt: bool, shift: bool) -> Keystroke {
    Keystroke {
        key,
        pressed: true,
        repeat: false,
        ctrl,
        shift,
        alt,
        meta: false,
    }
}

/// Ctrl, Alt, Shift (when asked) and then the key.
fn press_combination(page: &HotkeysController, shift: bool, key: &str) {
    for (modifier, ctrl, alt, held_shift) in [
        (Modifier::Ctrl, true, false, false),
        (Modifier::Alt, true, true, false),
        (Modifier::Shift, true, true, true),
    ] {
        if modifier == Modifier::Shift && !shift {
            continue;
        }
        assert!(page.key(&stroke(KeyName::Modifier(modifier), ctrl, alt, held_shift)));
    }
    assert!(page.key(&stroke(KeyName::Key(key.into()), true, true, shift)));
}

fn settled(page: &HotkeysController, step: &str) {
    assert!(
        page.wait_idle(),
        "the page's engine thread was not idle within its deadline after: {step}"
    );
}

fn stored(core: &Core) -> HotkeySettings {
    core.backend().db().unwrap().get_settings().unwrap().hotkeys
}

#[test]
fn the_page_runs_on_the_real_engine() {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(
        NativeHost::new(
            Folders::under(dir.path()).paths(),
            Flavor::Dev,
            Arc::new(ShellState::new()),
            Box::new(NoWindow),
            false,
        )
        .unwrap(),
    );
    let core = engine::start(host).expect("the engine starts");
    let (suspends, resumes) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let page = HotkeysController::new(Arc::new(Counting {
        real: CoreHotkeys(core.clone()),
        suspends: suspends.clone(),
        resumes: resumes.clone(),
    }));
    // With the keys of Paste last audio and Paste last note, which the engine
    // gives where they type nothing.
    let mut defaults = HotkeySettings::dev_defaults();
    scribe_core::hotkeys::give_new_keys(&mut defaults, core.host().as_ref(), true);

    // A copy without --hotkeys says so, and no row is a failure.
    assert!(page.model().hotkeys_off);

    // Start: the stored hotkeys and the status are read.
    page.start();
    settled(&page, "start");
    let model = page.model();
    assert_eq!(model.stored.as_ref(), Some(&defaults), "the Dev defaults");
    assert!(model.audio, "A pastes the audio in a new installation");
    assert_eq!(
        model.rows()[1].line,
        "Acts on release",
        "no word of Q and A in a copy that takes no hotkeys"
    );
    assert!(model.status.is_some(), "the status was read");
    assert!(model.rows().iter().all(|r| !r.failed));
    assert_eq!(model.rows()[5].bind_text, "Ctrl + Alt + Shift + F");

    // Press a row's button: it records, and the hotkeys are released.
    page.press_bind(HotkeyAction::PasteLastTranscript);
    settled(&page, "press the bind button");
    assert_eq!(
        page.model().capturing(),
        Some(HotkeyAction::PasteLastTranscript)
    );
    assert_eq!(suspends.load(Ordering::SeqCst), 1);

    // A combination rebinds, and the engine's own settings change.
    press_combination(&page, true, "K");
    settled(&page, "a combination");
    assert_eq!(page.model().capturing(), None);
    assert_eq!(stored(&core).paste_last_transcript, "Ctrl+Shift+Alt+K");
    assert_eq!(page.model().rows()[2].bind_text, "Ctrl + Shift + Alt + K");
    assert!(resumes.load(Ordering::SeqCst) >= 1, "the set came back");

    // Press and then Escape: the recording ends, nothing changes, and the
    // hotkeys come back.
    let (suspended, resumed) = (
        suspends.load(Ordering::SeqCst),
        resumes.load(Ordering::SeqCst),
    );
    page.press_bind(HotkeyAction::OpenDashboard);
    settled(&page, "press again");
    assert_eq!(suspends.load(Ordering::SeqCst), suspended + 1);
    assert!(page.key(&stroke(KeyName::Escape, false, false, false)));
    settled(&page, "Escape");
    assert_eq!(page.model().capturing(), None);
    assert_eq!(resumes.load(Ordering::SeqCst), resumed + 1);
    assert_eq!(stored(&core).open_dashboard, defaults.open_dashboard);

    // Release as the trigger of Toggle dictation.
    let was = stored(&core).toggle_dictation_trigger;
    let chosen = if was == TriggerEdge::Press {
        TriggerEdge::Release
    } else {
        TriggerEdge::Press
    };
    page.set_trigger(HotkeyAction::ToggleDictation, chosen);
    settled(&page, "set_trigger");
    assert_eq!(stored(&core).toggle_dictation_trigger, chosen);
    assert_eq!(page.model().rows()[1].trigger, Some(chosen));

    // A shortcut another row has is refused; the working one is kept.
    page.press_bind(HotkeyAction::PasteLastTranscript);
    settled(&page, "press for a duplicate");
    press_combination(&page, true, "F");
    settled(&page, "a duplicate");
    assert_eq!(stored(&core).paste_last_transcript, "Ctrl+Shift+Alt+K");
    assert_eq!(stored(&core).open_dashboard, defaults.open_dashboard);
    let model = page.model();
    assert_eq!(model.capturing(), None);
    let row = &model.rows()[2];
    assert!(
        row.line_is_error && row.line.contains("already assigned"),
        "the refusal is shown on the row: {}",
        row.line
    );
    assert_eq!(
        row.bind_text, "Ctrl + Shift + Alt + K",
        "the working one stays"
    );

    // Paste last audio without a shortcut: saved as cleared, which is no
    // failure.
    page.clear(HotkeyAction::PasteLastAudio);
    settled(&page, "clear");
    assert_eq!(stored(&core).paste_last_audio.as_deref(), Some(""));
    let row = &page.model().rows()[3];
    assert_eq!(row.bind_text, "Not set");
    assert!(!row.failed && !row.line_is_error);

    // Reset: everything is back to the Dev defaults.
    page.reset();
    settled(&page, "reset");
    assert_eq!(stored(&core), defaults);
    assert_eq!(page.model().rows()[2].bind_text, "Ctrl + Alt + Shift + V");

    // The controller goes while a row records: the hotkeys are asked to
    // come back, and nothing is left changed.
    let before = resumes.load(Ordering::SeqCst);
    page.press_bind(HotkeyAction::DiscardDictation);
    settled(&page, "press, then close");
    let suspended = suspends.load(Ordering::SeqCst);
    assert_eq!(
        page.model().capturing(),
        Some(HotkeyAction::DiscardDictation)
    );
    drop(page);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while resumes.load(Ordering::SeqCst) == before {
        assert!(
            std::time::Instant::now() < deadline,
            "closing the page while it records did not register the hotkeys again"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(suspended >= 1);
    assert_eq!(stored(&core), defaults);
}
