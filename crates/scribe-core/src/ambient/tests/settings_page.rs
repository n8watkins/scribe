//! What the Listening page and its setup ask of a whole engine: every setting
//! of theirs, the end of the setup, the room test and "Delete all".

use crate::{
    ambient::shown::Mark,
    sounds::{self, Cue},
};

use super::*;

const NEW: Setup = Setup {
    everyone_agrees: true,
    saves_audio: true,
    keep_days: None,
};

impl Bench {
    /// Scribe runs, and nobody went through the setup yet.
    fn before_the_setup() -> Self {
        let bench = Self::new();
        bench
            .listening()
            .start_with(bench.core(), bench.room.devices());
        bench
    }

    fn set(&self, patch: serde_json::Value) {
        let patch = patch.as_object().unwrap();
        crate::settings_store::patch_settings_now(self.core(), patch).unwrap();
    }

    fn settings(&self) -> AppSettings {
        let db = self.core().backend().db().unwrap();
        db.get_settings().unwrap()
    }

    fn turns_on(&self) {
        self.listening().turn(true);
        self.opens();
    }

    /// Every file of the test's Scribe that has these words, or sound.
    fn files_with(&self, words: &str) -> Vec<PathBuf> {
        fn look(folder: &Path, words: &str, found: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    look(&path, words, found);
                    continue;
                }
                let is_sound = path.extension().is_some_and(|end| end == "opus");
                let bytes = fs::read(&path).unwrap_or_default();
                let has = bytes
                    .windows(words.len())
                    .any(|part| part == words.as_bytes());
                if is_sound || has {
                    found.push(path);
                }
            }
        }
        let mut found = Vec::new();
        look(self.test.dir.path(), words, &mut found);
        found
    }

    #[track_caller]
    fn ends(&self, test: &RoomTest) -> RoomState {
        until("the room test ends", || {
            self.room.is_heard(false);
            !matches!(
                test.state(),
                RoomState::Opening | RoomState::Listening | RoomState::Hearing | RoomState::Writing
            )
        });
        test.state()
    }
}

// ---- The setup ----

#[test]
fn only_a_finished_setup_with_a_yes_turns_it_on() {
    let bench = Bench::before_the_setup();
    let no = Setup {
        everyone_agrees: false,
        ..NEW
    };
    let error = bench
        .listening()
        .finish_setup(bench.core(), no)
        .unwrap_err();
    assert_eq!(error.code, "listening_not_agreed");
    // Neither the switch nor the key is a way around it.
    bench.listening().turn(true);
    bench.listening().toggle();
    thread::sleep(Duration::from_millis(300));
    assert!(!bench.settings().listening_set_up);
    assert!(bench.listening().status().is_none());
    assert!(!bench.folder().exists());
    assert_eq!(bench.room.opened(), 0);

    let yes = Setup {
        saves_audio: false,
        keep_days: Some(30),
        ..NEW
    };
    bench.listening().finish_setup(bench.core(), yes).unwrap();
    bench.opens();
    let settings = bench.settings();
    assert!(settings.listening_set_up);
    assert!(!settings.listening_saves_audio);
    assert_eq!(settings.listening_keep_days, Some(30));
    until("it listens", || {
        bench.room.sounds(false, 0.05);
        bench.listening().status() == Some(Status::Listening)
    });
    bench.core().shutdown();
}

#[test]
fn a_setting_that_does_not_exist_is_not_saved_by_the_setup() {
    let bench = Bench::before_the_setup();
    let odd = Setup {
        keep_days: Some(3),
        ..NEW
    };
    assert!(bench.listening().finish_setup(bench.core(), odd).is_err());
    assert!(!bench.settings().listening_set_up);
    assert!(bench.listening().status().is_none());
    bench.core().shutdown();
}

// ---- The room test ----

