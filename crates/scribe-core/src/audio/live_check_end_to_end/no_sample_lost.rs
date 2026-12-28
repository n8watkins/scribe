//! What dictations hold of what was said, to the sample: they record in a
//! room where every sample is different ([`crate::test_room`]).
//!
//! Its time moves only when the test says so, and never past anyone who
//! still has to act on it: the numbers here are exact on any machine.

use std::{
    ops::Range,
    sync::{atomic::Ordering, Arc},
};

use super::*;
use crate::{
    audio::{act_on_stop_signal, stop_failed, StopLimits, StopSignal},
    mic_check::{Observation, LEARNED_AFTER},
    test_room::{wait_for, Microphone, Room, Sends, BUFFER},
};

const fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

const fn microphone(begins: u64, arrives: u64) -> Microphone {
    Microphone {
        opening: Duration::ZERO,
        begins: ms(begins),
        zeros: Duration::ZERO,
        arrives: ms(arrives),
    }
}

const ORDINARY: Microphone = microphone(20, 15);
/// Bluetooth, or a busy PC.
const SLOW: Microphone = microphone(200, 250);
const MICROPHONES: [Microphone; 3] = [microphone(0, 0), ORDINARY, SLOW];
/// A disk or a driver that does not answer for a while.
const SLOW_TO_OPEN: Microphone = Microphone {
    opening: ms(1_500),
    ..ORDINARY
};

/// Samples in this many ms.
const fn samples(ms: usize) -> usize {
    RATE as usize / 1_000 * ms
}

struct Scene {
    bench: Bench,
    room: Arc<Room>,
}

impl Scene {
    fn new(microphones: &[Microphone]) -> Self {
        let bench = Bench::new();
        voice_detector_answers(&bench, Ok(Duration::ZERO));
        let room = Arc::new(Room::new(microphones));
        let backend = bench.test.core.backend();
        {
            let db = backend.db().unwrap();
            let mut settings = db.get_settings().unwrap();
            // "Too short" is not what these are about.
            settings.min_recording_ms = 1;
            db.save_settings(&settings).unwrap();
        }
        let never = Duration::from_secs(3_600);
        let mut audio = backend.audio().unwrap();
        audio.test_room = Some(room.clone());
        // Those go by the real time.
        audio.no_audio = crate::mic_check::NoAudioLimits {
            stalled_after: never,
            never_started_after: never,
        };
        drop(audio);
        *backend.next_dictation().test_clock.lock().unwrap() = Some(room.clock.clone());
        Self { bench, room }
    }

    /// A microphone Scribe has learned answers at once, so it is watched for
    /// a mute switch.
    fn watched() -> Self {
        let scene = Self::new(&[ORDINARY]);
        scene.room.live_check.store(true, Ordering::SeqCst);
        let memory = scene.bench.test.core.backend().mic_memory();
        for _ in 0..LEARNED_AFTER {
            memory.learn(
                Room::DEVICE,
                Observation {
                    heard_sound: true,
                    prompt: true,
                    ..Observation::default()
                },
            );
        }
        assert!(memory.watches(Room::DEVICE));
        scene
    }

    /// The microphone sends this for `ms`, and the recording, while it runs,
    /// takes it all.
    fn sends(&self, sends: Sends, ms: u64) {
        /// Little enough at once that the recording's file keeps up.
        const STEP: u64 = 500;
        let late = ORDINARY.arrives + 3 * crate::test_room::TICK;
        let core = &self.bench.test.core;
        *self.room.sends.lock().unwrap() = sends;
        let mut left = ms;
        while left > 0 {
            let step = left.min(STEP);
            self.room.pass(step);
            left -= step;
            wait_for("the recording to take the audio", || {
                let audio = core.backend().audio().unwrap();
                let taken = audio.active.as_ref().is_none_or(|session| {
                    let until = session.heard.get().until;
                    until.is_some_and(|until| until + late >= self.room.clock.now())
                });
                taken && !core.dictation_worker().has_work()
            });
        }
    }

    /// Presses the key; the sample said at that moment.
    fn press(&self, intent: Intent) -> usize {
        self.bench.press(intent);
        self.room.now()
    }

    fn wait_status(&self, status: AppStatus) {
        wait_for(&format!("{status:?}"), || self.bench.status() == status);
    }

