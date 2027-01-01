//! The Listening page's model and controller on the fixture engine: no
//! window, no microphone, no real settings.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use scribe_core::ambient::shown;
use scribe_core::error::CommandError;
use scribe_core::events::CoreEvent;
use scribe_core::settings::AppSettings;

use super::ListeningController;
use super::engine::{
    Away, Change, DeleteFromTimelineToo, ListeningEngine, Now, Problem, RoomState, Silence, Speech,
    Status, Turned,
};
use super::fixtures::{FixtureListening, HEARD, LIST_FAILURE, READ_FAILURE, SCENES, room_named};
use super::model::{
    ListeningModel, Step, history_choice, history_row, keep_days, keep_row, key_cap,
};
use crate::on_screen::{Main, Mark, Shown};
use crate::pages::history::outstanding::Outstanding;

fn page(scene: &str) -> (Arc<FixtureListening>, ListeningController) {
    let engine = Arc::new(FixtureListening::new(None));
    assert!(engine.set_scene(scene), "{scene}");
    let page = ListeningController::new(engine.clone());
    page.start();
    page.wait_idle();
    (engine, page)
}

fn count(engine: &FixtureListening, call: &str) -> usize {
    engine.calls().iter().filter(|c| *c == call).count()
}

/// Goes to the setup's step `step`, with everyone's yes.
fn set_up_to(page: &ListeningController, step: Step) {
    page.open_setup();
    page.wait_idle();
    for _ in 1..step.number() {
        page.agree(true);
        page.next_step();
    }
    page.wait_idle();
    assert_eq!(page.model().step(), Some(step));
}

// ---- the settings ----

#[test]
fn the_page_shows_the_stored_settings() {
    let engine = Arc::new(FixtureListening::new(None));
    engine.set_scene("on");
    let page = ListeningController::new(engine.clone());
    assert!(!page.model().ready(), "nothing was read yet");
    page.set(Change::OpenSound(false));
    page.wait_idle();
    assert!(
        engine.calls().is_empty(),
        "a click before that does nothing"
    );
    page.start();
    page.wait_idle();
    let model = page.model();
    assert!(model.ready() && model.on());
    assert!(model.settings.starts_with_scribe && model.settings.asks_when_away);
    assert!(model.settings.shows_mark && model.settings.open_sound);
    assert!(model.settings.saves_audio);
    assert_eq!(model.settings.keep_days, None);
    assert_eq!(model.mic_row(), 0);
    assert_eq!(
        model.switch_text(),
        "Ctrl+Alt+L turns it off and on, in any app."
    );
    assert_eq!(model.note(), "");
}

#[test]
fn each_setting_is_saved_under_its_own_name() {
    let (engine, page) = page("on");
    for (change, call) in [
        (
            Change::StartsWithScribe(false),
            "set listeningStartsWithScribe=false",
        ),
        (
            Change::Mic(Some("usb".into())),
            "set listeningMicId=\"usb\"",
        ),
        (Change::Mic(None), "set listeningMicId=null"),
        (
            Change::AsksWhenAway(false),
            "set listeningAsksWhenAway=false",
        ),
        (Change::ShowsMark(false), "set showListeningMark=false"),
        (Change::OpenSound(false), "set listeningOpenSound=false"),
        (Change::SavesAudio(false), "set listeningSavesAudio=false"),
        (Change::KeepDays(Some(30)), "set listeningKeepDays=30"),
        (Change::KeepDays(None), "set listeningKeepDays=null"),
        (
            Change::HistoryDeletes(DeleteFromTimelineToo::Always),
            "set deleteFromTimelineToo=\"always\"",
        ),
        (Change::AsksAboutCalls(true), "set callsAsk=true"),
    ] {
        page.set(change.clone());
        page.wait_idle();
        assert_eq!(count(&engine, call), 1, "{:?}", engine.calls());
        let mut wanted = page.model().settings;
        wanted.apply(&change);
        assert_eq!(page.model().settings, wanted);
        // The same again changes nothing.
        page.set(change);
        page.wait_idle();
        assert_eq!(count(&engine, call), 1);
    }
}