#[test]
fn the_room_test_shows_what_was_said_and_keeps_nothing() {
    let bench = Bench::before_the_setup();
    *lock(&bench.room.says) = Some("A plum pudding for nine.".into());
    // The model was not loaded yet.
    bench.room.not_now.store(3, Ordering::SeqCst);
    let test = bench.listening().room_test().unwrap();
    until("it waits for a sentence", || {
        bench.room.sounds(false, 0.05);
        test.state() == RoomState::Listening
    });
    assert_eq!(bench.room.prepared.load(Ordering::SeqCst), 1);
    bench.room.sounds(true, 1.0);
    until("it hears somebody", || {
        bench.room.is_heard(true);
        test.state() == RoomState::Hearing
    });
    assert!(test.level() > 0.2, "{}", test.level());
    let heard = RoomState::Heard("A plum pudding for nine.".into());
    assert_eq!(bench.ends(&test), heard);
    assert!(!bench.room.is_open());
    assert_eq!(test.level(), 0.0);
    drop(test);

    assert_eq!(bench.files_with("plum pudding"), Vec::<PathBuf>::new());
    assert!(!bench.folder().exists());
    assert!(!bench.settings().listening_set_up);
    assert!(bench.listening().status().is_none());
    let db = bench.core().backend().db().unwrap();
    assert!(db.get_last_transcript().unwrap().is_none());
    drop(db);
    bench.core().shutdown();
}

#[test]
fn leaving_the_room_test_closes_the_microphone() {
    let bench = Bench::before_the_setup();
    let test = bench.listening().room_test().unwrap();
    bench.opens();
    bench.room.sounds(true, 0.5);
    drop(test);
    until("the microphone is closed", || !bench.room.is_open());
    thread::sleep(Duration::from_millis(300));
    assert_eq!(bench.room.transcribed.load(Ordering::SeqCst), 0);
    bench.core().shutdown();
}

#[test]
fn the_room_test_says_what_is_missing() {
    let bench = Bench::before_the_setup();
    let room = &bench.room;
    let run = || bench.ends(&bench.listening().room_test().unwrap());

    *lock(&room.no_model) = Some("Download one.".into());
    assert_eq!(run(), RoomState::NoModel("Download one.".into()));
    assert_eq!(room.opened(), 0, "there is nothing to say a sentence for");
    *lock(&room.no_model) = None;

    room.unplugged.store(true, Ordering::SeqCst);
    let no_microphone = RoomState::NoMicrophone("It is unplugged.".into());
    assert_eq!(run(), no_microphone);
    room.unplugged.store(false, Ordering::SeqCst);

    // Not a sound, and then there is one after all.
    let test = bench.listening().room_test().unwrap();
    until("it is muted", || test.state() == RoomState::Muted);
    until("it is not muted", || {
        room.sounds(false, 0.05);
        test.state() == RoomState::Listening
    });
    drop(test);
    until("the microphone is closed", || !room.is_open());

    // Before the shell started it, and after it closed.
    bench.core().shutdown();
    let error = bench.listening().room_test().err().unwrap();
    assert_eq!(error.code, "listening_not_ready");
}

/// The real one: its file is gone after a crash too, and the model is the one
/// dictation uses.
#[test]
fn the_real_room_test_leaves_no_file() {
    let bench = Bench::new();
    let file = room_test::file(bench.core().paths());
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, b"of a crash").unwrap();
    bench
        .listening()
        .start_with(bench.core(), bench.room.devices());
    assert!(!file.exists());
    let real = Devices::of_this_pc(bench.core());
    assert_eq!(real.room_text.blocker(), None);
    let models = crate::model_manager::models_dir(bench.core().host().as_ref());
    fs::remove_dir_all(models).unwrap();
    let blocker = real.room_text.blocker().unwrap();
    assert!(blocker.contains("speech model"), "{blocker}");
    bench.core().shutdown();
}

// ---- The settings ----

#[test]
fn the_switch_turns_it_on_and_off() {
    let bench = Bench::new();
    bench.listen();
    bench.turns_on();
    bench.listening().turn(false);
    until("it is off", || {
        bench.listening().status() == Some(Status::Off)
    });
    // The device goes a moment after the engine let go of it.
    until("the microphone is closed", || !bench.room.is_open());
    bench.core().shutdown();
}

