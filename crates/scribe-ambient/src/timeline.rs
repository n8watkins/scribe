//! What the Timeline page asks for and does, as plain data. All of it may
//! block, so call it off the thread that draws.

use std::time::Duration;

use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use scribe_ambient_audio::{read_phrase, Clock, For, Sound, Time};
use scribe_ambient_store::{
    self as store, AmbientStore, Behind, Conversation, ConversationId, Deletion, DeletionId, Found,
    Item, NoteText, PhraseId, Search, Timeline, TitleBy, What,
};

use crate::{
    core::{utc, Core},
    engine::{lock, Engine, Error},
    memory::OpenGap,
};

/// A day on the Timeline.
#[derive(Debug, Clone)]
pub struct Day {
    pub timeline: Timeline,
    /// Why nothing is heard just now, and since when. It becomes a stretch
    /// once listening goes on. `None` while it listens, and for other days.
    pub open: Option<Open>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Open {
    pub reason: store::Reason,
    pub since: DateTime<Utc>,
}

/// The setting for deleting in History what the Timeline has as well.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeleteToo {
    /// Ask, with the box not ticked.
    #[default]
    Ask,
    Never,
    Always,
}

/// What to do on the Timeline after something was deleted in History.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Matching {
    /// Nothing, and nothing to ask.
    Nothing,
    /// Ask whether to delete these too, with [`Engine::delete`].
    Ask(Vec<Item>),
    /// Delete them with [`Engine::delete`].
    Delete(Vec<Item>),
}

impl Engine {
    // ---- Reading ----

    /// One local day. A phrase belongs to the day it began.
    pub fn read_day(&self, day: NaiveDate) -> Result<Day, Error> {
        let clock = &*self.parts.clock;
        let from = midnight(clock, day);
        let to = day.succ_opt().map_or(from, |next| midnight(clock, next));
        let open = self
            .with_core(|core| core.open_gap())
            .map(|OpenGap { reason, since, .. }| Open {
                reason,
                since: utc(since),
            })
            .filter(|open| open.since < to && utc(clock.now().time) >= from);
        Ok(Day {
            timeline: self.read(|store| store.read(from, to))?,
            open,
        })
    }

    /// How far text is behind: how many phrases wait, how long they are, and
    /// how old the oldest is. `None` when there is text for all.
    pub fn behind(&self) -> Result<Option<Behind>, Error> {
        let now = utc(self.parts.clock.now().time);
        self.read(|store| store.behind(now))
    }

    pub fn search(&self, search: &Search<'_>) -> Result<Vec<Found>, Error> {
        self.read(|store| store.search(search))
    }

    /// "What we just talked about."
    pub fn recent_conversation(&self) -> Result<Option<Conversation>, Error> {
        self.read(|store| store.recent_conversation())
    }

    /// Everything in a conversation, to delete it, mark it or make a note.
    pub fn conversation_items(&self, id: ConversationId) -> Result<Vec<Item>, Error> {
        self.read(|store| store.conversation_items(id))
    }

    /// The text for a note of what was selected. Private phrases are left
    /// out and counted, and so are ones without text yet.
    pub fn note_text(&self, items: &[Item]) -> Result<NoteText, Error> {
        self.read(|store| store.note_text(items))
    }

    /// The sound of a phrase, to play it. `None` when it has none any more.
    pub fn sound(&self, phrase: PhraseId) -> Result<Option<Sound>, Error> {
        let found = self.read(|store| store.phrase(phrase))?;
        let Some(path) = found.and_then(|phrase| phrase.audio) else {
            return Ok(None);
        };
        let sound = read_phrase(&self.parts.folder.join(path), For::Playing);
        Ok(Some(sound.map_err(store::Error::Files)?))
    }

    /// What to do when a dictation or note is deleted in History by hand.
    /// Deleting there never touches the Timeline by itself, and when History
    /// deletes by its own timer nothing is asked: don't call this then.
    pub fn matching(&self, history_id: &str, setting: DeleteToo) -> Result<Matching, Error> {
        if setting == DeleteToo::Never {
            return Ok(Matching::Nothing);
        }
        let items = self.read(|store| store.copy_of(history_id))?;
        Ok(match setting {
            _ if items.is_empty() => Matching::Nothing,
            DeleteToo::Always => Matching::Delete(items),
            _ => Matching::Ask(items),
        })
    }

    fn read<T>(&self, what: impl FnOnce(&AmbientStore) -> store::Result<T>) -> Result<T, Error> {
        Ok(what(&lock(&self.reader))?)
    }

    // ---- Deleting ----

    /// Hides it at once and erases it ten seconds later, unless
    /// [`Self::undo`] comes first. `None` when there was nothing. The result
    /// names the copies in History, for the question whether to delete those
    /// too: that is the app's to do.
    pub fn delete(&self, items: &[Item]) -> Result<Option<Deletion>, Error> {
        self.write(|core| core.delete(What::Items(items)))
    }