#[test]
fn a_refused_save_goes_back_and_says_why() {
    let (engine, page) = page("on");
    engine.fail_next("The settings could not be saved.");
    page.set(Change::OpenSound(false));
    page.wait_idle();
    let model = page.model();
    assert!(model.settings.open_sound);
    assert_eq!(
        model.error.as_deref(),
        Some("The settings could not be saved.")
    );
    page.retry();
    page.wait_idle();
    assert_eq!(page.model().error, None);
}

#[test]
fn settings_that_cannot_be_read_leave_the_page_locked() {
    let (engine, page) = page("unreadable");
    assert!(!page.model().ready());
    assert_eq!(page.model().error.as_deref(), Some(READ_FAILURE));
    page.turn(true);
    page.wait_idle();
    assert_eq!(count(&engine, "turn on"), 0);
    assert_eq!(page.model().setup, None, "nor does the setup open");
    engine.set_scene("on");
    page.retry();
    page.wait_idle();
    assert!(page.model().ready());
}

/// A change made elsewhere, such as the key on the Hotkeys page.
#[test]
fn the_page_follows_the_stored_settings() {
    let (engine, page) = page("on");
    engine.set_speech(Speech::WaitsForDictation);
    let mut stored = AppSettings {
        listening_open_sound: false,
        ..AppSettings::default()
    };
    stored.hotkeys.toggle_listening = None;
    page.on_event(&CoreEvent::SettingsChanged(stored));
    page.wait_idle();
    let model = page.model();
    assert!(!model.settings.open_sound);
    assert_eq!(model.speech, Speech::WaitsForDictation);
}

/// What erases something is asked first, and only when there may be
/// something.
#[test]
fn a_change_that_erases_asks_first() {
    let (_, on) = page("on");
    let audio = on.asks_first(&Change::SavesAudio(false)).unwrap();
    assert!(audio.message.contains("deletes the audio"), "{audio:?}");
    let keep = on.asks_first(&Change::KeepDays(Some(30))).unwrap();
    assert!(keep.message.contains("older than 30 days"), "{keep:?}");
    for change in [
        Change::SavesAudio(true),
        Change::KeepDays(None),
        Change::OpenSound(false),
        Change::StartsWithScribe(false),
    ] {
        assert_eq!(on.asks_first(&change), None, "{change:?}");
    }
    let (_, new) = page("new");
    assert_eq!(new.asks_first(&Change::SavesAudio(false)), None);
    assert_eq!(new.asks_first(&Change::KeepDays(Some(30))), None);
}

#[test]
fn a_quit_waits_for_what_erases() {
    let engine = Arc::new(FixtureListening::new(None));
    engine.set_scene("on");
    engine.hold_delete(true);
    let deletes = Outstanding::default();
    let page = ListeningController::keeping(engine.clone(), deletes.clone());
    page.start();
    page.wait_idle();
    let (done, over) = mpsc::channel();
    page.delete_everything(move || done.send(()).unwrap());
    // The page closes before the delete is over.
    page.close();
    drop(page);
    let soon = std::time::Instant::now() + Duration::from_millis(50);
    assert_eq!(deletes.wait_until(soon), ["a delete on Listening"]);
    engine.hold_delete(false);
    over.recv_timeout(Duration::from_secs(20)).unwrap();
    let later = std::time::Instant::now() + Duration::from_secs(20);
    assert!(deletes.wait_until(later).is_empty());
    assert_eq!(count(&engine, "deleted everything"), 1);
}

// ---- the microphone ----

#[test]
fn a_microphone_that_is_not_connected_keeps_its_row() {
    let (engine, page) = page("unplugged");
    let model = page.model();
    let rows = model.mic_rows();
    assert_eq!(rows[0], ("Same as dictation".into(), String::new()));
    assert_eq!(
        rows[model.mic_row()],
        ("Not connected".into(), "gone".into())
    );
    assert!(model.mic_note().contains("isn't connected"));
    page.choose_mic("");
    page.wait_idle();
    let model = page.model();
    assert_eq!(engine.stored().mic_id, None);
    assert_eq!((model.mic_row(), model.mic_note()), (0, String::new()));
    assert_eq!(model.mic_rows().len(), rows.len() - 1);
}

#[test]
fn a_device_list_that_fails_is_said() {
    let (_, page) = page("failing");
    assert_eq!(page.model().mic_note(), LIST_FAILURE);
    assert!(page.model().ready(), "the other settings still work");
}

// ---- the switch ----

