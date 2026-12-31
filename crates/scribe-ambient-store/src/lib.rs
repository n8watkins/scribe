//! Where Scribe's all-day listening keeps what it heard: one row per phrase,
//! its words, and the conversations, dictations, gaps and deletions around
//! them. docs/ROADMAP.md, "Listening on Windows" and "Data", is the plan.
//!
//! The store is one folder the caller names: `ambient.sqlite3`, the audio files
//! under `audio/`, and those of recorded calls under `calls/` (calls.rs). It never opens dictation's database, and nothing
//! that happens in History reaches it by itself.
//!
//! What a caller must do on its own:
//!
//! * Call [`AmbientStore::recover`] once after opening, when the phrases that
//!   never got a row were added (the order is at the top of recover.rs).
//! * Time the 10 seconds a deletion can be undone, then call
//!   [`AmbientStore::erase`].
//! * Call [`AmbientStore::finish_erasing`] every few minutes: another program
//!   may have held a file, or another connection the log. It costs nothing
//!   when nothing is left.
//! * Name audio files as [`audio_path`] does, so that a crash cannot leave one
//!   nobody can place.
//!
//! **Erasing.** SQLite's `secure_delete` clears a deleted row but not the
//! copies that moving rows between pages leaves in the free part of a page,
//! and FTS5's own does not reach them either. So words are only ever in the
//! weekly tables of `words.rs`, and a deletion writes the week again without
//! them and drops the old table, whose pages SQLite does clear.

mod calls;
mod erase;
mod phrases;
mod read;
mod records;
mod recover;
mod schema;
mod talk;
mod words;

#[cfg(test)]
mod erase_tests;
#[cfg(test)]
mod speed_tests;

use std::fmt;
use std::path::{Path, PathBuf};

use chrono::{DateTime, FixedOffset, TimeDelta, TimeZone, Utc};
use rusqlite::{Connection, TransactionBehavior};

pub use calls::{
    call_audio_path, call_folder, Call, CallEnd, CallGap, CallPhrase, Captures, NewCall, Side,
    WholeCall, CALLS_FOLDER,
};
pub use erase::{Deletion, Erased, HistoryCopy, Keep, KeepFor, What};
pub use phrases::{Added, Arrival, Behind, NewDictation, NewPhrase, Outcome};
pub use read::{Conversation, Dictation, Found, NoteText, Phrase, Search, Stretch, Timeline};
pub use records::{DictationSpan, Disclosure, Draft, GuestChoice, Reason, StretchKind};
pub use recover::{audio_path, Recovered};
pub use talk::TitleBy;
/// So that a caller can name a phrase or a call without a crate of its own for
/// it.
pub use uuid::Uuid;

/// The database's file name in the store's folder.
pub const DATABASE_FILE: &str = "ambient.sqlite3";
/// The folder of the audio files, beside the database.
pub const AUDIO_FOLDER: &str = "audio";

/// A conversation ends after this long without speech.
pub const QUIET: TimeDelta = TimeDelta::minutes(5);
/// A conversation longer than this is split at the longest pause of its last
/// hour ([`LATELY`]).
pub const LONGEST: TimeDelta = TimeDelta::hours(2);
/// How far back the pause to split a long conversation at is looked for.
pub const LATELY: TimeDelta = TimeDelta::hours(1);
/// No phrase is longer. Listening cuts at 25 seconds; this only keeps the
/// search for what overlaps a time range short.
pub const LONGEST_PHRASE: TimeDelta = TimeDelta::hours(1);
/// Dictation has its own limit; this only keeps out nonsense.
pub const LONGEST_DICTATION: TimeDelta = TimeDelta::hours(24);

/// An instant with the PC's offset from UTC at that moment.
pub type Moment = DateTime<FixedOffset>;

#[derive(Debug)]
pub enum Error {
    Database(rusqlite::Error),
    Files(std::io::Error),
    /// A newer Scribe wrote this database. It is left alone: this version
    /// could not promise to erase what it does not know.
    NewerVersion(i32),
    /// The end is before the start, before 1970, or too far after it.
    BadTimes,
    /// Not a file right under a folder of `audio/`, or not one of the call and
    /// the side it was given for.
    BadAudioPath(String),
    /// There is no such phrase, dictation or conversation to do this with.
    NotFound,
    /// Text that is only spaces. Deleting is the way to remove words.
    Blank,
    /// Only a conversation and the next one can be joined.
    NotNeighbors,
    /// A recorded call is one conversation: it is neither split nor joined.
    IsACall,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(error) => write!(f, "the listening database failed: {error}"),
            Self::Files(error) => write!(f, "the listening folder failed: {error}"),
            Self::NewerVersion(version) => {
                write!(
                    f,
                    "a newer Scribe wrote the listening database (version {version})"
                )
            }
            Self::BadTimes => f.write_str("the times are not in order"),
            Self::BadAudioPath(path) => write!(f, "not a path of a listening audio file: {path}"),
            Self::NotFound => f.write_str("there is no such entry in the Timeline"),
            Self::Blank => f.write_str("the text is empty"),
            Self::NotNeighbors => f.write_str("only neighboring conversations can be joined"),
            Self::IsACall => f.write_str("a recorded call can't be split or joined"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Database(error) => Some(error),
            Self::Files(error) => Some(error),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error)
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Files(error)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

macro_rules! ids {
    ($($(#[$doc:meta])* $name:ident),*) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub i64);
    )*};
}

ids!(
    /// A phrase. Never given to another one, so `[s1042]` in a draft stays
    /// true.
    PhraseId,
    /// The Timeline's copy of a dictation (not its id in History).
    DictationId,
    ConversationId,
    DeletionId,
    DraftId,
    StretchId
);

/// Something with words on the Timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Item {
    Phrase(PhraseId),
    Dictation(DictationId),
}

impl Item {
    /// The row of its words: a phrase's id, or a dictation's below zero.
    fn key(self) -> i64 {
        match self {
            Self::Phrase(id) => id.0,
            Self::Dictation(id) => -id.0,
        }
    }

