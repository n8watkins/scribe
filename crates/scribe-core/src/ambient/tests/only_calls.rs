//! "Ask to record calls" in a whole engine, mostly with all-day listening off
//! or never set up: what there is then, what is asked, shown and stored, and
//! what is not. The cases one by one, with a clock of their own, are in
//! `scribe-ambient`'s `tests/recording.rs` and `tests/only_calls.rs`.

use scribe_ambient::store::{Call, CallEnd, Side};

use super::*;
use crate::{
    ambient::{
        copies::{copies, erase_copies},
        on_calls::{CallQuestion, NoticeKind, Recording},
        shown::Mark,
    },
    data_hygiene,
    events::CoreEvent,
};

const APP: &str = "talk";
/// Long enough for an app to be asked about at once.
const A_WHILE: Duration = Duration::from_secs(10);
const ONLY_THE_CALL: [Choice; 2] = [Choice::Record, Choice::NotThisCall];

fn no_calls() -> Calls {
    Calls::default()
}

impl Bench {
    /// Scribe runs in an app that can record calls, and nobody wants it yet.
    fn can_record() -> Self {
        let bench = Self::new();
        bench.test.host.record_calls();
        bench.starts();
        bench
    }

    /// The user turned the switch on, and never set up all-day listening.
    fn only_calls() -> Self {
        let bench = Self::can_record();
        bench.switch(true);
        bench.calls_are(CallsState::On);
        bench
    }

    fn starts(&self) {
        self.listening()
            .start_with(self.core(), self.room.devices());
    }

    fn change(&self, patch: serde_json::Value) {
        let patch = patch.as_object().unwrap();
        crate::settings_store::patch_settings_now(self.core(), patch).unwrap();
    }

    fn switch(&self, on: bool) {
        self.change(serde_json::json!({ "callsAsk": on }));
    }

    #[track_caller]
    fn calls_are(&self, state: CallsState) {
        until(&format!("{state:?}"), || {
            self.listening().calls_state() == state
        });
    }

    /// The same Scribe, started once more.
    fn again(self) -> Self {
        self.core().shutdown();
        let Self { test, room } = self;
        let TestCore { core, dir, .. } = test;
        drop(core);
        let test = TestCore::with_note_sync_in(dir, NoteSyncWorker::spawn);
        test.host.record_calls();
        let bench = Self { test, room };
        bench.starts();
        bench
    }

    /// An app takes the microphone, and Scribe asks about it.
    #[track_caller]
    fn rings(&self) -> CallQuestion {
        self.room.app_opened(APP, A_WHILE);
        until("a call is asked about", || {
            self.listening().calls().question.is_some()
        });
        self.listening().calls().question.unwrap()
    }

    /// It lets go of it for so long that the next time is another call.
    fn hangs_up(&self) {
        self.room.app_closes(APP);
        thread::sleep(Duration::from_millis(4_500));
    }

    #[track_caller]
    fn records(&self) -> Recording {
        let question = self.rings();
        self.listening()
            .answer_call(question.number, Choice::Record, |_| {});
        self.is_recorded()
    }

    #[track_caller]
    fn is_recorded(&self) -> Recording {
        until("both sides are recorded", || {
            self.room.is_open() && lock(&self.room.them).is_some()
        });
        self.listening().calls().recording.expect("it is recorded")
    }

    #[track_caller]
    fn nothing_is_open(&self) {
        until("both sides are closed", || {
            !self.room.is_open() && lock(&self.room.them).is_none()
        });
    }

    /// First the user says something, then the others.
    #[track_caller]
    fn they_talk(&self) {
        let before = self.room.transcribed.load(Ordering::SeqCst);
        for loud in [[true, false], [false; 2], [false, true], [false; 2]] {
            self.room.both_sound(loud, 1.2);
        }
        until("the text of both", || {
            self.room.sounds(false, 0.05);
            self.room.transcribed.load(Ordering::SeqCst) == before + 2
        });
    }

    fn stored_calls(&self) -> Vec<Call> {
        let today = chrono::Local::now().date_naive();
        self.listening().engine().unwrap().calls(today).unwrap()
    }