#[test]
fn the_switch_shows_what_was_pressed_until_the_engine_follows() {
    let (engine, page) = page("on");
    page.turn(false);
    assert!(!page.model().on());
    page.wait_idle();
    assert!(!page.model().on());
    assert_eq!(count(&engine, "turn off"), 1);
    page.turn(true);
    page.wait_idle();
    assert!(page.model().on());
    // Refused: back to how it is.
    engine.fail_next("Listening isn't ready yet.");
    page.turn(false);
    page.wait_idle();
    let model = page.model();
    assert!(model.on());
    assert_eq!(model.error.as_deref(), Some("Listening isn't ready yet."));
}

#[test]
fn turned_on_with_a_guest_here_it_says_who_has_to_agree() {
    let (engine, page) = page("guest");
    let asks = "Needs your answer: paused for a guest. The question is on the Timeline.";
    assert_eq!(page.model().note(), asks);
    // Turned off, and on again: the guest is still here.
    engine.set_status(Some(Status::Paused { until: None }));
    page.look();
    assert_eq!(page.model().note(), "");
    page.turn(true);
    page.wait_idle();
    let model = page.model();
    assert!(!model.on());
    assert_eq!(model.note(), asks);
    engine.set_status(Some(Status::Listening));
    page.look();
    assert_eq!(page.model().note(), "");
}

/// It still listens then, and a key or the mouse is the answer.
#[test]
fn being_asked_whether_anybody_is_there_is_no_note() {
    let mut model = ListeningModel::default();
    model.follow(super::fixtures::settings(true));
    model.look(Now {
        status: Some(Status::Listening),
        shown: Some(Shown {
            mark: Mark::Answer,
            text: "Needs your answer: are you still here?".into(),
            main: Main::Listening(shown::Main::KeepListening),
            hears: true,
            asks_when_away: true,
            is_set_up: true,
            ..Shown::default()
        }),
        calls: None,
    });
    assert_eq!(model.note(), "");
}

#[test]
fn the_note_says_what_keeps_it_from_listening() {
    let settings = super::fixtures::settings(true);
    let engine = FixtureListening::new(None);
    let says = |status| {
        let mut model = ListeningModel::default();
        model.follow(settings.clone());
        engine.set_status(Some(status));
        model.look(engine.now());
        (model.on(), model.note())
    };
    for (status, on, note) in [
        (Status::Off, false, ""),
        (Status::Starting, true, ""),
        (Status::Listening, true, ""),
        (Status::Paused { until: None }, false, ""),
        (Status::Away(Away::Locked), true, "Away: PC locked."),
        (
            Status::Away(Away::Call),
            true,
            "Paused: Discord is using the microphone.",
        ),
        (
            Status::Problem(Problem::NotHearing(Silence::Muted)),
            true,
            "Hearing nothing: your microphone is muted.",
        ),
        (
            Status::Problem(Problem::NotHearing(Silence::NoMicrophone)),
            true,
            "Not listening: no microphone works.",
        ),
        (
            Status::Problem(Problem::NotSaved),
            true,
            "Listening, but new text can't be saved right now.",
        ),
    ] {
        assert_eq!(says(status), (on, note.to_string()), "{status:?}");
    }
}

/// Said on the page and in the setup's last step.
#[test]
fn text_that_does_not_come_is_explained() {
    for (scene, words) in [
        ("no-model", "There is no speech model yet"),
        ("waits", "waits for your next dictation"),
    ] {
        let (_, page) = page(scene);
        assert!(page.model().note().contains(words), "{scene}");
        assert!(page.model().speech_note().contains(words), "{scene}");
    }
}

#[test]
fn looking_again_redraws_only_for_news() {
    let (engine, page) = page("on");
    let drawn = Arc::new(AtomicBool::new(false));
    let seen = drawn.clone();
    page.on_change(move || seen.store(true, Ordering::SeqCst));
    page.look();
    assert!(!drawn.load(Ordering::SeqCst));
    engine.set_status(Some(Status::Away(Away::Locked)));
    page.look();
    assert!(drawn.load(Ordering::SeqCst));
}

// ---- the setup ----

#[test]
fn the_switch_opens_the_setup_first() {
    let (engine, page) = page("new");
    page.turn(true);
    page.wait_idle();
    let model = page.model();
    assert_eq!(model.step(), Some(Step::What));
    assert!(!model.on());
    assert_eq!(count(&engine, "turn on"), 0);
}

