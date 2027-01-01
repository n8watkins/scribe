//! What the shell is told to show, from a whole engine. Which words and which
//! mark belong to which state is tested in `shown.rs`.

use chrono::Local;
use scribe_ambient::store::Reason;

use super::*;
use crate::{
    ambient::shown::{Asking, Main, Mark, Shown},
    events::CoreEvent,
};

impl Bench {
    /// All that was told so far.
    fn told(&self) -> Vec<Option<Shown>> {
        let events = self.test.host.events();
        let listening = events.into_iter().filter_map(|event| match event {
            CoreEvent::Listening(shown) => Some(shown),
            _ => None,
        });
        listening.collect()
    }

    pub(super) fn shows(&self, mark: Mark, words: &str) -> Shown {
        let last = || self.told().pop().flatten().unwrap_or_default();
        let patience = Instant::now() + Duration::from_secs(30);
        loop {
            let shown = last();
            if shown.mark == mark && shown.text.starts_with(words) {
                return shown;
            }
            assert!(
                Instant::now() < patience,
                "never {mark:?} {words:?}, but {:?}",
                self.told()
            );
            thread::sleep(Duration::from_millis(5));
        }
    }
}

/// A quiet room makes a sound too, and without any the microphone counts as
/// broken.
struct Quiet {
    over: Arc<AtomicBool>,
    room: Option<thread::JoinHandle<()>>,
}

impl Quiet {
    fn in_the_room(bench: &Bench) -> Self {
        let over = Arc::new(AtomicBool::new(false));
        let (room, end) = (Arc::clone(&bench.room), Arc::clone(&over));
        let room = thread::spawn(move || {
            while !end.load(Ordering::SeqCst) {
                room.sounds(false, 0.05);
            }
        });
        Self {
            over,
            room: Some(room),
        }
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        self.over.store(true, Ordering::SeqCst);
        let _ = self.room.take().expect("one room").join();
    }
}

const MINUTE: Duration = Duration::from_secs(60);

#[test]
fn the_shell_is_told_of_every_change_and_of_nothing_else() {
    let bench = Bench::new();
    let _quiet = Quiet::in_the_room(&bench);
    let listening = bench.core().listening();
    assert_eq!(bench.told(), [], "before the setup");
    bench.listen();
    assert_eq!(
        bench.shows(Mark::None, "Listening is off").main,
        Main::TurnOn
    );
    listening.click(Main::TurnOn);
    let shown = bench.shows(Mark::Listening, "Listening since");
    assert!(shown.hears && shown.main == Main::Pause);

    // The engine looks around several times a second. Nobody is woken.
    let told = bench.told().len();
    thread::sleep(Duration::from_millis(2_500));
    assert_eq!(bench.told().len(), told, "{:?}", bench.told());

    listening.pause_for(15 * MINUTE);
    let shown = bench.shows(Mark::Paused, "Paused: you paused it until");
    assert!(!shown.hears && shown.main == Main::Resume);
    // The key was faster: it stays paused.
    listening.click(Main::Pause);
    listening.click(Main::Resume);
    bench.shows(Mark::Listening, "Listening since");
    listening.click(Main::Pause);
    bench.shows(Mark::Paused, "Paused: you paused it at");

    bench.core().shutdown();
    assert_eq!(bench.told().last(), Some(&None), "it is closed");
}

#[test]
fn a_call_is_named_from_the_first_moment_to_the_answer_and_after_it() {
    let bench = Bench::new();
    let _quiet = Quiet::in_the_room(&bench);
    bench.listen();
    let listening = bench.core().listening();
    listening.click(Main::TurnOn);
    bench.shows(Mark::Listening, "Listening since");
    bench.room.app_opens("Discord");
    let asks = "Needs your answer: The Discord app is using the microphone";
    let shown = bench.shows(Mark::Answer, asks);
    assert_eq!(shown.main, Main::Answer);
    // A click brings the question to the front, and answers nothing.
    listening.click(Main::Answer);
    let question = listening.question().unwrap();
    listening.answer(question.id, Answer::PauseForThisCall);
    let shown = bench.shows(Mark::Paused, "Paused: The Discord app is using the");
    assert_eq!(shown.main, Main::Resume);
    // Asked again, not listened to.
    listening.click(Main::Resume);
    bench.shows(Mark::Answer, asks);
    assert!(!bench.room.is_open());
    bench.room.app_closes("Discord");
    bench.shows(Mark::Listening, "Listening since");
    bench.core().shutdown();
}

