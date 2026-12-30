//! Saved phrases: writing them while they are spoken, and finding the ones a
//! crash left behind.
//!
//! A phrase is one file, `audio/<local day>/<start in UTC>-<id>.opus`, under
//! the folder for all-day listening. It has that name from its first byte;
//! whether it was finished is in the file itself. So a phrase that was never
//! reported is found by its id, which the caller doesn't know yet
//! ([`recover`]).

use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use chrono::NaiveDate;
use uuid::Uuid;

use crate::{
    cutter::{Cut, Ended, Rules, Why},
    detector::{Scorer, WINDOW},
    disk::Disk,
    opus_file::{self, extent, mend, OpusWriter},
    time::{day, micros_to_samples, samples_to_micros, Clock, Time},
};

/// A saved phrase, as plain data for the database.
#[derive(Debug, Clone, PartialEq)]
pub struct Phrase {
    pub id: Uuid,
    pub start: Time,
    /// The end of its last sample. `end` minus `start` is the length of its
    /// sound.
    pub end: Time,
    /// Seconds the local time was ahead of UTC at the start.
    pub utc_offset: i32,
    /// Its file, below the folder, with `/` between the parts.
    pub path: String,
    /// Bytes on disk.
    pub size: u64,
    /// The voice detector's highest score in it, 0 to 1.
    pub peak: f32,
    /// How long the detector was sure of a voice ([`Rules::text`]).
    pub voice: Duration,
    /// Whether it was sure at any moment. If not, the phrase is faint sound:
    /// something to play, without text.
    pub worth_text: bool,
    pub ended: EndedBy,
}

/// Why a phrase ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndedBy {
    /// Nobody spoke for a while.
    Pause,
    /// It reached the longest length. The next phrase goes on with the very
    /// next sample.
    Longest,
    /// Listening stopped, or the caller asked for the phrase now.
    Asked,
    /// The disk took no more. What came after is in a gap.
    Disk,
    /// Scribe ended without finishing it, and [`recover`] did.
    Crash,
}

struct Open {
    writer: OpusWriter,
    id: Uuid,
    path: String,
    first: u64,
    start: Time,
    /// The disk refused something: only what was saved before counts.
    broken: bool,
}

/// Turns what the cutter says into files.
pub(crate) struct Saver {
    folder: PathBuf,
    disk: Arc<dyn Disk>,
    clock: Arc<dyn Clock>,
    text: f32,
    open: Option<Open>,
    /// The phrase before a cut at the longest length. It ends only after the
    /// next one has the sound that is taken from it, so that a crash in
    /// between loses nothing.
    closing: Option<(Open, Ended)>,
    /// The last phrase's end, as a sample and as a time.
    last: Option<(u64, Time)>,
    /// Something could not be written: no new phrase is begun.
    failed: bool,
    /// The first moment that is on no disk, until it is taken.
    unsaved: Option<Time>,
}

impl Saver {
    pub fn new(folder: &Path, disk: Arc<dyn Disk>, clock: Arc<dyn Clock>, rules: &Rules) -> Self {
        Self {
            folder: folder.to_path_buf(),
            disk,
            clock,
            text: rules.text,
            open: None,
            closing: None,
            last: None,
            failed: false,
            unsaved: None,
        }
    }

    /// The stream's samples have new times from here on, none before
    /// `earliest`.
    pub fn break_time(&mut self, earliest: Option<Time>) {
        self.last = earliest.map(|time| (u64::MAX, time));
    }

    /// The end of the last phrase.
    pub fn last_end(&self) -> Option<Time> {
        self.last.map(|(_, time)| time)
    }

    /// Since when nothing could be saved, told once.
    pub fn take_unsaved(&mut self) -> Option<Time> {
        self.unsaved.take()
    }