#[test]
fn it_does_not_go_on_before_everyone_agrees() {
    let (engine, page) = page("new");
    page.open_setup();
    page.wait_idle();
    page.next_step();
    page.next_step();
    page.next_step();
    assert_eq!(page.model().step(), Some(Step::OtherPeople));
    page.finish_setup();
    page.wait_idle();
    assert!(!engine.calls().iter().any(|c| c.starts_with("finish")));
    page.agree(true);
    page.next_step();
    assert_eq!(page.model().step(), Some(Step::Kept));
    // Taken back: it stops there again.
    page.step_back();
    page.agree(false);
    page.next_step();
    assert_eq!(page.model().step(), Some(Step::OtherPeople));
}

#[test]
fn left_halfway_it_stores_nothing_and_forgets() {
    for step in Step::ALL {
        let (engine, page) = page("new");
        let before = engine.stored();
        set_up_to(&page, step);
        page.setup_saves_audio(false);
        page.setup_keeps(Some(30));
        page.leave_setup();
        page.wait_idle();
        assert_eq!(page.model().setup, None);
        assert_eq!(engine.stored(), before, "{step:?}");
        assert!(!page.model().on());
        let calls = engine.calls();
        assert!(
            !calls
                .iter()
                .any(|c| c.starts_with("set ") || c.starts_with("finish")),
            "{calls:?}"
        );
        let tests = usize::from(step == Step::RoomTest);
        assert_eq!(count(&engine, "room test"), tests);
        assert_eq!(count(&engine, "room test ends"), tests);
        // Opened again it starts from the beginning.
        page.open_setup();
        page.wait_idle();
        let setup = page.model().setup.unwrap();
        assert_eq!(setup.step, Step::What);
        assert!(!setup.everyone_agrees && setup.saves_audio);
        assert_eq!(setup.keep_days, None);
    }
}

#[test]
fn the_room_test_shows_what_was_heard_and_then_forgets_it() {
    let (engine, page) = page("new");
    engine.set_room(RoomState::Listening, 0.4);
    set_up_to(&page, Step::RoomTest);
    assert!((page.look_at_room() - 0.4).abs() < f32::EPSILON);
    let setup = page.model().setup.unwrap();
    assert_eq!(setup.room_text(), "Listening. Say a sentence.");
    engine.set_room(RoomState::Heard(HEARD.into()), 0.0);
    page.look_at_room();
    assert_eq!(page.model().setup.unwrap().heard(), HEARD);
    // Try again: the old words go at once.
    page.start_room_test();
    assert_eq!(page.model().setup.unwrap().heard(), "");
    page.wait_idle();
    assert_eq!(count(&engine, "room test"), 2);
    assert_eq!(count(&engine, "room test ends"), 1);
    // Back closes the microphone.
    page.step_back();
    assert_eq!(count(&engine, "room test ends"), 2);
    assert!((page.look_at_room()).abs() < f32::EPSILON);
    // So does the page.
    page.next_step();
    page.wait_idle();
    page.close();
    assert_eq!(count(&engine, "room test ends"), 3);
    assert_eq!(page.model().setup, None);
    // What was heard is in no call.
    assert!(!engine.calls().iter().any(|c| c.contains("kettle")));
}

/// Left before the microphone opened: it never does.
#[test]
fn a_step_left_at_once_opens_no_microphone() {
    let (engine, page) = page("new");
    page.open_setup();
    page.wait_idle();
    page.agree(true);
    page.next_step();
    page.next_step();
    // Something slow is in the way, so the room test waits its turn.
    engine.hold_delete(true);
    page.delete_everything(|| ());
    page.next_step();
    page.step_back();
    engine.hold_delete(false);
    page.wait_idle();
    assert_eq!(count(&engine, "room test"), 0);
}

#[test]
fn every_room_state_says_something() {
    let (engine, page) = page("new");
    set_up_to(&page, Step::RoomTest);
    for name in [
        "opening",
        "listening",
        "hearing",
        "writing",
        "heard",
        "nothing",
        "muted",
        "no-microphone",
        "no-model",
        "no-text",
    ] {
        engine.set_room(room_named(name).unwrap(), 0.0);
        page.look_at_room();
        let setup = page.model().setup.unwrap();
        let said = [
            setup.heard().to_string(),
            setup.room_text().to_string(),
            setup.room_problem(),
        ];
        let said: Vec<_> = said.iter().filter(|text| !text.is_empty()).collect();
        assert_eq!(said.len(), 1, "{name}: {said:?}");
    }
    assert_eq!(room_named("zebra"), None);
}

