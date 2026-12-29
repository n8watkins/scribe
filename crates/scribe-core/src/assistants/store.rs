//! The assistants in the database: who may connect, what each may read, and
//! the reads themselves.
//!
//! What an assistant reads goes through an [`Access`], and only a key that is
//! connected gives one ([`Database::assistant_access`]). It borrows the
//! database, so key, levels and data are read under one lock. Every read has
//! the levels and today's bounds in its `WHERE` ([`Access::readable`]), never
//! in a filter afterwards, so no count and no page can tell that older
//! entries exist.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, Days, NaiveDate, TimeDelta, TimeZone, Utc};
use rusqlite::{params, types::ToSql, OptionalExtension, Row};
use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    db::{escape_like_query, optional_date, optional_enum_from_json, Database},
    error::CommandError,
    local_day::{created_at_bound, day_start, today_bounds},
    transcript::{Transcript, TranscriptOrigin},
};

/// How long a note an assistant saved is held from the GitHub backup, so it
/// can be undone before it gets there.
pub const NOTE_BACKUP_WAIT: TimeDelta = TimeDelta::minutes(10);
/// The most characters of text on one page of a search.
pub const PAGE_CHARACTERS: usize = 30_000;
/// How long the activity list goes back, and how long a disconnected
/// assistant is kept so the list has its name.
pub(super) const KEPT_FOR: TimeDelta = TimeDelta::days(30);
/// The longest name an assistant can have, in characters.
const MAX_NAME: usize = 60;

/// How much an assistant may read of the dictations, or of the notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Off,
    /// The PC's local day, without combined entries: one made today can hold
    /// older words, and nothing says which.
    Today,
    /// All that Scribe still keeps.
    Everything,
}

impl Level {
    /// The name in the database.
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Today => "today",
            Self::Everything => "everything",
        }
    }

    /// A level this version doesn't know reads as Off.
    fn from_name(name: &str) -> Self {
        match name {
            "today" => Self::Today,
            "everything" => Self::Everything,
            _ => Self::Off,
        }
    }
}

/// One assistant, without its key: Scribe only has the key's hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assistant {
    pub id: String,
    pub name: String,
    pub dictations: Level,
    pub notes: Level,
    pub created_at: DateTime<Utc>,
    /// When it first said hello, or made its first call. None while Scribe
    /// waits for its first start.
    pub first_seen_at: Option<DateTime<Utc>>,
    pub last_used_at: Option<DateTime<Utc>>,
    /// Its key is gone since then, for good.
    pub disconnected_at: Option<DateTime<Utc>>,
}

/// What an assistant did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    ReadDictations,
    ReadNotes,
    SavedNote,
    Suggested,
}

impl Action {
    /// The name in the database.
    fn name(self) -> &'static str {
        match self {
            Self::ReadDictations => "read_dictations",
            Self::ReadNotes => "read_notes",
            Self::SavedNote => "saved_note",
            Self::Suggested => "suggested",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        [
            Self::ReadDictations,
            Self::ReadNotes,
            Self::SavedNote,
            Self::Suggested,
        ]
        .into_iter()
        .find(|action| action.name() == name)
    }
}

/// A line of the activity list. It holds no search words and no text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    pub id: i64,
    pub assistant_id: String,
    pub assistant_name: String,
    pub at: DateTime<Utc>,
    pub action: Action,
    /// How many entries it read, or replacements it suggested.
    pub entries: u32,
    /// The local day of the oldest entry it read.
    pub oldest_day: Option<NaiveDate>,
    /// The note it saved, for as long as that exists.
    pub note_id: Option<String>,
}

/// Which entries a search looks at.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Kind {
    /// The person's own words: dictations and notes, without combined entries
    /// and the notes assistants saved.
    #[default]
    Spoken,
    /// All dictations, combined entries among them.
    Dictations,
    /// All notes, those assistants saved among them.
    Notes,
}

/// What to search for. The default is everything the person said.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Search {
    /// A phrase, matched as History's search does.
    pub words: Option<String>,
    /// The first and the last local day, both included.
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub kind: Kind,
    /// The most entries on the page.
    pub limit: u32,
    /// Where the page before ended.
    pub after: Option<Position>,
}

