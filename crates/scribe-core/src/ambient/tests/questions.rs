//! The guest check and the call question in a whole engine, with the key as
//! Windows reports it and the database and audio on the disk. The cases one by
//! one, with a clock of their own, are in `scribe-ambient`'s
//! `tests/questions.rs`.

use scribe_ambient::{About, Answer, QuestionId};

use super::*;

const GUEST: Option<Status> = Some(Status::Away(Away::Guest));
const CALL: Option<Status> = Some(Status::Away(Away::Call));
const PAUSED: Option<Status> = Some(Status::Paused { until: None });

impl Bench {
    /// Set up, with its key.
    pub fn with_the_key() -> Self {
        let bench = Self::new();
        bench.give_the_key();
        bench.listen();
        bench
    }

    /// Scribe takes it only when listening is set up.
    pub fn give_the_key(&self) {
        self.test.host.listen_all_day();
        let hotkeys = HotkeySettings {
            toggle_listening: Some("Ctrl+Alt+L".into()),
            ..HotkeySettings::default()
        };
        self.change_settings(|settings| {
            settings.listening_set_up = true;
            settings.hotkeys = hotkeys.clone();
        });
        crate::hotkeys::setup(self.core(), &hotkeys, false).unwrap();
    }

    pub fn press_the_key(&self) {
        let key: HotKey = "Ctrl+Alt+L".parse().unwrap();
        for state in [HotKeyState::Pressed, HotKeyState::Released] {
            let id = key.id();
            crate::hotkeys::handle_shortcut(self.core(), &key, GlobalHotKeyEvent { id, state });
        }
    }