#[test]
fn a_room_test_that_cannot_start_says_why() {
    let (engine, page) = page("new");
    set_up_to(&page, Step::Kept);
    engine.fail_next("No microphone is connected.");
    page.next_step();
    page.wait_idle();
    let setup = page.model().setup.unwrap();
    assert_eq!(setup.room_problem(), "No microphone is connected.");
}

#[test]
fn the_last_button_saves_the_choices_and_listens() {
    let (engine, page) = page("new");
    set_up_to(&page, Step::Kept);
    page.setup_saves_audio(false);
    page.setup_keeps(Some(30));
    page.next_step();
    page.wait_idle();
    page.finish_setup();
    // Once: a second press does nothing.
    page.finish_setup();
    page.wait_idle();
    assert_eq!(
        count(&engine, "finish setup agreed=true audio=off keep=30 days"),
        1,
        "{:?}",
        engine.calls()
    );
    let model = page.model();
    assert_eq!(model.setup, None);
    assert!(model.on() && model.settings.set_up);
    assert_eq!(model.settings.keep_days, Some(30));
    assert_eq!(count(&engine, "room test ends"), 1);
    // Done once, it does not open again.
    page.open_setup();
    page.wait_idle();
    assert_eq!(page.model().setup, None);
}

#[test]
fn a_refused_finish_leaves_the_setup_open() {
    let (engine, page) = page("new");
    set_up_to(&page, Step::RoomTest);
    engine.fail_next("Listening can't be turned on in this version yet.");
    page.finish_setup();
    page.wait_idle();
    let model = page.model();
    let setup = model.setup.clone().unwrap();
    assert!(!setup.finishing && !model.on());
    assert_eq!(
        setup.error.as_deref(),
        Some("Listening can't be turned on in this version yet.")
    );
    assert!(!engine.stored().set_up);
}

#[test]
fn a_way_to_windows_that_fails_is_said_in_the_step() {
    let (engine, page) = page("new");
    set_up_to(&page, Step::Kept);
    page.open_drive_encryption();
    page.wait_idle();
    assert_eq!(count(&engine, "open drive encryption"), 1);
    assert_eq!(page.model().setup.unwrap().error, None);
    engine.fail_next("Windows Settings couldn't be opened.");
    page.open_drive_encryption();
    page.wait_idle();
    let setup = page.model().setup.unwrap();
    assert_eq!(
        setup.error.as_deref(),
        Some("Windows Settings couldn't be opened.")
    );
}

// ---- the delete ----

#[test]
fn delete_all_locks_the_page_until_it_is_over() {
    let (engine, page) = page("on");
    engine.hold_delete(true);
    let (done, over) = mpsc::channel();
    page.delete_everything(move || done.send(()).unwrap());
    assert!(page.model().deleting && !page.model().ready());
    page.set(Change::OpenSound(false));
    assert!(over.try_recv().is_err());
    engine.hold_delete(false);
    over.recv_timeout(Duration::from_secs(20)).unwrap();
    page.wait_idle();
    let model = page.model();
    assert!(model.ready() && !model.on());
    assert!(model.settings.open_sound, "the change came too early");
}

#[test]
fn a_delete_that_fails_says_so_and_unlocks_the_page() {
    let (engine, page) = page("on");
    engine.fail_next("Some of it could not be deleted.");
    page.delete_everything(|| ());
    page.wait_idle();
    let model = page.model();
    assert!(model.ready());
    assert_eq!(
        model.error.as_deref(),
        Some("Some of it could not be deleted.")
    );
}

// ---- small things ----

