use super::*;
use crate::audio::{normalize_to_whisper_wav_samples, resample_linear, trim_silence, write_wav};

/// A folder with this in its name fails the recording's writes after a
/// second.
pub(crate) const SIMULATE_DISK_FULL: &str = "simulate-disk-full";
/// A folder with this in its name: the writer thread panics after a second.
pub(crate) const SIMULATE_WRITER_PANIC: &str = "simulate-writer-panic";
/// A folder with this in its name: the rename at the stop fails twice, then
/// works (another program had the file open for a moment).
pub(crate) const SIMULATE_RENAME_BUSY: &str = "simulate-rename-busy";
/// A folder with this in its name: the rename at the stop always fails.
pub(crate) const SIMULATE_RENAME_FAILS: &str = "simulate-rename-fails";
/// A folder with this in its name: the spool file can't be written.
pub(crate) const SIMULATE_SPOOL_FAILS: &str = "simulate-spool-fails";
/// A folder with this in its name: the spool file's first write fails,
/// later ones work (a disk that was full for a moment).
pub(crate) const SIMULATE_SPOOL_BREAKS_ONCE: &str = "simulate-spool-breaks-once";
/// A folder with this in its name: the writer keeps moving, but takes
/// [`SLOW_DISK_PACE`] for each buffer (slower than the microphone), and
/// the stop's limit is [`SLOW_DISK_FINISH_LIMIT`].
pub(crate) const SIMULATE_SLOW_DISK: &str = "simulate-slow-disk";
pub(crate) const SLOW_DISK_PACE: Duration = Duration::from_millis(40);
pub(crate) const SLOW_DISK_FINISH_LIMIT: Duration = Duration::from_secs(1);
pub(crate) const SLOW_DISK_FINISH_CAP: Duration = Duration::from_secs(3);
/// A folder with this in its name: the writer stops before each buffer
/// while a file named [`FREEZE_SWITCH`] is in the folder (a disk that
/// stopped answering).
pub(crate) const SIMULATE_FROZEN_DISK: &str = "simulate-frozen-disk";
pub(crate) const FREEZE_SWITCH: &str = "frozen";

/// The writer started last in this process. Read only by the recording
/// memory probe (`audio::recording_memory`), which runs in a process of its
/// own with one recording, so "last" is its own.
static NEWEST_WRITER: Mutex<Option<std::sync::Weak<Shared>>> = Mutex::new(None);

/// Called as each writer starts.
pub(super) fn watch_writer(shared: &Arc<Shared>) {
    *NEWEST_WRITER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Arc::downgrade(shared));
}

/// The buffers queued for the newest writer and not yet taken off its
/// queue (0 once it has gone).
pub(crate) fn newest_writer_queued() -> usize {
    NEWEST_WRITER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(std::sync::Weak::upgrade)
        .map_or(0, |shared| shared.backlog().buffers)
}

/// A small deterministic generator: buffer sizes and room noise.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit as u64) as usize
    }
}

fn room(rate: u32, ms: usize, seed: u64) -> Vec<f32> {
    let mut lcg = Lcg(seed);
    (0..rate as usize * ms / 1_000)
        .map(|_| (lcg.below(2_001) as f32 / 1_000.0 - 1.0) * 1e-3)
        .collect()
}

fn tone(rate: u32, ms: usize, amplitude: f32) -> Vec<f32> {
    (0..rate as usize * ms / 1_000)
        .map(|index| {
            let t = index as f32 / rate as f32;
            amplitude * (2.0 * std::f32::consts::PI * 210.0 * t).sin()
                + 0.1 * amplitude * (2.0 * std::f32::consts::PI * 1_330.0 * t).sin()
        })
        .collect()
}

fn joined(parts: Vec<Vec<f32>>) -> Vec<f32> {
    parts.into_iter().flatten().collect()
}

/// Recordings that reach every case of the trim: speech in the middle
/// with a pause longer than [`HELD_IN_MEMORY_MS`] (spooled), speech from
/// the first sample, speech up to the last (partial) window, no speech at
/// all, exact zeros, one click, clipping, and less than one window.
fn fixtures(rate: u32) -> Vec<(&'static str, Vec<f32>)> {
    vec![
        (
            "speech with pauses",
            joined(vec![
                room(rate, 1_200, 1),
                tone(rate, 2_000, 0.3),
                room(rate, 700, 2),
                tone(rate, 1_500, 0.2),
                room(rate, 6_500, 3),
                tone(rate, 1_000, 0.4),
                room(rate, 2_000, 4),
            ]),
        ),
        (
            "loud from the start",
            joined(vec![tone(rate, 1_000, 0.5), room(rate, 1_000, 5)]),
        ),
        (
            "loud to the end",
            joined(vec![
                room(rate, 500, 6),
                tone(rate, 1_000, 0.5),
                tone(rate, 3, 0.5),
            ]),
        ),
        ("all quiet", room(rate, 2_000, 7)),
        ("zeros", vec![0.0; rate as usize]),
        (
            "one click",
            joined(vec![
                room(rate, 1_000, 8),
                tone(rate, 10, 0.9),
                room(rate, 1_000, 9),
            ]),
        ),
        (
            "clipping",
            joined(vec![room(rate, 400, 10), tone(rate, 800, 1.6)]),
        ),
        ("shorter than a window", tone(rate, 2, 0.5)),
    ]
}

/// Limits that send every pause longer than 50 ms to the spool file.
fn tiny(rate: u32) -> HeldLimits {
    HeldLimits {
        memory: rate as usize / 20,
    }
}

/// The WAV the stop wrote from the whole recording in memory.
fn whole_buffer(dir: &Path, samples: &[f32], rate: u32, trim: bool) -> Vec<u8> {
    let path = dir.join("whole.wav");
    let trimmed = trim_silence(samples.to_vec(), rate, trim);
    let normalized = normalize_to_whisper_wav_samples(trimmed, rate);
    write_wav(&path, &normalized).unwrap();
    fs::read(path).unwrap()
}

fn samples_in(bytes: &[u8]) -> usize {
    (bytes.len() - WAV_HEADER_BYTES as usize) / 2
}

/// The WAV written as the samples come, in buffers of `size()` samples.
fn streamed(
    dir: &Path,
    samples: &[f32],
    rate: u32,
    trim: bool,
    limits: HeldLimits,
    mut size: impl FnMut() -> usize,
) -> Vec<u8> {
    let paths = RecordingPaths::new(dir, "streamed");
    let mut file = RecordingFile::create_with(paths, rate, trim, limits).unwrap();
    let mut rest = samples;
    while !rest.is_empty() {
        let take = size().clamp(1, rest.len());
        file.push(&rest[..take]).unwrap();
        rest = &rest[take..];
    }
    let saved = file.finish().unwrap();
    assert!(!dir.join("streamed.partial.wav").exists());
    assert!(!dir.join("streamed.partial.spool").exists());
    let bytes = fs::read(&saved.path).unwrap();
    assert_eq!(saved.bytes, Some(bytes.len() as u64));
    fs::remove_file(saved.path).unwrap();
    bytes
}

/// The streamed WAV is byte for byte the one the stop wrote from memory,
/// for every fixture, with the trim on and off, with pauses held in memory
/// and on disk, however the audio is cut into buffers (where the buffers
/// join is where a resampler or trim that kept state wrongly would show).
fn assert_streamed_matches(rate: u32, fixed_sizes: bool) {
    let dir = tempfile::tempdir().unwrap();
    let mut lcg = Lcg(u64::from(rate));
    for (name, samples) in fixtures(rate) {
        for trim in [true, false] {
            let expected = whole_buffer(dir.path(), &samples, rate, trim);
            for (limits, held) in [
                (HeldLimits::for_rate(rate), "memory"),
                (tiny(rate), "spool"),
            ] {
                let random = streamed(dir.path(), &samples, rate, trim, limits, || {
                    1 + lcg.below(3_000)
                });
                assert!(
                    random == expected,
                    "{rate} Hz, {name}, trim {trim}, pauses in {held}: random buffers differ ({} vs {} bytes)",
                    random.len(),
                    expected.len()
                );
            }
            if fixed_sizes {
                for size in [480, 4_096, usize::MAX] {
                    let fixed = streamed(
                        dir.path(),
                        &samples,
                        rate,
                        trim,
                        HeldLimits::for_rate(rate),
                        || size,
                    );
                    assert!(
                        fixed == expected,
                        "{rate} Hz, {name}, trim {trim}: {size}-sample buffers differ"
                    );
                }
            }
        }
    }
}

#[test]
fn streamed_recording_matches_the_whole_buffer_at_48_khz() {
    assert_streamed_matches(48_000, true);
}

#[test]
fn streamed_recording_matches_the_whole_buffer_at_44_1_khz() {
    assert_streamed_matches(44_100, false);
}