    /// "stop": the grace of a stop. "next": the dictation that waits.
    fn wait_watchers(&self, watchers: &[&str]) {
        wait_for(&format!("{watchers:?}"), || {
            self.room.clock.watchers() == watchers
        });
        // Until each has done what there is to do now.
        self.room.pass(0);
    }

    /// Starts the first dictation and says something for `ms`.
    fn start(&self, ms: u64) {
        self.press(Intent::Toggle);
        self.wait_status(AppStatus::Recording);
        self.room.pass(ms);
    }

    /// Stops the current dictation, which is then in its grace.
    fn stop(&self) -> usize {
        let at = self.press(Intent::Toggle);
        self.wait_watchers(&["stop"]);
        at
    }

    /// Starts the next dictation in the grace of the last one.
    fn start_in_the_grace(&self) -> usize {
        let at = self.press(Intent::Toggle);
        self.wait_watchers(&["next", "stop"]);
        at
    }

    /// One dictation said and stopped, which stays in Transcribing until the
    /// sender is used.
    fn first_in_transcribing(&self, start: Intent) -> (usize, std::sync::mpsc::Sender<()>) {
        let release = hold_the_first(&self.bench);
        self.press(start);
        self.wait_status(AppStatus::Recording);
        self.room.pass(500);
        let stopped = self.press(Intent::Stop);
        self.wait_watchers(&["stop"]);
        self.room.pass_until_closed(1);
        self.wait_status(AppStatus::Transcribing);
        (stopped, release)
    }

    fn wait_ended(&self, recordings: usize) {
        wait_for("the recordings to end", || {
            ended_ms(&self.bench).len() >= recordings
        });
    }

    fn wait_settled(&self) {
        wait_for("the worker to be done", || {
            matches!(
                self.bench.status(),
                AppStatus::Idle | AppStatus::Ready | AppStatus::Error
            ) && !self.bench.test.core.dictation_worker().has_work()
        });
    }

    /// Stops the last dictation, the `number`th, and says what each holds.
    fn finish(self, number: usize, what: &str) -> Vec<Range<usize>> {
        self.wait_status(AppStatus::Recording);
        self.room.pass(500);
        let last_word = self.stop();
        self.room.pass_until_closed(number);
        let recordings = self.recordings(number, what);
        let last = recordings.last().unwrap();
        assert!(
            last.end >= last_word + samples(400),
            "{what}: {last:?} ends too soon after the stop at {last_word}"
        );
        recordings
    }

    /// What each recording holds, as positions in the room. Each must be in
    /// one piece: nothing missing in it, nothing in it twice.
    fn recordings(self, number: usize, what: &str) -> Vec<Range<usize>> {
        self.wait_ended(number);
        self.wait_settled();
        self.bench.test.core.shutdown();
        self.room
            .recordings()
            .into_iter()
            .map(|parts| match &parts[..] {
                [whole] => whole.clone(),
                _ => panic!("{what}: a recording in pieces: {parts:?}"),
            })
            .collect()
    }
}

/// The first recording ends where the second begins: no sample is in
/// neither, and no more than a few buffers are in both.
fn assert_split(first: &Range<usize>, second: &Range<usize>, what: &str) {
    assert!(
        second.start <= first.end,
        "{what}: {} samples lost between {first:?} and {second:?}",
        second.start - first.end
    );
    let both = first.end - second.start;
    assert!(
        both <= samples(40),
        "{what}: {both} samples in both {first:?} and {second:?}"
    );
}

/// A press during the last word's grace: the first recording ends where the
/// second begins. Together they hold every sample from the first start to
/// the last stop, however late either microphone hears (the last pair: the
/// second one is quicker), and the first one waits no longer than for that.
#[test]
fn a_press_in_the_grace_splits_the_audio_with_none_lost_or_doubled() {
    let [quick, ordinary, slow] = MICROPHONES;
    for (first, second) in [
        (quick, quick),
        (ordinary, ordinary),
        (slow, slow),
        (slow, quick),
    ] {
        let what = format!("{first:?}, {second:?}");
        let mut scene = Scene::new(&[first, second]);
        scene.bench.mark();
        scene.start(600);
        scene.stop();
        scene.room.pass(100);
        let pressed = scene.start_in_the_grace();
        scene.room.pass_until_closed(1);
        let took = scene.room.closed_after(0, pressed);
        let needed = (second.begins + first.arrives).as_millis() as u64;
        assert!(took <= needed + 40, "{what}: {took} ms");
        scene.wait_status(AppStatus::Recording);
        // No stop cue after the second start cue, which would sound like
        // its end.
        assert_eq!(scene.bench.cue_names(), [Cue::Start, Cue::Start]);
        let recordings = scene.finish(2, &what);
        assert_split(&recordings[0], &recordings[1], &what);
    }
}

