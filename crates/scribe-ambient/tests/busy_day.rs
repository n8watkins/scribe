//! Busy days made up at random: talk, dictations one after another, cancels,
//! deletes, pauses, a microphone that is unplugged, restarts, and crashes at
//! any moment. Afterwards every word that was said is in exactly one place,
//! and every moment was heard or has a reason. The seeds are fixed.

mod common;

use std::{collections::HashMap, ops::RangeInclusive, sync::Mutex, thread, time::Duration};

use common::{moment, span, Dice, Word, World};
use scribe_ambient::{
    audio::Time,
    store::{DeletionId, Item, Timeline},
    Dictated,
};

/// What the day did to a word, by the middle of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    /// Nothing special.
    Said,
    /// Its phrase or dictation was deleted.
    Deleted,
    /// Said in a dictation that was going on when the last minutes were
    /// deleted. The whole dictation goes with them, or stays.
    Either,
}

struct Dictation {
    session: String,
    from: Time,
    to: Option<Time>,
    /// The last minutes were deleted while it went on.
    cut_into: bool,
}

/// A deletion that may be undone, and what its words were before.
struct Undoable {
    id: DeletionId,
    at: Time,
    before: Vec<(String, Fate)>,
}

struct Day {
    world: World,
    dice: Dice,
    fates: HashMap<String, Fate>,
    /// Under way or being saved.
    dictations: Vec<Dictation>,
    /// The ones in History, and whether the engine heard of it.
    saved: Vec<(Time, Time)>,
    count: usize,
    undoable: Vec<Undoable>,
    crashes: usize,
    deletes: usize,
}

impl Day {
    fn new(seed: u64) -> Self {
        let mut world = World::listening();
        world.dice = Dice(seed ^ 0xabcd);
        Self {
            world,
            dice: Dice(seed),
            fates: HashMap::new(),
            dictations: Vec::new(),
            saved: Vec::new(),
            count: 0,
            undoable: Vec::new(),
            crashes: 0,
            deletes: 0,
        }
    }

    fn seconds(&mut self, from: f64, to: f64) -> f64 {
        from + (to - from) * self.dice.below(1_000) as f64 / 1_000.0
    }

    /// A word, or a few without a breath between them.
    fn talk(&mut self) {
        for _ in 0..=self.dice.below(3) {
            let length = self.seconds(0.8, 3.0);
            self.world.say(length);
        }
    }

    fn quiet(&mut self) {
        let length = match self.dice.below(4) {
            0 => self.seconds(0.1, 0.8),
            1 | 2 => self.seconds(1.0, 5.0),
            _ => self.seconds(5.0, 20.0),
        };
        self.world.quiet(length);
    }

    fn recording(&self) -> Option<usize> {
        self.dictations.iter().position(|one| one.to.is_none())
    }

    fn step(&mut self) {
        // Nobody leaves it off for long.
        if !self.world.is_listening() && self.dice.below(3) == 0 {
            self.world.engine().toggle().unwrap();
        }
        match self.dice.below(200) {
            0..=59 => self.talk(),
            60..=94 => self.quiet(),
            95..=144 => match self.recording() {
                Some(at) => self.stop(at),
                None => self.start(),
            },
            145..=174 => self.settle(),
            175..=180 => self.delete_something(),
            181 => self.delete_last(),
            182..=186 => self.undo(),
            187..=190 => {
                self.world.engine().toggle().unwrap();
            }
            191 | 192 => {
                self.world.unplug();
                self.quiet();
                self.talk();
                self.world.room().unplugged = false;
            }
            193 => {
                self.world.sleep(Duration::from_secs(120));
                // The engine wakes up before anyone can press a key.
                self.world.quiet(0.5);
            }
            194 => self.restart(false),
            195..=197 => self.restart(true),
            _ => {
                // The key twice, faster than anything can happen.
                self.world.engine().toggle().unwrap();
                self.world.engine().toggle().unwrap();
            }
        }
    }

