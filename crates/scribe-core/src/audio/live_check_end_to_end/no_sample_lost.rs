//! What dictations hold of what was said, to the sample: they record in a
//! room where every sample is different ([`crate::test_room`]).

use std::{ops::Range, sync::Arc};

use super::*;
use crate::test_room::{Room, BUFFER};

/// By how long after its start a stream begins to hear, and how long a
/// buffer takes to arrive (ms): a microphone that does both at once, an
/// ordinary one, and a slow one (Bluetooth, or a busy PC).
const MICROPHONES: [(u64, u64); 3] = [(0, 0), (20, 15), (200, 250)];

fn bench_in_a_room((begins, arrives): (u64, u64)) -> (Bench, Arc<Room>) {
    let bench = Bench::new();
    voice_detector_answers(&bench, Ok(Duration::ZERO));
    let room = Arc::new(Room::new(
        Duration::from_millis(begins),
        Duration::from_millis(arrives),
    ));
    bench.test.core.backend().audio().unwrap().test_room = Some(room.clone());
    (bench, room)
}

/// A longer grace than 400 ms, so that a press on a busy machine still
/// comes in it; `None` for the shipped one.
fn set_grace(bench: &Bench, ms: Option<u64>) {
    let next = bench.test.core.backend().next_dictation();
    *next.test_grace.lock().unwrap() = ms.map(Duration::from_millis);
}

/// What each recording holds, as positions in the room. Each must be in one
/// piece: nothing missing in it, nothing in it twice.
fn in_one_piece(room: &Room, what: &str) -> Vec<Range<usize>> {
    room.recordings()
        .into_iter()
        .map(|parts| match &parts[..] {
            [whole] => whole.clone(),
            _ => panic!("{what}: a recording in pieces: {parts:?}"),
        })
        .collect()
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
        both <= RATE as usize / 5,
        "{what}: {both} samples in both {first:?} and {second:?}"
    );
}

/// A press during the last word's grace: the first recording ends where the
/// second begins. Together they hold every sample from the first start to
/// the last stop, however late the second one's microphone hears.
#[test]
fn a_press_in_the_grace_splits_the_audio_with_none_lost_or_doubled() {
    for microphone in MICROPHONES {
        let what = format!("{microphone:?}");
        let (mut bench, room) = bench_in_a_room(microphone);
        set_grace(&bench, Some(3_000));
        bench.mark();
        bench.press(Intent::Toggle);
        bench.wait_recording();
        std::thread::sleep(Duration::from_millis(600));
        bench.press(Intent::Toggle);
        wait_status(&bench, AppStatus::Stopping);
        bench.press(Intent::Toggle);
        bench.wait_until("the first to end", 5_000, || ended_ms(&bench).len() == 1);
        set_grace(&bench, None);
        bench.wait_recording();
        std::thread::sleep(Duration::from_millis(500));
        let last_word = room.now();
        bench.press(Intent::Toggle);
        bench.wait_until("the second to end", 5_000, || ended_ms(&bench).len() == 2);
        bench.wait_settled(5_000);

        let recordings = in_one_piece(&room, &what);
        assert_split(&recordings[0], &recordings[1], &what);
        assert!(recordings[1].end > last_word, "{what}: {recordings:?}");
        // No stop cue after the second start cue, which would sound like
        // its end.
        assert_eq!(bench.cue_names(), [Cue::Start, Cue::Start, Cue::Stop]);
        bench.test.core.shutdown();
    }
}

/// The second microphone takes 2 s to open (a disk or a driver that does not
/// answer): the first one keeps the words said meanwhile.
#[test]
fn a_microphone_slow_to_open_loses_nothing_between_two_dictations() {
    let (bench, room) = bench_in_a_room((20, 15));
    set_grace(&bench, Some(1_000));
    *room.opening.lock().unwrap() = vec![Duration::ZERO, Duration::from_secs(2)];
    bench.press(Intent::Toggle);
    bench.wait_recording();
    std::thread::sleep(Duration::from_millis(400));
    bench.press(Intent::Toggle);
    wait_status(&bench, AppStatus::Stopping);
    bench.press(Intent::Toggle);
    bench.wait_until("the first to end", 8_000, || ended_ms(&bench).len() == 1);
    bench.wait_recording();
    bench.press(Intent::Toggle);
    bench.wait_until("the second to end", 5_000, || ended_ms(&bench).len() == 2);
    bench.wait_settled(5_000);

    let recordings = in_one_piece(&room, "slow to open");
    assert_split(&recordings[0], &recordings[1], "slow to open");
    bench.test.core.shutdown();
}