    /// `time_of` tells when a sample of the stream was heard.
    pub fn handle(
        &mut self,
        cut: Cut,
        time_of: &dyn Fn(u64) -> Time,
        phrases: &mut dyn FnMut(Phrase),
    ) {
        match cut {
            Cut::Begin { start } => {
                let time = match self.last {
                    // Right after the last one, whatever the clocks say.
                    Some((sample, time)) if sample == start => time,
                    Some((_, time)) => time_of(start).max(time),
                    None => time_of(start),
                };
                self.open = self.create(start, time);
            }
            Cut::Sound(samples) => {
                if let Some(open) = self.open.as_mut().filter(|open| !open.broken) {
                    if let Err(error) = open.writer.push(&samples) {
                        open.broken = true;
                        let from = open.start.plus_samples(open.writer.saved());
                        self.fail(from, &error);
                    }
                }
                self.close_the_one_before(phrases);
            }
            Cut::Split(ended) => {
                self.close_the_one_before(phrases);
                let Some(open) = self.open.take() else { return };
                let time = open.start.plus_samples(ended.end - ended.start);
                let first = ended.end;
                self.closing = Some((open, ended));
                self.open = self.create(first, time);
            }
            Cut::End(ended) => {
                self.close_the_one_before(phrases);
                if let Some(open) = self.open.take() {
                    self.finish(open, &ended, phrases);
                }
            }
        }
    }

    fn close_the_one_before(&mut self, phrases: &mut dyn FnMut(Phrase)) {
        if let Some((open, ended)) = self.closing.take() {
            self.finish(open, &ended, phrases);
        }
    }

    /// Only the first failure counts: later ones follow from it.
    fn fail(&mut self, from: Time, error: &io::Error) {
        log::error!("A phrase could not be saved: {error}");
        if !self.failed {
            self.failed = true;
            self.unsaved = Some(from);
        }
    }

    fn create(&mut self, first: u64, start: Time) -> Option<Open> {
        if self.failed {
            return None;
        }
        let id = Uuid::new_v4();
        let path = format!(
            "audio/{}/{}-{id}.opus",
            day(&*self.clock, start),
            start.utc().format("%Y%m%dT%H%M%S%3fZ"),
        );
        let created = self
            .disk
            .create(&self.folder.join(&path))
            .and_then(|file| OpusWriter::create(file, start, id));
        match created {
            Ok(writer) => Some(Open {
                writer,
                id,
                path,
                first,
                start,
                broken: false,
            }),
            Err(error) => {
                // A file without its first page is nothing to recover.
                let _ = self.disk.remove(&self.folder.join(&path));
                self.fail(start, &error);
                None
            }
        }
    }

    fn finish(&mut self, mut open: Open, ended: &Ended, phrases: &mut dyn FnMut(Phrase)) {
        let mut length = ended.end - open.first;
        let mut size = Err(io::ErrorKind::Other.into());
        if !open.broken {
            size = open.writer.finish(length);
            if let Err(error) = &size {
                open.broken = true;
                let saved = length.min(open.writer.saved());
                self.fail(open.start.plus_samples(saved), error);
            }
        }
        if open.broken {
            length = length.min(open.writer.saved());
            if length > 0 {
                // Needs no room: it writes the last page again in its place.
                size = open.writer.finish(length);
            }
        }
        let end = open.start.plus_samples(length);
        if self.open.is_none() {
            self.last = Some((open.first + length, end));
        }
        // The file is closed before anyone hears of it.
        drop(open.writer);
        if length == 0 {
            let _ = self.disk.remove(&self.folder.join(&open.path));
            return;
        }
        match size {
            Ok(size) => phrases(Phrase {
                id: open.id,
                start: open.start,
                end,
                utc_offset: self.clock.local_offset(open.start),
                path: open.path,
                size,
                peak: ended.peak,
                voice: Duration::from_micros(samples_to_micros(ended.voice.min(length)) as u64),
                worth_text: ended.peak >= self.text,
                ended: match ended.why {
                    _ if open.broken => EndedBy::Disk,
                    Why::Pause => EndedBy::Pause,
                    Why::Longest => EndedBy::Longest,
                    Why::Asked => EndedBy::Asked,
                },
            }),
            // Its sound is on disk, and `recover` finds it at the next start.
            Err(error) => log::error!("The phrase {} stays unfinished: {error}", open.path),
        }
    }
}