#[test]
fn streamed_recording_matches_the_whole_buffer_at_16_khz() {
    assert_streamed_matches(16_000, false);
}

#[test]
fn streamed_recording_matches_the_whole_buffer_when_upsampling() {
    assert_streamed_matches(8_000, false);
    assert_streamed_matches(22_050, false);
}

#[test]
fn streamed_recording_matches_the_whole_buffer_at_96_khz() {
    assert_streamed_matches(96_000, false);
}

#[test]
fn streamed_recording_matches_the_whole_buffer_at_192_khz() {
    assert_streamed_matches(192_000, false);
}

/// The header written here is the one hound writes, and it says what
/// whisper.cpp needs: 16 kHz, one channel, 16-bit PCM.
#[test]
fn the_header_is_the_one_hound_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hound.wav");
    write_wav(&path, &tone(16_000, 100, 0.3)).unwrap();
    assert_eq!(
        hound::WavReader::open(&path).unwrap().spec(),
        hound::WavSpec {
            channels: 1,
            sample_rate: 16_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        }
    );
    let bytes = fs::read(path).unwrap();
    let data = (bytes.len() - WAV_HEADER_BYTES as usize) as u32;
    assert_eq!(bytes[..WAV_HEADER_BYTES as usize], wav_header(data));
}

/// The linear fallback (used when the sinc resampler can't be built), as
/// the samples come, against `audio::resample_linear` over the whole
/// buffer.
#[test]
fn the_linear_fallback_streams_to_the_same_samples() {
    let dir = tempfile::tempdir().unwrap();
    let mut lcg = Lcg(7);
    for rate in [48_000, 44_100, 22_050, 11_025, 8_000] {
        for (name, samples) in fixtures(rate) {
            let path = dir.path().join("whole.wav");
            write_wav(&path, &resample_linear(&samples, rate, TARGET_SAMPLE_RATE)).unwrap();
            let expected = fs::read(&path).unwrap();

            let streamed_path = dir.path().join("linear.wav");
            let mut output = Output::create(streamed_path.clone()).unwrap();
            let mut linear = LinearStream::new(rate);
            let mut rest = &samples[..];
            while !rest.is_empty() {
                let take = (1 + lcg.below(2_000)).min(rest.len());
                linear.push(&rest[..take], &mut output).unwrap();
                rest = &rest[take..];
            }
            linear.finish(&mut output).unwrap();
            output.checkpoint().unwrap();
            drop(output);
            assert!(
                fs::read(&streamed_path).unwrap() == expected,
                "{rate} Hz, {name}"
            );
        }
    }
}

/// Two long pauses: the spool file is emptied after the first and used
/// again from its start for the second.
#[test]
fn two_long_pauses_use_the_spool_twice() {
    let rate = 48_000;
    let dir = tempfile::tempdir().unwrap();
    let samples = joined(vec![
        tone(rate, 1_000, 0.3),
        room(rate, 8_000, 20),
        tone(rate, 1_000, 0.3),
        room(rate, 8_000, 21),
        tone(rate, 1_000, 0.3),
        room(rate, 1_000, 22),
    ]);
    let expected = whole_buffer(dir.path(), &samples, rate, true);
    let paths = RecordingPaths::new(dir.path(), "twice");
    let mut file = RecordingFile::create(paths.clone(), rate, true).unwrap();
    // The first pause ends at 9 s, the second at 18 s.
    let (first_part, second_part) = samples.split_at(rate as usize * 9);
    for part in first_part.chunks(480) {
        file.push(part).unwrap();
    }
    assert!(file.stream.held.spool_end > 0, "the first pause is spooled");
    // Speech released the first pause.
    file.push(&second_part[..rate as usize / 2]).unwrap();
    while file.has_backlog() {
        file.release_slice().unwrap();
    }
    assert_eq!(
        (file.stream.held.spool_start, file.stream.held.spool_end),
        (0, 0)
    );
    assert_eq!(fs::metadata(&paths.spool).unwrap().len(), 0, "emptied");
    let pause_end = rate as usize * 8 + rate as usize / 2;
    for part in second_part[rate as usize / 2..pause_end].chunks(480) {
        file.push(part).unwrap();
    }
    let held = &file.stream.held;
    assert_eq!(held.spool_start, 0, "used again from its start");
    assert!(held.spool_end > rate as usize, "{}", held.spool_end);
    for part in second_part[pause_end..].chunks(480) {
        file.push(part).unwrap();
    }
    let saved = file.finish().unwrap();
    assert!(fs::read(saved.path).unwrap() == expected);
}

/// Speech releases a long spooled pause a slice at a time: it stops
/// partway through what was read back from the spool, more buffers are
/// added behind it meanwhile, and the file is still the same.
#[test]
fn a_release_that_stops_partway_keeps_the_order() {
    let rate = 48_000;
    let dir = tempfile::tempdir().unwrap();
    let samples = joined(vec![
        room(rate, 500, 30),
        tone(rate, 1_000, 0.3),
        room(rate, 30_000, 31),
        tone(rate, 2_000, 0.3),
        room(rate, 7_000, 32),
    ]);
    let expected = whole_buffer(dir.path(), &samples, rate, true);
    let paths = RecordingPaths::new(dir.path(), "partway");
    let mut file = RecordingFile::create(paths, rate, true).unwrap();
    let speech = rate as usize * 31_500 / 1_000;
    let (before, after) = samples.split_at(speech);
    for part in before.chunks(480) {
        file.push(part).unwrap();
    }
    let mut saw_partway = false;
    for part in after.chunks(480) {
        file.push(part).unwrap();
        let held = &file.stream.held;
        if file.has_backlog() && !held.read.is_empty() && held.spooled() > 0 {
            saw_partway = true;
        }
    }
    assert!(saw_partway, "the release never stopped partway");
    let saved = file.finish().unwrap();
    assert!(fs::read(saved.path).unwrap() == expected);
}

/// A recording that ends in a pause long enough to be spooled is trimmed
/// exactly as before: the spooled tail is dropped.
#[test]
fn a_recording_that_ends_in_a_spooled_pause_is_the_same() {
    let dir = tempfile::tempdir().unwrap();
    for rate in [48_000, 44_100] {
        let samples = joined(vec![
            room(rate, 300, 40),
            tone(rate, 1_500, 0.3),
            room(rate, 12_000, 41),
        ]);
        let expected = whole_buffer(dir.path(), &samples, rate, true);
        for limits in [HeldLimits::for_rate(rate), tiny(rate)] {
            let bytes = streamed(dir.path(), &samples, rate, true, limits, || 441);
            assert!(bytes == expected, "{rate} Hz, {limits:?}");
        }
    }
}

/// A pause of exactly [`HELD_IN_MEMORY_MS`] after the padding stays in
/// memory; one window more goes to the spool. Both files are the same as
/// before.
#[test]
fn a_pause_of_exactly_the_memory_limit_stays_in_memory() {
    let rate = 48_000;
    let window = rate as usize * TRIM_WINDOW_MS as usize / 1_000;
    let padding = rate as usize * TRIM_PADDING_MS as usize / 1_000;
    let dir = tempfile::tempdir().unwrap();
    for (extra, spooled) in [(0, false), (window, true)] {
        let pause = padding + HeldLimits::for_rate(rate).memory + extra;
        let mut pause_samples = room(rate, 6_000, 50);
        pause_samples.truncate(pause);
        let before = joined(vec![tone(rate, 1_000, 0.3), pause_samples]);
        let samples = joined(vec![before.clone(), tone(rate, 1_000, 0.3)]);
        let expected = whole_buffer(dir.path(), &samples, rate, true);

        let paths = RecordingPaths::new(dir.path(), "exact");
        let mut file = RecordingFile::create(paths.clone(), rate, true).unwrap();
        for part in before.chunks(window) {
            file.push(part).unwrap();
        }
        assert_eq!(
            paths.spool.exists(),
            spooled,
            "a pause of the limit plus {extra}"
        );
        for part in samples[before.len()..].chunks(window) {
            file.push(part).unwrap();
        }
        let saved = file.finish().unwrap();
        assert!(fs::read(&saved.path).unwrap() == expected, "plus {extra}");
        fs::remove_file(saved.path).unwrap();
    }
}