/// Where a page ended: after this entry, or within it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Position {
    /// Its `created_at` exactly as stored, which is what the pages are
    /// ordered by.
    pub created_at: String,
    pub id: String,
    /// How many of its characters were given, when that was not all of it.
    pub characters: Option<usize>,
}

/// An entry as an assistant reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub is_note: bool,
    pub origin: Option<TranscriptOrigin>,
    pub saved_by: Option<String>,
    /// When its text was ready.
    pub created_at: DateTime<Utc>,
    /// The recording's times, as `Transcript` has them.
    pub started_at: Option<DateTime<Utc>>,
    pub stopped_at: Option<DateTime<Utc>>,
    pub utc_offset_minutes: Option<i32>,
    pub text: String,
    /// Its text goes on on the next page.
    pub continues: bool,
}

/// One page of a search, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// How many entries match in all, of those this assistant may read.
    pub matching: u32,
    pub entries: Vec<Entry>,
    /// Where the next page begins. None on the last one.
    pub next: Option<Position>,
}

/// The person's words and entries in a span, as Home counts them: notes
/// assistants saved are left out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Count {
    pub words: u64,
    pub dictations: u32,
}

/// The dictation stats. Only today's at [`Level::Today`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stats {
    pub today: Count,
    /// Today and the six local days before it.
    pub last_7_days: Option<Count>,
    pub all_time: Option<Count>,
}

/// A note that was just saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedNote {
    pub note: Transcript,
    /// For `NoteSyncWorker::notify_at`, once the database is let go of.
    pub backup_after: DateTime<Utc>,
}

const ASSISTANT_COLUMNS: &str = "id, name, dictations, notes, created_at, first_seen_at, \
                                 last_used_at, disconnected_at";
const ENTRY_COLUMNS: &str = "id, is_note, origin, saved_by, created_at, started_at, stopped_at, \
                             utc_offset_minutes, text";
const OWN_WORDS: &str = "origin IS NOT 'assistant'";