#[test]
fn it_starts_with_scribe_if_it_should() {
    for starts in [true, false] {
        let bench = Bench::with_the_key();
        bench.set(serde_json::json!({ "listeningStartsWithScribe": starts }));
        bench.turns_on();
        let opened = bench.room.opened();
        let bench = bench.restarted();
        until("the engine is open", || {
            bench.listening().status().is_some()
        });
        if starts {
            bench.opens();
        } else {
            thread::sleep(Duration::from_millis(500));
            assert_eq!(bench.room.opened(), opened);
            assert_eq!(bench.listening().status(), Some(Status::Off));
        }
        bench.core().shutdown();
    }
}

#[test]
fn it_has_a_microphone_of_its_own_if_one_is_chosen() {
    let mut settings = AppSettings::default();
    assert_eq!(app::chosen_microphone(&settings), None);
    settings.selected_mic_id = Some("desk".into());
    assert_eq!(app::chosen_microphone(&settings), Some("desk"));
    settings.listening_mic_id = Some("room".into());
    assert_eq!(app::chosen_microphone(&settings), Some("room"));

    let bench = Bench::new();
    bench.listen();
    bench.turns_on();
    let changes = |patch, times| {
        let before = bench.room.opened();
        bench.set(patch);
        if times == 0 {
            thread::sleep(Duration::from_millis(500));
        } else {
            until("it opens the other one", || bench.room.opened() > before);
        }
        assert_eq!(bench.room.opened(), before + times);
        bench.opens();
    };
    changes(serde_json::json!({ "selectedMicId": "desk" }), 1);
    changes(serde_json::json!({ "listeningMicId": "room" }), 1);
    // Dictation's is another matter now, and Windows' default too.
    changes(serde_json::json!({ "selectedMicId": null }), 0);
    let before = bench.room.opened();
    bench.room.tell(PcEvent::NewDefaultMicrophone);
    thread::sleep(Duration::from_millis(500));
    assert_eq!(bench.room.opened(), before);
    changes(serde_json::json!({ "listeningMicId": null }), 1);
    bench.room.tell(PcEvent::NewDefaultMicrophone);
    until("it follows Windows", || bench.room.opened() == before + 2);
    bench.core().shutdown();
}

#[test]
fn the_room_hears_a_sound_when_the_microphone_opens() {
    let bench = Bench::new();
    let played = || {
        let played = sounds::tests::played_for(bench.core().backend());
        played.into_iter().filter(|(cue, _)| *cue == Cue::Room)
    };
    bench.listen();
    // Its own switch, whatever dictation does.
    bench.set(serde_json::json!({ "soundsEnabled": false }));
    for (sound, times) in [(true, 1), (false, 1), (true, 2)] {
        bench.set(serde_json::json!({ "listeningOpenSound": sound }));
        bench.turns_on();
        until("it listens", || {
            bench.room.sounds(false, 0.05);
            bench.listening().status() == Some(Status::Listening)
        });
        // It is told with the next look, a quarter of a second later.
        bench.room.sounds(false, 0.6);
        assert_eq!(played().count(), times);
        bench.listening().turn(false);
        until("it is off", || !bench.room.is_open());
    }
    bench.core().shutdown();
}

#[test]
fn what_is_kept_follows_the_settings_at_once() {
    use scribe_ambient::store::KeepFor::{Days, Forever};
    let mut settings = AppSettings::default();
    let mut keeps = |saves, days| {
        settings.listening_saves_audio = saves;
        settings.listening_keep_days = days;
        let keep = app::keep(&settings);
        (keep.text, keep.audio)
    };
    assert_eq!(keeps(true, None), (Forever, Forever));
    assert_eq!(keeps(true, Some(30)), (Days(30), Days(30)));
    assert_eq!(keeps(false, None), (Forever, Days(0)));
    assert_eq!(keeps(false, Some(30)), (Days(30), Days(0)));

    let bench = Bench::new();
    bench.listen();
    bench.turns_on();
    bench.talk();
    let sound = || {
        let timeline = bench.timeline();
        let phrases = timeline.phrases.iter();
        phrases.filter(|one| one.audio.is_some()).count()
    };
    assert_eq!(sound(), 1);
    bench.set(serde_json::json!({ "listeningSavesAudio": false }));
    until("the audio is gone", || sound() == 0);
    bench.talk();
    until("the new audio is gone", || sound() == 0);
    assert_eq!(bench.heard(), [words(0), words(1)]);
    bench.core().shutdown();
}

