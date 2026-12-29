//! What Scribe remembers of each assistant while it runs, in memory only: the
//! limits, the notes a retry must not save twice, and the counter Disconnect
//! raises, which drops an answer that is not yet written.
//!
//! Where both are held, the database's lock is taken before this one.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, TimeDelta, Utc};

/// The most calls an assistant may make in [`CALLS_WITHIN`].
pub(super) const MAX_CALLS: usize = 60;
const CALLS_WITHIN: TimeDelta = TimeDelta::minutes(1);
/// The most notes it may save in [`NOTES_WITHIN`].
pub(super) const MAX_NOTES: usize = 20;
const NOTES_WITHIN: TimeDelta = TimeDelta::hours(1);
/// For how long the same note is recognized.
const SAME_NOTE_WITHIN: TimeDelta = TimeDelta::minutes(10);
/// How long an assistant reads nothing before Windows says again that it
/// reads.
const QUIET: TimeDelta = TimeDelta::minutes(10);

/// All assistants by their id.
#[derive(Default)]
pub(super) struct Memory(Mutex<HashMap<String, Remembered>>);

#[derive(Default)]
struct Remembered {
    /// Raised to drop the answers that are not yet written.
    dropped: u64,
    /// The answers being written now, each with what stops it.
    writing: Vec<(u64, Stop)>,
    last_writing: u64,
    calls: Vec<DateTime<Utc>>,
    notes: Vec<Note>,
    last_read: Option<DateTime<Utc>>,
}

/// Stops the writing of an answer at once. Called with the lock held, so it
/// must not come back here.
pub(super) type Stop = Arc<dyn Fn() + Send + Sync>;

/// A note an assistant saved, to know it again. The text itself is not kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Note {
    pub content: [u8; 32],
    pub id: String,
    pub saved_at: DateTime<Utc>,
    pub words: u32,
}

/// Whose answer it is, from the moment its key was found good. Worthless once
/// the assistant is disconnected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Ticket {
    assistant: String,
    dropped: u64,
}

/// Whether `at` is within `span` of `now`. On both sides: two calls at once
/// can come here in the wrong order, and a clock set back must not keep an
/// assistant out until it has caught up.
fn within(span: TimeDelta, at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    (now - at).abs() < span
}

impl Memory {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Remembered>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// For a call whose key was just found good, with the database still
    /// locked: Disconnect needs that lock too, so it comes before or after.
    pub fn ticket(&self, assistant: &str) -> Ticket {
        Ticket {
            assistant: assistant.to_string(),
            dropped: self
                .lock()
                .get(assistant)
                .map_or(0, |remembered| remembered.dropped),
        }
    }

    /// Drops every answer to this assistant that is not yet written, also one
    /// that is being written now.
    pub fn drop_answers(&self, assistant: &str) {
        let mut all = self.lock();
        let remembered = all.entry(assistant.to_string()).or_default();
        remembered.dropped += 1;
        for (_, stop) in &remembered.writing {
            stop();
        }
    }

    /// Before an answer is written: None when it was dropped. Until the guard
    /// is gone, [`Self::drop_answers`] calls `stop`.
    pub fn begin_writing(&self, ticket: &Ticket, stop: Stop) -> Option<Writing<'_>> {
        let mut all = self.lock();
        let remembered = all.entry(ticket.assistant.clone()).or_default();
        if remembered.dropped != ticket.dropped {
            return None;
        }
        remembered.last_writing += 1;
        let id = remembered.last_writing;
        remembered.writing.push((id, stop));
        Some(Writing {
            memory: self,
            assistant: ticket.assistant.clone(),
            id,
        })
    }

    /// Counts a call, unless the assistant made too many.
    pub fn may_call(&self, assistant: &str, now: DateTime<Utc>) -> bool {
        let mut all = self.lock();
        let calls = &mut all.entry(assistant.to_string()).or_default().calls;
        calls.retain(|at| within(CALLS_WITHIN, *at, now));
        let may = calls.len() < MAX_CALLS;
        if may {
            calls.push(now);
        }
        may
    }

    /// The note with this content that the assistant saved a moment ago.
    pub fn same_note(
        &self,
        assistant: &str,
        content: &[u8; 32],
        now: DateTime<Utc>,
    ) -> Option<Note> {
        self.lock()
            .get(assistant)?
            .notes
            .iter()
            .find(|note| note.content == *content && within(SAME_NOTE_WITHIN, note.saved_at, now))
            .cloned()
    }

    pub fn may_save_note(&self, assistant: &str, now: DateTime<Utc>) -> bool {
        self.lock().get(assistant).is_none_or(|remembered| {
            let recent = remembered
                .notes
                .iter()
                .filter(|note| within(NOTES_WITHIN, note.saved_at, now));
            recent.count() < MAX_NOTES
        })
    }

    pub fn saved_note(&self, assistant: &str, note: Note) {
        let mut all = self.lock();
        let notes = &mut all.entry(assistant.to_string()).or_default().notes;
        notes.retain(|earlier| within(NOTES_WITHIN, earlier.saved_at, note.saved_at));
        notes.push(note);
    }

    /// Remembers that the assistant reads now. True when it read nothing for
    /// a while.
    pub fn begins_to_read(&self, assistant: &str, now: DateTime<Utc>) -> bool {
        let mut all = self.lock();
        let before = all
            .entry(assistant.to_string())
            .or_default()
            .last_read
            .replace(now);
        before.is_none_or(|before| !within(QUIET, before, now))
    }
}