/// Day folders [`recover`] looks in, from the newest. A phrase is unknown to
/// the caller for seconds at most, so only the last run's days matter, and a
/// year of sound isn't gone through at every start.
const DAYS_BACK: usize = 3;

/// Finds the phrases the caller doesn't know: unfinished ones, which it
/// finishes, and ones that were finished but not stored in time. Call it
/// before listening starts. `known` must say no to a phrase that was never
/// reported as an event, and yes to one that was deleted since: neither its
/// sound nor its file is touched here.
///
/// The detector goes over them again, since its scores were lost too.
pub fn recover(
    folder: &Path,
    clock: &dyn Clock,
    rules: &Rules,
    scorer: &mut dyn Scorer,
    known: &dyn Fn(Uuid) -> bool,
) -> io::Result<Vec<Phrase>> {
    let mut found = Vec::new();
    let mut days = names(&folder.join("audio"))?;
    // Windows may put files of its own there.
    days.retain(|day| {
        NaiveDate::parse_from_str(day, "%Y-%m-%d").is_ok()
            && folder.join("audio").join(day).is_dir()
    });
    for day in days.iter().rev().take(DAYS_BACK).rev() {
        for name in names(&folder.join("audio").join(day))? {
            let id = name
                .strip_suffix(".opus")
                .and_then(|name| name.split_once('-'))
                .and_then(|(_, id)| Uuid::parse_str(id).ok());
            if let Some(id) = id {
                found.push((id, format!("audio/{day}/{name}")));
            }
        }
    }
    let mut phrases = Vec::new();
    let mut redundant = BTreeSet::new();
    for (at, (id, path)) in found.iter().enumerate() {
        if redundant.contains(&at) || known(*id) {
            continue;
        }
        let file = folder.join(path);
        // A crash during a cut at the longest length leaves sound in two
        // files: this one, and the next, which begins inside it.
        let mut longest = u64::MAX;
        let here = extent(&file).ok().filter(|here| !here.finished);
        if let (Some(here), Some((next_id, next_path))) = (here, found.get(at + 1)) {
            if let Ok(next) = extent(&folder.join(next_path)) {
                let next_first = micros_to_samples(next.start.0 - here.start.0);
                if next.length > 0 && next_first < here.length {
                    // Before this file is finished: after that nothing would
                    // tell that the two have the same sound. This one has it
                    // on disk, whatever happens now.
                    let whole = next_first + next.length <= here.length;
                    if whole && !known(*next_id) && remove(&folder.join(next_path)) {
                        redundant.insert(at + 1);
                    } else {
                        longest = next_first;
                    }
                }
            }
        }
        match mend(&file, longest) {
            Ok(Some(mended)) => {
                // One that can't be scored is worth a try at its text.
                let heard = scores(&file, rules, scorer).unwrap_or_else(|error| {
                    log::error!("The phrase {path} can't be scored: {error}");
                    (1.0, Duration::ZERO)
                });
                phrases.push(Phrase {
                    id: *id,
                    start: mended.start,
                    end: mended.start.plus_samples(mended.length),
                    utc_offset: clock.local_offset(mended.start),
                    path: path.clone(),
                    size: mended.size,
                    peak: heard.0,
                    voice: heard.1,
                    worth_text: heard.0 >= rules.text,
                    ended: EndedBy::Crash,
                });
            }
            // Nothing in it.
            Ok(None) => {
                remove(&file);
            }
            // One bad file must not keep the rest from being found.
            Err(error) => log::error!("The phrase {path} can't be recovered: {error}"),
        }
    }
    Ok(phrases)
}

/// Whether the file is gone. One another program holds is found again at the
/// next start.
fn remove(file: &Path) -> bool {
    let removed = fs::remove_file(file);
    if let Err(error) = &removed {
        log::warn!("{} can't be removed yet: {error}", file.display());
    }
    removed.is_ok()
}

/// The names in a folder, in order; none when there is no such folder.
fn names(folder: &Path) -> io::Result<Vec<String>> {
    let entries = match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut names = Vec::new();
    for entry in entries {
        names.extend(entry?.file_name().into_string().ok());
    }
    names.sort();
    Ok(names)
}

