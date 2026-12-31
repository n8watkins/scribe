//! Phrases coming in, their states (`State` in lib.rs), and what a person
//! changes about them.

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::{
    calls, erase, moment, ms, recover, talk, words, words::Words, AmbientStore, DeletionId,
    DictationId, Error, Item, Moment, Phrase, PhraseId, Result, SavedAs, Side, Source, State,
    LONGEST_DICTATION, LONGEST_PHRASE,
};

/// How a phrase arrives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrival {
    /// To be transcribed.
    Pending,
    /// Said during a dictation, or while a call prompt is unanswered.
    Held,
    /// Too faint to be worth transcribing: it stays as audio.
    Faint,
    /// Both: when it is released it is a faint one again, and never waits for
    /// a text.
    HeldFaint,
}

/// A phrase whose audio is on disk.
#[derive(Debug, Clone)]
pub struct NewPhrase {
    pub uuid: Uuid,
    pub source: Source,
    pub started_at: Moment,
    pub ended_at: DateTime<Utc>,
    pub arrives: Arrival,
    /// The audio file, as [`crate::audio_path`] names it. `None` when audio
    /// is not saved.
    pub audio: Option<String>,
}

/// Whether something new is on the Timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Added<Id> {
    Kept(Id),
    /// It lies in a time that was deleted, or was itself deleted: nothing of
    /// it was stored and its audio is erased.
    Deleted,
}

/// What came of transcribing a phrase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Text(String),
    /// No words in it.
    NoText,
    /// Text the engine made up. It is kept, and hidden.
    Filtered(String),
    Failed,
}

/// A dictation saved to History while listening was on.
#[derive(Debug, Clone)]
pub struct NewDictation {
    /// Its id in History.
    pub history_id: String,
    pub saved_as: SavedAs,
    pub started_at: Moment,
    pub ended_at: DateTime<Utc>,
    /// History's text of it, which outlives History's own timers here.
    pub text: String,
}

/// How far the text is behind the talk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Behind {
    pub phrases: usize,
    /// How much audio waits.
    pub audio: TimeDelta,
    /// "Text is 4 min behind": since the end of the oldest phrase waiting.
    pub by: TimeDelta,
}

fn check_times(started_at: Moment, ended_at: DateTime<Utc>, longest: TimeDelta) -> Result<()> {
    let took = ended_at.signed_duration_since(started_at);
    if ms(started_at) < 0 || took < TimeDelta::zero() || took > longest {
        return Err(Error::BadTimes);
    }
    Ok(())
}

impl AmbientStore {
    /// Stores a phrase of the room. The same uuid twice is the same phrase.
    /// [`Self::add_call_phrase`] is for those of a recorded call.
    pub fn add_phrase(&mut self, phrase: &NewPhrase) -> Result<Added<PhraseId>> {
        self.take(phrase, None)
    }

    pub(crate) fn take(
        &mut self,
        phrase: &NewPhrase,
        call: Option<(Uuid, Side)>,
    ) -> Result<Added<PhraseId>> {
        check_times(phrase.started_at, phrase.ended_at, LONGEST_PHRASE)?;
        if let Some(path) = &phrase.audio {
            if recover::check_path(path)? != call {
                return Err(Error::BadAudioPath(path.clone()));
            }
        }
        let added = self.write(|conn| add(conn, phrase, call))?;
        if added == Added::Deleted {
            let _ = self.finish_erasing()?;
        }
        Ok(added)
    }

    /// The phrase to transcribe next: the one that began first, in the room or
    /// on either side of a call. It stays pending until
    /// [`Self::finish_phrase`], so one that was interrupted, by a dictation
    /// or a crash, comes again.
    pub fn next_pending(&self) -> Result<Option<Phrase>> {
        self.next_pending_since(DateTime::UNIX_EPOCH)
    }

    /// The oldest of those that began at `since` or later: an answer Scribe
    /// waits for goes before older talk.
    pub fn next_pending_since(&self, since: DateTime<Utc>) -> Result<Option<Phrase>> {
        self.snapshot(|conn| {
            let next: Option<i64> = conn
                .prepare_cached(
                    "SELECT id FROM segments
                     WHERE state = 'pending' AND deletion_id IS NULL AND started_at >= ?1
                     ORDER BY started_at, id LIMIT 1",
                )?
                .query_row([ms(since)], |row| row.get(0))
                .optional()?;
            next.map_or(Ok(None), |id| Phrase::load(conn, id))
        })
    }