/// The second microphone takes long to open, or is a Bluetooth headset,
/// which sends zeros until it is ready: the first recording keeps the words
/// said meanwhile.
#[test]
fn a_microphone_that_is_not_ready_loses_nothing_between_two_dictations() {
    let zeros_first = Microphone {
        zeros: ms(370),
        ..ORDINARY
    };
    for second in [SLOW_TO_OPEN, zeros_first] {
        let what = format!("{second:?}");
        let scene = Scene::new(&[ORDINARY, second]);
        scene.start(400);
        scene.stop();
        scene.start_in_the_grace();
        scene.room.pass_until_closed(1);
        let recordings = scene.finish(2, &what);
        assert_split(&recordings[0], &recordings[1], &what);
    }
}

/// The second dictation is stopped while the first is still being
/// transcribed, becomes the current one in its own grace, and a third is
/// pressed then: the second and the third are split as any two are. On the
/// slow microphone the first sound of a short second one comes after the
/// third press, and must not pass for the third's.
#[test]
fn a_press_in_the_grace_of_a_dictation_that_waited_loses_nothing() {
    for microphone in MICROPHONES {
        for said in [50, 700] {
            let what = format!("{microphone:?}, {said} ms");
            let scene = Scene::new(&[microphone]);
            let (_, release) = scene.first_in_transcribing(Intent::Toggle);
            scene.press(Intent::Toggle);
            scene.wait_watchers(&["next"]);
            scene.room.pass(said);
            scene.press(Intent::Toggle);
            scene.room.pass(50);
            release.send(()).unwrap();
            scene.wait_watchers(&["stop"]);
            scene.start_in_the_grace();
            scene.room.pass_until_closed(2);
            let recordings = scene.finish(3, &what);
            assert_split(&recordings[1], &recordings[2], &what);
        }
    }
}

/// One that becomes the current dictation in its own grace ends by the press
/// that stopped it, not by when its turn came.
#[test]
fn a_dictation_taken_over_in_its_grace_ends_by_its_own_stop() {
    let scene = Scene::new(&[ORDINARY]);
    let (_, release) = scene.first_in_transcribing(Intent::Toggle);
    scene.press(Intent::Toggle);
    scene.wait_watchers(&["next"]);
    scene.room.pass(500);
    let stopped = scene.press(Intent::Toggle);
    scene.room.pass(300);
    release.send(()).unwrap();
    scene.wait_watchers(&["stop"]);
    scene.room.pass_until_closed(2);
    let took = scene.room.closed_after(1, stopped);
    assert!((400..=430).contains(&took), "{took} ms");
    scene.recordings(2, "taken over");
}

/// Each dictation on its own holds every sample from its first to the stop,
/// and the last word's after it, however late they arrive, and no more than
/// that: with a toggle and with hold to talk, one said whole while the one
/// before it is still being transcribed (its microphone closes while it
/// waits), and one stopped before its microphone is open.
#[test]
fn every_sample_from_the_start_to_the_stop_is_in_the_recording() {
    for microphone in MICROPHONES {
        for start in [Intent::Toggle, Intent::StartHold] {
            let what = format!("{microphone:?} {start:?}");
            let late = Microphone {
                opening: ms(300),
                ..microphone
            };
            let scene = Scene::new(&[microphone, microphone, late]);
            let (stopped, release) = scene.first_in_transcribing(start);
            let mut stops = vec![stopped];

            scene.press(start);
            scene.wait_watchers(&["next"]);
            scene.room.pass(700);
            stops.push(scene.press(Intent::Stop));
            scene.room.pass_until_closed(2);
            let arrives = microphone.arrives.as_millis() as u64;
            for (stream, stop) in stops.iter().enumerate() {
                let took = scene.room.closed_after(stream, *stop);
                assert!(took <= 400 + arrives + 20, "{what}: {took} ms");
            }
            release.send(()).unwrap();
            scene.wait_ended(2);
            scene.wait_settled();

            scene.press(start);
            scene.wait_watchers(&["opening"]);
            stops.push(scene.press(Intent::Stop));
            scene.room.pass(300);
            scene.wait_watchers(&["stop"]);
            scene.room.pass_until_closed(3);

            let recordings = scene.recordings(3, &what);
            for (recording, stop) in recordings.iter().zip(&stops) {
                assert!(
                    recording.end >= stop + samples(400),
                    "{what}: {recordings:?} end too soon after the stops at {stops:?}"
                );
            }
            // The first one's microphone was closed at the second press.
            assert!(recordings[0].end <= recordings[1].start, "{recordings:?}");
        }
    }
}