    fn lines(&self, call: &Call) -> Vec<(Side, String)> {
        let engine = self.listening().engine().unwrap();
        let whole = engine.whole_call(call.uuid).unwrap().unwrap();
        let lines = whole.phrases.into_iter();
        lines
            .filter_map(|line| Some((line.side, line.phrase.text?)))
            .collect()
    }

    /// The shell was told of calls, and never of all-day listening.
    fn told_only_of_calls(&self) -> Vec<Calls> {
        let events = self.test.host.events().into_iter();
        events
            .filter_map(|event| match event {
                CoreEvent::Calls(calls) => Some(calls),
                CoreEvent::Listening(shown) => panic!("listening is shown: {shown:?}"),
                _ => None,
            })
            .collect()
    }

    fn notified(&self) -> Vec<String> {
        let calls = self.test.host.calls().into_iter();
        calls
            .filter_map(|call| match call {
                HostCall::Notify { title, .. } => Some(title),
                _ => None,
            })
            .collect()
    }

    /// Listening is set up, and the user paused it. Calls are asked about.
    fn paused() -> Self {
        let bench = Self::new();
        bench.test.host.record_calls();
        bench.change_settings(|settings| settings.calls_ask = true);
        bench.give_the_key();
        bench.listen();
        bench.press_the_key();
        bench.opens();
        bench.press_the_key();
        until("it is paused", || bench.is_paused());
        bench
    }

    fn is_paused(&self) -> bool {
        self.listening().status() == Some(Status::Paused { until: None })
    }
}

fn choices(question: &CallQuestion) -> Vec<Choice> {
    question.answers.iter().map(|one| one.choice).collect()
}

/// As long as the engine needs to look around once or twice.
fn a_while() {
    thread::sleep(Duration::from_millis(2_500));
}

#[test]
fn a_call_is_recorded_without_listening_and_nothing_else_is() {
    let bench = Bench::only_calls();
    let (room, listening) = (&bench.room, bench.listening());
    // Somebody is away for long, and there is nobody to ask.
    *lock(&room.left) = Some((Instant::now(), Duration::from_secs(3_600)));
    bench.dictate(Intent::Toggle, "Before the call.", |_| {
        room.sounds(true, 0.5);
    });
    a_while();
    assert_eq!(room.opened(), 0, "it only reads the list");
    assert_eq!(bench.told_only_of_calls(), [], "there is nothing to show");

    let question = bench.rings();
    assert_eq!(choices(&question), ONLY_THE_CALL);
    until("the shell is told of it", || {
        let told = bench.told_only_of_calls();
        told.iter().any(|calls| calls.question.is_some())
    });
    assert_eq!(
        question.title,
        "Call in The talk app. Has everyone agreed to be recorded?"
    );
    assert_eq!(room.opened(), 0, "nobody said yes yet");
    // No such thing as listening is there to be shown or answered.
    assert!(listening.status().is_none() && listening.shown().is_none());
    assert!(listening.question().is_none());
    assert_eq!(listening.start_state(), StartState::NotSetUp);

    listening.answer_call(question.number, Choice::Record, |_| {});
    let recording = bench.is_recorded();
    assert!(recording.text.starts_with("Recording The talk app since "));
    assert_eq!(
        recording.saves,
        "Saving your microphone and The talk app's sound."
    );
    assert!(recording.notices.is_empty() && !recording.paused);
    bench.they_talk();
    listening.stop_recording(recording.id, |_| {});
    bench.nothing_is_open();
    until("it is shown", || listening.calls() == no_calls());

    // The app still has the microphone, and that is nobody's business now.
    room.sounds(true, 0.5);
    bench.dictate(Intent::Toggle, "After the call.", |_| {});
    a_while();
    assert_eq!(room.opened(), 1);
    assert_eq!(listening.calls(), no_calls(), "it is not asked about again");
    let [call] = &bench.stored_calls()[..] else {
        panic!("one call");
    };
    assert_eq!(
        (call.uuid, call.ended_by),
        (recording.id, Some(CallEnd::Stopped))
    );
    let lines = bench.lines(call);
    assert_eq!(lines, [(Side::Me, words(0)), (Side::Them, words(1))]);
    let timeline = bench.timeline();
    assert_eq!(timeline.phrases.len(), 2, "only what was said in the call");
    assert!(timeline.dictations.is_empty(), "{:?}", timeline.dictations);
    assert_eq!(room.asked_for_input.load(Ordering::SeqCst), 0, "away?");

    let told = bench.told_only_of_calls();
    assert!(told.iter().any(|calls| calls.recording.is_some()));
    assert_eq!(told.last(), Some(&no_calls()));
    assert_eq!(bench.notified(), [""; 0]);
    bench.core().shutdown();
}