    /// How far behind the text is, or `None` when it is not.
    pub fn behind(&self, now: DateTime<Utc>) -> Result<Option<Behind>> {
        let (phrases, audio, oldest): (i64, Option<i64>, Option<i64>) = self
            .conn
            .prepare_cached(
                "SELECT count(*), sum(ended_at - started_at), min(ended_at) FROM segments
                 WHERE state = 'pending' AND deletion_id IS NULL",
            )?
            .query_row([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        Ok(oldest.map(|oldest| Behind {
            phrases: phrases as usize,
            audio: TimeDelta::milliseconds(audio.unwrap_or(0)),
            by: TimeDelta::milliseconds((ms(now) - oldest).max(0)),
        }))
    }

    /// Stores what came of transcribing a phrase. `false` when the phrase no
    /// longer waits for it (deleted, held, or typed by hand meanwhile); the
    /// text is then not stored.
    pub fn finish_phrase(&mut self, id: PhraseId, outcome: &Outcome) -> Result<bool> {
        self.write(|conn| {
            let waiting: Option<i64> = conn
                .prepare_cached(
                    "SELECT started_at FROM segments
                     WHERE id = ?1 AND state = 'pending' AND deletion_id IS NULL",
                )?
                .query_row([id.0], |row| row.get(0))
                .optional()?;
            let Some(started_at) = waiting else {
                return Ok(false);
            };
            let (state, text) = match outcome {
                Outcome::Text(text) if text.trim().is_empty() => (State::NoText, None),
                Outcome::Text(text) => (State::Done, Some(text)),
                Outcome::NoText => (State::NoText, None),
                Outcome::Filtered(text) => (State::Filtered, Some(text)),
                Outcome::Failed => (State::Failed, None),
            };
            if let Some(text) = text {
                let words = Words {
                    text: text.trim().to_string(),
                    original: None,
                };
                words::set(conn, Item::Phrase(id), started_at, &words)?;
            }
            set_state(conn, id.0, state)?;
            if !talk::is_talk(state) {
                talk::hushed(conn, id.0)?;
            }
            Ok(true)
        })
    }

    /// Puts every failed phrase that still has its audio back in the queue,
    /// and says how many.
    pub fn retry_failed(&mut self) -> Result<usize> {
        self.write(|conn| {
            Ok(conn.execute(
                "UPDATE segments SET state = 'pending'
                 WHERE state = 'failed' AND audio_path IS NOT NULL AND deletion_id IS NULL",
                [],
            )?)
        })
    }

    /// Holds everything heard since `at`, also a phrase that was being said
    /// then and what already has text: a dictation began, or an app opened
    /// the microphone for a call. Held phrases are in no read but
    /// [`Self::held`]. What a recorded call has is not held: everyone on it
    /// agreed already.
    pub fn hold_since(&mut self, at: DateTime<Utc>) -> Result<Vec<PhraseId>> {
        self.write(|conn| {
            let mut statement = conn.prepare(
                "SELECT id FROM segments
                 WHERE started_at > ?1 AND ended_at > ?2 AND deletion_id IS NULL
                   AND call_id IS NULL AND state NOT IN ('held', 'covered') ORDER BY started_at, id",
            )?;
            let since = statement
                .query_map(
                    [ms(at) - LONGEST_PHRASE.num_milliseconds() - 1, ms(at)],
                    |row| Ok(PhraseId(row.get(0)?)),
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            hold(conn, &since)?;
            Ok(since)
        })
    }

    /// Holds these phrases, for a caller that knows which were said during a
    /// dictation. Ones that are held or covered already stay as they are, and
    /// so does what the others on a call said meanwhile: only your own words
    /// can be the dictation.
    pub fn hold(&mut self, phrases: &[PhraseId]) -> Result<()> {
        self.write(|conn| hold(conn, phrases))
    }

    /// The phrases that wait for a dictation or a call prompt to end, oldest
    /// first. After a crash the app decides what becomes of them. Those of a
    /// deletion that can still be undone are among them, so that they are
    /// settled like the rest should it be undone.
    pub fn held(&self) -> Result<Vec<Phrase>> {
        self.snapshot(|conn| Phrase::list(conn, "state = 'held' ORDER BY started_at, id", []))
    }

    /// Makes held phrases normal talk: the dictation was cancelled, or
    /// everyone on the call agreed. Others are left as they are.
    pub fn release(&mut self, phrases: &[PhraseId]) -> Result<()> {
        self.write(|conn| {
            for id in phrases {
                let state: Option<(State, i64, bool)> = conn
                    .prepare_cached(
                        "SELECT coalesce(held_from, 'pending'), started_at, deletion_id IS NOT NULL
                         FROM segments WHERE id = ?1 AND state = 'held'",
                    )?
                    .query_row([id.0], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                    .optional()?;
                let Some((state, started_at, hidden)) = state else {
                    continue;
                };
                conn.prepare_cached(
                    "UPDATE segments SET state = ?2, held_from = NULL WHERE id = ?1",
                )?
                .execute(params![id.0, state])?;
                // A hidden one finds its place if the deletion is undone.
                if hidden {
                    continue;
                }
                if talk::is_talk(state) {
                    talk::place(conn, id.0)?;
                } else {
                    talk::attach(conn, id.0, started_at)?;
                }
            }
            Ok(())
        })
    }

    /// Stores a dictation that was saved to History, over the held phrases
    /// said during it. The Timeline then shows it once: with the dictation's
    /// text and the phrases' audio. The same `history_id` again replaces the
    /// text and what it was saved as.
    pub fn cover(
        &mut self,
        dictation: &NewDictation,
        phrases: &[PhraseId],
    ) -> Result<Added<DictationId>> {
        check_times(dictation.started_at, dictation.ended_at, LONGEST_DICTATION)?;
        let covered = self.write(|conn| cover(conn, dictation, phrases))?;
        match covered {
            Covered::Kept(id) => Ok(Added::Kept(id)),
            Covered::Doomed(deletion) => {
                let _ = self.erase(deletion)?;
                Ok(Added::Deleted)
            }
        }
    }

    /// Adds held phrases to a dictation that is stored already: they arrived
    /// late. Its text stays as it is.
    pub fn cover_more(&mut self, dictation: DictationId, phrases: &[PhraseId]) -> Result<()> {
        self.write(|conn| {
            let hidden_by: Option<Option<i64>> = conn
                .query_row(
                    "SELECT deletion_id FROM spans WHERE id = ?1 AND kind = 'dictation'",
                    [dictation.0],
                    |row| row.get(0),
                )
                .optional()?;
            let hidden_by = hidden_by.ok_or(Error::NotFound)?;
            cover_phrases(conn, dictation, hidden_by, phrases)
        })
    }

    /// Replaces the text of a phrase or a dictation's copy. The first
    /// wording stays, for [`Self::restore`]. A phrase without text gets one
    /// this way, and is talk from then on.
    pub fn edit(&mut self, item: Item, text: &str) -> Result<()> {
        let text = text.trim();
        if text.is_empty() {
            return Err(Error::Blank);
        }
        self.write(|conn| {
            let before = Editable::find(conn, item)?;
            let words = words::read(conn, item, before.started_at)?;
            let original = match (&words, before.edited) {
                (Some(words), true) => words.original.clone(),
                (Some(words), false) => Some(words.text.clone()),
                (None, _) => None,
            };
            // Back to the first wording is no edit, except of text the engine
            // made up: typing the same says that it was right.
            let first_state = before.edited_from.or(before.state);
            if original.as_deref() == Some(text) && first_state.is_none_or(talk::is_talk) {
                return restore(conn, item, &before);
            }
            let words = Words {
                text: text.to_string(),
                original,
            };
            words::set(conn, item, before.started_at, &words)?;
            let (rows, id) = item.row();
            conn.execute(&format!("UPDATE {rows} SET edited = 1 WHERE id = ?1"), [id])?;
            if let Some(state) = before.state {
                conn.execute(
                    "UPDATE segments SET state = 'done', edited_from = coalesce(edited_from, ?2)
                     WHERE id = ?1",
                    params![id, state],
                )?;
                if !talk::is_talk(state) {
                    talk::place(conn, id)?;
                }
            }
            Ok(())
        })
    }

    /// Brings back the wording from before every edit. Does nothing to what
    /// was not edited.
    pub fn restore(&mut self, item: Item) -> Result<()> {
        self.write(|conn| {
            let before = Editable::find(conn, item)?;
            restore(conn, item, &before)
        })
    }

    /// Marks phrases or dictations. Private ones stay on the Timeline and in
    /// its search; what leaves the PC must not have them.
    pub fn set_private(&mut self, items: &[Item], private: bool) -> Result<()> {
        self.write(|conn| {
            for item in items {
                let (rows, id) = item.row();
                conn.prepare_cached(&format!("UPDATE {rows} SET private = ?2 WHERE id = ?1"))?
                    .execute(params![id, private])?;
            }
            Ok(())
        })
    }
}

fn set_state(conn: &Connection, id: i64, state: State) -> Result<()> {
    conn.prepare_cached("UPDATE segments SET state = ?2 WHERE id = ?1")?
        .execute(params![id, state])?;
    Ok(())
}

fn add(
    conn: &Connection,
    phrase: &NewPhrase,
    call: Option<(Uuid, Side)>,
) -> Result<Added<PhraseId>> {
    let uuid = phrase.uuid.to_string();
    let known: Option<i64> = conn
        .prepare_cached("SELECT id FROM segments WHERE uuid = ?1")?
        .query_row([&uuid], |row| row.get(0))
        .optional()?;
    if let Some(id) = known {
        return Ok(Added::Kept(PhraseId(id)));
    }
    let side = call.map(|(_, side)| side);
    let call = match call {
        Some((call, _)) => calls::find(conn, call)?.map(Some),
        None => Some(None),
    };
    let Some(call) = call else {
        // The whole call was deleted.
        if let Some(path) = &phrase.audio {
            erase::doom_file(conn, path, None)?;
        }
        return Ok(Added::Deleted);
    };
    let (started_at, offset) = talk::columns(phrase.started_at);
    let ended_at = ms(phrase.ended_at);
    let mut fate = erase::fate(conn, &uuid, started_at, ended_at)?;
    if let Some(call) = &call {
        fate = calls::fate(conn, call, fate, started_at, ended_at)?;
    }
    let hidden_by = match fate {
        erase::Fate::Free => None,
        erase::Fate::Hidden(deletion) => Some(deletion.0),
        erase::Fate::Erased(deletion) => {
            if let Some(path) = &phrase.audio {
                erase::doom_file(conn, path, deletion)?;
            }
            return Ok(Added::Deleted);
        }
    };
    let arrives = match (side, phrase.arrives) {
        (Some(Side::Them), Arrival::Held) => Arrival::Pending,
        (Some(Side::Them), Arrival::HeldFaint) => Arrival::Faint,
        (_, arrives) => arrives,
    };
    let source = match call {
        Some(_) => Source::Call,
        None => phrase.source,
    };
    let state = match arrives {
        Arrival::Pending => State::Pending,
        Arrival::Held | Arrival::HeldFaint => State::Held,
        Arrival::Faint => State::NoText,
    };
    let held_from = (arrives == Arrival::HeldFaint).then_some(State::NoText);
    conn.prepare_cached(
        "INSERT INTO segments
           (uuid, source, started_at, ended_at, utc_offset, state, audio_path, deletion_id,
            held_from, call_id, side)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
    )?
    .execute(params![
        uuid,
        source,
        started_at,
        ended_at,
        offset,
        state,
        phrase.audio,
        hidden_by,
        held_from,
        call.as_ref().map(|call| call.id),
        side
    ])?;
    let id = conn.last_insert_rowid();
    if let Some(call) = &call {
        calls::lasted_until(conn, call, ended_at)?;
    }
    if hidden_by.is_none() {
        match state {
            State::Pending => talk::place(conn, id)?,
            State::NoText => talk::attach(conn, id, started_at)?,
            _ => {}
        }
    }
    Ok(Added::Kept(PhraseId(id)))
}

enum Covered {
    Kept(DictationId),
    Doomed(DeletionId),
}

fn cover(conn: &Connection, dictation: &NewDictation, phrases: &[PhraseId]) -> Result<Covered> {
    let (started_at, offset) = talk::columns(dictation.started_at);
    let ended_at = ms(dictation.ended_at);
    let key = erase::history_key(&dictation.history_id);
    let hidden_by = match erase::fate(conn, &key, started_at, ended_at)? {
        erase::Fate::Free => None,
        erase::Fate::Hidden(deletion) => Some(deletion),
        // Its words were deleted before it was saved, so what is left of it
        // goes the same way.
        erase::Fate::Erased(_) => {
            return erase::doom_phrases(conn, phrases).map(Covered::Doomed);
        }
    };
    let known: Option<(i64, i64, Option<i64>)> = conn
        .query_row(
            "SELECT id, started_at, deletion_id FROM spans WHERE history_id = ?1",
            [&dictation.history_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let (id, started_at, hidden_by) = match known {
        Some((id, started_at, hidden_by)) => {
            conn.execute(
                "UPDATE spans SET saved_as = ?2, edited = 0 WHERE id = ?1",
                params![id, dictation.saved_as],
            )?;
            (id, started_at, hidden_by.map(DeletionId))
        }
        None => {
            conn.execute(
                "INSERT INTO spans
                   (kind, started_at, ended_at, utc_offset, history_id, saved_as, deletion_id)
                 VALUES ('dictation', ?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    started_at,
                    ended_at,
                    offset,
                    dictation.history_id,
                    dictation.saved_as,
                    hidden_by.map(|deletion| deletion.0)
                ],
            )?;
            (conn.last_insert_rowid(), started_at, hidden_by)
        }
    };
    let item = Item::Dictation(DictationId(id));
    let text = dictation.text.trim();
    if text.is_empty() {
        words::unset(conn, item, started_at)?;
    } else {
        let words = Words {
            text: text.to_string(),
            original: None,
        };
        words::set(conn, item, started_at, &words)?;
    }
    let id = DictationId(id);
    cover_phrases(conn, id, hidden_by.map(|deletion| deletion.0), phrases)?;
    Ok(Covered::Kept(id))
}

fn cover_phrases(
    conn: &Connection,
    dictation: DictationId,
    hidden_by: Option<i64>,
    phrases: &[PhraseId],
) -> Result<()> {
    for phrase in phrases {
        // One deletion for all of it, so it goes, or comes back, as one.
        conn.prepare_cached(
            "UPDATE segments SET state = 'covered', held_from = NULL, dictation = ?2,
               deletion_id = coalesce(?3, deletion_id)
             WHERE id = ?1 AND state = 'held'",
        )?
        .execute(params![phrase.0, dictation.0, hidden_by])?;
    }
    Ok(())
}

fn hold(conn: &Connection, phrases: &[PhraseId]) -> Result<()> {
    let mut conversations = Vec::new();
    for phrase in phrases {
        let conversation: Option<Option<i64>> = conn
            .prepare_cached(
                "SELECT conversation_id FROM segments
                 WHERE id = ?1 AND state NOT IN ('held', 'covered')
                   AND side IS NOT 'them'",
            )?
            .query_row([phrase.0], |row| row.get(0))
            .optional()?;
        let Some(conversation) = conversation else {
            continue;
        };
        conn.prepare_cached(
            "UPDATE segments SET held_from = state, state = 'held', conversation_id = NULL
             WHERE id = ?1",
        )?
        .execute([phrase.0])?;
        conversations.extend(conversation);
    }
    conversations.sort_unstable();
    conversations.dedup();
    for conversation in conversations {
        talk::refresh(conn, conversation)?;
    }
    Ok(())
}

struct Editable {
    started_at: i64,
    edited: bool,
    /// Of a phrase.
    state: Option<State>,
    edited_from: Option<State>,
}

impl Editable {
    fn find(conn: &Connection, item: Item) -> Result<Self> {
        let sql = match item {
            Item::Phrase(_) => {
                "SELECT started_at, edited, state, edited_from FROM segments
                 WHERE id = ?1 AND deletion_id IS NULL AND state NOT IN ('held', 'covered')"
            }
            Item::Dictation(_) => {
                "SELECT started_at, edited, NULL, NULL FROM spans
                 WHERE id = ?1 AND deletion_id IS NULL AND kind = 'dictation'"
            }
        };
        conn.query_row(sql, [item.row().1], |row| {
            Ok(Self {
                started_at: row.get(0)?,
                edited: row.get(1)?,
                state: row.get(2)?,
                edited_from: row.get(3)?,
            })
        })
        .optional()?
        .ok_or(Error::NotFound)
    }
}

fn restore(conn: &Connection, item: Item, before: &Editable) -> Result<()> {
    if !before.edited {
        return Ok(());
    }
    let original = words::read(conn, item, before.started_at)?.and_then(|words| words.original);
    match original {
        Some(text) => {
            let words = Words {
                text,
                original: None,
            };
            words::set(conn, item, before.started_at, &words)?;
        }
        None => words::unset(conn, item, before.started_at)?,
    }
    let (rows, id) = item.row();
    conn.execute(&format!("UPDATE {rows} SET edited = 0 WHERE id = ?1"), [id])?;
    if let Some(state) = before.edited_from {
        conn.execute(
            "UPDATE segments SET state = ?2, edited_from = NULL WHERE id = ?1",
            params![id, state],
        )?;
        if !talk::is_talk(state) {
            talk::hushed(conn, id)?;
        }
    }
    Ok(())
}

/// A stored time back as a [`Moment`].
pub(crate) fn moment_at(
    row: &rusqlite::Row<'_>,
    at: usize,
    offset: usize,
) -> rusqlite::Result<Moment> {
    Ok(moment(row.get(at)?, row.get(offset)?))
}