    fn start(&mut self) {
        self.count += 1;
        let session = format!("session {}", self.count);
        let from = self.world.start_dictation(&session);
        self.dictations.push(Dictation {
            session,
            from,
            to: None,
            cut_into: false,
        });
    }

    fn stop(&mut self, at: usize) {
        let to = self.world.now();
        self.dictations[at].to = Some(to);
        let session = self.dictations[at].session.clone();
        if self.dictations[at].cut_into {
            let from = self.dictations[at].from;
            for word in self.words(|at| at >= from && at < to) {
                if self.fate(&word) == Fate::Said {
                    self.fates.insert(word, Fate::Either);
                }
            }
        }
        // Cancelled, there is no "stopped".
        if self.dice.below(4) == 0 {
            self.dictations.remove(at);
            self.world.cancel_dictation(&session);
            return;
        }
        self.world.engine().dictation_stopped(&session, to);
        if self.dice.below(3) == 0 {
            // The next one starts at once, with this one not saved.
            self.start();
        }
    }

    /// One of those that are over is saved, or nothing was heard in it.
    fn settle(&mut self) {
        let Some(at) = self.dictations.iter().position(|one| one.to.is_some()) else {
            return self.talk();
        };
        let one = self.dictations.remove(at);
        let (from, to) = (one.from, one.to.unwrap());
        match self.dice.below(6) {
            0 => self.world.cancel_dictation(&one.session),
            1 => {
                // Scribe dies between saving it and telling.
                self.world.save_in_history(&one.session, from, to);
                self.saved.push((from, to));
                self.restart(true);
            }
            2 => {
                // The event is lost: the engine has to ask.
                self.world.save_in_history(&one.session, from, to);
                self.saved.push((from, to));
            }
            _ => {
                self.world.save_dictation(&one.session, from, to);
                self.saved.push((from, to));
            }
        }
    }

    fn fate(&self, word: &str) -> Fate {
        self.fates.get(word).copied().unwrap_or(Fate::Said)
    }

    /// A deletion does this to these words.
    fn deleted(&mut self, id: DeletionId, words: Vec<(String, Fate)>) {
        let mut before = Vec::new();
        for (word, fate) in words {
            let was = self.fate(&word);
            // What was deleted before stays so.
            if was != Fate::Deleted {
                self.fates.insert(word.clone(), fate);
            }
            before.push((word, was));
        }
        let at = self.world.now();
        self.undoable.push(Undoable { id, at, before });
        self.deletes += 1;
    }

    fn words(&self, inside: impl Fn(Time) -> bool) -> Vec<String> {
        let said = self.world.speech.said.lock().unwrap();
        let words = said.iter().filter(|word| inside(word.middle()));
        words.map(|word| word.word.clone()).collect()
    }

    fn delete_something(&mut self) {
        let Timeline {
            phrases,
            dictations,
            ..
        } = self.world.timeline();
        let all = phrases.len() + dictations.len();
        if all == 0 {
            return;
        }
        let at = self.dice.below(all);
        let (item, (from, to)) = match phrases.get(at) {
            Some(phrase) => (Item::Phrase(phrase.id), span(phrase)),
            None => {
                let one = &dictations[at - phrases.len()];
                let from = Time(one.started_at.timestamp_micros());
                let to = Time(one.ended_at.timestamp_micros());
                (Item::Dictation(one.id), (from, to))
            }
        };
        let deletion = self.world.engine().delete(&[item]).unwrap().unwrap();
        let words = self.words(|at| at >= from && at < to);
        let words = words.into_iter().map(|word| (word, Fate::Deleted));
        self.deleted(deletion.id, words.collect());
    }