#[test]
fn a_guest_and_a_locked_pc_are_told_apart() {
    let bench = Bench::new();
    let _quiet = Quiet::in_the_room(&bench);
    bench.listen();
    let listening = bench.core().listening();
    listening.click(Main::TurnOn);
    bench.shows(Mark::Listening, "Listening since");
    bench.room.locked.store(true, Ordering::SeqCst);
    bench.room.tell(PcEvent::Locked);
    bench.shows(Mark::Away, "Away: PC locked since");
    bench.room.locked.store(false, Ordering::SeqCst);
    bench.room.tell(PcEvent::Unlocked);
    bench.shows(Mark::Listening, "Listening since");
    listening.someone_is_here();
    bench.shows(Mark::Answer, "Needs your answer: paused for a guest");
    let question = listening.question().unwrap();
    listening.answer(question.id, Answer::StayPaused);
    until("it is put away", || listening.question().is_none());
    // Still the question mark: only an answer ends it.
    let shown = bench.shows(Mark::Answer, "Needs your answer: paused for a guest");
    assert_eq!(shown.main, Main::Answer);
    listening.click(Main::Answer);
    until("it is asked again", || listening.question().is_some());
    assert!(!bench.room.is_open());
    bench.core().shutdown();
}

/// It asks with the microphone open. A click says yes, and never pauses.
#[test]
fn whether_anybody_is_there_is_asked_and_a_click_answers_it() {
    let bench = Bench::new();
    let _quiet = Quiet::in_the_room(&bench);
    bench.listen();
    let listening = bench.core().listening();
    listening.click(Main::TurnOn);
    let shown = bench.shows(Mark::Listening, "Listening since");
    assert!(shown.asks_when_away);
    // Later than the click, which was a sign of the user.
    thread::sleep(Duration::from_millis(300));
    *lock(&bench.room.left) = Some((Instant::now(), MINUTE));
    bench.room.tell(PcEvent::ScreenOff);
    let asks = "Needs your answer: are you still here?";
    let shown = bench.shows(Mark::Answer, asks);
    assert!(shown.hears && shown.main == Main::KeepListening);
    listening.click(shown.main);
    bench.shows(Mark::Listening, "Listening since");
    assert!(bench.room.is_open());
    thread::sleep(Duration::from_millis(300));
    *lock(&bench.room.left) = Some((Instant::now(), MINUTE));
    bench.room.tell(PcEvent::ScreenOn);
    bench.room.tell(PcEvent::ScreenOff);
    bench.shows(Mark::Answer, asks);
    let patch = serde_json::json!({ "listeningAsksWhenAway": false });
    crate::settings_store::patch_settings_now(bench.core(), patch.as_object().unwrap()).unwrap();
    let shown = bench.shows(Mark::Listening, "Listening since");
    until("the menu hears of the setting", || {
        let last = bench.told().pop().flatten();
        last.is_some_and(|shown| !shown.asks_when_away)
    });
    assert!(shown.hears);
    bench.core().shutdown();
}

impl Bench {
    /// The question the shell is told to put on the screen, once it is another
    /// one than `last`.
    #[track_caller]
    fn asks_on_the_screen(&self, last: u64) -> Asking {
        let now = || self.told().pop().flatten()?.question;
        until("another question", || {
            now().is_some_and(|asked| asked.number != last)
        });
        now().unwrap()
    }

    #[track_caller]
    fn asks_nothing_on_the_screen(&self) {
        until("the question goes", || {
            let last = self.told().pop().flatten();
            last.is_some_and(|shown| shown.question.is_none())
        });
    }
}