/// The assistants themselves.
impl Database {
    /// Adds an assistant, which begins at Today only for both. Answers it
    /// with its key, which can't be read again.
    pub fn add_assistant(
        &self,
        name: &str,
        now: DateTime<Utc>,
    ) -> Result<(Assistant, String), CommandError> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control)
        {
            return Err(CommandError::new(
                "invalid_assistant_name",
                format!("Give the assistant a name of up to {MAX_NAME} characters."),
            ));
        }
        let assistant = Assistant {
            id: Uuid::new_v4().to_string(),
            name: name.to_string(),
            dictations: Level::Today,
            notes: Level::Today,
            created_at: now,
            first_seen_at: None,
            last_used_at: None,
            disconnected_at: None,
        };
        let key = new_key();
        self.conn
            .execute(
                "INSERT INTO assistants (id, name, key_hash, dictations, notes, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    assistant.id,
                    assistant.name,
                    hash_of(&key),
                    assistant.dictations.name(),
                    assistant.notes.name(),
                    now.to_rfc3339(),
                ],
            )
            .map_err(CommandError::database)?;
        Ok((assistant, key))
    }

    /// Every assistant, the disconnected ones of the last 30 days among them,
    /// in the order they were added.
    pub fn assistants(&self) -> Result<Vec<Assistant>, CommandError> {
        let mut statement = self
            .conn
            .prepare(&format!(
                "SELECT {ASSISTANT_COLUMNS} FROM assistants ORDER BY created_at, id"
            ))
            .map_err(CommandError::database)?;
        let rows = statement
            .query_map([], assistant_from_row)
            .map_err(CommandError::database)?;
        rows.collect::<Result<_, _>>()
            .map_err(CommandError::database)
    }

    /// The connected assistant with this key.
    pub fn assistant_by_key(&self, key: &str) -> Result<Option<Assistant>, CommandError> {
        self.conn
            .query_row(
                &format!(
                    "SELECT {ASSISTANT_COLUMNS} FROM assistants
                     WHERE key_hash = ?1 AND disconnected_at IS NULL"
                ),
                [hash_of(key)],
                assistant_from_row,
            )
            .optional()
            .map_err(CommandError::database)
    }

    pub fn set_assistant_levels(
        &self,
        id: &str,
        dictations: Level,
        notes: Level,
    ) -> Result<(), CommandError> {
        self.change_connected(
            "dictations = ?2, notes = ?3",
            params![id, dictations.name(), notes.name()],
        )
    }

    /// Gives a connected assistant a new key; the one before stops working.
    pub fn new_assistant_key(&self, id: &str) -> Result<String, CommandError> {
        let key = new_key();
        self.change_connected("key_hash = ?2", params![id, hash_of(&key)])?;
        Ok(key)
    }

    /// Ends an assistant's access for good. Its row stays, so the activity
    /// list still has its name.
    pub fn disconnect_assistant(&self, id: &str, now: DateTime<Utc>) -> Result<(), CommandError> {
        self.change_connected(
            "key_hash = NULL, disconnected_at = ?2",
            params![id, now.to_rfc3339()],
        )
    }

    /// The assistant started its side of the connection.
    pub fn assistant_was_seen(&self, id: &str, now: DateTime<Utc>) -> Result<(), CommandError> {
        self.change_connected(
            "first_seen_at = COALESCE(first_seen_at, ?2)",
            params![id, now.to_rfc3339()],
        )
    }

    /// The assistant used a tool.
    pub fn assistant_was_used(&self, id: &str, now: DateTime<Utc>) -> Result<(), CommandError> {
        self.change_connected(
            "first_seen_at = COALESCE(first_seen_at, ?2), last_used_at = ?2",
            params![id, now.to_rfc3339()],
        )
    }

    /// Updates the assistant whose id is `?1`, when it is connected.
    fn change_connected(&self, set: &str, values: &[&dyn ToSql]) -> Result<(), CommandError> {
        let changed = self
            .conn
            .execute(
                &format!("UPDATE assistants SET {set} WHERE id = ?1 AND disconnected_at IS NULL"),
                values,
            )
            .map_err(CommandError::database)?;
        if changed == 0 {
            return Err(CommandError::new(
                "assistant_not_connected",
                "This assistant is no longer connected.",
            ));
        }
        Ok(())
    }

    /// Adds a line to the activity list and answers its id.
    pub fn add_assistant_activity(
        &self,
        assistant_id: &str,
        at: DateTime<Utc>,
        action: Action,
        entries: u32,
        oldest_day: Option<NaiveDate>,
        note_id: Option<&str>,
    ) -> Result<i64, CommandError> {
        self.conn
            .execute(
                "INSERT INTO assistant_activity
                    (assistant_id, at, action, entries, oldest_day, note_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    assistant_id,
                    at.to_rfc3339(),
                    action.name(),
                    entries,
                    oldest_day.map(|day| day.to_string()),
                    note_id,
                ],
            )
            .map_err(CommandError::database)?;
        Ok(self.conn.last_insert_rowid())
    }

    /// The newest `limit` lines of the activity list, newest first. An action
    /// this version doesn't know is left out.
    pub fn assistant_activity(&self, limit: u32) -> Result<Vec<Activity>, CommandError> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT activity.id, assistant_id, assistants.name, at, action, entries, oldest_day,
                        (SELECT id FROM transcripts WHERE id = note_id)
                 FROM assistant_activity AS activity
                 JOIN assistants ON assistants.id = assistant_id
                 ORDER BY at DESC, activity.id DESC
                 LIMIT ?1",
            )
            .map_err(CommandError::database)?;
        let rows = statement
            .query_map([limit], |row| {
                let action: String = row.get(4)?;
                let oldest_day: Option<String> = row.get(6)?;
                let activity = (Action::from_name(&action), optional_date(Some(row.get(3)?)));
                let (Some(action), Some(at)) = activity else {
                    return Ok(None);
                };
                Ok(Some(Activity {
                    id: row.get(0)?,
                    assistant_id: row.get(1)?,
                    assistant_name: row.get(2)?,
                    at,
                    action,
                    entries: row.get(5)?,
                    oldest_day: oldest_day.and_then(|day| day.parse().ok()),
                    note_id: row.get(7)?,
                }))
            })
            .map_err(CommandError::database)?;
        rows.filter_map(Result::transpose)
            .collect::<Result<_, _>>()
            .map_err(CommandError::database)
    }

    /// Removes activity, and assistants disconnected, more than 30 days ago.
    /// Once per start (`data_hygiene::run_startup_maintenance`).
    pub fn forget_old_assistants(&self, now: DateTime<Utc>) -> Result<(), CommandError> {
        let cutoff = (now - KEPT_FOR).to_rfc3339();
        for old in [
            "DELETE FROM assistant_activity WHERE at < ?1",
            // Not one whose name the Words page still shows.
            "DELETE FROM assistants WHERE disconnected_at < ?1 AND id NOT IN (
                 SELECT assistant_id FROM suggestions
                 WHERE assistant_id IS NOT NULL AND (state = 'waiting' OR decided_at >= ?1))",
        ] {
            self.conn
                .execute(old, [&cutoff])
                .map_err(CommandError::database)?;
        }
        Ok(())
    }

    /// What the assistant with this key may read and save when it is `now` on
    /// a computer in `zone`. None for a key that is unknown or disconnected.
    pub fn assistant_access<Z: TimeZone>(
        &self,
        key: &str,
        now: DateTime<Utc>,
        zone: Z,
    ) -> Result<Option<Access<'_, Z>>, CommandError> {
        Ok(self.assistant_by_key(key)?.map(|assistant| {
            let (from, to) = today_bounds(now, &zone);
            Access {
                db: self,
                assistant,
                now,
                today: (created_at_bound(from), created_at_bound(to)),
                zone,
            }
        }))
    }
}