// ---- Delete all ----

#[test]
fn delete_all_leaves_nothing_but_history_and_the_settings() {
    let bench = Bench::new();
    bench.listen();
    bench.turns_on();
    bench.talk();
    bench.dictate(Intent::Toggle, "A lemon tree in a pot.", |_| {});
    until("the dictation is on it", || {
        bench.room.sounds(false, 0.05);
        !bench.timeline().dictations.is_empty()
    });
    bench.listening().someone_is_here();
    bench.asked();
    assert!(!bench.files_with(&words(0)).is_empty());

    bench.listening().delete_everything(bench.core()).unwrap();
    assert_eq!(bench.files_with(&words(0)), Vec::<PathBuf>::new());
    assert!(!deleted_folder(&bench.folder()).exists());
    assert_eq!(bench.last_text(), "A lemon tree in a pot.");
    assert!(bench.settings().listening_set_up);
    until("the engine is open again", || {
        bench.listening().status().is_some()
    });
    assert_eq!(bench.listening().status(), Some(Status::Off));
    assert!(bench.listening().question().is_none());
    assert!(!bench.room.is_open());
    // The tray and the mark on the screen follow it, and not the old engine.
    bench.shows(Mark::None, "Listening is off");
    let timeline = bench.timeline();
    assert!(timeline.phrases.is_empty() && timeline.dictations.is_empty());
    assert!(timeline.stretches.is_empty());

    // It works as on the first day, dictations too.
    bench.turns_on();
    bench.talk();
    assert_eq!(bench.heard(), [words(1)]);
    bench.dictate(Intent::Toggle, "A second one.", |_| {});
    until("the dictation is on it", || {
        bench.room.sounds(false, 0.05);
        bench.timeline().dictations.len() == 1
    });
    bench.core().shutdown();
}

/// Without an engine, and what a crash in the middle of it left.
#[test]
fn delete_all_works_without_an_engine() {
    let bench = Bench::before_the_setup();
    bench.listening().delete_everything(bench.core()).unwrap();
    assert!(!bench.folder().exists());

    let gone = deleted_folder(&bench.folder());
    fs::create_dir_all(&gone).unwrap();
    fs::write(gone.join("old.opus"), b"sound").unwrap();
    fs::create_dir_all(bench.folder()).unwrap();
    fs::write(bench.folder().join("new.opus"), b"sound").unwrap();
    bench.listening().delete_everything(bench.core()).unwrap();
    assert!(!gone.exists() && !bench.folder().exists());

    fs::create_dir_all(&gone).unwrap();
    fs::write(gone.join("old.opus"), b"sound").unwrap();
    bench.set(serde_json::json!({ "listeningSetUp": true }));
    until("the engine is open", || {
        bench.listening().status().is_some()
    });
    assert!(!gone.exists());
    bench.core().shutdown();
}

/// A setting that changes in the middle opens no second engine.
#[test]
fn nothing_opens_while_everything_is_deleted() {
    let bench = Bench::new();
    bench.listen();
    bench.turns_on();
    thread::scope(|scope| {
        let deleting = scope.spawn(|| bench.listening().delete_everything(bench.core()));
        until("it began", || lock(&bench.listening().0).deleting);
        bench.set(serde_json::json!({ "listeningOpenSound": false }));
        deleting.join().unwrap().unwrap();
    });
    until("the engine is open again", || {
        bench.listening().status().is_some()
    });
    assert_eq!(bench.listening().status(), Some(Status::Off));
    bench.core().shutdown();
    assert!(!bench.room.is_open());
}