/// A first and a last phrase too quiet for the silence level, but clearly
/// above the room: they stay in the saved recording, the only copy of those
/// words. A room's own steady noise is still trimmed, also a loud room's.
#[test]
fn a_very_quiet_phrase_at_either_end_is_not_trimmed() {
    let rate = 48_000;
    let dir = tempfile::tempdir().unwrap();
    // About 0.0085 loud, under SILENCE_RMS_THRESHOLD.
    let phrase = || tone(rate, 1_200, 0.012);
    let samples = joined(vec![
        room(rate, 1_000, 70),
        phrase(),
        room(rate, 1_000, 71),
        tone(rate, 1_000, 0.3),
        room(rate, 3_600, 72),
        phrase(),
        room(rate, 1_500, 73),
    ]);
    let expected = whole_buffer(dir.path(), &samples, rate, true);
    let bytes = streamed(dir.path(), &samples, rate, true, tiny(rate), || 480);
    assert!(bytes == expected);
    let ms = |bytes: &[u8]| (bytes.len() - WAV_HEADER_BYTES as usize) / 2 / 16;
    // 300 ms on each side of the two phrases, give or take a window.
    let kept: usize = 300 + 1_200 + 1_000 + 1_000 + 3_600 + 1_200 + 300;
    assert!(ms(&bytes).abs_diff(kept) <= 40, "{} of {kept}", ms(&bytes));

    // A room about as loud as that phrase, all the time: noise, trimmed.
    let loud_room = |ms, seed| -> Vec<f32> {
        room(rate, ms, seed)
            .iter()
            .map(|sample| sample * 14.0)
            .collect()
    };
    let samples = joined(vec![
        loud_room(2_000, 74),
        tone(rate, 1_000, 0.3),
        loud_room(3_000, 75),
    ]);
    let bytes = streamed(dir.path(), &samples, rate, true, tiny(rate), || 480);
    assert!(ms(&bytes).abs_diff(1_600) <= 40, "{}", ms(&bytes));
}

/// A quiet stretch of several minutes that speech follows is kept whole
/// (it could be soft speech, and before, Whisper got all of it): the file
/// is the same, byte for byte, as the one the stop wrote from memory. The
/// stretch goes through the spool file, memory holds only its newest
/// [`HELD_IN_MEMORY_MS`], and the spool file is never larger than the
/// stretch itself.
#[test]
fn a_quiet_stretch_of_minutes_is_kept_whole() {
    let rate = 48_000;
    let dir = tempfile::tempdir().unwrap();
    let samples = joined(vec![
        room(rate, 400, 60),
        tone(rate, 1_500, 0.3),
        room(rate, 3 * 60_000, 61),
        tone(rate, 1_500, 0.3),
        room(rate, 500, 62),
    ]);
    let expected = whole_buffer(dir.path(), &samples, rate, true);
    let limits = HeldLimits::for_rate(rate);
    let paths = RecordingPaths::new(dir.path(), "minutes");
    let mut file = RecordingFile::create(paths.clone(), rate, true).unwrap();
    let mut largest = 0;
    let mut lcg = Lcg(63);
    let mut rest = &samples[..];
    while !rest.is_empty() {
        let take = (1 + lcg.below(960)).min(rest.len());
        file.push(&rest[..take]).unwrap();
        rest = &rest[take..];
        let held = &file.stream.held;
        assert!(held.read.len() + held.tail.len() <= limits.memory + SPOOL_READ_SAMPLES + 960);
        largest = largest.max(fs::metadata(&paths.spool).map_or(0, |m| m.len()));
    }
    let stretch = rate as u64 * 3 * 60 * 4;
    assert!(
        largest > stretch / 2,
        "the stretch went to the spool ({largest} bytes)"
    );
    assert!(largest <= stretch, "{largest} > {stretch}");
    let saved = file.finish().unwrap();
    assert!(
        fs::read(&saved.path).unwrap() == expected,
        "the quiet stretch was not kept whole"
    );
}

/// A spool file that fails once loses only the pause it failed in: the
/// next pause tries it again and is kept whole.
#[test]
fn a_spool_that_breaks_once_loses_only_that_pause() {
    let rate = 48_000;
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join(SIMULATE_SPOOL_BREAKS_ONCE);
    fs::create_dir_all(&dir).unwrap();
    let samples = joined(vec![
        tone(rate, 1_000, 0.3),
        room(rate, 8_000, 64),
        tone(rate, 1_000, 0.3),
        room(rate, 8_000, 65),
        tone(rate, 1_000, 0.3),
        room(rate, 500, 66),
    ]);
    let whole = samples_in(&whole_buffer(&dir, &samples, rate, true));
    let paths = RecordingPaths::new(&dir, "once");
    let mut file = RecordingFile::create(paths.clone(), rate, true).unwrap();
    for part in samples.chunks(480) {
        file.push(part).unwrap();
    }
    assert!(
        dir.join("once.partial.broke").exists(),
        "the spool file broke"
    );
    let saved = file.finish().unwrap();
    let length = hound::WavReader::open(&saved.path).unwrap().duration() as usize;
    // The first pause past the padding and the 5 s in memory (2.7 s) is
    // left out; the second is whole.
    let lost = whole - length;
    let one_pause = 16_000 * 2_700 / 1_000;
    assert!(lost.abs_diff(one_pause) <= 400, "lost {lost} samples");
}

/// A spool file that can't be written doesn't fail the recording: the
/// pause is left out, the speech on both sides of it is kept.
#[test]
fn a_spool_that_fails_drops_the_pause_not_the_recording() {
    let rate = 48_000;
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join(SIMULATE_SPOOL_FAILS);
    fs::create_dir_all(&dir).unwrap();
    let samples = joined(vec![
        tone(rate, 1_000, 0.3),
        room(rate, 8_000, 70),
        tone(rate, 1_000, 0.3),
        room(rate, 1_000, 71),
    ]);
    let whole = samples_in(&whole_buffer(&dir, &samples, rate, true));
    let paths = RecordingPaths::new(&dir, "spoolless");
    let mut file = RecordingFile::create(paths.clone(), rate, true).unwrap();
    for part in samples.chunks(480) {
        file.push(part).unwrap();
    }
    let saved = file.finish().unwrap();
    assert!(!paths.spool.exists());
    let length = hound::WavReader::open(&saved.path).unwrap().duration() as usize;
    // Both tones and 5 s of the pause; 2.7 s of it is left out.
    assert!(length < whole, "{length} of {whole}");
    assert!(
        length + 16_000 * 2_800 / 1_000 > whole,
        "{length} of {whole}"
    );
}