/// The second dictation is stopped while the first is still being
/// transcribed, becomes the current one in its own grace, and a third is
/// pressed then: the second and the third are split as any two are.
#[test]
fn a_press_in_the_grace_of_a_dictation_that_waited_loses_nothing() {
    for microphone in MICROPHONES {
        let what = format!("{microphone:?}");
        let (bench, room) = bench_in_a_room(microphone);
        let release = hold_the_first(&bench);
        bench.press(Intent::Toggle);
        bench.wait_recording();
        std::thread::sleep(Duration::from_millis(500));
        bench.press(Intent::Toggle);
        wait_status(&bench, AppStatus::Transcribing);
        set_grace(&bench, Some(3_000));

        bench.press(Intent::Toggle);
        std::thread::sleep(Duration::from_millis(700));
        bench.press(Intent::Toggle);
        release.send(()).unwrap();
        wait_status(&bench, AppStatus::Stopping);
        bench.press(Intent::Toggle);
        bench.wait_until("the second to end", 5_000, || ended_ms(&bench).len() == 2);
        set_grace(&bench, None);
        bench.wait_recording();
        std::thread::sleep(Duration::from_millis(300));
        bench.press(Intent::Toggle);
        bench.wait_until("the third to end", 5_000, || ended_ms(&bench).len() == 3);
        bench.wait_settled(5_000);

        let recordings = in_one_piece(&room, &what);
        assert_split(&recordings[1], &recordings[2], &what);
        bench.test.core.shutdown();
    }
}

/// Each dictation on its own holds every sample from its first to the stop,
/// and the last word's after it: with a toggle and with hold to talk, one
/// said whole while the one before it is still being transcribed (a press
/// after that one's grace), and one stopped before its microphone is open.
#[test]
fn every_sample_from_the_start_to_the_stop_is_in_the_recording() {
    for microphone in MICROPHONES {
        for start in [Intent::Toggle, Intent::StartHold] {
            let what = format!("{microphone:?} {start:?}");
            let (bench, room) = bench_in_a_room(microphone);
            let release = hold_the_first(&bench);
            let mut stops = Vec::new();
            bench.press(start);
            bench.wait_recording();
            std::thread::sleep(Duration::from_millis(500));
            stops.push(room.now());
            bench.press(Intent::Stop);
            wait_status(&bench, AppStatus::Transcribing);

            bench.press(start);
            std::thread::sleep(Duration::from_millis(700));
            stops.push(room.now());
            bench.press(Intent::Stop);
            release.send(()).unwrap();
            bench.wait_until("the second to end", 5_000, || ended_ms(&bench).len() == 2);
            bench.wait_settled(5_000);

            // Long enough that the recording is over the 300 ms minimum.
            set_grace(&bench, Some(1_000));
            *room.opening.lock().unwrap() = vec![Duration::from_millis(300)];
            bench.press(start);
            stops.push(room.now());
            bench.press(Intent::Stop);
            bench.wait_until("the third to end", 5_000, || ended_ms(&bench).len() == 3);
            bench.wait_settled(5_000);

            let recordings = in_one_piece(&room, &what);
            // The 400 ms after the stop, however late they arrive.
            let word = RATE as usize * 2 / 5;
            for (recording, stop) in recordings.iter().zip(&stops) {
                assert!(
                    recording.end >= stop + word,
                    "{what}: {recordings:?} end too soon after the stops at {stops:?}"
                );
            }
            // The first one's microphone was closed at the second press.
            assert!(recordings[0].end <= recordings[1].start, "{recordings:?}");
            bench.test.core.shutdown();
        }
    }
}

/// What these tests rest on: one buffer lost on its way is seen, to the
/// sample.
#[test]
fn a_buffer_lost_on_its_way_is_seen_in_the_recording() {
    let (bench, room) = bench_in_a_room((0, 0));
    bench.press(Intent::Toggle);
    bench.wait_recording();
    let lost = (room.now() / BUFFER + 100) * BUFFER;
    *room.loses.lock().unwrap() = Some(lost);
    bench.wait_until("the buffer to be lost", 5_000, || {
        room.loses.lock().unwrap().is_none()
    });
    std::thread::sleep(Duration::from_millis(100));
    bench.press(Intent::Toggle);
    bench.wait_until("the recording to end", 5_000, || {
        ended_ms(&bench).len() == 1
    });
    bench.wait_settled(5_000);
    let recordings = room.recordings();
    let [before, after] = &recordings[0][..] else {
        panic!("{recordings:?}");
    };
    assert_eq!((before.end, after.start), (lost, lost + BUFFER));
    bench.test.core.shutdown();
}