#[test]
fn not_this_call_opens_and_stores_nothing() {
    let bench = Bench::only_calls();
    let listening = bench.listening();
    let first = bench.rings();
    // A number of no question, and the same answer twice.
    listening.answer_call(first.number + 1_000, Choice::Record, |_| {});
    listening.answer_call(first.number, Choice::NotThisCall, |_| {});
    listening.answer_call(first.number, Choice::Record, |_| {});
    until("it is answered", || listening.calls() == no_calls());
    a_while();
    assert_eq!(listening.calls(), no_calls());

    // The next call is asked about, and a late click is no answer to it.
    bench.hangs_up();
    let second = bench.rings();
    assert_ne!(first.number, second.number);
    listening.answer_call(first.number, Choice::Record, |_| {});
    a_while();
    assert!(listening.calls().question.is_some());
    // The app is done before anybody answers.
    bench.room.app_closes(APP);
    until("it is not asked any more", || {
        listening.calls() == no_calls()
    });
    assert_eq!(bench.room.opened(), 0);
    assert!(bench.stored_calls().is_empty() && bench.timeline().phrases.is_empty());
    bench.core().shutdown();
}

/// The yes to another app that takes the microphone lets the recording go on,
/// and what is asked says so.
#[test]
fn another_app_pauses_the_recording_until_it_is_answered() {
    let bench = Bench::only_calls();
    let listening = bench.listening();
    let recording = bench.records();
    bench.room.app_opened("other", A_WHILE);
    until("it is asked", || listening.calls().question.is_some());
    bench.nothing_is_open();
    let calls = listening.calls();
    let question = calls.question.unwrap();
    assert_eq!(choices(&question), [Choice::GoOn, Choice::NotThisCall]);
    assert_eq!(question.app, "The other app");
    let paused = calls.recording.unwrap();
    assert!(paused.paused && paused.id == recording.id, "{paused:?}");
    listening.answer_call(question.number, Choice::GoOn, |_| {});
    assert_eq!(bench.is_recorded().id, recording.id);
    bench.core().shutdown();
}

#[test]
fn a_lock_and_a_guest_end_the_recording() {
    let bench = Bench::only_calls();
    let listening = bench.listening();
    bench.records();
    bench.they_talk();
    bench.room.tell(PcEvent::Locked);
    bench.nothing_is_open();
    bench.room.tell(PcEvent::Unlocked);
    until("that yes was for before", || {
        listening.calls().question.is_some()
    });
    let question = listening.calls().question.unwrap();
    // As long as the engine thinks that the PC is locked, a yes is refused.
    until("it is recorded once more", || {
        listening.answer_call(question.number, Choice::Record, |_| {});
        listening.calls().recording.is_some()
    });
    bench.is_recorded();
    bench.they_talk();

    listening.someone_is_here();
    bench.nothing_is_open();
    a_while();
    // Without listening there is nothing that waits for the guest.
    assert_eq!(listening.calls(), no_calls());
    assert!(listening.question().is_none() && listening.status().is_none());
    let ends: Vec<_> = bench
        .stored_calls()
        .iter()
        .map(|one| one.ended_by)
        .collect();
    assert_eq!(ends, [Some(CallEnd::Locked), Some(CallEnd::Stopped)]);
    bench.core().shutdown();
}

