//! Reading the Timeline: a stretch of time, a conversation, a search, and the
//! text for a note. Nothing here shows what is being deleted, held, or
//! covered by a dictation.

use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension, Params};

use crate::{
    calls, ms, phrases::moment_at, words, AmbientStore, ConversationId, DictationId, Item, Moment,
    PhraseId, Reason, Result, SavedAs, Source, State, StretchId, StretchKind, TitleBy,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phrase {
    pub id: PhraseId,
    pub uuid: String,
    pub source: Source,
    pub state: State,
    pub started_at: Moment,
    pub ended_at: Moment,
    /// `None` for sound outside every conversation.
    pub conversation: Option<ConversationId>,
    /// The text as it reads now. `None` until there is one, and for text the
    /// engine made up.
    pub text: Option<String>,
    /// The wording from before an edit.
    pub original: Option<String>,
    pub edited: bool,
    pub private: bool,
    /// Its audio file, relative to the store's folder.
    pub audio: Option<String>,
}

const PHRASE: &str = "SELECT id, uuid, source, state, started_at, ended_at, utc_offset,
    conversation_id, edited, private, audio_path FROM segments";

impl Phrase {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: PhraseId(row.get(0)?),
            uuid: row.get(1)?,
            source: row.get(2)?,
            state: row.get(3)?,
            started_at: moment_at(row, 4, 6)?,
            ended_at: moment_at(row, 5, 6)?,
            conversation: row.get::<_, Option<i64>>(7)?.map(ConversationId),
            text: None,
            original: None,
            edited: row.get(8)?,
            private: row.get(9)?,
            audio: row.get(10)?,
        })
    }

    /// The phrases `condition` finds, with their text.
    pub(crate) fn list(
        conn: &Connection,
        condition: &str,
        params: impl Params,
    ) -> Result<Vec<Self>> {
        let mut phrases = conn
            .prepare_cached(&format!("{PHRASE} WHERE {condition}"))?
            .query_map(params, Self::from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for phrase in &mut phrases {
            if phrase.state != State::Done {
                continue;
            }
            let words = words::read(conn, Item::Phrase(phrase.id), ms(phrase.started_at))?;
            if let Some(words) = words {
                phrase.text = Some(words.text);
                phrase.original = words.original;
            }
        }
        Ok(phrases)
    }

    pub(crate) fn load(conn: &Connection, id: i64) -> Result<Option<Self>> {
        Ok(Self::list(conn, "id = ?1 AND deletion_id IS NULL", [id])?
            .into_iter()
            .next())
    }
}

/// The Timeline's copy of something dictated while listening was on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dictation {
    pub id: DictationId,
    /// Its id in History, where it may be gone by now.
    pub history_id: String,
    pub saved_as: SavedAs,
    pub started_at: Moment,
    pub ended_at: Moment,
    /// Empty when History had no text of it.
    pub text: String,
    pub original: Option<String>,
    pub edited: bool,
    pub private: bool,
    /// Listening's own audio of it, in order.
    pub audio: Vec<String>,
}