/// The highest score of a saved phrase and how long it has a sure voice.
fn scores(path: &Path, rules: &Rules, scorer: &mut dyn Scorer) -> io::Result<(f32, Duration)> {
    let sound = opus_file::read_phrase(path, opus_file::For::Text)?;
    Ok(voice_in(&sound.samples, rules, scorer))
}

/// The voice detector's highest score in some sound at 16 kHz, and how long
/// it was sure of a voice: many words from hardly any voice are ones the
/// speech engine made up.
pub fn voice_in(samples: &[f32], rules: &Rules, scorer: &mut dyn Scorer) -> (f32, Duration) {
    scorer.reset();
    let (mut peak, mut voice) = (0.0_f32, 0);
    for part in samples.chunks(WINDOW) {
        let mut window = [0.0; WINDOW];
        window[..part.len()].copy_from_slice(part);
        let score = scorer.score(&window);
        peak = peak.max(score);
        if score >= rules.text {
            voice += part.len() as u64;
        }
    }
    scorer.reset();
    (peak, Duration::from_micros(samples_to_micros(voice) as u64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{disk::RealDisk, time::SystemClock};

    /// Has no opinion.
    struct Always(f32);

    impl Scorer for Always {
        fn score(&mut self, _: &[f32; WINDOW]) -> f32 {
            self.0
        }
        fn reset(&mut self) {}
    }

    const START: Time = Time(1_798_495_140_000_000);

    fn sound(samples: usize) -> Vec<f32> {
        (0..samples)
            .map(|i| (i as f32 * 0.07).sin() * 0.3)
            .collect()
    }

    fn saver(folder: &Path) -> Saver {
        let disk = Arc::new(RealDisk::new(|| None));
        let clock = Arc::new(SystemClock::default());
        Saver::new(folder, disk, clock, &Rules::default())
    }

    fn feed(saver: &mut Saver, cuts: Vec<Cut>) -> Vec<Phrase> {
        let mut phrases = Vec::new();
        for cut in cuts {
            let time_of = |sample| START.plus_samples(sample);
            saver.handle(cut, &time_of, &mut |phrase| phrases.push(phrase));
        }
        phrases
    }

    fn find(folder: &Path, known: &[Uuid]) -> Vec<Phrase> {
        let clock = SystemClock::default();
        let mut scorer = Always(0.4);
        let known = |id| known.contains(&id);
        recover(folder, &clock, &Rules::default(), &mut scorer, &known).unwrap()
    }

    /// How many files there are, whatever day it is here.
    fn files(folder: &Path) -> usize {
        let audio = folder.join("audio");
        let days = names(&audio).unwrap();
        let of = |day: &String| names(&audio.join(day)).unwrap().len();
        days.iter().map(of).sum()
    }

    fn split(end: u64) -> Cut {
        Cut::Split(Ended {
            start: 0,
            end,
            peak: 1.0,
            voice: end,
            why: Why::Longest,
        })
    }

    /// A crash right in a cut at the longest length, at each of its steps:
    /// no sound is lost, and none is there twice.
    #[test]
    fn a_crash_during_a_long_cut_loses_and_doubles_nothing() {
        const SAID: usize = 400_000;
        const CUT: u64 = 250_000;
        let begin = || vec![Cut::Begin { start: 0 }, Cut::Sound(sound(SAID))];
        for step in 0..3 {
            let folder = tempfile::tempdir().unwrap();
            let mut saver = saver(folder.path());
            assert_eq!(feed(&mut saver, begin()), []);
            let mut reported = Vec::new();
            if step > 0 {
                // The next file is there, without any sound.
                reported.extend(feed(&mut saver, vec![split(CUT)]));
                assert_eq!(reported, []);
            }
            if step > 1 {
                let rest = sound(SAID)[CUT as usize..].to_vec();
                reported.extend(feed(&mut saver, vec![Cut::Sound(rest)]));
                assert_eq!(reported.len(), 1);
            }
            std::mem::forget(saver);

            let found = find(folder.path(), &[]);
            assert_eq!(found.len(), if step == 2 { 2 } else { 1 });
            assert_eq!(found[0].start, START);
            for pair in found.windows(2) {
                assert_eq!(pair[0].end, pair[1].start);
            }
            let lost = START
                .plus_samples(SAID as u64)
                .since(found.last().unwrap().end);
            assert!(lost < Duration::from_millis(600), "step {step}: {lost:?}");
            assert_eq!(files(folder.path()), found.len());
        }
    }

    /// The old file still has all of its sound when the crash comes after
    /// the next one has more than it: the old one is cut where that begins.
    #[test]
    fn sound_in_two_files_is_kept_once() {
        let folder = tempfile::tempdir().unwrap();
        let mut old = saver(folder.path());
        feed(
            &mut old,
            vec![Cut::Begin { start: 0 }, Cut::Sound(sound(400_000))],
        );
        std::mem::forget(old);
        let mut next = saver(folder.path());
        let cuts = vec![Cut::Begin { start: 250_000 }, Cut::Sound(sound(200_000))];
        feed(&mut next, cuts);
        std::mem::forget(next);
        let found = find(folder.path(), &[]);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].end, found[1].start);
        assert_eq!(found[1].start, START.plus_samples(250_000));
        // The detector went over them again.
        assert_eq!((found[0].peak, found[0].worth_text), (0.4, false));
    }

    #[test]
    fn a_finished_phrase_nobody_stored_is_found_too() {
        let folder = tempfile::tempdir().unwrap();
        let mut saver = saver(folder.path());
        let ended = Ended {
            start: 0,
            end: 40_000,
            peak: 0.9,
            voice: 30_000,
            why: Why::Pause,
        };
        let cuts = vec![
            Cut::Begin { start: 0 },
            Cut::Sound(sound(40_000)),
            Cut::End(ended),
        ];
        let reported = feed(&mut saver, cuts);
        assert_eq!(reported.len(), 1);
        assert_eq!(find(folder.path(), &[reported[0].id]), []);
        let found = find(folder.path(), &[]);
        assert_eq!(
            (found[0].id, found[0].end),
            (reported[0].id, reported[0].end)
        );
        assert_eq!(found[0].size, reported[0].size);
    }

    #[test]
    fn a_folder_with_other_things_in_it_is_no_trouble() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(find(folder.path(), &[]), []);
        let day = folder.path().join("audio/2026-12-28");
        fs::create_dir_all(&day).unwrap();
        fs::write(day.join("notes.txt"), "mine").unwrap();
        // Cut off before its header was whole, and damaged later.
        let name = || day.join(format!("20261228T215900000Z-{}.opus", Uuid::new_v4()));
        let (empty, damaged) = (name(), name());
        fs::write(&empty, "OggS").unwrap();
        fs::write(&damaged, vec![7; 10_000]).unwrap();
        assert_eq!(find(folder.path(), &[]), []);
        assert!(!empty.exists() && damaged.exists());
        assert!(day.join("notes.txt").exists());
    }

    /// Damage in one phrase's first sound: that file stays, for it has more,
    /// and the others are found, whatever else lies in the folder.
    #[test]
    fn a_damaged_phrase_is_kept_and_keeps_none_back() {
        let folder = tempfile::tempdir().unwrap();
        let mut paths = Vec::new();
        for start in [0, 100_000] {
            let mut saver = saver(folder.path());
            let cuts = vec![Cut::Begin { start }, Cut::Sound(sound(50_000))];
            feed(&mut saver, cuts);
            paths.push(saver.open.as_ref().unwrap().path.clone());
            std::mem::forget(saver);
        }
        for name in ["desktop.ini", "x", "y", "z"] {
            fs::write(folder.path().join("audio").join(name), "Windows").unwrap();
        }
        let damaged = folder.path().join(&paths[0]);
        let mut bytes = fs::read(&damaged).unwrap();
        // The headers are some 170 bytes, and the first page some 1,500.
        bytes[600] ^= 0xff;
        fs::write(&damaged, &bytes).unwrap();

        let found = find(folder.path(), &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, paths[1]);
        assert_eq!(fs::read(&damaged).unwrap(), bytes);
    }
}