    /// "Delete the last 10 minutes", with the sentence being said just now.
    /// Always a deletion, maybe of no phrases: a file from that time that
    /// turns up after a crash is erased too.
    pub fn delete_last(&self, length: Duration) -> Result<Option<Deletion>, Error> {
        self.cut();
        self.write(|core| core.delete_last(length))
    }

    /// Whether it was still in time.
    pub fn undo(&self, deletion: DeletionId) -> Result<bool, Error> {
        self.write(|core| core.undo(deletion))
    }

    // ---- Changing ----

    /// Private: never in a note and never sent anywhere.
    pub fn set_private(&self, items: &[Item], private: bool) -> Result<(), Error> {
        self.write(|core| core.store.set_private(items, private))
    }

    /// Also what is still said in it.
    pub fn set_conversation_private(&self, id: ConversationId, private: bool) -> Result<(), Error> {
        self.write(|core| core.store.set_conversation_private(id, private))
    }

    pub fn edit(&self, item: Item, text: &str) -> Result<(), Error> {
        self.write(|core| core.store.edit(item, text))
    }

    /// Back to the text before it was edited.
    pub fn restore(&self, item: Item) -> Result<(), Error> {
        self.write(|core| core.store.restore(item))
    }

    pub fn split_at(&self, phrase: PhraseId) -> Result<ConversationId, Error> {
        self.write(|core| core.store.split_at(phrase))
    }

    pub fn join(
        &self,
        one: ConversationId,
        other: ConversationId,
    ) -> Result<ConversationId, Error> {
        self.write(|core| core.store.join(one, other))
    }

    pub fn set_title(&self, id: ConversationId, title: &str, by: TitleBy) -> Result<(), Error> {
        self.write(|core| core.store.set_title(id, title, by))
    }

    /// The app saved a note of [`Self::note_text`] in History: with this,
    /// deleting it there can ask about the phrases.
    pub fn note_made(&self, history_id: &str, items: &[Item]) -> Result<(), Error> {
        let now = utc(self.parts.clock.now().time);
        self.write(|core| core.store.note_made(history_id, now, items))
    }

    fn write<T>(&self, what: impl FnOnce(&mut Core) -> store::Result<T>) -> Result<T, Error> {
        Ok(self.with_core(what)?)
    }
}

/// When a local day begins. Where clocks change at midnight, it is the first
/// moment that has the new date.
fn midnight(clock: &dyn Clock, day: NaiveDate) -> DateTime<Utc> {
    let local = day.and_time(NaiveTime::MIN).and_utc().timestamp_micros();
    let offset = |at: i64| i64::from(clock.local_offset(Time(at))) * 1_000_000;
    // The offset before and after a change that may be near.
    const DAY: i64 = 86_400_000_000;
    let (before, after) = (offset(local - DAY), offset(local + DAY));
    let (early, late) = (local - before.max(after), local - before.min(after));
    let is_that_day = |at: i64| at + offset(at) >= local;
    if is_that_day(early) {
        return utc(Time(early));
    }
    // Between the two the clock jumps over midnight, or it is the later one.
    let (mut no, mut yes) = (early, late);
    while yes - no > 1_000_000 {
        let half = no + (yes - no) / 2;
        if is_that_day(half) {
            yes = half;
        } else {
            no = half;
        }
    }
    utc(Time(yes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use scribe_ambient_audio::Now;

    /// The offset changes from one to the other at a moment.
    struct Changing(i64, i32, i32);

    impl Clock for Changing {
        fn now(&self) -> Now {
            unreachable!()
        }

        fn local_offset(&self, at: Time) -> i32 {
            if at.0 < self.0 {
                self.1
            } else {
                self.2
            }
        }
    }

    #[test]
    fn a_day_begins_at_its_first_moment() {
        let day = NaiveDate::from_ymd_opt(2026, 3, 8).unwrap();
        let at = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
        let begins = |change: &str, before: i32, after: i32| {
            let change = at(change).timestamp_micros();
            midnight(&Changing(change, before * 3600, after * 3600), day)
        };
        // Nowhere near, at two in the morning, and at eleven the evening
        // before.
        assert_eq!(
            begins("2026-01-01T00:00:00Z", 0, -6),
            at("2026-03-08T06:00:00Z")
        );
        assert_eq!(
            begins("2026-03-08T08:00:00Z", -6, -5),
            at("2026-03-08T06:00:00Z")
        );
        assert_eq!(
            begins("2026-03-08T05:00:00Z", -6, -5),
            at("2026-03-08T05:00:00Z")
        );
        // From midnight to one o'clock: there is no midnight.
        assert_eq!(
            begins("2026-03-08T06:00:00Z", -6, -5),
            at("2026-03-08T06:00:00Z")
        );
        // Back an hour at two.
        assert_eq!(
            begins("2026-03-08T07:00:00Z", -5, -6),
            at("2026-03-08T05:00:00Z")
        );
    }
}