/// Turned off again, the engine only keeps what is stored: nobody is watched,
/// also after a restart. When everything is deleted, it is not even opened.
#[test]
fn turned_off_again_it_watches_nobody_and_what_was_recorded_stays() {
    let bench = Bench::only_calls();
    bench.records();
    bench.they_talk();
    bench.switch(false);
    bench.nothing_is_open();
    bench.calls_are(CallsState::Off);
    let only_reads = |bench: &Bench| {
        until("the engine is there", || {
            bench.listening().engine().is_some()
        });
        assert!(lock(&bench.room.watching).is_none(), "the PC");
        assert!(lock(&bench.room.telling).is_none(), "the list");
        let looked = bench.room.looked.load(Ordering::SeqCst);
        bench.room.app_closes(APP);
        bench.room.app_opened(APP, A_WHILE);
        a_while();
        assert_eq!(bench.room.looked.load(Ordering::SeqCst), looked);
        assert_eq!(bench.listening().calls(), no_calls());
        assert_eq!(bench.listening().start_state(), StartState::NotSetUp);
        let [call] = &bench.stored_calls()[..] else {
            panic!("one call");
        };
        assert_eq!(bench.lines(call).len(), 2);
    };
    only_reads(&bench);
    let bench = bench.again();
    only_reads(&bench);
    assert_eq!(bench.room.opened(), 1);

    // On again, it asks about the call that goes on.
    bench.switch(true);
    until("it asks", || bench.listening().calls().question.is_some());
    bench.switch(false);
    bench.calls_are(CallsState::Off);
    bench.listening().delete_everything(bench.core()).unwrap();
    assert!(!bench.folder().exists());
    assert!(lock(&bench.listening().0).open.is_none());

    // A folder is left when the switch was on with nothing recorded.
    bench.switch(true);
    bench.calls_are(CallsState::On);
    bench.switch(false);
    let bench = bench.again();
    until("it ended", || {
        !bench.core().backend().reports().listened_to()
    });
    assert!(bench.listening().engine().is_none());
    assert_eq!(bench.listening().calls_state(), CallsState::Off);
    assert_eq!(copies(bench.core(), &["any".into()]).unwrap(), []);
    bench.core().shutdown();
    assert_eq!(bench.notified(), [""; 0]);
}

/// "Delete all" while the switch is on, and a call is recorded.
#[test]
fn delete_all_ends_the_call_and_deletes_it_and_goes_on_asking() {
    let bench = Bench::only_calls();
    bench.records();
    bench.they_talk();
    bench.listening().delete_everything(bench.core()).unwrap();
    bench.nothing_is_open();
    until("the call that goes on is asked about", || {
        bench.listening().calls().question.is_some()
    });
    assert!(bench.stored_calls().is_empty());
    assert!(bench.timeline().phrases.is_empty());
    bench.core().shutdown();
}

/// The key always means stop while a call is recorded, and opens nothing.
#[test]
fn the_key_ends_a_call_and_listening_stays_paused() {
    let bench = Bench::paused();
    let listening = bench.listening();
    let question = bench.rings();
    assert_eq!(choices(&question), ONLY_THE_CALL);
    // Paused, listening doesn't wait for anything: its mark says what it did.
    assert!(listening.question().is_none() && bench.is_paused());
    assert!(listening
        .shown()
        .is_some_and(|shown| shown.mark == Mark::Paused));
    listening.answer_call(question.number, Choice::Record, |_| {});
    bench.is_recorded();
    bench.they_talk();
    bench.press_the_key();
    bench.nothing_is_open();
    a_while();
    assert!(bench.is_paused() && listening.calls() == no_calls());
    assert_eq!(bench.stored_calls()[0].ended_by, Some(CallEnd::Stopped));

    // Once more, and it is what it always was: listening on, and a question.
    bench.press_the_key();
    until("it asks about the call", || listening.question().is_some());
    let question = listening.calls().question.unwrap();
    assert_eq!(
        choices(&question),
        [Choice::Record, Choice::GoOn, Choice::NotThisCall]
    );
    assert!(!bench.room.is_open());
    bench.core().shutdown();
}