/// How long after a press 100 ms into the grace the first microphone is
/// closed, which is what its text waits for.
fn first_closes_after(microphones: [Microphone; 2], then: impl Fn(&Scene)) -> u64 {
    let scene = Scene::new(&microphones);
    scene.start(500);
    scene.stop();
    scene.room.pass(100);
    let pressed = scene.start_in_the_grace();
    then(&scene);
    scene.room.pass_until_closed(1);
    let took = scene.room.closed_after(0, pressed);
    // Until the second one is open, for the test only: it takes the finished
    // recordings from the audio service, which is busy opening it.
    scene.room.pass(1_500);
    scene.wait_ended(1);
    scene.bench.test.core.shutdown();
    took
}

/// A microphone that dies during a quick restart: the first text does not
/// wait for audio that is not coming.
#[test]
fn a_microphone_lost_in_a_restart_does_not_hold_up_the_first_text() {
    // The first one, while the second is opening.
    let took = first_closes_after([ORDINARY, SLOW_TO_OPEN], |scene| {
        scene.room.pass(50);
        scene.room.unplug(0, true);
    });
    assert!(took <= 60, "the first: {took} ms");
    // The second one, before it heard anything: what is left is the first
    // one's own grace.
    let both = [ORDINARY; 2];
    let took = first_closes_after(both, |scene| scene.room.unplug(1, true));
    assert!((300..=330).contains(&took), "the second: {took} ms");
    // Without a word from Windows.
    let took = first_closes_after(both, |scene| scene.room.unplug(1, false));
    assert!((500..=510).contains(&took), "the second, silent: {took} ms");
    let took = first_closes_after(both, |scene| scene.room.unplug(0, false));
    assert!((500..=560).contains(&took), "the first, silent: {took} ms");
}

/// A double tap on a microphone that is slow to open: the second dictation
/// is over before it hears anything, and the first text waits for the
/// opening only.
#[test]
fn a_double_tap_waits_no_longer_than_the_microphone_takes_to_open() {
    let took = first_closes_after([ORDINARY, SLOW_TO_OPEN], |scene| {
        scene.press(Intent::Toggle);
    });
    assert!((1_500..=1_520).contains(&took), "{took} ms");
}

/// The second dictation is discarded while its microphone still opens: the
/// first one is then an ordinary stopped one. It ends at its own grace, or at
/// the discard when that is over, and holds nothing said after that.
#[test]
fn a_dictation_discarded_while_it_opens_does_not_hold_up_the_first() {
    let slow = Microphone {
        opening: ms(4_000),
        ..ORDINARY
    };
    // Discarded 200 ms and 1,000 ms after the first one's stop.
    for (discarded, ends) in [(200, 400), (1_000, 1_000)] {
        let what = format!("discarded after {discarded} ms");
        let scene = Scene::new(&[ORDINARY, slow]);
        scene.start(500);
        let stopped = scene.stop();
        scene.room.pass(100);
        scene.start_in_the_grace();
        scene.room.pass(discarded - 100);
        scene.press(Intent::Cancel);
        scene.room.pass_until_closed(1);
        let took = scene.room.closed_after(0, stopped);
        assert!((ends..=ends + 30).contains(&took), "{what}: {took} ms");
        // The second one's microphone opens, and is closed again.
        scene.room.pass_until_closed(2);
        let recordings = scene.recordings(1, &what);
        let past_the_stop = recordings[0].end - stopped;
        assert!(
            (samples(400)..=samples(ends as usize + 30)).contains(&past_the_stop),
            "{what}: {past_the_stop} samples past the stop"
        );
    }
}