#[test]
fn the_words_of_keys_and_rows() {
    assert_eq!(key_cap("Ctrl+Alt+L"), "Ctrl Alt L");
    assert_eq!(key_cap("Backquote"), "~");
    assert_eq!(key_cap(""), "");
    for days in [None, Some(30)] {
        assert_eq!(keep_days(keep_row(days)), days);
    }
    for (row, choice) in [
        (0, DeleteFromTimelineToo::Ask),
        (1, DeleteFromTimelineToo::Never),
        (2, DeleteFromTimelineToo::Always),
    ] {
        assert_eq!((history_row(choice), history_choice(row)), (row, choice));
    }
    let engine = FixtureListening::new(None);
    engine.set_scene("on");
    engine.set_key("");
    let page = ListeningController::new(Arc::new(engine));
    page.start();
    page.wait_idle();
    assert_eq!(
        page.model().switch_text(),
        "You can give it a key on the Hotkeys page."
    );
}

// ---- calls ----

/// "Ask to record calls" is off until somebody turns it on, and needs no
/// setup of listening: nothing else turns on with it.
#[test]
fn calls_are_asked_about_without_the_setup() {
    let (engine, page) = page("new");
    let model = page.model();
    assert!(model.has_calls());
    assert!(!model.settings.asks_about_calls && !model.settings.set_up);
    page.set(Change::AsksAboutCalls(true));
    page.wait_idle();
    let model = page.model();
    assert!(model.settings.asks_about_calls && engine.stored().asks_about_calls);
    assert!(!model.on() && !model.settings.set_up);
    assert_eq!(model.step(), None, "no setup opened");
    assert_eq!(model.calls_note(), "");
}

/// A Scribe that can't record calls has nothing about them.
#[test]
fn without_recording_there_is_no_card_about_calls() {
    let mut model = ListeningModel::default();
    model.follow(super::fixtures::settings(true));
    model.look(Now::default());
    assert!(!model.has_calls());
}

#[test]
fn why_calls_cannot_be_asked_about_is_said_with_another_go() {
    let (engine, page) = page("calls-cannot");
    assert_eq!(
        page.model().calls_note(),
        "Scribe can't ask about calls: Windows' microphone list is missing. \
         Without that list Scribe can't tell when a call starts. Try again. \
         If that doesn't help, restart your PC."
    );
    page.try_calls_again();
    page.wait_idle();
    assert_eq!(count(&engine, "try calls again"), 1);
    assert_eq!(page.model().calls_note(), "");
    // Turned off, nothing is wrong any more.
    engine.set_scene("calls-cannot");
    page.refresh();
    page.set(Change::AsksAboutCalls(false));
    page.wait_idle();
    page.look();
    assert_eq!(page.model().calls_note(), "");
}

/// An engine that panics is a refusal like any other.
#[test]
fn a_panic_in_the_engine_is_contained() {
    struct Broken(FixtureListening);
    impl ListeningEngine for Broken {
        fn settings(&self) -> Result<super::engine::ListeningSettings, CommandError> {
            self.0.settings()
        }
        fn save(&self, _: &Change) -> Result<super::engine::ListeningSettings, CommandError> {
            panic!("a device's name")
        }
        fn microphones(&self) -> Result<Vec<super::engine::Mic>, CommandError> {
            self.0.microphones()
        }
        fn speech(&self) -> Speech {
            self.0.speech()
        }
        fn now(&self) -> Now {
            self.0.now()
        }
        fn turn(&self, on: bool) -> Result<Turned, CommandError> {
            self.0.turn(on)
        }
        fn room_test(&self) -> Result<Box<dyn super::engine::Ear>, CommandError> {
            self.0.room_test()
        }
        fn finish_setup(&self, setup: super::engine::Setup) -> Result<(), CommandError> {
            self.0.finish_setup(setup)
        }
        fn try_calls_again(&self) {
            self.0.try_calls_again();
        }
        fn delete_everything(&self) -> Result<(), CommandError> {
            self.0.delete_everything()
        }
        fn open_drive_encryption(&self) -> Result<(), CommandError> {
            self.0.open_drive_encryption()
        }
    }
    let page = ListeningController::new(Arc::new(Broken(FixtureListening::new(None))));
    page.start();
    page.wait_idle();
    page.set(Change::OpenSound(false));
    page.wait_idle();
    let model = page.model();
    assert!(model.ready() && model.settings.open_sound);
    assert!(!model.error.unwrap().contains("device"));
}

#[test]
fn every_scene_is_known() {
    let engine = FixtureListening::new(None);
    for scene in SCENES {
        assert!(engine.set_scene(scene), "{scene}");
    }
    assert!(!engine.set_scene("zebra"));
}