/// The buttons on the screen, with a second question right behind the first.
#[test]
fn a_late_click_never_answers_the_next_question() {
    let bench = Bench::new();
    let _quiet = Quiet::in_the_room(&bench);
    bench.listen();
    let listening = bench.core().listening();
    listening.click(Main::TurnOn);
    bench.shows(Mark::Listening, "Listening since");
    bench.room.app_opens("Discord");
    bench.room.app_opens("Zoom");
    let first = bench.asks_on_the_screen(0);
    let title = "Call in The Discord app. Has everyone agreed to be recorded?";
    assert_eq!(first.question.title, title);
    listening.answer_asking(first.number, true, |_| {});
    let second = bench.asks_on_the_screen(first.number);
    let title = "Call in The Zoom app. Has everyone agreed to be recorded?";
    assert_eq!(second.question.title, title);
    // A double click, or one that was on its way.
    listening.answer_asking(first.number, true, |_| {});
    listening.answer_asking(first.number, false, |_| {});
    a_moment();
    assert_eq!(bench.asks_on_the_screen(0), second);
    assert!(!bench.room.is_open());

    listening.answer_asking(second.number, false, |_| {});
    bench.asks_nothing_on_the_screen();
    // The same question, asked again, is another one.
    bench.shows(Mark::Paused, "Paused: other apps are using");
    listening.click(Main::Resume);
    let third = bench.asks_on_the_screen(second.number);
    assert_eq!(third.question, second.question);
    listening.answer_asking(second.number, true, |_| {});
    a_moment();
    assert!(!bench.room.is_open());
    // Answered on the Timeline.
    let asked = listening.question().unwrap();
    listening.answer(asked.id, Answer::KeepListening);
    bench.asks_nothing_on_the_screen();
    bench.shows(Mark::Listening, "Listening since");
    bench.core().shutdown();
}

#[test]
fn stay_paused_puts_the_guest_check_away_and_the_key_brings_it_back() {
    let bench = Bench::with_the_key();
    let _quiet = Quiet::in_the_room(&bench);
    let listening = bench.core().listening();
    listening.click(Main::TurnOn);
    bench.shows(Mark::Listening, "Listening since");
    listening.someone_is_here();
    let first = bench.asks_on_the_screen(0);
    assert_eq!(first.question.no, "Stay paused");
    // Pressed while it is there, the key changes nothing.
    bench.press_the_key();
    a_moment();
    assert_eq!(bench.asks_on_the_screen(0), first);
    listening.answer_asking(first.number, false, |_| {});
    bench.asks_nothing_on_the_screen();
    let waits = "Needs your answer: paused for a guest";
    assert_eq!(bench.shows(Mark::Answer, waits).main, Main::Answer);
    bench.press_the_key();
    let second = bench.asks_on_the_screen(first.number);
    assert_eq!(second.question, first.question);
    listening.answer_asking(first.number, true, |_| {});
    a_moment();
    assert!(!bench.room.is_open(), "that one was put away");
    listening.answer_asking(second.number, true, |_| {});
    bench.asks_nothing_on_the_screen();
    bench.shows(Mark::Listening, "Listening since");
    bench.core().shutdown();
}