/// A crash while a pause is held back keeps the phrase before it: the
/// header is brought up to date when holding starts.
#[test]
fn a_crash_during_a_held_pause_keeps_the_phrase_before_it() {
    let rate = 48_000;
    let dir = tempfile::tempdir().unwrap();
    let paths = RecordingPaths::new(dir.path(), "crashed");
    let mut file = RecordingFile::create(paths.clone(), rate, true).unwrap();
    for part in joined(vec![tone(rate, 2_500, 0.3), room(rate, 3_000, 80)]).chunks(480) {
        file.push(part).unwrap();
    }
    file.kill();
    let reader = hound::WavReader::open(&paths.partial).unwrap();
    // 2.5 s and the padding, less what the resampler still had (its last
    // block and its delay: 1,430 samples at 48 kHz).
    let at_least = 16_000 * 2_800 / 1_000 - 1_500;
    assert!(
        reader.duration() as usize >= at_least,
        "{} < {at_least}",
        reader.duration()
    );
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn wait_until(what: &str, limit: Duration, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + limit;
    while !done() {
        assert!(Instant::now() < deadline, "never: {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// Ways to slow the writer thread down.
#[derive(Default)]
pub(crate) struct Hooks {
    /// The writer waits here before each message while a test holds it.
    pub(crate) gate: Option<Arc<Mutex<()>>>,
    /// A slow disk: this long for each message.
    pub(crate) pace: Duration,
    /// This long between finishing the file and renaming it.
    pub(crate) before_rename: Duration,
    /// Counts the writer's turns while speech-released audio waits.
    pub(crate) backlog_steps: Option<Arc<std::sync::atomic::AtomicUsize>>,
    /// The writer waits before each message while this file exists.
    pub(crate) freeze: Option<PathBuf>,
    /// A disk that turns slow when the test says: this many ms for each
    /// step of the writer (a message, or a slice of released audio at the
    /// finish).
    pub(crate) step_pace: Option<Arc<AtomicU64>>,
    /// With `step_pace`: only this many steps are slow, then the disk is
    /// fast again (a scan of the file as it opens, a disk waking).
    pub(crate) slow_steps: Option<Arc<AtomicU64>>,
}

impl Hooks {
    fn slow_step(&self) {
        let Some(pace) = &self.step_pace else {
            return;
        };
        let pace = pace.load(Ordering::SeqCst);
        if pace == 0 {
            return;
        }
        // Only the writer thread counts the steps down.
        if let Some(left) = &self.slow_steps {
            let had = left.load(Ordering::SeqCst);
            if had == 0 {
                return;
            }
            left.store(had - 1, Ordering::SeqCst);
        }
        thread::sleep(Duration::from_millis(pace));
    }

    pub(crate) fn before_slice(&self) {
        self.slow_step();
    }

    pub(crate) fn before_message(&self, backlog: bool) {
        if backlog {
            if let Some(steps) = &self.backlog_steps {
                steps.fetch_add(1, Ordering::SeqCst);
            }
        }
        if let Some(gate) = &self.gate {
            drop(gate.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
        }
        if let Some(freeze) = &self.freeze {
            while freeze.exists() {
                thread::sleep(Duration::from_millis(5));
            }
        }
        thread::sleep(self.pace);
        self.slow_step();
    }
}

/// The writer as the recording worker starts it, with a stop clock of its
/// own.
fn start_writer(
    temp_dir: &Path,
    data_dir: &Path,
    session_id: &str,
    source_rate: u32,
    trim_silence: bool,
) -> RecordingWriter {
    RecordingWriter::start(
        temp_dir,
        data_dir,
        session_id,
        source_rate,
        trim_silence,
        true,
        StopClock::default(),
    )
}

impl RecordingWriter {
    /// Queues a buffer captured just now.
    fn push_now(&mut self, samples: Vec<f32>) {
        self.push(samples, Instant::now());
    }
}

/// Short limits, so tests of a stuck writer are quick; the ones a test
/// does not exercise are long, so a slow runner never trips them.
fn quick() -> Timing {
    Timing {
        stall: Duration::from_millis(300),
        finish: Duration::from_secs(2),
        finish_cap: Duration::from_secs(4),
        moving: Duration::from_millis(300),
        pace_window: Duration::from_secs(60),
        queue_wait: Duration::from_millis(100),
        backlog: BACKLOG_LIMIT,
        lag: LAG_LIMIT,
        discard_wait: Duration::from_millis(300),
    }
}

struct Bench {
    _root: tempfile::TempDir,
    temp: PathBuf,
    data: PathBuf,
}

impl Bench {
    fn new(folder: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let temp = root.path().join(folder);
        let data = root.path().join("data");
        fs::create_dir_all(&temp).unwrap();
        fs::create_dir_all(&data).unwrap();
        Self {
            _root: root,
            temp,
            data,
        }
    }

    fn writer(
        &self,
        session: &str,
        rate: u32,
        trim: bool,
        timing: Timing,
        hooks: Hooks,
    ) -> RecordingWriter {
        RecordingWriter::spawn(
            WriterJob {
                paths: RecordingPaths::new(&self.temp, session),
                data_dir: self.data.clone(),
                session_id: session.to_string(),
                source_rate: rate,
                trim_silence: trim,
                mark_pending: true,
                limits: HeldLimits::for_rate(rate),
                shared: Shared::new(),
                hooks,
            },
            timing,
        )
    }

    fn failed(&self, session: &str) -> PathBuf {
        self.data.join("failed").join(format!("{session}.wav"))
    }
}

/// The same through the writer thread, the way a recording uses it.
#[test]
fn the_writer_thread_saves_the_same_wav() {
    let bench = Bench::new("recordings");
    let (_, samples) = fixtures(48_000).remove(0);
    let expected = whole_buffer(&bench.data, &samples, 48_000, true);
    let mut writer = start_writer(&bench.temp, &bench.data, "threaded", 48_000, true);
    for part in samples.chunks(441) {
        writer.push_now(part.to_vec());
    }
    let saved = writer.finish().unwrap();
    assert_eq!(saved.path, bench.temp.join("threaded.wav"));
    assert!(fs::read(&saved.path).unwrap() == expected);
    // With its marker, until its dictation's result reaches the person.
    assert_eq!(files_in(&bench.temp), ["threaded.pending", "threaded.wav"]);
}

/// A pause longer than [`HELD_IN_MEMORY_MS`] after speech goes to the
/// spool file, not memory, and comes back when speech follows.
#[test]
fn a_long_pause_is_held_on_disk_not_in_memory() {
    let rate = 48_000;
    let dir = tempfile::tempdir().unwrap();
    let paths = RecordingPaths::new(dir.path(), "pause");
    let mut file = RecordingFile::create(paths.clone(), rate, true).unwrap();
    file.push(&tone(rate, 1_000, 0.3)).unwrap();
    for part in room(rate, 30_000, 11).chunks(480) {
        file.push(part).unwrap();
    }
    let held = &file.stream.held;
    assert!(held.read.len() + held.tail.len() <= HeldLimits::for_rate(rate).memory);
    assert!(paths.spool.exists(), "the pause is spooled");
    assert!(held.len() > 29 * rate as usize, "held back: {}", held.len());
    file.push(&tone(rate, 500, 0.3)).unwrap();
    while file.has_backlog() {
        file.release_slice().unwrap();
    }
    assert_eq!(file.stream.held.len(), 0, "speech released the pause");
    let saved = file.finish().unwrap();
    assert!(!paths.spool.exists());
    let length = hound::WavReader::open(&saved.path).unwrap().duration();
    // 1 s, the 30 s pause and 0.5 s: speech to the last sample.
    assert_eq!(length, 16_000 * 31_500 / 1_000);
}

/// While a recording runs its file is a WAV of what was saved so far (up
/// to the last second), so a crash leaves something readable.
#[test]
fn the_file_is_readable_while_recording() {
    let dir = tempfile::tempdir().unwrap();
    let paths = RecordingPaths::new(dir.path(), "live");
    let mut file = RecordingFile::create(paths.clone(), 16_000, false).unwrap();
    file.push(&tone(16_000, 2_500, 0.3)).unwrap();
    let reader = hound::WavReader::open(&paths.partial).unwrap();
    assert!(reader.duration() >= 32_000, "{}", reader.duration());
    drop(reader);
    file.discard();
}

#[test]
fn discarding_deletes_the_files_at_once() {
    let bench = Bench::new("recordings");
    let mut writer = start_writer(&bench.temp, &bench.data, "gone", 48_000, true);
    writer.push_now(tone(48_000, 1_000, 0.3));
    // A pause long enough to be spooled.
    for part in room(48_000, 8_000, 12).chunks(4_800) {
        writer.push_now(part.to_vec());
    }
    writer.discard();
    assert!(
        files_in(&bench.temp).is_empty(),
        "{:?}",
        files_in(&bench.temp)
    );
    assert!(!bench.data.join("failed").exists());
}

/// A disk that fills up mid-recording: the writer says so, the stop gets
/// the usual recording error (no panic, no wait), what was saved is kept
/// with the failed recordings, and a discard still deletes everything.
#[test]
fn a_failed_write_fails_the_recording() {
    let bench = Bench::new(SIMULATE_DISK_FULL);
    let mut writer = start_writer(&bench.temp, &bench.data, "full", 16_000, false);
    for part in tone(16_000, 3_000, 0.3).chunks(160) {
        writer.push_now(part.to_vec());
    }
    wait_until("the failure", Duration::from_secs(10), || writer.failed());
    let error = writer.finish().unwrap_err();
    assert_eq!(error.code, "recording_failed");
    assert!(error.message.contains("No space left"), "{}", error.message);
    assert!(
        files_in(&bench.temp).is_empty(),
        "{:?}",
        files_in(&bench.temp)
    );
    let kept = hound::WavReader::open(bench.failed("full")).unwrap();
    assert!(kept.duration() >= 16_000 - 160, "{}", kept.duration());

    let mut writer = start_writer(
        &bench.temp,
        &bench.data,
        "full-then-cancelled",
        16_000,
        false,
    );
    for part in tone(16_000, 3_000, 0.3).chunks(160) {
        writer.push_now(part.to_vec());
    }
    writer.discard();
    assert!(
        files_in(&bench.temp).is_empty(),
        "{:?}",
        files_in(&bench.temp)
    );
    assert!(!bench.failed("full-then-cancelled").exists());
}

#[test]
fn a_folder_that_cannot_be_written_fails_the_recording() {
    let root = tempfile::tempdir().unwrap();
    let missing = root.path().join("no-such-folder");
    let mut writer = start_writer(&missing, root.path(), "nowhere", 48_000, true);
    writer.push_now(tone(48_000, 100, 0.3));
    let error = writer.finish().unwrap_err();
    assert_eq!(error.code, "recording_failed");
    let writer = start_writer(&missing, root.path(), "nowhere", 48_000, true);
    writer.discard();
}

/// The stop gives up on a writer that makes no progress: it answers with
/// the error at once, and when the writer gets there it keeps what was
/// saved with the failed recordings, never as a finished `<session>.wav`
/// no one collects.
#[test]
fn a_stop_that_gives_up_leaves_the_recording_with_the_failed_ones() {
    let bench = Bench::new("recordings");
    let gate = Arc::new(Mutex::new(()));
    let gated = Hooks {
        gate: Some(gate.clone()),
        ..Hooks::default()
    };
    let mut writer = bench.writer("slow", 16_000, false, quick(), gated);
    for part in tone(16_000, 1_500, 0.3).chunks(160) {
        writer.push_now(part.to_vec());
    }
    let shared = writer.shared.clone();
    wait_until("the first buffers written", Duration::from_secs(10), || {
        shared.progress.load(Ordering::SeqCst) >= 150
    });
    let held = gate.lock().unwrap();
    for part in tone(16_000, 1_000, 0.3).chunks(160) {
        writer.push_now(part.to_vec());
    }
    // The writer stays stuck until the gate opens below: the stop
    // answering at all, with the stall rule's error, is the proof it did
    // not wait for the writer.
    let error = writer.finish().unwrap_err();
    assert_eq!(error.code, "recording_failed");
    assert!(
        error.message.contains("did not keep up"),
        "{}",
        error.message
    );
    assert!(
        !bench.failed("slow").exists(),
        "kept before the writer moved"
    );

    drop(held);
    wait_until("the recording kept", Duration::from_secs(10), || {
        bench.failed("slow").exists() && files_in(&bench.temp).is_empty()
    });
    let kept = hound::WavReader::open(bench.failed("slow")).unwrap();
    assert!(kept.duration() >= 16_000, "{}", kept.duration());
}

/// The longest a stop waits for a writer that keeps moving is
/// [`FINISH_CAP`] (here 1 s, past a 0.2 s limit): it answers with the cap's
/// error while the writer is still far from done (it needs 10 s for what
/// is queued). The writer then keeps the recording with the failed ones.
#[test]
fn a_stop_waits_no_longer_than_the_cap() {
    let bench = Bench::new("recordings");
    let timing = Timing {
        stall: Duration::from_secs(60),
        finish: Duration::from_millis(200),
        finish_cap: Duration::from_secs(1),
        moving: Duration::from_secs(60),
        ..quick()
    };
    // A slow disk that keeps moving: a buffer every 100 ms.
    let slow = Hooks {
        pace: Duration::from_millis(100),
        ..Hooks::default()
    };
    let mut writer = bench.writer("limit", 16_000, false, timing, slow);
    for part in tone(16_000, 1_000, 0.3).chunks(160) {
        writer.push_now(part.to_vec());
    }
    let shared = writer.shared.clone();
    let error = writer.finish().unwrap_err();
    let done = shared.progress.load(Ordering::SeqCst);
    assert!(
        error.message.contains("longer than 1 s"),
        "{}",
        error.message
    );
    assert!(done > 0, "the writer was moving");
    assert!(done < 100, "the stop waited for the writer ({done} of 100)");
    wait_until("the recording kept", Duration::from_secs(20), || {
        bench.failed("limit").exists() && files_in(&bench.temp).is_empty()
    });
}

/// The speech after a 20 s pause at 48 kHz (`rate`) and the stop reach the
/// writer together, so the finish releases the whole pause from the spool
/// file: 59 slices, each `slice_pace` long here. Returns the stop's answer
/// and the bytes the same audio makes as a whole buffer.
fn finish_a_long_release(
    bench: &Bench,
    name: &str,
    timing: Timing,
    slice_pace: Duration,
    slow_steps: Option<u64>,
) -> (Reply, Vec<u8>) {
    let rate = 48_000;
    let before = joined(vec![tone(rate, 1_000, 0.3), room(rate, 20_000, 130)]);
    let speech = tone(rate, 500, 0.3);
    let samples = joined(vec![before.clone(), speech.clone()]);
    let expected = whole_buffer(&bench.data, &samples, rate, true);
    let gate = Arc::new(Mutex::new(()));
    let step_pace = Arc::new(AtomicU64::new(0));
    let slow = Hooks {
        gate: Some(gate.clone()),
        step_pace: Some(step_pace.clone()),
        slow_steps: slow_steps.map(|steps| Arc::new(AtomicU64::new(steps))),
        ..Hooks::default()
    };
    let mut writer = bench.writer(name, rate, true, timing, slow);
    for part in before.chunks(480) {
        writer.push_now(part.to_vec());
    }
    wait_until("the pause held back", Duration::from_secs(20), || {
        backlog_of(&writer) == (0, 0)
    });
    let held = gate.lock().unwrap();
    // Each buffer of speech releases a slice too: from here every step of
    // the writer is slow, whether a buffer or a slice.
    step_pace.store(slice_pace.as_millis() as u64, Ordering::SeqCst);
    for part in speech.chunks(480) {
        writer.push_now(part.to_vec());
    }
    let queue = writer.queue.clone().unwrap();
    let stop = thread::spawn(move || writer.finish());
    // The first buffer of speech is at the gate; the rest and the stop's
    // message are queued behind it.
    wait_until("the stop asked", Duration::from_secs(20), || {
        queue.len() == speech.len() / 480
    });
    drop(queue);
    drop(held);
    (stop.join().unwrap(), expected)
}

/// Speech after a long pause, then a quick stop, on a slow disk: the
/// finish (59 slices of 20 ms here, at least 1.2 s) runs far past the
/// stop's limit (here 0.3 s). The writer keeps moving, so the stop waits
/// for it, and the recording is saved, byte for byte the same, instead of
/// going to the failed ones. The pace estimate runs (over 0.3 s) but
/// says about 1.2 s against a 60 s cap, and the moving rule is out of
/// reach (60 s), so how long the writer is held first, or how fast the
/// runner is, does not matter.
#[test]
fn a_finish_that_keeps_moving_outlasts_the_limit() {
    let bench = Bench::new("recordings");
    let timing = Timing {
        stall: Duration::from_secs(60),
        finish: Duration::from_millis(300),
        finish_cap: Duration::from_secs(60),
        moving: Duration::from_secs(60),
        pace_window: Duration::from_millis(300),
        ..quick()
    };
    let (reply, expected) = finish_a_long_release(
        &bench,
        "slow-finish",
        timing,
        Duration::from_millis(20),
        None,
    );
    let saved = reply.unwrap();
    assert!(
        fs::read(&saved.path).unwrap() == expected,
        "the slow finish saved a different file"
    );
}

/// A disk slow for the first steps of the finish (a scan of the spool file
/// as it opens, a disk waking), then fast: the first steps alone would say
/// the rest takes far past the cap (3 steps of 300 ms with about 60 to go:
/// about 17 s against 12 s), but nothing is judged before the stop's limit
/// (3 s, well after the 0.9 s of slow steps), and from then the pace of
/// the last window is the fast one. The recording is saved, byte for byte
/// the same. The fast part has 9 s to spare for a busy runner.
#[test]
fn a_slow_first_second_then_a_fast_disk_saves() {
    let bench = Bench::new("recordings");
    let timing = Timing {
        stall: Duration::from_secs(60),
        finish: Duration::from_secs(3),
        finish_cap: Duration::from_secs(12),
        moving: Duration::from_secs(60),
        pace_window: Duration::from_millis(300),
        ..quick()
    };
    let (reply, expected) = finish_a_long_release(
        &bench,
        "slow-start",
        timing,
        Duration::from_millis(300),
        Some(3),
    );
    let saved = reply.unwrap();
    assert!(
        fs::read(&saved.path).unwrap() == expected,
        "the finish saved a different file"
    );
}

/// A finish whose pace says it would not be done by the cap (59 slices of
/// 100 ms, at least 5.9 s, against a 2 s cap) ends once past the stop's
/// limit (0.3 s) every estimate for a whole window (0.3 s) says so, not at
/// the cap, and the
/// writer keeps the whole recording with the failed ones. A slower runner
/// only makes the estimate longer.
#[test]
fn a_finish_that_cannot_make_the_cap_ends_at_once() {
    let bench = Bench::new("recordings");
    let timing = Timing {
        stall: Duration::from_secs(60),
        finish: Duration::from_millis(300),
        finish_cap: Duration::from_secs(2),
        moving: Duration::from_secs(60),
        pace_window: Duration::from_millis(300),
        ..quick()
    };
    let (reply, expected) =
        finish_a_long_release(&bench, "hopeless", timing, Duration::from_millis(100), None);
    let error = reply.unwrap_err();
    assert!(error.message.contains("would take"), "{}", error.message);
    wait_until("the recording kept", Duration::from_secs(30), || {
        bench.failed("hopeless").exists() && files_in(&bench.temp).is_empty()
    });
    assert!(
        fs::read(bench.failed("hopeless")).unwrap() == expected,
        "the kept recording is not the whole of it"
    );
}

/// Past the stop's limit only a writer that keeps moving is waited for:
/// one that stops (here held still) fails the stop once it made no
/// progress for [`FINISH_MOVING`] (here 0.3 s), with the limit's error, not
/// at the cap (60 s) or the stall rule (60 s).
#[test]
fn a_finish_past_the_limit_ends_once_the_writer_stops_moving() {
    let bench = Bench::new("recordings");
    let timing = Timing {
        stall: Duration::from_secs(60),
        finish: Duration::from_millis(200),
        finish_cap: Duration::from_secs(60),
        moving: Duration::from_millis(300),
        ..quick()
    };
    let gate = Arc::new(Mutex::new(()));
    let gated = Hooks {
        gate: Some(gate.clone()),
        ..Hooks::default()
    };
    let mut writer = bench.writer("still", 16_000, false, timing, gated);
    for part in tone(16_000, 1_000, 0.3).chunks(160) {
        writer.push_now(part.to_vec());
    }
    wait_until("the first second written", Duration::from_secs(20), || {
        backlog_of(&writer) == (0, 0)
    });
    let held = gate.lock().unwrap();
    writer.push_now(tone(16_000, 10, 0.3));
    let error = writer.finish().unwrap_err();
    assert!(
        error.message.contains("longer than 0.2 s"),
        "{}",
        error.message
    );
    drop(held);
    wait_until("the recording kept", Duration::from_secs(20), || {
        bench.failed("still").exists() && files_in(&bench.temp).is_empty()
    });
}

/// The audio queued for the writer: buffers and samples.
fn backlog_of(writer: &RecordingWriter) -> (usize, usize) {
    let backlog = writer.shared.backlog();
    (backlog.buffers, backlog.samples)
}

/// A disk that stops answering mid-recording (an antivirus scan, a disk
/// waking up) for 30 s of audio, far past the stall rule (here 0.3 s): the
/// recording carries on, the audio waits in memory, the worker is never
/// held up past the first [`QUEUE_WAIT`], and when the disk comes back
/// the writer works through it all: the WAV is the same, byte for byte, as
/// with a disk that never stopped, and nothing waits in memory any more.
#[test]
fn a_disk_frozen_for_30_s_loses_nothing() {
    let rate = 48_000;
    let bench = Bench::new("recordings");
    let before = joined(vec![
        room(rate, 600, 120),
        tone(rate, 2_000, 0.3),
        room(rate, 400, 121),
    ]);
    // What the microphone sends while the disk does not answer: speech,
    // pauses (one long enough for the spool file) and speech again.
    let frozen = joined(vec![
        tone(rate, 8_000, 0.3),
        room(rate, 7_000, 122),
        tone(rate, 10_000, 0.2),
        room(rate, 1_000, 123),
        tone(rate, 4_000, 0.4),
    ]);
    let after = joined(vec![tone(rate, 1_500, 0.3), room(rate, 1_000, 124)]);
    let samples = joined(vec![before.clone(), frozen.clone(), after.clone()]);
    assert_eq!(frozen.len(), rate as usize * 30);
    let expected = whole_buffer(&bench.data, &samples, rate, true);

    let gate = Arc::new(Mutex::new(()));
    let gated = Hooks {
        gate: Some(gate.clone()),
        ..Hooks::default()
    };
    let mut writer = bench.writer("frozen", rate, true, quick(), gated);
    for part in before.chunks(480) {
        writer.push_now(part.to_vec());
    }
    wait_until("the writer caught up", Duration::from_secs(20), || {
        backlog_of(&writer).0 == 0
    });

    let held = gate.lock().unwrap();
    for part in frozen.chunks(480) {
        writer.push_now(part.to_vec());
    }
    assert!(
        !writer.failed(),
        "a disk frozen for 30 s failed the recording"
    );
    let (buffers, waiting) = backlog_of(&writer);
    assert_eq!(buffers, frozen.len() / 480, "every buffer waits in memory");
    assert_eq!(waiting, frozen.len());
    // In wall time too the disk stays frozen past the stall rule.
    thread::sleep(quick().stall * 2);
    drop(held);

    for part in after.chunks(480) {
        writer.push_now(part.to_vec());
    }
    wait_until(
        "the writer caught up again",
        Duration::from_secs(60),
        || backlog_of(&writer) == (0, 0),
    );
    let saved = writer.finish().unwrap();
    assert!(
        fs::read(&saved.path).unwrap() == expected,
        "the frozen recording differs from the unfrozen one"
    );
}

/// A disk that does not come back: the recording fails once more than
/// [`BACKLOG_LIMIT`] (here 4 s) of audio waits for it, the stop answers at
/// once with the error, and when the disk comes back the writer writes
/// everything that waited and keeps it with the failed recordings.
#[test]
fn a_disk_frozen_past_the_backlog_limit_fails_and_keeps_what_waited() {
    let bench = Bench::new("recordings");
    let timing = Timing {
        backlog: Duration::from_secs(4),
        ..quick()
    };
    let gate = Arc::new(Mutex::new(()));
    let gated = Hooks {
        gate: Some(gate.clone()),
        ..Hooks::default()
    };
    let mut writer = bench.writer("lost-disk", 16_000, false, timing, gated);
    let audio = tone(16_000, 10_000, 0.3);
    let (written, rest) = audio.split_at(16_000);
    for part in written.chunks(160) {
        writer.push_now(part.to_vec());
    }
    wait_until("the first second written", Duration::from_secs(20), || {
        backlog_of(&writer).0 == 0
    });
    let held = gate.lock().unwrap();
    let mut pushed = 0;
    for part in rest.chunks(160) {
        if writer.failed() {
            break;
        }
        writer.push_now(part.to_vec());
        pushed += 1;
    }
    assert!(
        writer.failed(),
        "a disk that never came back kept the recording going"
    );
    // 400 buffers of 10 ms make the 4 s; the next one fails it.
    assert_eq!(pushed, 401);
    assert_eq!(backlog_of(&writer), (400, 64_000));
    let error = writer.finish().unwrap_err();
    assert_eq!(error.code, "recording_failed");
    assert!(
        error.message.contains("waited for the disk"),
        "{}",
        error.message
    );
    assert!(
        !bench.failed("lost-disk").exists(),
        "kept before the disk came back"
    );

    drop(held);
    wait_until("the recording kept", Duration::from_secs(20), || {
        bench.failed("lost-disk").exists() && files_in(&bench.temp).is_empty()
    });
    let kept = hound::WavReader::open(bench.failed("lost-disk")).unwrap();
    // The first second and the 4 s that waited: nothing that reached the
    // writer is lost.
    assert_eq!(kept.duration(), 16_000 * 5);
}

/// A disk that keeps moving but slower than the microphone is not taken
/// for a freeze: once the backlog built up while the writer moved passes
/// [`LAG_LIMIT`] (here 1 s), the recording fails at once as behind the
/// microphone, long before the 120 s a frozen disk may take, and every
/// buffer that was queued is written into the failed recordings. Here the
/// writer takes a buffer every 10 ms while the microphone's buffers, all
/// captured long ago, arrive as fast as the test can send them.
#[test]
fn a_disk_slower_than_the_microphone_fails_the_recording_early() {
    let bench = Bench::new("recordings");
    let timing = Timing {
        stall: Duration::from_secs(60),
        lag: Duration::from_secs(1),
        ..quick()
    };
    let trickle = Hooks {
        pace: Duration::from_millis(10),
        ..Hooks::default()
    };
    let mut writer = bench.writer("slow-disk", 16_000, false, timing, trickle);
    let captured = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .expect("a clock that has run for a second");
    let mut queued = 0;
    for part in tone(16_000, 60_000, 0.3).chunks(160) {
        writer.push(part.to_vec(), captured);
        if writer.failed() {
            break;
        }
        queued += 1;
    }
    assert!(
        writer.failed(),
        "a disk slower than the microphone was waited for"
    );
    // At least the 1 s of lag was queued, and far less than the 120 s a
    // frozen disk may hold.
    assert!((100..6_000).contains(&queued), "{queued} buffers queued");
    let error = writer.finish().unwrap_err();
    assert!(
        error.message.contains("behind the microphone"),
        "{}",
        error.message
    );
    wait_until("the recording kept", Duration::from_secs(60), || {
        bench.failed("slow-disk").exists() && files_in(&bench.temp).is_empty()
    });
    let kept = hound::WavReader::open(bench.failed("slow-disk")).unwrap();
    assert_eq!(kept.duration() as usize, queued * 160);
}

/// The stop gives up while the writer is already finishing the file: the
/// writer, when it gets to the rename, keeps the file with the failed
/// recordings instead.
#[test]
fn a_stop_that_gives_up_during_the_finish_never_leaves_a_saved_file() {
    let bench = Bench::new("recordings");
    // Only the finish limit can end the wait (the stall rule could too,
    // as the writer sleeps before the rename, so it is set out of reach).
    let timing = Timing {
        stall: Duration::from_secs(60),
        finish: Duration::from_millis(300),
        ..quick()
    };
    let late = Hooks {
        before_rename: Duration::from_millis(800),
        ..Hooks::default()
    };
    let mut writer = bench.writer("late", 16_000, false, timing, late);
    writer.push_now(tone(16_000, 1_000, 0.3));
    let error = writer.finish().unwrap_err();
    assert!(error.message.contains("longer than"), "{}", error.message);
    wait_until("the recording kept", Duration::from_secs(10), || {
        bench.failed("late").exists() && files_in(&bench.temp).is_empty()
    });
    thread::sleep(Duration::from_millis(300));
    assert!(
        files_in(&bench.temp).is_empty(),
        "{:?}",
        files_in(&bench.temp)
    );
    assert_eq!(
        hound::WavReader::open(bench.failed("late"))
            .unwrap()
            .duration(),
        16_000
    );
}

/// Speech after a long pause releases it a slice at a time between the
/// buffers that keep coming, so the queue keeps moving and the stall rule
/// never fails a recording whose writer is busy, not stuck: the writer
/// takes many turns while the released pause waits (one turn per
/// [`RELEASE_SLICE`]; all in one turn, it would take none), and the file
/// is the same.
#[test]
fn a_long_pause_released_by_speech_does_not_stall_the_queue() {
    let bench = Bench::new("recordings");
    let rate = 48_000;
    let samples = joined(vec![
        tone(rate, 1_000, 0.3),
        room(rate, 50_000, 110),
        tone(rate, 3_000, 0.3),
        room(rate, 500, 111),
    ]);
    let expected = whole_buffer(&bench.data, &samples, rate, true);
    let steps = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counting = Hooks {
        backlog_steps: Some(steps.clone()),
        ..Hooks::default()
    };
    // The proof is the count of turns and the file's bytes, not the time, so
    // every limit a busy PC's disk could meet is out of reach.
    let timing = Timing {
        stall: Duration::from_secs(60),
        finish: Duration::from_secs(60),
        finish_cap: Duration::from_secs(60),
        lag: BACKLOG_LIMIT,
        ..quick()
    };
    let mut writer = bench.writer("backlog", rate, true, timing, counting);
    for part in samples.chunks(480) {
        writer.push_now(part.to_vec());
    }
    let saved = writer.finish().unwrap();
    assert!(fs::read(saved.path).unwrap() == expected);
    // The pause is 2.4 million samples: about 145 slices of 16,384. A
    // fixed floor, so a change to the slice size can't make this pass.
    let steps = steps.load(Ordering::SeqCst);
    assert!(steps >= 40, "{steps} turns while the pause waited");
}

/// A cancel while the disk does not answer: the files are gone at once,
/// and the writer, when it gets going again, writes nothing more of what
/// waited for it and deletes whatever it still had.
#[test]
fn a_cancel_while_the_disk_is_stalled_leaves_nothing() {
    let bench = Bench::new("recordings");
    let gate = Arc::new(Mutex::new(()));
    let held = gate.lock().unwrap();
    let gated = Hooks {
        gate: Some(gate.clone()),
        ..Hooks::default()
    };
    let mut writer = bench.writer("stalled", 48_000, true, quick(), gated);
    writer.push_now(tone(48_000, 1_000, 0.3));
    // A long pause queued behind: would be spooled.
    for part in room(48_000, 8_000, 90).chunks(480) {
        writer.push_now(part.to_vec());
    }
    assert!(!writer.failed(), "a stalled disk failed the recording");
    assert!(
        backlog_of(&writer).0 > WRITER_QUEUE,
        "the pause waits in memory"
    );
    writer.discard();
    drop(held);
    wait_until("the files gone", Duration::from_secs(10), || {
        files_in(&bench.temp).is_empty()
    });
    thread::sleep(Duration::from_millis(300));
    assert!(
        files_in(&bench.temp).is_empty(),
        "{:?}",
        files_in(&bench.temp)
    );
    assert!(!bench.data.join("failed").exists());
}

/// A writer that panics: the stop gets the usual error, and what was saved
/// is kept with the failed recordings.
#[test]
fn a_writer_that_panics_fails_the_recording_and_keeps_it() {
    let bench = Bench::new(SIMULATE_WRITER_PANIC);
    let mut writer = bench.writer("panics", 16_000, false, quick(), Hooks::default());
    for part in tone(16_000, 3_000, 0.3).chunks(160) {
        writer.push_now(part.to_vec());
    }
    let error = writer.finish().unwrap_err();
    assert_eq!(error.code, "recording_failed");
    assert!(
        files_in(&bench.temp).is_empty(),
        "{:?}",
        files_in(&bench.temp)
    );
    let kept = hound::WavReader::open(bench.failed("panics")).unwrap();
    assert!(kept.duration() >= 16_000, "{}", kept.duration());
}

/// Another program has the file for a moment at the stop: tried again.
#[test]
fn a_rename_that_is_busy_for_a_moment_is_tried_again() {
    let bench = Bench::new(SIMULATE_RENAME_BUSY);
    let mut writer = start_writer(&bench.temp, &bench.data, "busy", 16_000, false);
    writer.push_now(tone(16_000, 1_000, 0.3));
    let saved = writer.finish().unwrap();
    assert_eq!(saved.path, bench.temp.join("busy.wav"));
    assert_eq!(files_in(&bench.temp), ["busy.pending", "busy.wav"]);
}

/// The rename fails for good: the stop gets an error, and the recording is
/// kept with the failed recordings, not left for the next start.
#[test]
fn a_rename_that_keeps_failing_keeps_the_recording() {
    let bench = Bench::new(SIMULATE_RENAME_FAILS);
    let mut writer = start_writer(&bench.temp, &bench.data, "stuck", 16_000, false);
    writer.push_now(tone(16_000, 1_000, 0.3));
    let error = writer.finish().unwrap_err();
    assert_eq!(error.code, "recording_failed");
    assert!(
        error.message.contains("could not be renamed"),
        "{}",
        error.message
    );
    assert!(
        error.message.contains("kept with the failed recordings"),
        "{}",
        error.message
    );
    assert!(
        files_in(&bench.temp).is_empty(),
        "{:?}",
        files_in(&bench.temp)
    );
    let kept = hound::WavReader::open(bench.failed("stuck")).unwrap();
    assert_eq!(kept.duration(), 16_000);
}

/// A finished recording, last written at `at` (set explicitly: no file
/// system clock is relied on). Returns its bytes.
fn finished_wav(temp: &Path, name: &str, at: SystemTime) -> Vec<u8> {
    let mut file = RecordingFile::create(RecordingPaths::new(temp, name), 16_000, false).unwrap();
    file.push(&tone(16_000, 1_000, 0.3)).unwrap();
    let saved = file.finish().unwrap().path;
    set_modified(&saved, at);
    fs::read(saved).unwrap()
}

fn set_modified(path: &Path, at: SystemTime) {
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(at)
        .unwrap();
}

/// Marks `<name>.wav` in `temp` as a dictation's recording waiting for its
/// result, as the writer does before the final name.
fn mark(temp: &Path, name: &str) {
    fs::write(pending_marker(temp, name), b"").unwrap();
}

/// A dictation's finished recording whose result never reached the person
/// (Scribe quit or crashed between the stop and the result), older than the
/// margin: the next start keeps it with the failed recordings, byte for
/// byte, so the sweep of old temp files never deletes it, and its marker
/// goes. Even an empty one is kept, not deleted. Left alone: every WAV
/// without a marker (what older versions leave, `<uuid>.wav` test clips,
/// copies and leftovers alike, a leftover of a dictation that delivered, a
/// "Transcribe anyway" copy, a test clip, a live segment file), and a
/// marked one finished within the margin (another Scribe may still be
/// transcribing it). Here the next start is an hour after these files were
/// made.
#[test]
fn a_finished_recording_never_transcribed_is_kept_at_the_next_start() {
    let bench = Bench::new("recordings");
    let (temp, data) = (&bench.temp, &bench.data);
    let started = SystemTime::now() + Duration::from_secs(60 * 60);
    let long_ago = started - ORPHAN_MARGIN - Duration::from_secs(60);
    let orphan = finished_wav(temp, "orphan", long_ago);
    mark(temp, "orphan");
    // Unmarked: an older version's file, a pasted leftover, a copy, a test
    // clip and a segment.
    let old_version = "0b9f4c1e-7a51-4c55-9d43-1f0e6f2a8c11";
    finished_wav(temp, old_version, long_ago);
    finished_wav(temp, "pasted", long_ago);
    let copy = format!("{COPY_PREFIX}anyway");
    finished_wav(temp, &copy, long_ago);
    let test_clip = format!("{TEST_CLIP_PREFIX}clip");
    finished_wav(temp, &test_clip, long_ago);
    let segment = temp.join("orphan-segment-0.wav");
    fs::write(&segment, b"RIFF-segment").unwrap();
    set_modified(&segment, long_ago);
    // Marked, finished 10 minutes before the start: maybe still being
    // transcribed.
    finished_wav(temp, "young", started - Duration::from_secs(10 * 60));
    mark(temp, "young");
    let empty = temp.join("empty.wav");
    fs::write(&empty, b"").unwrap();
    set_modified(&empty, long_ago);
    mark(temp, "empty");

    let kept = keep_interrupted_recordings(temp, data, None, started);

    assert_eq!(kept, 2, "the orphan and the empty one");
    assert_eq!(fs::read(bench.failed("orphan")).unwrap(), orphan);
    assert!(
        bench.failed("empty").exists(),
        "an empty one is kept, not deleted"
    );
    assert_eq!(files_in(&data.join("failed")), ["empty.wav", "orphan.wav"]);
    assert_eq!(
        files_in(temp),
        [
            format!("{old_version}.wav"),
            format!("{copy}.wav"),
            "orphan-segment-0.wav".to_string(),
            "pasted.wav".to_string(),
            format!("{test_clip}.wav"),
            "young.pending".to_string(),
            "young.wav".to_string(),
        ]
    );

    // A later start, past the margin: the young one is kept too.
    let later = started + ORPHAN_MARGIN;
    assert_eq!(keep_interrupted_recordings(temp, data, None, later), 1);
    assert!(bench.failed("young").exists());
    assert!(!temp.join("young.pending").exists());
}

/// A marked file made during this run is never taken, whatever its
/// modified time says: its creation time is after the start. Checked where
/// the file system keeps creation times.
#[test]
fn a_file_made_during_this_run_is_never_taken() {
    let bench = Bench::new("recordings");
    let (temp, data) = (&bench.temp, &bench.data);
    let started = SystemTime::now() - Duration::from_secs(1);
    finished_wav(
        temp,
        "copied",
        started - Duration::from_secs(2 * 24 * 60 * 60),
    );
    mark(temp, "copied");
    if fs::metadata(temp.join("copied.wav"))
        .unwrap()
        .created()
        .is_err()
    {
        return;
    }

    assert_eq!(keep_interrupted_recordings(temp, data, None, started), 0);
    assert_eq!(files_in(temp), ["copied.pending", "copied.wav"]);
}

/// A marker that cannot be written is tried exactly once more: written on
/// the second try, or given up after it, never more tries and never a
/// failed recording.
#[test]
fn a_marker_that_fails_is_tried_once_more() {
    let pending = Path::new("session.pending");
    for (fails, written, tries) in [(0, true, 1), (1, true, 2), (5, false, 2)] {
        let mut calls = 0;
        let marked = mark_pending_or_log(pending, "session", |_| {
            calls += 1;
            if calls <= fails {
                Err(io::Error::other("disk busy"))
            } else {
                Ok(())
            }
        });
        assert_eq!(marked, written, "{fails} failures");
        assert_eq!(calls, tries, "{fails} failures");
    }
}

/// The writer marks a dictation's recording before its final name: a
/// finished `<session>.wav` never exists without its marker. A test clip's
/// is never marked. A discard removes the marker with the files.
#[test]
fn a_dictation_s_finished_recording_is_marked_and_a_test_clip_s_is_not() {
    let bench = Bench::new("recordings");
    let (temp, data) = (&bench.temp, &bench.data);
    for (session, dictation) in [("dictation", true), ("clip", false)] {
        let mut writer = RecordingWriter::start(
            temp,
            data,
            session,
            16_000,
            false,
            dictation,
            StopClock::default(),
        );
        writer.push_now(tone(16_000, 1_000, 0.3));
        writer.finish().unwrap();
    }
    assert_eq!(
        files_in(temp),
        ["clip.wav", "dictation.pending", "dictation.wav"]
    );

    let mut writer = start_writer(temp, data, "cancelled", 16_000, false);
    writer.push_now(tone(16_000, 1_000, 0.3));
    writer.discard();
    assert_eq!(
        files_in(temp),
        ["clip.wav", "dictation.pending", "dictation.wav"]
    );
}

/// A crash after the marker but before the final name leaves the marker
/// beside the `.partial.wav`: the next start keeps the partial file and
/// removes the marker with it.
#[test]
fn a_crash_between_the_marker_and_the_rename_keeps_the_recording() {
    let bench = Bench::new("recordings");
    let (temp, data) = (&bench.temp, &bench.data);
    let mut file =
        RecordingFile::create(RecordingPaths::new(temp, "between"), 16_000, false).unwrap();
    file.push(&tone(16_000, 1_000, 0.3)).unwrap();
    let completed = file.complete().map_err(|(error, _)| error).unwrap();
    mark_pending(&completed.paths.pending).unwrap();
    drop(completed);

    assert_eq!(
        keep_interrupted_recordings(temp, data, None, SystemTime::now()),
        1
    );
    assert!(bench.failed("between").exists());
    assert!(files_in(temp).is_empty());
}

/// Nothing unmarked reaches the failed recordings, so their limit of 20
/// never drops a real failed recording for files older versions left.
#[test]
fn unmarked_files_never_crowd_out_failed_recordings() {
    let bench = Bench::new("recordings");
    let (temp, data) = (&bench.temp, &bench.data);
    let failed = data.join("failed");
    fs::create_dir_all(&failed).unwrap();
    fs::write(failed.join("real.wav"), b"RIFF-real").unwrap();
    let started = SystemTime::now() + Duration::from_secs(60 * 60);
    let long_ago = started - Duration::from_secs(2 * 24 * 60 * 60);
    for n in 0..25 {
        finished_wav(temp, &format!("old-{n}"), long_ago);
    }

    assert_eq!(keep_interrupted_recordings(temp, data, None, started), 0);
    assert_eq!(files_in(&failed), ["real.wav"]);
    assert_eq!(files_in(temp).len(), 25);
}

/// The failed recordings are never written over: a session kept twice
/// gets the next free name.
#[test]
fn a_failed_recording_is_never_written_over() {
    let bench = Bench::new("recordings");
    let (temp, data) = (&bench.temp, &bench.data);
    let first = finished_wav(temp, "twice", SystemTime::now());
    crate::dictation::move_to_failed_recordings(data, &temp.join("twice.wav"), "twice").unwrap();
    let second = finished_wav(temp, "twice", SystemTime::now());
    let target =
        crate::dictation::move_to_failed_recordings(data, &temp.join("twice.wav"), "twice")
            .unwrap();
    assert_eq!(target, data.join("failed").join("twice-1.wav"));
    assert_eq!(fs::read(bench.failed("twice")).unwrap(), first);
    assert_eq!(fs::read(target).unwrap(), second);
}

/// A kill mid-recording: the next start keeps the file with the failed
/// recordings, everything that reached the disk in it; leaves a recording
/// that is running now alone; drops spool files and files with no audio.
#[test]
fn a_recording_left_by_a_kill_is_kept_at_the_next_start() {
    let bench = Bench::new("recordings");
    let (temp, data) = (&bench.temp, &bench.data);

    let mut file =
        RecordingFile::create(RecordingPaths::new(temp, "killed"), 16_000, false).unwrap();
    file.push(&tone(16_000, 2_300, 0.3)).unwrap();
    file.kill();
    let mut running =
        RecordingFile::create(RecordingPaths::new(temp, "running"), 16_000, false).unwrap();
    running.push(&tone(16_000, 200, 0.3)).unwrap();
    // Killed before any audio: a header alone.
    drop(RecordingFile::create(RecordingPaths::new(temp, "empty"), 16_000, false).unwrap());
    fs::write(temp.join("old.partial.spool"), b"held").unwrap();

    let kept = keep_interrupted_recordings(temp, data, Some("running"), SystemTime::now());

    assert_eq!(kept, 1);
    let reader = hound::WavReader::open(bench.failed("killed")).unwrap();
    // Up to the last header update; the kill lost what was buffered.
    assert!(reader.duration() >= 32_000, "{}", reader.duration());
    assert_eq!(
        files_in(temp),
        ["running.partial.wav"],
        "only the running recording stays"
    );
    running.discard();
}

/// A recording another Scribe sharing the folder is making (or this one,
/// started between the start's look at what is active and its look at
/// the folder) is left alone, its spool file too.
#[test]
fn the_start_leaves_a_recording_someone_has_open_alone() {
    let bench = Bench::new("recordings");
    let rate = 48_000;
    let mut other =
        RecordingFile::create(RecordingPaths::new(&bench.temp, "other"), rate, true).unwrap();
    other.push(&tone(rate, 1_000, 0.3)).unwrap();
    for part in room(rate, 8_000, 100).chunks(480) {
        other.push(part).unwrap();
    }
    assert_eq!(
        files_in(&bench.temp),
        ["other.partial.spool", "other.partial.wav"]
    );

    assert_eq!(
        keep_interrupted_recordings(&bench.temp, &bench.data, None, SystemTime::now()),
        0
    );

    assert_eq!(
        files_in(&bench.temp),
        ["other.partial.spool", "other.partial.wav"]
    );
    assert!(!bench.data.join("failed").exists());
    other.discard();
    assert!(files_in(&bench.temp).is_empty());
}