    fn from_key(key: i64) -> Self {
        if key < 0 {
            Self::Dictation(DictationId(-key))
        } else {
            Self::Phrase(PhraseId(key))
        }
    }

    /// Its table and its id there.
    fn row(self) -> (&'static str, i64) {
        match self {
            Self::Phrase(id) => ("segments", id.0),
            Self::Dictation(id) => ("spans", id.0),
        }
    }
}

/// An enum stored as text.
macro_rules! stored_as_text {
    ($(#[$doc:meta])* $name:ident { $($(#[$vdoc:meta])* $variant:ident = $text:literal),* $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name { $($(#[$vdoc])* $variant),* }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),* }
            }
        }

        impl rusqlite::ToSql for $name {
            fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
                Ok(self.as_str().into())
            }
        }

        impl rusqlite::types::FromSql for $name {
            fn column_result(
                value: rusqlite::types::ValueRef<'_>,
            ) -> rusqlite::types::FromSqlResult<Self> {
                match value.as_str()? {
                    $($text => Ok(Self::$variant),)*
                    _ => Err(rusqlite::types::FromSqlError::InvalidType),
                }
            }
        }
    };
}
pub(crate) use stored_as_text;

stored_as_text!(
    /// What a phrase is waiting for, or what became of it.
    ///
    /// ```text
    /// new ------> pending --> done, no_text, filtered, failed
    /// new ------> held -----> covered, or back to what it was
    /// new ------> no_text     (too faint to be worth transcribing)
    /// failed ---> pending     (tried again)
    /// any but covered ------> held     (a dictation or a call prompt)
    /// any but held, covered -> done    (its text typed by hand)
    /// ```
    State {
        /// Waiting for its text.
        Pending = "pending",
        /// Said during a dictation, or while a call prompt is unanswered.
        Held = "held",
        Done = "done",
        /// Too faint, or no words found.
        NoText = "no_text",
        /// Invented by the speech engine: hidden, not deleted.
        Filtered = "filtered",
        /// Belongs to a dictation, which has the text.
        Covered = "covered",
        Failed = "failed",
    }
);

stored_as_text!(
    /// Where a phrase was heard.
    Source {
        Room = "room",
        Call = "call",
        Phone = "phone",
    }
);

stored_as_text!(
    /// What a dictation was saved as.
    SavedAs {
        Text = "text",
        Note = "note",
        Audio = "audio",
    }
);

pub struct AmbientStore {
    conn: Connection,
    folder: PathBuf,
    /// Called between the steps of an erase, to crash there.
    #[cfg(test)]
    on_step: Option<Box<dyn FnMut(&'static str)>>,
}

impl AmbientStore {
    /// Opens the store in `folder`, making both when there is none.
    pub fn open(folder: impl AsRef<Path>) -> Result<Self> {
        let folder = folder.as_ref().to_path_buf();
        std::fs::create_dir_all(folder.join(AUDIO_FOLDER))?;
        let conn = Connection::open(folder.join(DATABASE_FILE))?;
        schema::prepare(&conn)?;
        Ok(Self {
            conn,
            folder,
            #[cfg(test)]
            on_step: None,
        })
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// All of `work`, or none of it.
    fn write<T>(&mut self, work: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let done = work(&tx)?;
        tx.commit()?;
        Ok(done)
    }

    /// Reads that must agree with each other.
    fn snapshot<T>(&self, work: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let tx = self.conn.unchecked_transaction()?;
        let done = work(&tx)?;
        tx.commit()?;
        Ok(done)
    }
}

fn ms<Tz: TimeZone>(at: DateTime<Tz>) -> i64 {
    at.timestamp_millis()
}

fn offset_minutes(at: Moment) -> i32 {
    at.offset().local_minus_utc() / 60
}

fn moment(ms: i64, offset_minutes: i32) -> Moment {
    let zone = FixedOffset::east_opt(offset_minutes.saturating_mul(60))
        .unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC is an offset"));
    DateTime::<Utc>::from_timestamp_millis(ms)
        .unwrap_or_default()
        .with_timezone(&zone)
}