#[test]
fn are_you_still_here_goes_with_a_touch_and_can_be_paused_after_it() {
    let bench = Bench::new();
    let _quiet = Quiet::in_the_room(&bench);
    bench.listen();
    let listening = bench.core().listening();
    listening.click(Main::TurnOn);
    let mut last = 0;
    let mut asks = || {
        bench.shows(Mark::Listening, "Listening since");
        // Later than the click or the touch.
        thread::sleep(Duration::from_millis(300));
        *lock(&bench.room.left) = Some((Instant::now(), MINUTE));
        bench.room.tell(PcEvent::ScreenOn);
        bench.room.tell(PcEvent::ScreenOff);
        let asked = bench.asks_on_the_screen(last);
        last = asked.number;
        asked
    };
    let touch = || *lock(&bench.room.left) = None;

    let asked = asks();
    let two_minutes = chrono::Duration::minutes(2);
    let since = listening.question().unwrap().since;
    let since = DateTime::from_timestamp_micros(since.0).unwrap();
    let until_then = (since + two_minutes).with_timezone(&Local);
    let words = &asked.question.words;
    let pauses = format!("Scribe pauses at {} if", until_then.format("%-I:%M %p"));
    assert!(words.contains(&pauses), "{words}");
    touch();
    bench.asks_nothing_on_the_screen();
    let just_over = || bench.told().pop().flatten().unwrap().just_over;
    assert_eq!(just_over(), Some(asked.number));
    // The mouse on its way to "Pause now" was that touch. The card stays as
    // long as the pointer is on it, and Scribe looks many times meanwhile.
    thread::sleep(Duration::from_millis(2500));
    assert_eq!(just_over(), Some(asked.number));
    listening.answer_asking(asked.number, false, |_| {});
    bench.shows(Mark::Paused, "Paused: you paused it at");
    assert_eq!(just_over(), None);
    // And once more is no way to turn it on.
    listening.answer_asking(asked.number, false, |_| {});
    a_moment();
    assert!(!bench.room.is_open());

    listening.click(Main::Resume);
    let asked = asks();
    listening.answer_asking(asked.number, true, |_| {});
    bench.asks_nothing_on_the_screen();
    bench.shows(Mark::Listening, "Listening since");
    assert_eq!(just_over(), None, "that was an answer");

    // Over by a touch, and then answered in the tray menu after all.
    let asked = asks();
    touch();
    bench.asks_nothing_on_the_screen();
    assert_eq!(just_over(), Some(asked.number));
    listening.click(Main::KeepListening);
    until("the card may go", || just_over().is_none());
    // Paused in the meantime with the key: a late "Pause now" is no way to
    // turn it on.
    let asked = asks();
    touch();
    bench.asks_nothing_on_the_screen();
    listening.toggle();
    listening.answer_asking(asked.number, false, |_| {});
    bench.shows(Mark::Paused, "Paused: you paused it at");
    a_moment();
    assert!(!bench.room.is_open());
    listening.click(Main::Resume);

    let asked = asks();
    listening.answer_asking(asked.number, false, |_| {});
    bench.shows(Mark::Paused, "Paused: you paused it at");
    bench.core().shutdown();
}

/// The setup taken back while it runs.
#[test]
fn nothing_is_shown_once_it_is_not_set_up() {
    let bench = Bench::new();
    let _quiet = Quiet::in_the_room(&bench);
    bench.listen();
    bench.core().listening().click(Main::TurnOn);
    bench.shows(Mark::Listening, "Listening since");
    let patch = serde_json::json!({ "listeningSetUp": false });
    crate::settings_store::patch_settings_now(bench.core(), patch.as_object().unwrap()).unwrap();
    until("it shows nothing", || {
        bench.told().last() == Some(&None) && !bench.room.is_open()
    });
    bench.core().shutdown();
}

/// The Timeline asks the engine itself, and doesn't wait for the beat on
/// which the shell is told.
#[test]
fn the_timeline_sees_at_once_what_the_shell_is_told() {
    let bench = Bench::new();
    let _quiet = Quiet::in_the_room(&bench);
    let listening = bench.core().listening();
    assert_eq!(listening.shown(), None, "before the setup");
    bench.listen();
    listening.click(Main::TurnOn);
    let told = bench.shows(Mark::Listening, "Listening since");
    assert_eq!(listening.shown(), Some(told));
    listening.engine().unwrap().toggle().unwrap();
    let shown = listening.shown().unwrap();
    assert_eq!(shown.mark, Mark::Paused);
    assert_eq!(bench.shows(Mark::Paused, "Paused: you paused it at"), shown);
    bench.core().shutdown();
    assert_eq!(listening.shown(), None);
}

#[test]
fn a_pause_keeps_its_time_while_scribe_is_closed() {
    let bench = Bench::with_the_key();
    let quiet = Quiet::in_the_room(&bench);
    bench.core().listening().click(Main::TurnOn);
    bench.shows(Mark::Listening, "Listening since");
    bench.core().listening().click(Main::Pause);
    bench.shows(Mark::Paused, "Paused: you paused it at");
    drop(quiet);
    bench.core().shutdown();
    // Made at a time nobody can take for the restart's.
    let made = Utc::now() - chrono::Duration::hours(3);
    let micros = made.timestamp_micros();
    let gap = format!("{} {micros} {micros}", Reason::Paused.as_str());
    let mut store = AmbientStore::open(bench.folder()).unwrap();
    store.remember("gap", Some(&gap)).unwrap();
    drop(store);
    let bench = bench.restarted();
    let clock = made.with_timezone(&Local).format("%-I:%M %p");
    let words = format!("Paused: you paused it at {clock}");
    let shown = bench.shows(Mark::Paused, &words);
    assert_eq!(bench.core().listening().shown(), Some(shown));
    bench.core().shutdown();
}