/// One assistant's way to the entries, for one call. Get a new one for the
/// next: the levels may have changed.
pub struct Access<'db, Z: TimeZone> {
    db: &'db Database,
    assistant: Assistant,
    now: DateTime<Utc>,
    zone: Z,
    /// The first instant of today and of tomorrow.
    today: (String, String),
}

impl<Z: TimeZone> Access<'_, Z> {
    pub fn assistant(&self) -> &Assistant {
        &self.assistant
    }

    /// The entries this assistant may read. Every query for entries begins
    /// with it.
    fn readable(&self) -> Conditions {
        let mut readable = Conditions::default();
        let mut of_kind = |kind: &str, level: Level| match level {
            Level::Off => "0".to_string(),
            Level::Everything => kind.to_string(),
            Level::Today => {
                readable.values.push(Box::new(self.today.0.clone()));
                readable.values.push(Box::new(self.today.1.clone()));
                format!(
                    "({kind} AND origin IS NOT 'combined' \
                     AND created_at >= ? AND created_at < ?)"
                )
            }
        };
        let dictations = of_kind("COALESCE(is_note, 0) = 0", self.assistant.dictations);
        let notes = of_kind("COALESCE(is_note, 0) <> 0", self.assistant.notes);
        readable.sql = format!("({dictations} OR {notes})");
        readable
    }

    /// The first instant of `day`, to compare `created_at` with.
    fn day_bound(&self, day: Option<NaiveDate>) -> String {
        day.and_then(|day| day_start(day, &self.zone))
            .map(created_at_bound)
            // A year past 9999 has a sign and would sort first.
            .filter(|bound| !bound.starts_with('+'))
            .unwrap_or_else(|| AFTER_EVERY_DATE.to_string())
    }

    /// A page of the entries `search` asks for, newest first. It ends at
    /// `search.limit` entries or [`PAGE_CHARACTERS`]; an entry longer than
    /// that has a page of its own and goes on on the next.
    pub fn search(&self, search: &Search) -> Result<Page, CommandError> {
        let mut found = self.readable();
        match search.kind {
            Kind::Spoken => found.and("origin IS NOT 'combined' AND origin IS NOT 'assistant'", []),
            Kind::Dictations => found.and("COALESCE(is_note, 0) = 0", []),
            Kind::Notes => found.and("COALESCE(is_note, 0) <> 0", []),
        }
        let words = search.words.as_deref().map(str::trim).unwrap_or_default();
        if !words.is_empty() {
            let pattern = format!("%{}%", escape_like_query(words));
            found.and("text LIKE ? ESCAPE '\\'", [pattern]);
        }
        if let Some(from) = search.from {
            found.and("created_at >= ?", [self.day_bound(Some(from))]);
        }
        if let Some(to) = search.to {
            let next_day = to.checked_add_days(Days::new(1));
            found.and("created_at < ?", [self.day_bound(next_day)]);
        }
        let matching = self
            .db
            .conn
            .query_row(
                &format!("SELECT COUNT(*) FROM transcripts WHERE {}", found.sql),
                found.values().as_slice(),
                |row| row.get(0),
            )
            .map_err(CommandError::database)?;

        if let Some(after) = &search.after {
            // The entry the page ended in comes again, for the rest of it.
            let after_it = if after.characters.is_some() {
                "(created_at, id) <= (?, ?)"
            } else {
                "(created_at, id) < (?, ?)"
            };
            found.and(after_it, [after.created_at.clone(), after.id.clone()]);
        }
        // One more, to know whether there is a next page, and one for an
        // entry with nothing left to give.
        found
            .values
            .push(Box::new(i64::from(search.limit).saturating_add(2)));
        let mut statement = self
            .db
            .conn
            .prepare(&format!(
                "SELECT {ENTRY_COLUMNS} FROM transcripts WHERE {}
                 ORDER BY created_at DESC, id DESC LIMIT ?",
                found.sql
            ))
            .map_err(CommandError::database)?;
        let rows = statement
            .query_map(found.values().as_slice(), |row| {
                Ok((row.get::<_, String>(4)?, entry_from_row(row)?))
            })
            .map_err(CommandError::database)?;

        let mut page = Page {
            matching,
            entries: Vec::new(),
            next: None,
        };
        let mut left = PAGE_CHARACTERS;
        let mut last: Option<Position> = None;
        for row in rows {
            let (created_at, mut entry) = row.map_err(CommandError::database)?;
            let given = search
                .after
                .as_ref()
                .filter(|after| after.id == entry.id)
                .and_then(|after| after.characters)
                .unwrap_or(0);
            if given > 0 {
                entry.text = entry.text.chars().skip(given).collect();
                if entry.text.is_empty() {
                    // It was made shorter since.
                    continue;
                }
            }
            let length = entry.text.chars().count();
            let full = page.entries.len() as u64 >= u64::from(search.limit);
            if full || (length > left && !page.entries.is_empty()) {
                page.next = last;
                break;
            }
            let mut position = Position {
                created_at,
                id: entry.id.clone(),
                characters: None,
            };
            if length > left {
                entry.text = entry.text.chars().take(left).collect();
                entry.continues = true;
                position.characters = Some(given + left);
                page.entries.push(entry);
                page.next = Some(position);
                break;
            }
            left -= length;
            page.entries.push(entry);
            last = Some(position);
        }
        Ok(page)
    }

    /// The entry with this id, whole. None, by the same query, for one that
    /// never was, one that was deleted and one this assistant may not read.
    pub fn entry(&self, id: &str) -> Result<Option<Entry>, CommandError> {
        let mut wanted = self.readable();
        wanted.and("id = ?", [id.to_string()]);
        self.db
            .conn
            .query_row(
                &format!(
                    "SELECT {ENTRY_COLUMNS} FROM transcripts WHERE {}",
                    wanted.sql
                ),
                wanted.values().as_slice(),
                entry_from_row,
            )
            .optional()
            .map_err(CommandError::database)
    }

    /// The person's words and dictations, their notes among them as far as
    /// this assistant may read notes. None when it may not read dictations.
    pub fn stats(&self) -> Result<Option<Stats>, CommandError> {
        let count = |from: Option<String>| {
            let mut counted = self.readable();
            counted.and(OWN_WORDS, []);
            if let Some(from) = from {
                counted.and("created_at >= ?", [from]);
            }
            self.count(&counted)
        };
        let mut today = self.readable();
        today.and(OWN_WORDS, []);
        today.and(
            "created_at >= ? AND created_at < ?",
            [self.today.0.clone(), self.today.1.clone()],
        );
        let today = self.count(&today)?;
        Ok(match self.assistant.dictations {
            Level::Off => None,
            Level::Today => Some(Stats {
                today,
                last_7_days: None,
                all_time: None,
            }),
            Level::Everything => {
                let first = self
                    .now
                    .with_timezone(&self.zone)
                    .date_naive()
                    .checked_sub_days(Days::new(6));
                Some(Stats {
                    today,
                    last_7_days: Some(count(Some(self.day_bound(first)))?),
                    all_time: Some(count(None)?),
                })
            }
        })
    }

    fn count(&self, counted: &Conditions) -> Result<Count, CommandError> {
        self.db
            .conn
            .query_row(
                &format!(
                    "SELECT COALESCE(SUM(word_count), 0), COUNT(*) FROM transcripts WHERE {}",
                    counted.sql
                ),
                counted.values().as_slice(),
                |row| {
                    Ok(Count {
                        words: row.get::<_, i64>(0)?.max(0) as u64,
                        dictations: row.get(1)?,
                    })
                },
            )
            .map_err(CommandError::database)
    }

    /// Saves a note in the assistant's name, held from the GitHub backup for
    /// [`NOTE_BACKUP_WAIT`]. None when its notes are Off. The caller passes
    /// the time to the backup's worker ([`SavedNote::backup_after`]).
    pub fn save_note(&self, text: &str) -> Result<Option<SavedNote>, CommandError> {
        if self.assistant.notes == Level::Off {
            return Ok(None);
        }
        let mut note = Transcript::new_last_buffer(text, None, None, None)
            .ok_or_else(|| CommandError::new("empty_transcript", "A note needs some text."))?;
        note.created_at = self.now;
        note.is_note = true;
        note.origin = Some(TranscriptOrigin::Assistant);
        note.saved_by = Some(self.assistant.name.clone());
        let backup_after = self.now + NOTE_BACKUP_WAIT;
        self.db.save_held_note(&note, backup_after)?;
        Ok(Some(SavedNote { note, backup_after }))
    }
}