/// With listening on, a question about a call is asked in one place, on the
/// call's card, and answered there once.
#[test]
fn with_listening_on_a_call_is_asked_about_once() {
    let bench = Bench::paused();
    let listening = bench.listening();
    bench.press_the_key();
    bench.opens();
    bench.room.app_opened(APP, A_WHILE);
    until("it asks", || listening.question().is_some());
    let number = |calls: Calls| calls.question.map(|one| one.number);
    let card = number(listening.calls()).expect("the card");
    let shown = listening.shown().unwrap();
    assert!(shown.question.is_none(), "{shown:?}");
    listening.answer_call(card, Choice::GoOn, |_| {});
    bench.opens();
    assert!(lock(&bench.room.them).is_none());
    assert_eq!(listening.calls(), no_calls());

    // The switch goes off in the middle of a recording: the call is over, and
    // listening asks with its two old answers.
    bench.hangs_up();
    bench.records();
    bench.switch(false);
    until("it ends", || listening.calls().recording.is_none());
    assert!(lock(&bench.room.them).is_none());
    // And listening itself is as it was.
    assert!(listening.status().is_some());
    assert_eq!(listening.calls_state(), CallsState::Off);
    bench.core().shutdown();
}

/// "Turn on" in the tray while a call is recorded in a pause: the call goes
/// on, and the room is heard after it.
#[test]
fn listening_turned_on_waits_for_the_end_of_the_call() {
    let bench = Bench::paused();
    let listening = bench.listening();
    let recording = bench.records();
    listening.click(Main::Resume);
    until("it is on", || !bench.is_paused());
    // Once more: it is on, and waits for the call.
    listening.click(Main::Resume);
    a_while();
    assert_eq!(bench.is_recorded().id, recording.id);
    listening.stop_recording(recording.id, |_| {});
    bench.nothing_is_open();
    bench.room.app_closes(APP);
    bench.opens();
    assert!(lock(&bench.room.them).is_none());
    bench.core().shutdown();
}

/// The setup is finished while only calls are asked about.
#[test]
fn the_setup_turns_listening_on_beside_the_calls() {
    let bench = Bench::only_calls();
    let engine = Arc::as_ptr(&bench.listening().engine().unwrap());
    let setup = Setup {
        everyone_agrees: true,
        saves_audio: true,
        keep_days: None,
    };
    bench.listening().finish_setup(bench.core(), setup).unwrap();
    bench.opens();
    assert_eq!(bench.listening().start_state(), StartState::Open);
    assert_eq!(bench.listening().calls_state(), CallsState::On);
    assert_eq!(Arc::as_ptr(&bench.listening().engine().unwrap()), engine);
    bench.core().shutdown();
}

/// The Keep settings and History's own deletes count for a recorded call.
#[test]
fn what_is_kept_and_a_delete_in_history_count_for_calls_too() {
    let bench = Bench::only_calls();
    let recording = bench.records();
    bench.they_talk();
    bench.dictate(Intent::Toggle, "The gate code is on the fridge.", |_| {
        bench.room.sounds(true, 1.0);
    });
    until("the copy is there", || {
        bench.room.sounds(false, 0.05);
        bench.timeline().dictations.len() == 1
    });
    bench.listening().stop_recording(recording.id, |_| {});
    bench.nothing_is_open();
    bench.switch(false);
    until("the engine is back", || {
        bench.listening().calls_state() == CallsState::Off && bench.listening().engine().is_some()
    });

    let id = [bench.timeline().dictations[0].history_id.clone()];
    assert_eq!(copies(bench.core(), &id).unwrap().len(), 1);
    data_hygiene::delete_transcripts(bench.core(), &id).unwrap();
    assert_eq!(erase_copies(bench.core(), &id).unwrap(), 1);
    assert!(bench.timeline().dictations.is_empty());

    let sounds = || {
        let files = bench.files().into_iter();
        files
            .filter(|(path, _)| path.extension().is_some_and(|end| end == "opus"))
            .count()
    };
    assert!(sounds() > 0);
    bench.change(serde_json::json!({ "listeningSavesAudio": false }));
    until("the sound is gone", || sounds() == 0);
    let call = &bench.stored_calls()[0];
    assert!(bench.lines(call).len() >= 2, "the text stays");
    bench.core().shutdown();
}