    fn delete_last(&mut self) {
        let now = self.world.now();
        let from = Time(now.0 - 30_000_000);
        let deletion = self
            .world
            .engine()
            .delete_last(Duration::from_secs(30))
            .unwrap()
            .unwrap();
        // A phrase or dictation is deleted whole, so what is near the start
        // can go either way; and so can a dictation that goes on.
        let mut either = self.words(|at| at.0 >= from.0 - 40_000_000 && at < from);
        for one in &self.dictations {
            let to = one.to.unwrap_or(Time(i64::MAX));
            either.extend(self.words(|at| at >= one.from && at < to));
        }
        for (start, end) in &self.saved {
            if *start < now && *end > from {
                either.extend(self.words(|at| at >= *start && at < *end));
            }
        }
        for one in &mut self.dictations {
            one.cut_into = true;
        }
        let sure = self.words(|at| at >= from);
        let sure = sure.into_iter().filter(|word| !either.contains(word));
        let mut words: Vec<_> = sure.map(|word| (word, Fate::Deleted)).collect();
        either.sort();
        either.dedup();
        words.extend(either.into_iter().map(|word| (word, Fate::Either)));
        self.deleted(deletion.id, words);
    }

    fn undo(&mut self) {
        let Some(deletion) = self.undoable.pop() else {
            return;
        };
        let undone = self.world.engine().undo(deletion.id).unwrap();
        let late = self.world.now().0 - deletion.at.0;
        // The engine looks three times a second.
        assert!(!undone || late < 10_500_000, "undone after {late}");
        assert!(undone || late > 9_500_000, "too late after {late}");
        if undone {
            // Later ones were undone before it.
            self.fates.extend(deletion.before);
        }
    }

    fn restart(&mut self, crash: bool) {
        if crash {
            self.crashes += 1;
            self.world.crash();
        } else {
            self.world.close();
            // Scribe closes: a recording under way is gone.
            for one in self.dictations.iter().filter(|one| one.to.is_none()) {
                let mut dictations = self.world.app.dictations.lock().unwrap();
                dictations.insert(one.session.clone(), Dictated::Gone);
            }
        }
        self.undoable.clear();
        // What was not saved never will be.
        self.dictations.clear();
        for became in self.world.app.dictations.lock().unwrap().values_mut() {
            if matches!(became, Dictated::Underway) {
                *became = Dictated::Gone;
            }
        }
        let down = self.seconds(0.0, 6.0);
        self.world.quiet(down);
        if self.dice.below(3) == 0 {
            self.world.say(1.0);
        }
        self.world.open();
    }

    /// Everything settles, and the text catches up.
    fn finish(&mut self) {
        if let Some(at) = self.recording() {
            self.stop(at);
        }
        for one in std::mem::take(&mut self.dictations) {
            if let Some(to) = one.to {
                self.world.save_dictation(&one.session, one.from, to);
                self.saved.push((one.from, to));
            } else {
                self.world.cancel_dictation(&one.session);
            }
        }
        // Long enough for lost events and for deletions.
        self.world.quiet(75.0);
        if !self.world.is_listening() {
            self.world.engine().toggle().unwrap();
        }
        self.world.quiet(3.0);
        self.world.catch_up();
    }