/// Sorts after every `created_at`.
const AFTER_EVERY_DATE: &str = ":";

/// A `WHERE` with the values it binds, in order.
#[derive(Default)]
struct Conditions {
    sql: String,
    values: Vec<Box<dyn ToSql>>,
}

impl Conditions {
    fn and<const N: usize>(&mut self, sql: &str, values: [String; N]) {
        self.sql = format!("{} AND {sql}", self.sql);
        for value in values {
            self.values.push(Box::new(value));
        }
    }

    fn values(&self) -> Vec<&dyn ToSql> {
        self.values.iter().map(AsRef::as_ref).collect()
    }
}

/// `scribe_` and 32 random bytes. A random (v4) UUID holds 122 random bits
/// from the operating system; the hash of three has all of its 256.
fn new_key() -> String {
    let mut random = Sha256::new();
    for _ in 0..3 {
        random.update(Uuid::new_v4().as_bytes());
    }
    format!("scribe_{}", URL_SAFE_NO_PAD.encode(random.finalize()))
}

/// A key is random, so it needs no slow hash.
fn hash_of(key: &str) -> String {
    format!("{:x}", Sha256::digest(key))
}

fn assistant_from_row(row: &Row<'_>) -> rusqlite::Result<Assistant> {
    let level = |index| {
        row.get::<_, String>(index)
            .map(|name| Level::from_name(&name))
    };
    Ok(Assistant {
        id: row.get(0)?,
        name: row.get(1)?,
        dictations: level(2)?,
        notes: level(3)?,
        created_at: optional_date(row.get(4)?).unwrap_or_default(),
        first_seen_at: optional_date(row.get(5)?),
        last_used_at: optional_date(row.get(6)?),
        disconnected_at: optional_date(row.get(7)?),
    })
}

fn entry_from_row(row: &Row<'_>) -> rusqlite::Result<Entry> {
    Ok(Entry {
        id: row.get(0)?,
        is_note: row.get::<_, Option<bool>>(1)?.unwrap_or(false),
        origin: optional_enum_from_json(row.get(2)?),
        saved_by: row.get(3)?,
        created_at: optional_date(row.get(4)?).unwrap_or_default(),
        started_at: optional_date(row.get(5)?),
        stopped_at: optional_date(row.get(6)?),
        utc_offset_minutes: row.get(7)?,
        text: row.get(8)?,
        continues: false,
    })
}

#[cfg(test)]
mod tests;