/// Zeros in both microphones are a pause behind a noise gate, not a headset
/// that is not ready: nothing to wait for.
#[test]
fn zeros_in_both_microphones_do_not_hold_up_the_first_text() {
    let gated = Microphone {
        zeros: ms(60_000),
        ..ORDINARY
    };
    let took = first_closes_after([gated; 2], |_| ());
    assert!(took <= 80, "{took} ms");
}

/// Silence ends the first dictation just as the person stops it and starts
/// the next: by the time the worker gets to that stop the next one records,
/// and it is not the one that was silent.
#[test]
fn the_silence_of_one_dictation_does_not_stop_the_next() {
    let scene = Scene::new(&[ORDINARY]);
    let core = scene.bench.test.core.clone();
    let session = || {
        let audio = core.backend().audio().unwrap();
        audio.active_session_id().unwrap().to_string()
    };
    let silent = |session: &str| {
        let settings = crate::settings::AppSettings::default();
        let limits = StopLimits::for_recording(&settings, None, false, true);
        act_on_stop_signal(&core, session, StopSignal::Silence, limits);
    };
    scene.start(500);
    let first = session();
    scene.stop();
    scene.start_in_the_grace();
    silent(&first);
    scene.room.pass_until_closed(1);
    scene.wait_status(AppStatus::Recording);
    wait_for("the worker", || !core.dictation_worker().has_work());
    assert_eq!(scene.bench.status(), AppStatus::Recording);

    // Its own silence does.
    scene.room.pass(200);
    silent(&session());
    scene.wait_watchers(&["stop"]);
    scene.room.pass_until_closed(2);
    scene.recordings(2, "silence");
}

/// A recording that can't be written is stopped at once, also while it waits
/// for its turn, and never in place of another one.
#[test]
fn a_failed_write_stops_the_waiting_dictation_and_no_other() {
    let scene = Scene::new(&[ORDINARY]);
    let core = scene.bench.test.core.clone();
    let recording = || {
        let audio = core.backend().audio().unwrap();
        let session = audio.active.as_ref().unwrap();
        (session.info.session_id.clone(), session.heard.clone())
    };
    scene.start(0);
    let first = recording();
    scene.press(Intent::Cancel);
    wait_for("the first to go", || {
        scene.bench.status() == AppStatus::Idle && !core.dictation_worker().has_work()
    });

    // The second is the one that is transcribed, the third waits.
    let release = hold_the_first(&scene.bench);
    scene.start(500);
    scene.stop();
    scene.room.pass_until_closed(2);
    scene.wait_status(AppStatus::Transcribing);
    scene.press(Intent::Toggle);
    scene.wait_watchers(&["next"]);
    scene.room.pass(1_000);
    stop_failed(&core, &first.0, &first.1);
    scene.room.pass(1_000);
    assert_eq!(
        scene.room.clock.watchers(),
        ["next"],
        "another one's failure"
    );

    let failed = recording();
    let at = scene.room.now();
    stop_failed(&core, &failed.0, &failed.1);
    scene.room.pass_until_closed(3);
    let took = scene.room.closed_after(2, at);
    assert!((400..=430).contains(&took), "{took} ms");
    assert_eq!(scene.bench.status(), AppStatus::Transcribing);
    release.send(()).unwrap();
    scene.wait_settled();
    scene.bench.test.core.shutdown();
}

/// What these tests rest on: one buffer lost on its way is seen, to the
/// sample.
#[test]
fn a_buffer_lost_on_its_way_is_seen_in_the_recording() {
    let scene = Scene::new(&[microphone(0, 0)]);
    let lost = 100 * BUFFER;
    *scene.room.loses.lock().unwrap() = Some(lost);
    scene.start(1_500);
    scene.stop();
    scene.room.pass_until_closed(1);
    scene.wait_ended(1);
    scene.wait_settled();
    let recordings = scene.room.recordings();
    let [before, after] = &recordings[0][..] else {
        panic!("{recordings:?}");
    };
    assert_eq!((before.end, after.start), (lost, lost + BUFFER));
    scene.bench.test.core.shutdown();
}

