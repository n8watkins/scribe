//! Whether anybody is still there, in a whole engine: what the PC says, the
//! setting, the background text, a dictation and a restart. What takes
//! minutes, and every case one by one, is in `scribe-ambient`'s
//! `tests/still_there.rs`, with a clock of its own.

use scribe_ambient::{store::StretchKind, About, Answer};

use super::*;

const GONE: Option<Status> = Some(Status::Away(Away::NobodyAnswered));

impl Room {
    /// Nobody touches the PC from now on, and nobody had for so long.
    fn is_left(&self, before: Duration) {
        *lock(&self.left) = Some((Instant::now(), before));
    }

    fn is_used(&self) {
        *lock(&self.left) = None;
    }

    fn looks(&self) -> usize {
        self.asked_for_input.load(Ordering::SeqCst)
    }

    /// Everybody is away from the PC when its screen goes off.
    fn goes_dark(&self) {
        self.is_left(Duration::from_secs(60));
        self.tell(PcEvent::ScreenOff);
    }
}

impl Bench {
    fn is_on(&self) {
        self.press_the_key();
        self.opens();
        // Later than the key, which was a sign of the user.
        thread::sleep(Duration::from_millis(300));
    }

    #[track_caller]
    fn is_answered(&self) {
        until("it is answered", || self.listening().question().is_none());
        self.opens();
        self.room.is_used();
        self.room.tell(PcEvent::ScreenOn);
    }

    fn asks_when_away(&self, asks: bool) {
        let patch = serde_json::json!({ "listeningAsksWhenAway": asks });
        crate::settings_store::patch_settings_now(self.core(), patch.as_object().unwrap()).unwrap();
    }
}

#[test]
fn a_dark_screen_asks_and_only_the_two_words_answer() {
    let bench = Bench::with_the_key();
    bench.is_on();
    let opened = bench.room.opened();
    bench.room.goes_dark();
    let asked = bench.asked();
    let about = bench.listening().question().unwrap().about;
    assert_eq!(about, About::StillThere { by_voice: true });
    assert!(bench.room.is_open());

    // Scribe's own voice, as it will be: nothing is left of it.
    let engine = bench.listening().engine().unwrap();
    assert!(engine.prompt_begins(asked));
    *lock(&bench.room.says) = Some("Keep listening".into());
    bench.room.sounds(true, 1.0);
    bench.room.sounds(false, 2.5);
    engine.prompt_ends();
    drop(engine);
    // A microphone never stops sending sound.
    bench.room.sounds(false, 0.5);
    assert_eq!(bench.room.transcribed.load(Ordering::SeqCst), 0);
    assert!(bench.heard().is_empty());
    *lock(&bench.room.says) = None;

    bench.talk();
    assert_eq!(bench.asked(), asked, "talk is no answer");
    *lock(&bench.room.says) = Some("Keep listening.".into());
    bench.talk();
    bench.is_answered();
    assert_eq!(bench.heard(), [words(0), "Keep listening.".into()]);
    assert_eq!(bench.room.opened(), opened, "it was open all along");
    let stretches = bench.timeline().stretches;
    assert!(stretches
        .iter()
        .all(|one| one.kind != StretchKind::Unconfirmed));
    bench.core().shutdown();
}

#[test]
fn a_button_and_a_dictation_answer_too() {
    let bench = Bench::with_the_key();
    bench.is_on();
    bench.room.goes_dark();
    bench.answer(Answer::StillHere);
    bench.is_answered();

    thread::sleep(Duration::from_millis(300));
    bench.room.goes_dark();
    bench.asked();
    let text = "Turn left at the light.";
    bench.dictate(Intent::Toggle, text, |_| {
        assert_eq!(bench.listening().question(), None);
        assert!(bench.room.is_open());
    });
    assert_eq!(bench.last_text(), text);
    bench.is_answered();
    bench.core().shutdown();
}

#[test]
fn staying_needs_no_question_and_ends_at_the_lock() {
    let bench = Bench::with_the_key();
    bench.is_on();
    bench.listening().stay(Some(Stay::TwoHours));
    a_moment();
    bench.room.goes_dark();
    thread::sleep(Duration::from_secs(1));
    assert_eq!(bench.listening().question(), None);
    bench.room.tell(PcEvent::Locked);
    let locked = Some(Status::Away(Away::Locked));
    until("it is locked", || bench.listening().status() == locked);
    bench.room.tell(PcEvent::Unlocked);
    bench.opens();
    thread::sleep(Duration::from_millis(300));
    bench.room.goes_dark();
    bench.asked();
    bench.core().shutdown();
}

/// Windows may start Scribe again at night, with listening on.
#[test]
fn a_start_with_nobody_there_waits_for_a_touch() {
    let bench = Bench::with_the_key();
    bench.is_on();
    let still_waits = |bench: &Bench, opened: usize| {
        until("nobody is there", || bench.listening().status() == GONE);
        a_moment();
        assert_eq!(bench.listening().status(), GONE);
        assert_eq!(bench.listening().question(), None);
        assert_eq!(bench.room.opened(), opened);
    };
    let opened = bench.room.opened();
    bench.room.is_left(Duration::from_secs(3 * 3600));
    let bench = bench.restarted();
    still_waits(&bench, opened);
    bench.room.is_used();
    bench.opens();
    bench.core().shutdown();

    // The same after sleep, when the screen was off before it. Here a
    // dictation is the touch.
    let bench = Bench::with_the_key();
    bench.is_on();
    let opened = bench.room.opened();
    bench.room.goes_dark();
    bench.room.tell(PcEvent::Sleeps);
    bench.room.tell(PcEvent::Woke);
    still_waits(&bench, opened);
    bench.dictate(Intent::Toggle, "Good morning.", |_| {});
    assert_eq!(bench.last_text(), "Good morning.");
    bench.opens();
    bench.core().shutdown();
}

#[test]
fn off_paused_or_kept_to_the_lock_it_never_looks_at_the_last_input() {
    let bench = Bench::with_the_key();
    let looks_never = |when: &str| {
        a_moment();
        let before = bench.room.looks();
        bench.room.goes_dark();
        thread::sleep(Duration::from_millis(1_500));
        assert_eq!(bench.listening().question(), None, "{when}");
        assert_eq!(bench.room.looks(), before, "{when}");
        bench.room.is_used();
        bench.room.tell(PcEvent::ScreenOn);
    };
    looks_never("off");
    assert_eq!(bench.room.looks(), 0);
    bench.is_on();
    bench.press_the_key();
    looks_never("paused");

    bench.is_on();
    bench.room.goes_dark();
    bench.asked();
    bench.asks_when_away(false);
    bench.is_answered();
    looks_never("kept to the lock");

    let bench = bench.restarted();
    bench.opens();
    let before = bench.room.looks();
    bench.room.goes_dark();
    a_moment();
    assert_eq!(bench.room.looks(), before, "after a restart");
    bench.asks_when_away(true);
    a_moment();
    bench.room.goes_dark();
    bench.asked();
    bench.core().shutdown();
}