impl Dictation {
    pub(crate) fn list(
        conn: &Connection,
        condition: &str,
        params: impl Params,
    ) -> Result<Vec<Self>> {
        let mut dictations = conn
            .prepare_cached(&format!(
                "SELECT id, history_id, saved_as, started_at, ended_at, utc_offset, edited, private
                 FROM spans WHERE kind = 'dictation' AND deletion_id IS NULL AND {condition}"
            ))?
            .query_map(params, |row| {
                Ok(Self {
                    id: DictationId(row.get(0)?),
                    history_id: row.get(1)?,
                    saved_as: row.get(2)?,
                    started_at: moment_at(row, 3, 5)?,
                    ended_at: moment_at(row, 4, 5)?,
                    text: String::new(),
                    original: None,
                    edited: row.get(6)?,
                    private: row.get(7)?,
                    audio: Vec::new(),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for dictation in &mut dictations {
            let item = Item::Dictation(dictation.id);
            if let Some(words) = words::read(conn, item, ms(dictation.started_at))? {
                dictation.text = words.text;
                dictation.original = words.original;
            }
            dictation.audio = conn
                .prepare_cached(
                    "SELECT audio_path FROM segments WHERE dictation = ?1
                       AND audio_path IS NOT NULL AND deletion_id IS NULL
                     ORDER BY started_at, id",
                )?
                .query_map([dictation.id.0], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
        }
        Ok(dictations)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversation {
    pub id: ConversationId,
    /// From its first talk to its last, also when a day was asked for that
    /// has only part of it.
    pub started_at: Moment,
    pub ended_at: Moment,
    pub title: Option<String>,
    pub title_by: Option<TitleBy>,
    pub private: bool,
    /// Phrases that are talk.
    pub phrases: usize,
    /// How many of them wait for their text.
    pub waiting: usize,
}

// A title Scribe made from the words goes with them at once, not only when
// they are erased.
const CONVERSATION: &str = "SELECT c.id, c.started_at, c.ended_at, c.utc_offset,
    iif(c.title_by = 'scribe' AND EXISTS (SELECT 1 FROM segments
          WHERE conversation_id = c.id AND deletion_id IS NOT NULL), NULL, c.title) AS shown,
    c.title_by, c.private,
    (SELECT count(*) FROM segments WHERE conversation_id = c.id
       AND state IN ('pending', 'done', 'failed') AND deletion_id IS NULL),
    (SELECT count(*) FROM segments WHERE conversation_id = c.id
       AND state = 'pending' AND deletion_id IS NULL)
    FROM conversations c";

impl Conversation {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        let title: Option<String> = row.get(4)?;
        Ok(Self {
            id: ConversationId(row.get(0)?),
            started_at: moment_at(row, 1, 3)?,
            ended_at: moment_at(row, 2, 3)?,
            title_by: if title.is_some() { row.get(5)? } else { None },
            title,
            private: row.get(6)?,
            phrases: row.get::<_, i64>(7)? as usize,
            waiting: row.get::<_, i64>(8)? as usize,
        })
    }

    pub(crate) fn load(conn: &Connection, id: ConversationId) -> Result<Option<Self>> {
        Ok(conn
            .prepare_cached(&format!(
                "{CONVERSATION} WHERE c.id = ?1 AND c.started_at IS NOT NULL"
            ))?
            .query_row([id.0], Self::from_row)
            .optional()?)
    }
}

/// A stretch that is not talk, or a [`StretchKind::Unconfirmed`] one over it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stretch {
    pub id: StretchId,
    pub kind: StretchKind,
    pub reason: Option<Reason>,
    pub started_at: Moment,
    /// `None` while it lasts.
    pub ended_at: Option<Moment>,
}

impl Stretch {
    pub(crate) fn list(
        conn: &Connection,
        condition: &str,
        params: impl Params,
    ) -> Result<Vec<Self>> {
        let stretches = conn
            .prepare_cached(&format!(
                "SELECT id, kind, reason, started_at, ended_at, utc_offset FROM spans
                 WHERE kind <> 'dictation' AND {condition}"
            ))?
            .query_map(params, |row| {
                Ok(Self {
                    id: StretchId(row.get(0)?),
                    kind: row.get(1)?,
                    reason: row.get(2)?,
                    started_at: moment_at(row, 3, 5)?,
                    ended_at: match row.get::<_, Option<i64>>(4)? {
                        Some(_) => Some(moment_at(row, 4, 5)?),
                        None => None,
                    },
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(stretches)
    }
}

/// Everything on the Timeline in a stretch of time, each list oldest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Timeline {
    /// The conversations the phrases are from.
    pub conversations: Vec<Conversation>,
    pub phrases: Vec<Phrase>,
    pub dictations: Vec<Dictation>,
    /// Those of the room. What one side of a call missed is no time in which
    /// nothing was heard: [`AmbientStore::whole_call`] has it.
    pub stretches: Vec<Stretch>,
}

/// What to search for.
#[derive(Debug, Clone)]
pub struct Search<'a> {
    /// Every word must be in the line; the last may be only its start.
    pub words: &'a str,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    /// Whether private lines are found too: yes on the Timeline, no for
    /// anything that leaves the PC.
    pub private: bool,
    pub limit: usize,
}

/// A line a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub item: Item,
    /// `None` for a dictation.
    pub conversation: Option<ConversationId>,
    pub started_at: Moment,
    pub text: String,
    pub private: bool,
}

/// The text of selected phrases, for a new note in History.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoteText {
    /// One line per phrase, in the order they were said.
    pub text: String,
    /// When the first of them was said.
    pub started_at: Option<Moment>,
    /// What it was made from, for [`AmbientStore::note_made`].
    pub items: Vec<Item>,
    /// How many were left out because they are private.
    pub private: usize,
    /// How many have talk but no text, yet or at all: the note misses them.
    pub missing: usize,
}

impl AmbientStore {
    /// What began in `from..to`, and the stretches without talk that reach
    /// into it. For a day, ask for the first instants of the local day and
    /// the next (scribe-core's `local_day`): a phrase belongs to the day it
    /// began.
    ///
    /// What was said on a call is among it, both sides in the order they began,
    /// so one phrase may begin before the one above it ends.
    /// [`AmbientStore::calls`] says which conversations are calls.
    pub fn read(&self, from: DateTime<Utc>, to: DateTime<Utc>) -> Result<Timeline> {
        let (from, to) = (ms(from), ms(to));
        self.snapshot(|conn| {
            let phrases = Phrase::list(
                conn,
                "started_at >= ?1 AND started_at < ?2 AND deletion_id IS NULL
                 AND state NOT IN ('held', 'covered') ORDER BY started_at, id",
                [from, to],
            )?;
            let mut ids: Vec<_> = phrases
                .iter()
                .filter_map(|phrase| phrase.conversation)
                .collect();
            ids.sort_unstable();
            ids.dedup();
            let mut conversations = Vec::new();
            for id in ids {
                conversations.extend(Conversation::load(conn, id)?);
            }
            conversations.sort_by_key(|conversation| (conversation.started_at, conversation.id));
            Ok(Timeline {
                conversations,
                phrases,
                dictations: Dictation::list(
                    conn,
                    "started_at >= ?1 AND started_at < ?2 ORDER BY started_at, id",
                    [from, to],
                )?,
                stretches: Stretch::list(
                    conn,
                    "started_at < ?2 AND (ended_at IS NULL OR ended_at > ?1) AND call_id IS NULL
                     ORDER BY started_at, id",
                    [from, to],
                )?,
            })
        })
    }

    pub fn phrase(&self, id: PhraseId) -> Result<Option<Phrase>> {
        self.snapshot(|conn| Phrase::load(conn, id.0))
    }

    pub fn conversation(&self, id: ConversationId) -> Result<Option<Conversation>> {
        self.snapshot(|conn| Conversation::load(conn, id))
    }

    /// The phrases of a conversation, also those without words.
    pub fn conversation_phrases(&self, id: ConversationId) -> Result<Vec<Phrase>> {
        self.snapshot(|conn| {
            Phrase::list(
                conn,
                "conversation_id = ?1 AND deletion_id IS NULL ORDER BY started_at, id",
                [id.0],
            )
        })
    }

    /// "What we just talked about": the conversation whose last words are the
    /// latest. Dictations never count.
    pub fn recent_conversation(&self) -> Result<Option<Conversation>> {
        Ok(self
            .conn
            .prepare_cached(&format!(
                "{CONVERSATION} WHERE c.ended_at IS NOT NULL
                 ORDER BY c.ended_at DESC, c.id DESC LIMIT 1"
            ))?
            .query_row([], Conversation::from_row)
            .optional()?)
    }

    /// The lines that have all the words, newest first.
    pub fn search(&self, search: &Search) -> Result<Vec<Found>> {
        let Some(query) = words::query(search.words) else {
            return Ok(Vec::new());
        };
        let from = search.from.map_or(0, ms);
        let to = search.to.map_or(i64::MAX, ms);
        self.snapshot(|conn| {
            let mut found: Vec<Found> = Vec::new();
            // Weeks follow each other, so the newest lines are in the first
            // tables and the rest need not be looked at.
            for table in words::tables(conn, words::week_of(from), words::week_of(to))? {
                if found.len() >= search.limit {
                    break;
                }
                let hits = conn
                    .prepare_cached(&format!(
                        "SELECT w.rowid, coalesce(s.started_at, d.started_at) AS at,
                                coalesce(s.utc_offset, d.utc_offset), s.conversation_id,
                                coalesce(s.private, d.private) AS hush
                         FROM {table} w
                         LEFT JOIN segments s
                           ON s.id = w.rowid AND s.state = 'done' AND s.deletion_id IS NULL
                         LEFT JOIN spans d ON d.id = -w.rowid AND d.deletion_id IS NULL
                         WHERE {table} MATCH ?1 AND at >= ?2 AND at < ?3 AND (?4 OR NOT hush)
                         ORDER BY at DESC, w.rowid DESC LIMIT ?5"
                    ))?
                    .query_map(
                        params![
                            query,
                            from,
                            to,
                            search.private,
                            (search.limit - found.len()) as i64
                        ],
                        |row| {
                            Ok(Found {
                                item: Item::from_key(row.get(0)?),
                                started_at: moment_at(row, 1, 2)?,
                                conversation: row.get::<_, Option<i64>>(3)?.map(ConversationId),
                                private: row.get(4)?,
                                text: String::new(),
                            })
                        },
                    )?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                for mut hit in hits {
                    if let Some(words) = words::read(conn, hit.item, ms(hit.started_at))? {
                        hit.text = words.text;
                    }
                    found.push(hit);
                }
            }
            Ok(found)
        })
    }

    /// The text for a note of `items`, as it reads now. Private ones are left
    /// out and counted; sounds without words add nothing. A line from a call
    /// begins with "Me: " or "Them: ".
    pub fn note_text(&self, items: &[Item]) -> Result<NoteText> {
        self.snapshot(|conn| {
            let mut items = items.to_vec();
            items.sort_unstable();
            items.dedup();
            let mut lines: Vec<(Moment, Item, String)> = Vec::new();
            let mut note = NoteText::default();
            for item in items {
                let (at, private, state, text) = match item {
                    Item::Phrase(id) => match Phrase::load(conn, id.0)? {
                        Some(phrase) => {
                            (phrase.started_at, phrase.private, phrase.state, phrase.text)
                        }
                        None => continue,
                    },
                    Item::Dictation(id) => match Dictation::list(conn, "id = ?1", [id.0])?.pop() {
                        Some(dictation) => (
                            dictation.started_at,
                            dictation.private,
                            State::Done,
                            Some(dictation.text).filter(|text| !text.is_empty()),
                        ),
                        None => continue,
                    },
                };
                match (private, state, text) {
                    (true, State::Pending | State::Done | State::Failed, _) => note.private += 1,
                    (false, State::Pending | State::Failed, _) => note.missing += 1,
                    (false, _, Some(text)) => {
                        let side = match item {
                            Item::Phrase(id) => calls::place_of(conn, id)?,
                            Item::Dictation(_) => None,
                        };
                        let line = match side {
                            Some((_, side)) => format!("{}: {text}", side.label()),
                            None => text,
                        };
                        lines.push((at, item, line));
                    }
                    _ => {}
                }
            }
            lines.sort_unstable_by_key(|(at, item, _)| (*at, *item));
            note.started_at = lines.first().map(|(at, ..)| *at);
            note.items = lines.iter().map(|(_, item, _)| *item).collect();
            note.text = lines
                .into_iter()
                .map(|(.., text)| text)
                .collect::<Vec<_>>()
                .join("\n");
            Ok(note)
        })
    }
}