/// The owner's report: his dictations ended after 1.5 s of quiet, whatever
/// silence limit he set. His microphone sends exact zeros in a pause, which
/// Scribe took for its mute switch. Speech, 5 s of zeros, speech: one
/// recording, with both parts in it and the pause between them as long as it
/// was.
#[test]
fn a_pause_of_zeros_does_not_end_the_dictation() {
    for start in [Intent::Toggle, Intent::StartHold] {
        let mut scene = Scene::watched();
        scene.bench.mark();
        scene.press(start);
        scene.wait_status(AppStatus::Recording);
        scene.sends(Sends::Speech, 1_000);
        scene.sends(Sends::Zeros, 5_000);
        assert_eq!(
            (scene.bench.status(), scene.bench.cue_names()),
            (AppStatus::Recording, vec![Cue::Start]),
            "{start:?}: 5 s into the pause"
        );
        scene.sends(Sends::Speech, 1_000);
        let stopped = scene.press(Intent::Stop);
        scene.wait_watchers(&["stop"]);
        scene.room.pass_until_closed(1);
        scene.wait_ended(1);
        scene.wait_settled();
        assert_eq!(scene.bench.cue_names(), [Cue::Start, Cue::Stop]);
        assert!(scene.bench.notifications().is_empty());
        let recordings = scene.room.recordings();
        let [before, after] = &recordings[0][..] else {
            panic!("{start:?}: {recordings:?}");
        };
        assert!(before.len() >= samples(900), "{start:?}: {before:?}");
        assert_eq!(after.start - before.end, samples(5_000), "{start:?}");
        assert!(after.end >= stopped + samples(400), "{start:?}: {after:?}");
        scene.bench.test.core.shutdown();
    }
}

/// The words of the notifications shown since the mark.
fn told(scene: &Scene) -> Vec<String> {
    let calls = scene.bench.test.host.calls();
    let since = calls.into_iter().skip(scene.bench.calls_from);
    since
        .filter_map(|call| match call {
            HostCall::Notify { body, .. } => Some(body),
            _ => None,
        })
        .collect()
}

/// A mute switch flipped mid-sentence, or a long pause on a microphone that
/// sends zeros in one: told after 10 s, once, and nothing ends. Hold to talk
/// runs until the key is let go, and what is said after the zeros is in the
/// recording.
#[test]
fn hold_to_talk_runs_through_15_s_of_zeros_which_are_told_once() {
    let mut scene = Scene::watched();
    scene.bench.mark();
    scene.press(Intent::StartHold);
    scene.wait_status(AppStatus::Recording);
    scene.sends(Sends::Speech, 1_000);
    scene.sends(Sends::Zeros, 9_900);
    assert_eq!(scene.bench.cue_names(), [Cue::Start], "9.9 s of zeros");
    scene.sends(Sends::Zeros, 200);
    wait_for("the warning", || !told(&scene).is_empty());
    let warning =
        ["Your microphone went silent. Check its mute switch. Scribe is still recording."];
    assert_eq!(told(&scene), warning);
    assert!(scene.bench.events().contains(&"scribe:microphone-off"));
    scene.sends(Sends::Zeros, 4_900);
    scene.sends(Sends::Speech, 1_000);
    // Muted a second time.
    scene.sends(Sends::Zeros, 12_000);
    scene.sends(Sends::Speech, 1_000);
    assert_eq!(scene.bench.status(), AppStatus::Recording);
    assert_eq!(scene.bench.cue_names(), [Cue::Start, Cue::Error]);
    assert_eq!(told(&scene), warning);

    let released = scene.press(Intent::Stop);
    scene.wait_watchers(&["stop"]);
    scene.room.pass_until_closed(1);
    scene.wait_ended(1);
    scene.wait_settled();
    assert_eq!(scene.bench.cue_names(), [Cue::Start, Cue::Error, Cue::Stop]);
    let recordings = scene.room.recordings();
    let [first, second, third] = &recordings[0][..] else {
        panic!("{recordings:?}");
    };
    assert_eq!(second.start - first.end, samples(15_000));
    assert_eq!(third.start - second.end, samples(12_000));
    assert!(third.end >= released + samples(400), "{third:?}");
    scene.bench.test.core.shutdown();
}