    fn check(&self, seed: u64) -> Tally {
        let timeline = self.world.timeline();
        let said = self.world.speech.said.lock().unwrap().clone();
        let mut tally = Tally::default();
        let gaps: Vec<(i64, i64)> = timeline
            .stretches
            .iter()
            .map(|one| {
                let end = one.ended_at.expect("a stretch that has not ended");
                (one.started_at.timestamp_micros(), end.timestamp_micros())
            })
            .collect();
        let in_a_gap = |at: Time, slack: i64| {
            gaps.iter()
                .any(|(a, b)| at.0 > a - slack && at.0 < b + slack)
        };
        let count = |texts: &mut dyn Iterator<Item = &str>, word: &Word| {
            let words = texts.flat_map(str::split_whitespace);
            words.filter(|one| *one == word.word).count()
        };
        for word in &said {
            let mut texts = timeline.phrases.iter().filter_map(|p| p.text.as_deref());
            let talk = count(&mut texts, word);
            let mut texts = timeline.dictations.iter().map(|d| &d.text[..]);
            let dictated = count(&mut texts, word);
            let place = format!(
                "seed {seed}: {} at {} ({talk} in talk, {dictated} in dictations)",
                word.word,
                moment(word.middle())
            );
            assert!(talk + dictated <= 1, "twice: {place}");
            let gap = in_a_gap(word.middle(), 60_000);
            let middle = word.middle();
            let in_saved = self.saved.iter().any(|(a, b)| middle >= *a && middle < *b);
            match self.fates.get(&word.word).copied().unwrap_or(Fate::Said) {
                Fate::Deleted => {
                    assert_eq!(talk + dictated, 0, "deleted and back: {place}");
                    tally.deleted += 1;
                }
                Fate::Either => tally.either += 1,
                Fate::Said if talk + dictated == 0 => {
                    assert!(gap, "lost: {place}");
                    tally.unheard += 1;
                }
                Fate::Said => {
                    assert_eq!(dictated == 1, in_saved, "in the wrong place: {place}");
                    tally.shown += 1;
                }
            }
        }
        for tenth in &self.world.deaf {
            let middle = Time(tenth.0 + 50_000);
            assert!(
                in_a_gap(middle, 160_000),
                "seed {seed}: nobody listened at {} and no reason is given",
                moment(middle)
            );
        }
        // No audio without a phrase that has it, and the other way round.
        let store = self.world.other_store();
        assert!(
            store.held().unwrap().is_empty(),
            "seed {seed}: held for ever"
        );
        let talk = timeline
            .phrases
            .iter()
            .filter(|p| p.audio.is_some())
            .count();
        let dictated: usize = timeline.dictations.iter().map(|d| d.audio.len()).sum();
        tally.files = self.world.audio_files();
        assert!(
            tally.files >= talk + dictated,
            "seed {seed}: a file is missing"
        );
        tally.crashes = self.crashes;
        tally.deletes = self.deletes;
        tally.dictations = timeline.dictations.len();
        tally
    }
}

#[derive(Debug, Default)]
struct Tally {
    shown: usize,
    unheard: usize,
    deleted: usize,
    either: usize,
    files: usize,
    crashes: usize,
    deletes: usize,
    dictations: usize,
}

fn a_day(seed: u64) -> Tally {
    let mut day = Day::new(seed);
    for _ in 0..200 {
        day.step();
    }
    day.finish();
    let tally = day.check(seed);
    // Another start changes nothing.
    let before = (day.world.talk(), day.world.dictations());
    day.world.close();
    day.world.open();
    day.world.catch_up();
    assert_eq!(before, (day.world.talk(), day.world.dictations()));
    tally
}

/// Four days at a time.
fn days(seeds: RangeInclusive<u64>) -> Tally {
    let next = Mutex::new(seeds);
    let all = Mutex::new(Tally::default());
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| loop {
                let Some(seed) = next.lock().unwrap().next() else {
                    break;
                };
                let day = a_day(seed);
                let mut all = all.lock().unwrap();
                all.shown += day.shown;
                all.unheard += day.unheard;
                all.deleted += day.deleted;
                all.either += day.either;
                all.crashes += day.crashes;
                all.deletes += day.deletes;
                all.dictations += day.dictations;
            });
        }
    });
    all.into_inner().unwrap()
}

#[test]
fn every_word_of_a_busy_day_ends_up_once() {
    let all = days(1..=16);
    println!("{all:?}");
    // The days were busy enough to mean something.
    assert!(all.shown > 800 && all.deleted > 50 && all.unheard > 50);
    assert!(all.crashes > 40 && all.deletes > 60 && all.dictations > 150);
}

/// By hand, after a change to how phrases find their dictation.
#[test]
#[ignore = "takes minutes"]
fn every_word_of_many_busy_days_ends_up_once() {
    println!("{:?}", days(1_000..=1_299));
}