    pub fn opens(&self) {
        let patience = Instant::now() + Duration::from_secs(30);
        while !self.room.is_open() {
            let (status, question) = (self.listening().status(), self.listening().question());
            assert!(
                Instant::now() < patience,
                "never open: {status:?}, {question:?}"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Scribe is closed and started again.
    pub fn restarted(self) -> Self {
        self.core().shutdown();
        assert!(!self.room.is_open());
        let Self { test, room } = self;
        let TestCore { core, dir, .. } = test;
        drop(core);
        let test = TestCore::with_note_sync_in(dir, NoteSyncWorker::spawn);
        let bench = Self { test, room };
        bench.give_the_key();
        bench.listen();
        bench
    }

    pub fn listening(&self) -> &Listening {
        self.core().listening()
    }

    #[track_caller]
    pub fn asked(&self) -> QuestionId {
        until("it asks", || self.listening().question().is_some());
        self.listening().question().unwrap().id
    }

    pub fn answer(&self, answer: Answer) {
        self.listening().answer(self.asked(), answer);
    }

    /// Somebody talks, and it is written down.
    #[track_caller]
    pub fn talk(&self) {
        let before = self.room.transcribed.load(Ordering::SeqCst);
        self.room.sounds(true, 1.0);
        self.room.sounds(false, 1.5);
        until("the text of the talk", || {
            self.room.sounds(false, 0.05);
            self.room.transcribed.load(Ordering::SeqCst) > before
                && self.timeline().phrases.iter().all(|one| one.text.is_some())
        });
    }

    /// What is heard in every phrase, in the order of the day.
    pub fn heard(&self) -> Vec<String> {
        let mut phrases = self.timeline().phrases;
        assert!(phrases.is_sorted_by_key(|one| one.started_at));
        phrases
            .iter_mut()
            .filter_map(|one| one.text.take())
            .collect()
    }

    /// Every file listening has: its database, that one's -wal, the audio.
    pub fn files(&self) -> Vec<(PathBuf, Vec<u8>)> {
        fn look(folder: &Path, files: &mut Vec<(PathBuf, Vec<u8>)>) {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    look(&path, files);
                } else if let Ok(bytes) = fs::read(&path) {
                    // One that was just erased can't be read any more.
                    files.push((path, bytes));
                }
            }
        }
        let mut files = Vec::new();
        look(&self.folder(), &mut files);
        files
    }

    fn audio(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut files = self.files();
        files.retain(|(path, _)| !path.to_string_lossy().contains("sqlite3"));
        files.sort();
        files
    }

    fn is_on_disk(&self, bytes: &[u8]) -> bool {
        let mut files = self.files().into_iter();
        files.any(|(_, file)| file.windows(bytes.len()).any(|part| part == bytes))
    }
}

#[test]
fn after_someone_is_here_nothing_is_heard_until_everyone_said_yes() {
    let mut bench = Bench::with_the_key();
    bench.press_the_key();
    bench.opens();
    bench.talk();
    let from = Instant::now();
    bench.listening().someone_is_here();
    until("the microphone is closed", || !bench.room.is_open());
    measured("closed for a guest", from.elapsed());
    let (audio, opened) = (bench.audio(), bench.room.opened());
    let still_waits = |bench: &Bench, when: &str| {
        a_moment();
        assert_eq!(bench.listening().status(), GUEST, "{when}");
        let question = bench.listening().question().expect("it asks");
        assert_eq!(question.about, About::Guest);
        assert_eq!(bench.room.opened(), opened, "{when}: it was open");
        assert_eq!(bench.audio(), audio, "{when}");
    };
    still_waits(&bench, "after the press");
    for (out, back) in OUT_AND_BACK {
        bench.room.tell(out);
        a_moment();
        bench.room.tell(back);
        still_waits(&bench, &format!("{back:?}"));
    }
    bench.press_the_key();
    still_waits(&bench, "after the key");
    bench = bench.restarted();
    still_waits(&bench, "after a restart");
    bench.press_the_key();
    still_waits(&bench, "after a restart and the key");

    // Put away, also over a restart, until the key brings it back.
    bench.answer(Answer::StayPaused);
    until("it is put away", || bench.listening().question().is_none());
    bench = bench.restarted();
    a_moment();
    assert_eq!(bench.listening().question(), None);
    assert_eq!(bench.listening().status(), GUEST);
    bench.press_the_key();
    bench.asked();
    still_waits(&bench, "after the key brought it back");

    bench.answer(Answer::EveryoneSaidYes);
    bench.opens();
    bench.talk();
    assert_eq!(bench.heard(), [words(0), words(1)]);
    bench.core().shutdown();
}

/// The app has the microphone for a while before that is told, so that one
/// phrase of the call has its text already.
#[test]
fn a_call_nobody_agreed_to_leaves_nothing_on_the_disk() {
    for how in ["pause for this call", "no answer", "Scribe is closed"] {
        let mut bench = Bench::with_the_key();
        bench.press_the_key();
        bench.opens();
        bench.talk();
        let before = bench.audio();
        let call = Instant::now();
        bench.talk();
        assert!(bench.is_on_disk(words(1).as_bytes()));
        let mut during = bench.audio();
        during.retain(|file| !before.contains(file));
        let [(_, during)] = &during[..] else {
            panic!("{how}: one more phrase, not {}", during.len());
        };
        // A piece from its middle, which no other sound has.
        let during = during[during.len() / 2..][..64].to_vec();
        assert!(bench.is_on_disk(&during));

        bench.room.app_opened("Talk", call.elapsed());
        assert!(!bench.room.is_open(), "closed when this was told");
        assert_eq!(bench.listening().status(), CALL);
        assert_eq!(bench.heard(), [words(0)], "{how}: it is not shown");
        let asked = bench.asked();
        match how {
            "pause for this call" => bench.listening().answer(asked, Answer::PauseForThisCall),
            "no answer" => bench.room.app_closes("Talk"),
            _ => bench = bench.restarted(),
        }
        until("nothing is left of it", || bench.audio() == before);
        bench.room.app_closes("Talk");
        bench.opens();
        assert_eq!(bench.listening().question(), None);
        assert!(bench.is_on_disk(words(0).as_bytes()));
        assert!(!bench.is_on_disk(words(1).as_bytes()), "{how}: the text");
        assert!(!bench.is_on_disk(&during), "{how}: the audio");
        assert_eq!(bench.heard(), [words(0)]);
        bench.core().shutdown();
        assert!(!bench.is_on_disk(words(1).as_bytes()), "{how}: the text");
        assert!(lock(&bench.room.telling).is_none(), "nobody is told now");
    }
}

#[test]
fn a_yes_keeps_what_was_held_once_and_in_order() {
    let bench = Bench::with_the_key();
    bench.press_the_key();
    bench.opens();
    bench.talk();
    let call = Instant::now();
    bench.talk();
    bench.room.app_opened("Talk", call.elapsed());
    let question = {
        bench.asked();
        bench.listening().question().unwrap()
    };
    let app = "The Talk app".to_string();
    assert_eq!(question.about, About::Call { app });
    let ago = Time(Utc::now().timestamp_micros()).since(question.since);
    assert!(ago >= Duration::from_secs(5), "since the app opened it");
    assert_eq!(bench.heard(), [words(0)]);
    bench.answer(Answer::KeepListening);
    bench.opens();
    bench.talk();
    let heard = bench.heard();
    assert_eq!(heard.len(), 3, "{heard:?}");
    assert_eq!(heard[0], words(0));
    assert!(heard[1] != heard[0] && heard[2] != heard[1]);
    assert_eq!(bench.audio().len(), 3);
    // The end of the call changes nothing.
    let opened = bench.room.opened();
    bench.room.app_closes("Talk");
    // One that sends nothing for three seconds would be opened again.
    bench.room.sounds(false, 4.0);
    assert_eq!((bench.heard(), bench.room.opened()), (heard, opened));
    bench.core().shutdown();
}

#[test]
fn paused_by_the_user_stays_paused_through_a_call() {
    let bench = Bench::with_the_key();
    bench.press_the_key();
    bench.opens();
    bench.press_the_key();
    until("it is paused", || bench.listening().status() == PAUSED);
    let opened = bench.room.opened();
    bench.room.app_opens("Talk");
    thread::sleep(Duration::from_secs(4));
    assert_eq!(bench.listening().question(), None);
    bench.room.app_closes("Talk");
    thread::sleep(Duration::from_secs(4));
    assert_eq!(bench.listening().status(), PAUSED);
    assert_eq!(bench.room.opened(), opened);
    bench.core().shutdown();
}

/// Before anything is heard, at a start of Scribe and at the key.
#[test]
fn an_app_that_had_the_microphone_first_is_asked_about_first() {
    let bench = Bench::with_the_key();
    bench.room.app_opens("nameless");
    bench.press_the_key();
    until("it waits for the call", || {
        bench.listening().status() == CALL
    });
    let first = bench.asked();
    let bench = bench.restarted();
    assert_eq!(bench.listening().status(), CALL);
    assert_eq!(bench.room.opened(), 0);
    let asked = bench.asked();
    let app = "nameless".to_string();
    let question = bench.listening().question().unwrap();
    assert_eq!(question.about, About::Call { app });
    bench.listening().answer(asked, Answer::KeepListening);
    bench.opens();
    // An answer to a question of long ago is none.
    bench.listening().answer(first, Answer::PauseForThisCall);
    bench.core().shutdown();
}

#[test]
fn a_dictation_works_while_a_question_waits_and_answers_none() {
    let bench = Bench::with_the_key();
    let dictates = |status: Option<Status>, text: &str| {
        until("the state is there", || {
            bench.listening().status() == status
        });
        let (question, opened) = (bench.listening().question(), bench.room.opened());
        bench.dictate(Intent::Toggle, text, |_| {
            assert_eq!(bench.listening().status(), status);
        });
        assert_eq!(bench.last_text(), text);
        a_moment();
        assert_eq!(bench.listening().status(), status, "{text}");
        assert_eq!(bench.listening().question(), question, "{text}");
        assert_eq!(bench.room.opened(), opened, "{text}");
    };
    dictates(Some(Status::Off), "Off.");
    bench.press_the_key();
    bench.opens();
    bench.room.app_opens("Talk");
    bench.asked();
    dictates(CALL, "During a call.");
    bench.answer(Answer::PauseForThisCall);
    until("it is answered", || bench.listening().question().is_none());
    dictates(CALL, "After a no.");
    bench.listening().someone_is_here();
    bench.asked();
    dictates(GUEST, "With a guest.");
    bench.answer(Answer::StayPaused);
    until("it is put away", || bench.listening().question().is_none());
    dictates(GUEST, "With a guest who stays.");
    bench.press_the_key();
    bench.answer(Answer::EveryoneSaidYes);
    until("the call is left", || bench.listening().status() == CALL);
    bench.press_the_key();
    dictates(PAUSED, "Paused.");
    bench.core().shutdown();
}

/// A Scribe that can't learn who has the microphone does not listen at all.
#[test]
fn without_a_word_on_the_microphone_it_does_not_listen() {
    struct Silent {
        says_it_once: bool,
    }

    impl Microphones for Silent {
        fn users(&self) -> Result<Vec<MicrophoneUser>, String> {
            match self.says_it_once {
                true => Ok(Vec::new()),
                false => Err("no list".into()),
            }
        }

        fn watch(&self, _: TellUsers) -> Result<Box<dyn Send>, String> {
            Err("no list".into())
        }

        fn friendly_name(&self, _: &str) -> Option<String> {
            None
        }
    }

    for says_it_once in [false, true] {
        let bench = Bench::new();
        bench.change_settings(|settings| settings.listening_set_up = true);
        let mut devices = bench.room.devices();
        devices.microphones = Arc::new(Silent { says_it_once });
        let core = bench.core();
        core.listening().start_with(core, devices);
        until("it gave up", || !core.backend().reports().listened_to());
        core.listening().toggle();
        a_moment();
        assert_eq!(bench.room.opened(), 0);
        assert!(core.listening().status().is_none());
        assert!(lock(&bench.room.watching).is_none());
        core.shutdown();
    }
}

/// With the real watcher, and a list in the registry like the one Windows
/// writes: an app opens the microphone, and listening closes its own.
#[cfg(windows)]
#[test]
fn an_app_in_windows_list_closes_the_microphone_until_it_is_gone() {
    use crate::platform::TestList;

    let list = TestList::new();
    let bench = Bench::new();
    bench.give_the_key();
    let mut devices = bench.room.devices();
    devices.microphones = Arc::new(list.microphones(&[r"C:\Scribe\scribe.exe"]));
    let listening = bench.listening();
    listening.start_with(bench.core(), devices);
    until("the engine is open", || listening.status().is_some());
    bench.press_the_key();
    bench.opens();

    // Scribe itself, which opened it just now.
    list.write("C:#Scribe#Scribe.exe", TestList::now(), 0);
    a_moment();
    assert!(bench.room.is_open() && bench.room.opened() == 1);

    let app = TestList::this_program();
    let (start, from) = (TestList::now(), Instant::now());
    list.write(&app, start, 0);
    until("the microphone is closed", || !bench.room.is_open());
    measured("closed for a call", from.elapsed());
    bench.asked();
    list.write(&app, start, TestList::now());
    bench.opens();
    assert_eq!(listening.question(), None);
    bench.core().shutdown();
}