/// The silence limit the person set is what ends a toggled dictation in a
/// stretch of zeros, as it ends one in any other silence: the text is pasted
/// as usual. One no longer than the warning takes ends it with no warning.
#[test]
fn only_the_silence_limit_ends_a_dictation_in_a_stretch_of_zeros() {
    let shipped = crate::settings::AppSettings::default().silence_auto_stop_ms;
    assert_eq!(shipped, 60_000);
    for (limit, cues) in [
        (shipped, &[Cue::Start, Cue::Error, Cue::Stop][..]),
        (10_000, &[Cue::Start, Cue::Stop]),
    ] {
        let mut scene = Scene::watched();
        {
            let db = scene.bench.test.core.backend().db().unwrap();
            let mut settings = db.get_settings().unwrap();
            settings.silence_auto_stop_ms = limit;
            db.save_settings(&settings).unwrap();
        }
        let limit = u64::from(limit);
        scene.bench.mark();
        scene.press(Intent::Toggle);
        scene.wait_status(AppStatus::Recording);
        scene.sends(Sends::Speech, 1_000);
        scene.sends(Sends::Zeros, limit - 100);
        assert_eq!(scene.bench.status(), AppStatus::Recording, "{limit} ms");
        scene.room.pass(200);
        scene.wait_watchers(&["stop"]);
        scene.room.pass_until_closed(1);
        scene.wait_ended(1);
        scene.wait_settled();
        assert_eq!(scene.bench.cue_names(), cues, "{limit} ms");
        let ended = scene.bench.test.host.events().iter().find_map(|event| {
            let CoreEvent::RecordingStopped(result) = event else {
                return None;
            };
            Some((result.duration_ms, result.disconnected))
        });
        let (ms, disconnected) = ended.unwrap();
        assert!((limit + 900..limit + 1_600).contains(&ms), "{ms} ms");
        assert!(!disconnected, "not pasted");
        scene.bench.test.core.shutdown();
    }
}

/// The key is pressed just before the warning is due: the zeros of the last
/// word's grace do not bring it, since nothing is recording any more.
#[test]
fn a_dictation_stopped_before_the_warning_is_not_told_of_its_zeros() {
    let mut scene = Scene::watched();
    scene.bench.mark();
    scene.press(Intent::Toggle);
    scene.wait_status(AppStatus::Recording);
    scene.sends(Sends::Speech, 1_000);
    scene.sends(Sends::Zeros, 9_800);
    scene.stop();
    scene.room.pass_until_closed(1);
    scene.wait_ended(1);
    scene.wait_settled();
    assert_eq!(scene.bench.cue_names(), [Cue::Start, Cue::Stop]);
    assert_eq!(told(&scene), Vec::<String>::new());
    scene.bench.test.core.shutdown();
}

/// A microphone Scribe has not learned, or knows to send zeros in pauses:
/// zeros in the middle are never told, and a recording of nothing else is
/// told at the stop, as ever.
#[test]
fn an_unwatched_microphone_is_told_only_at_the_stop_of_an_all_zeros_recording() {
    for (first, cues, titles) in [
        (Sends::Speech, &[Cue::Start, Cue::Stop][..], &[][..]),
        (
            Sends::Zeros,
            &[Cue::Start, Cue::Stop, Cue::Error],
            &["Scribe can't hear your microphone"],
        ),
    ] {
        let mut scene = Scene::new(&[ORDINARY]);
        scene.room.live_check.store(true, Ordering::SeqCst);
        scene.bench.mark();
        scene.press(Intent::Toggle);
        scene.wait_status(AppStatus::Recording);
        scene.sends(first, 1_000);
        scene.sends(Sends::Zeros, 15_000);
        assert_eq!(scene.bench.status(), AppStatus::Recording);
        assert_eq!(scene.bench.cue_names(), [Cue::Start], "{first:?}");
        scene.stop();
        scene.room.pass_until_closed(1);
        scene.wait_ended(1);
        scene.wait_settled();
        assert_eq!(scene.bench.cue_names(), cues, "{first:?}");
        assert_eq!(scene.bench.notifications(), titles, "{first:?}");
        scene.bench.test.core.shutdown();
    }
}