/// Scribe ends without closing anything, in the middle of a call.
#[test]
fn after_a_crash_the_call_is_over_and_there() {
    let bench = Bench::only_calls();
    let recording = bench.records();
    bench.they_talk();
    let (folder, crashed) = (bench.folder(), bench.test.dir.path().join("crashed"));
    copy(&folder, &crashed);
    bench.core().shutdown();
    fs::remove_dir_all(&folder).unwrap();
    fs::rename(&crashed, &folder).unwrap();

    let opened = bench.room.opened();
    let bench = bench.again();
    until("the call that goes on is asked about", || {
        bench.listening().calls().question.is_some()
    });
    assert!(bench.listening().calls().recording.is_none());
    assert_eq!(bench.room.opened(), opened, "not without a new yes");
    let [call] = &bench.stored_calls()[..] else {
        panic!("one call");
    };
    assert_eq!(
        (call.uuid, call.ended_by),
        (recording.id, Some(CallEnd::Crashed))
    );
    assert_eq!(bench.lines(call).len(), 2);
    bench.core().shutdown();
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let to = to.join(entry.file_name());
        match entry.path().is_dir() {
            true => copy(&entry.path(), &to),
            false => drop(fs::copy(entry.path(), to).unwrap()),
        }
    }
}

/// Words about a thing the user never turned on would only confuse.
#[test]
fn when_it_cannot_start_it_says_so_of_calls() {
    struct NoList(Arc<AtomicBool>, RoomMicrophones);

    impl Microphones for NoList {
        fn users(&self) -> Result<Vec<MicrophoneUser>, String> {
            match self.0.load(Ordering::SeqCst) {
                true => Err("no list".into()),
                false => self.1.users(),
            }
        }

        fn watch(&self, tell: TellUsers) -> Result<Box<dyn Send>, String> {
            self.1.watch(tell)
        }

        fn friendly_name(&self, _: &str) -> Option<String> {
            None
        }
    }

    let bench = Bench::new();
    bench.test.host.record_calls();
    let missing = Arc::new(AtomicBool::new(true));
    let mut devices = bench.room.devices();
    let list = RoomMicrophones(Arc::clone(&bench.room));
    devices.microphones = Arc::new(NoList(Arc::clone(&missing), list));
    let listening = bench.listening();
    listening.start_with(bench.core(), devices);
    bench.switch(true);
    bench.calls_are(CallsState::CannotStart(CannotStart::MicrophoneList));
    assert_eq!(listening.start_state(), StartState::NotSetUp);
    until("it is said", || !bench.notified().is_empty());
    assert_eq!(bench.notified(), ["Scribe can't ask about calls"]);
    let error = copies(bench.core(), &["any".into()]).unwrap_err();
    assert_eq!(error.code, "listening_not_open");

    missing.store(false, Ordering::SeqCst);
    listening.try_again(bench.core());
    bench.calls_are(CallsState::On);
    bench.records();
    bench.core().shutdown();
}

/// Without a microphone the other side is recorded, and that is shown with
/// the call, not as a notification about listening.
#[test]
fn a_side_that_is_missing_is_shown_with_the_call() {
    let bench = Bench::only_calls();
    let listening = bench.listening();
    bench.room.unplugged.store(true, Ordering::SeqCst);
    let question = bench.rings();
    listening.answer_call(question.number, Choice::Record, |_| {});
    let notices = || {
        let recording = listening.calls().recording;
        recording.map(|one| one.notices).unwrap_or_default()
    };
    // Until the other side is open nothing is said of it.
    until("it is shown", || {
        bench.room.sounds(false, 0.05);
        let notices = notices();
        let words = notices.first().map(|notice| notice.words.clone());
        words.is_some_and(|words| words.ends_with("Their side is still being recorded."))
    });
    let [notice] = &notices()[..] else {
        panic!("one notice");
    };
    assert_eq!(notice.kind, NoticeKind::MeNotHeard);
    assert!(notice.words.starts_with("No microphone has worked since "));
    assert_eq!(bench.notified(), [""; 0]);
    bench.core().shutdown();
}