/// An answer that is being written.
pub(super) struct Writing<'a> {
    memory: &'a Memory,
    assistant: String,
    id: u64,
}

impl Drop for Writing<'_> {
    fn drop(&mut self) {
        if let Some(remembered) = self.memory.lock().get_mut(&self.assistant) {
            remembered.writing.retain(|(id, _)| *id != self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;
    use crate::local_day::test_zones::utc;

    fn at(seconds: i64) -> DateTime<Utc> {
        utc("2026-12-28T12:00:00Z") + TimeDelta::seconds(seconds)
    }

    #[test]
    fn a_minute_holds_60_calls_of_each_assistant() {
        let memory = Memory::default();
        for call in 0..60 {
            assert!(memory.may_call("a", at(call / 2)), "{call}");
        }
        assert!(!memory.may_call("a", at(59)));
        assert!(memory.may_call("b", at(59)), "another one is not touched");
        // The two made at second 0 are a minute ago; a refused one was not
        // counted.
        assert!(memory.may_call("a", at(60)));
        assert!(memory.may_call("a", at(60)));
        assert!(!memory.may_call("a", at(60)));
    }

    #[test]
    fn a_clock_set_back_keeps_no_one_out() {
        let memory = Memory::default();
        for _ in 0..60 {
            assert!(memory.may_call("a", at(0)));
        }
        assert!(!memory.may_call("a", at(-1)));
        assert!(memory.may_call("a", at(-3600)));
    }

    fn note(content: u8, saved_at: DateTime<Utc>) -> Note {
        Note {
            content: [content; 32],
            id: format!("tx_{content}"),
            saved_at,
            words: 1,
        }
    }

    #[test]
    fn an_hour_holds_20_notes_and_the_same_one_is_known_for_10_minutes() {
        let memory = Memory::default();
        for content in 0..20 {
            assert!(memory.may_save_note("a", at(0)));
            memory.saved_note("a", note(content, at(0)));
        }
        assert!(!memory.may_save_note("a", at(3599)));
        assert!(memory.may_save_note("b", at(3599)));
        assert!(memory.may_save_note("a", at(3600)));

        let same = |assistant, seconds| memory.same_note(assistant, &[7; 32], at(seconds));
        assert_eq!(same("a", 599), Some(note(7, at(0))));
        assert_eq!(same("a", 600), None);
        assert_eq!(same("b", 1), None, "another assistant's note");
        assert_eq!(memory.same_note("a", &[77; 32], at(1)), None);
    }

    #[test]
    fn only_10_quiet_minutes_begin_a_new_read() {
        let memory = Memory::default();
        assert!(memory.begins_to_read("a", at(0)));
        assert!(!memory.begins_to_read("a", at(599)));
        assert!(!memory.begins_to_read("a", at(1198)), "it read at 599");
        assert!(memory.begins_to_read("b", at(1198)));
        assert!(memory.begins_to_read("a", at(1798)));
    }

    #[test]
    fn dropping_answers_reaches_the_waiting_and_the_half_written_ones() {
        let memory = Memory::default();
        let stopped = Arc::new(AtomicU32::new(0));
        let stop = || {
            let stopped = stopped.clone();
            Arc::new(move || {
                stopped.fetch_add(1, Ordering::SeqCst);
            }) as Stop
        };
        let waiting = memory.ticket("a");
        let written = memory.begin_writing(&memory.ticket("a"), stop());
        assert!(written.is_some());
        drop(written);
        let writing = memory.begin_writing(&memory.ticket("a"), stop());
        let other = memory.ticket("b");

        memory.drop_answers("a");
        assert_eq!(stopped.load(Ordering::SeqCst), 1, "only the one under way");
        assert!(memory.begin_writing(&waiting, stop()).is_none());
        assert!(memory.begin_writing(&other, stop()).is_some());
        // A new key's calls are not the old one's.
        assert!(memory.begin_writing(&memory.ticket("a"), stop()).is_some());
        drop(writing);
    }
}
