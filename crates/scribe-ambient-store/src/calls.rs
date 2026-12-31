//! Recorded calls: both sides of a PC call, Me and Them. docs/CALLS.md is the
//! design.
//!
//! A call is named by its uuid, as its folder is. Its phrases and gaps are
//! rows like those of the room, with the call and the side beside them, so
//! what holds for a phrase holds for one of a call: the text queue, search,
//! editing, deleting and the Keep setting. What is different:
//!
//! * **The two sides overlap in time.** Whatever is said of phrases that
//!   follow each other (a pause, a split, the one before) is never said of
//!   those of a call.
//! * **One call is one conversation** from its first words to its last, and
//!   nothing said in the room joins it (talk.rs).
//! * **A dictation takes only from Me.** Them is never held and never covered.
//! * **What a call began goes with it.** A call that is over and has no phrase
//!   left loses its row and its folder too, whatever removed the phrases.
//!
//! The caller writes the call down before anything is recorded
//! ([`AmbientStore::begin_call`]), and ends it after it stored all that the
//! two sides told ([`AmbientStore::end_call`]). After a crash one is left
//! without an end: [`AmbientStore::calls_to_recover`].

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{params, Connection, OptionalExtension, Params};
use uuid::Uuid;

use crate::{
    erase, erase::Fate, ms, phrases::moment_at, recover, stored_as_text, talk, Added, AmbientStore,
    Conversation, ConversationId, DeletionId, Error, Moment, NewPhrase, Phrase, PhraseId, Reason,
    Result, Stretch, StretchKind,
};

/// The folder of the calls, beside the database.
pub const CALLS_FOLDER: &str = "calls";

/// How far back [`AmbientStore::calls_to_recover`] goes from the newest call.
/// The room's folders are looked through for as many days.
const RECENT: TimeDelta = TimeDelta::days(3);

stored_as_text!(
    /// Whose words they are.
    #[derive(PartialOrd, Ord)]
    Side {
        /// The microphone.
        Me = "me",
        /// What the call app plays: everyone else.
        Them = "them",
    }
);

impl Side {
    pub const BOTH: [Self; 2] = [Self::Me, Self::Them];

    /// As a page and a note show it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Me => "Me",
            Self::Them => "Them",
        }
    }
}

stored_as_text!(
    /// What was captured as Them.
    Captures {
        /// The call app, with the programs it started.
        App = "app",
        /// Everything the PC played, if only for a part of the call.
        Everything = "everything",
    }
);

stored_as_text!(
    /// Why a call's recording ended. A fixed list, so no words end up here.
    CallEnd {
        /// The user pressed Stop.
        Stopped = "stopped",
        /// The call app closed.
        AppClosed = "app_closed",
        /// The call app let go of the microphone and did not take it back.
        AppLetGo = "app_let_go",
        /// The PC was locked.
        Locked = "locked",
        /// Less than 1 GB was free.
        DiskFull = "disk_full",
        /// Scribe was closed.
        Quit = "quit",
        /// Scribe stopped without ending it. Its end is the last thing known
        /// of it.
        Crashed = "crashed",
        /// Anything else that went wrong.
        Problem = "problem",
    }
);

/// A call that everyone on it agreed to have recorded.
#[derive(Debug, Clone, Copy)]
pub struct NewCall<'a> {
    pub uuid: Uuid,
    /// The call app as Windows names it: a path or a package.
    pub app_key: &'a str,
    /// The call app as a person names it.
    pub app_name: &'a str,
    /// When the yes was given.
    pub agreed_at: DateTime<Utc>,
    /// Not before the yes.
    pub started_at: Moment,
}

/// A recorded call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub uuid: Uuid,
    pub app_key: String,
    pub app_name: String,
    pub agreed_at: Moment,
    pub started_at: Moment,
    /// `None` while it lasts.
    pub ended_at: Option<Moment>,
    pub ended_by: Option<CallEnd>,
    /// `None` until it is known.
    pub captures: Option<Captures>,
    /// `None` while neither side has said anything.
    pub conversation: Option<ConversationId>,
}

/// A phrase of a call, and who said it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallPhrase {
    pub side: Side,
    pub phrase: Phrase,
}

/// A stretch in which one side was not heard. The other may have been.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallGap {
    pub side: Side,
    pub gap: Stretch,
}

/// Everything a page shows of a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WholeCall {
    pub call: Call,
    /// `None` while neither side has said anything.
    pub conversation: Option<Conversation>,
    /// Both sides together in the order they began, also sounds without
    /// words. One may begin before the one above it ends.
    pub phrases: Vec<CallPhrase>,
    pub gaps: Vec<CallGap>,
}

/// The folder of one side of a call, relative to the store's. What the audio
/// crate says of a phrase's file is relative to this one.
pub fn call_folder(call: Uuid, side: Side) -> String {
    format!("{CALLS_FOLDER}/{call}/{}", side.as_str())
}

/// The path of the audio file of a phrase of a call, relative to the store's
/// folder.
pub fn call_audio_path(call: Uuid, side: Side, started_at: Moment, uuid: Uuid) -> String {
    let file = recover::audio_path(started_at, uuid);
    format!("{}/{file}", call_folder(call, side))
}

/// The key of a call in `deleted_items`, which no phrase's can be.
fn key(call: &str) -> String {
    format!("call:{call}")
}

pub(crate) fn is_deleted(conn: &Connection, call: &str) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM deleted_items WHERE item = ?1")?
        .exists([key(call)])?)
}

/// What storing something of a call has to know about it.
pub(crate) struct Row {
    pub id: i64,
    started_at: i64,
    ended_at: Option<i64>,
    ended_by: Option<CallEnd>,
    hidden_by: Option<i64>,
}

/// `None` when the call was deleted, an error when there never was one.
pub(crate) fn find(conn: &Connection, call: Uuid) -> Result<Option<Row>> {
    let uuid = call.to_string();
    let row = conn
        .prepare_cached(
            "SELECT id, started_at, ended_at, ended_by, deletion_id FROM calls WHERE uuid = ?1",
        )?
        .query_row([&uuid], |row| {
            Ok(Row {
                id: row.get(0)?,
                started_at: row.get(1)?,
                ended_at: row.get(2)?,
                ended_by: row.get(3)?,
                hidden_by: row.get(4)?,
            })
        })
        .optional()?;
    if row.is_none() && !is_deleted(conn, &uuid)? {
        return Err(Error::NotFound);
    }
    Ok(row)
}

/// What becomes of a phrase of `call`, given what its own time says.
pub(crate) fn fate(
    conn: &Connection,
    call: &Row,
    by_time: Fate,
    started_at: i64,
    ended_at: i64,
) -> Result<Fate> {
    if matches!(by_time, Fate::Erased(_)) {
        return Ok(by_time);
    }
    // The end of one that crashed is only the last thing known of it.
    let end = call
        .ended_at
        .filter(|_| call.ended_by != Some(CallEnd::Crashed));
    if end.is_some_and(|end| is_after(started_at, ended_at, end)) {
        return Ok(Fate::Erased(None));
    }
    let Some(deletion) = call.hidden_by else {
        return Ok(by_time);
    };
    let open = conn
        .prepare_cached("SELECT 1 FROM deletions WHERE id = ?1 AND state = 'open'")?
        .exists([deletion])?;
    Ok(if open {
        Fate::Hidden(DeletionId(deletion))
    } else {
        Fate::Erased(Some(DeletionId(deletion)))
    })
}

/// Whether more than half of a phrase was said after the end of its call.
/// Phrases are whole, so one that goes over the end is on one side of it.
fn is_after(started_at: i64, ended_at: i64, end: i64) -> bool {
    started_at + ended_at > 2 * end
}

/// A phrase was found after a crash: the call went on at least that long.
pub(crate) fn lasted_until(conn: &Connection, call: &Row, at: i64) -> Result<()> {
    conn.prepare_cached(
        "UPDATE calls SET ended_at = max(ended_at, ?2) WHERE id = ?1 AND ended_by = 'crashed'",
    )?
    .execute([call.id, at])?;
    Ok(())
}

/// The call a phrase is from, and whose words it has. `None` for the room's.
pub(crate) fn place_of(conn: &Connection, phrase: PhraseId) -> Result<Option<(Uuid, Side)>> {
    Ok(conn
        .prepare_cached(
            "SELECT c.uuid, s.side FROM segments s JOIN calls c ON c.id = s.call_id
             WHERE s.id = ?1",
        )?
        .query_row([phrase.0], |row| Ok((uuid_at(row, 0)?, row.get(1)?)))
        .optional()?)
}

fn uuid_at(row: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<Uuid> {
    let text: String = row.get(at)?;
    Uuid::try_parse(&text).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(at, rusqlite::types::Type::Text, Box::new(error))
    })
}

/// The calls that `deletion` takes something from.
pub(crate) fn touched_by(conn: &Connection, deletion: DeletionId) -> Result<Vec<i64>> {
    let calls = conn
        .prepare_cached(
            "SELECT id FROM calls WHERE deletion_id = ?1
             UNION SELECT call_id FROM segments WHERE deletion_id = ?1 AND call_id IS NOT NULL",
        )?
        .query_map([deletion.0], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(calls)
}

/// Removes those of `calls` that were deleted whole, and those that are over
/// and have no phrase left. Their folders are listed for erasing, and they are
/// remembered by their uuid alone, so that a folder that turns up again goes
/// too. Says whether there were any.
pub(crate) fn forget(conn: &Connection, calls: &[i64], deletion: DeletionId) -> Result<bool> {
    let mut any = false;
    for call in calls {
        let gone: Option<String> = conn
            .prepare_cached(
                "SELECT uuid FROM calls WHERE id = ?1 AND (deletion_id = ?2
                   OR ended_at IS NOT NULL
                     AND NOT EXISTS (SELECT 1 FROM segments WHERE call_id = ?1))",
            )?
            .query_row([*call, deletion.0], |row| row.get(0))
            .optional()?;
        let Some(uuid) = gone else {
            continue;
        };
        erase::doom_file(conn, &format!("{CALLS_FOLDER}/{uuid}"), Some(deletion))?;
        conn.execute(
            "INSERT OR IGNORE INTO deleted_items (item, deletion_id) VALUES (?1, ?2)",
            params![key(&uuid), deletion.0],
        )?;
        for table in ["spans", "conversations"] {
            conn.execute(&format!("DELETE FROM {table} WHERE call_id = ?1"), [call])?;
        }
        conn.execute("DELETE FROM calls WHERE id = ?1", [call])?;
        any = true;
    }
    Ok(any)
}

/// Ends a call that has no end. What was recorded after the end is doomed, and
/// so is a call without a phrase, unless `unread` says that its folder has one
/// that could not be read.
fn end(
    conn: &Connection,
    call: &Row,
    at: i64,
    by: CallEnd,
    unread: bool,
) -> Result<Option<DeletionId>> {
    let at = at.max(call.started_at);
    conn.execute(
        "UPDATE calls SET ended_at = ?2, ended_by = ?3 WHERE id = ?1",
        params![call.id, at, by],
    )?;
    conn.execute(
        "DELETE FROM spans WHERE call_id = ?1 AND started_at >= ?2",
        [call.id, at],
    )?;
    conn.execute(
        "UPDATE spans SET ended_at = min(coalesce(ended_at, ?2), ?2) WHERE call_id = ?1",
        [call.id, at],
    )?;
    // What a dictation has is the dictation's.
    let after = "call_id = ?1 AND started_at + ended_at > 2 * ?2 AND state <> 'covered'";
    let late = conn
        .prepare(&format!("SELECT 1 FROM segments WHERE {after}"))?
        .exists([call.id, at])?;
    let empty = !unread
        && !conn
            .prepare("SELECT 1 FROM segments WHERE call_id = ?1")?
            .exists([call.id])?;
    if !late && !empty {
        return Ok(None);
    }
    let deletion = erase::begin_doomed(conn)?;
    conn.execute(
        &format!("UPDATE segments SET deletion_id = ?3 WHERE {after}"),
        [call.id, at, deletion.0],
    )?;
    if empty {
        conn.execute(
            "UPDATE calls SET deletion_id = ?2 WHERE id = ?1",
            [call.id, deletion.0],
        )?;
    }
    erase::refresh_all(conn, &erase::conversations_of(conn, deletion)?)?;
    Ok(Some(deletion))
}

/// A call whose phrases are all hidden is hidden too, and the app's name with
/// it: a stretch of time was deleted that has all of it.
const SHOWN: &str = "deletion_id IS NULL AND (ended_at IS NULL OR EXISTS
    (SELECT 1 FROM segments s WHERE s.call_id = calls.id AND s.deletion_id IS NULL
       AND s.state NOT IN ('held', 'covered')))";

impl Call {
    fn list(conn: &Connection, condition: &str, params: impl Params) -> Result<Vec<Self>> {
        let calls = conn
            .prepare_cached(&format!(
                "SELECT uuid, app_key, app_name, agreed_at, started_at, ended_at, utc_offset,
                   ended_by, captures,
                   (SELECT t.id FROM conversations t
                    WHERE t.call_id = calls.id AND t.started_at IS NOT NULL)
                 FROM calls WHERE {condition} ORDER BY started_at, id"
            ))?
            .query_map(params, |row| {
                Ok(Self {
                    uuid: uuid_at(row, 0)?,
                    app_key: row.get(1)?,
                    app_name: row.get(2)?,
                    agreed_at: moment_at(row, 3, 6)?,
                    started_at: moment_at(row, 4, 6)?,
                    ended_at: match row.get::<_, Option<i64>>(5)? {
                        Some(_) => Some(moment_at(row, 5, 6)?),
                        None => None,
                    },
                    ended_by: row.get(7)?,
                    captures: row.get(8)?,
                    conversation: row.get::<_, Option<i64>>(9)?.map(ConversationId),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(calls)
    }
}

impl AmbientStore {
    // ---- Recording ----

    /// Writes a call down, before anything of it is recorded: after a crash
    /// only this row says whose files the ones in its folder are. The same
    /// uuid twice is the same call.
    pub fn begin_call(&mut self, call: &NewCall<'_>) -> Result<()> {
        let (started_at, offset) = talk::columns(call.started_at);
        let agreed_at = ms(call.agreed_at);
        if agreed_at < 0 || agreed_at > started_at {
            return Err(Error::BadTimes);
        }
        let uuid = call.uuid.to_string();
        self.write(|conn| {
            if is_deleted(conn, &uuid)? {
                return Err(Error::NotFound);
            }
            conn.execute(
                "INSERT OR IGNORE INTO calls
                   (uuid, app_key, app_name, agreed_at, started_at, utc_offset)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    uuid,
                    call.app_key,
                    call.app_name,
                    agreed_at,
                    started_at,
                    offset
                ],
            )?;
            Ok(())
        })
    }

    /// Notes what Them is, each time its sound is opened. Once it was
    /// everything the PC plays, that stays: the call has some of it.
    pub fn set_captures(&mut self, call: Uuid, captures: Captures) -> Result<()> {
        self.write(|conn| {
            let Some(call) = find(conn, call)? else {
                return Ok(());
            };
            conn.execute(
                "UPDATE calls SET captures = ?2 WHERE id = ?1 AND captures IS NOT 'everything'",
                params![call.id, captures],
            )?;
            Ok(())
        })
    }

    /// Stores a phrase of a call, as [`Self::add_phrase`] does one of the
    /// room, whatever its `source` says. Its audio file is one of this side of
    /// this call ([`call_audio_path`]).
    ///
    /// One of Them never arrives held: a dictation is something you say. One
    /// that was mostly said after the call ended is erased, and so is one of a
    /// deleted call.
    pub fn add_call_phrase(
        &mut self,
        call: Uuid,
        side: Side,
        phrase: &NewPhrase,
    ) -> Result<Added<PhraseId>> {
        self.take(phrase, Some((call, side)))
    }

    /// Notes that one side was not heard from `from` on, and to when once that
    /// is known. The same side and start is the same gap, so one that is open
    /// is closed by telling it again.
    pub fn add_call_gap(
        &mut self,
        call: Uuid,
        side: Side,
        reason: Reason,
        from: Moment,
        to: Option<DateTime<Utc>>,
    ) -> Result<()> {
        let (started_at, offset) = talk::columns(from);
        let to = to.map(|to| ms(to).max(started_at));
        self.write(|conn| {
            let Some(call) = find(conn, call)? else {
                return Ok(());
            };
            if call.ended_at.is_some_and(|end| started_at >= end) {
                return Ok(());
            }
            let to = match (to, call.ended_at) {
                (Some(to), Some(end)) => Some(to.min(end)),
                (to, end) => to.or(end),
            };
            let known: Option<i64> = conn
                .prepare_cached(
                    "SELECT id FROM spans WHERE call_id = ?1 AND side = ?2 AND started_at = ?3",
                )?
                .query_row(params![call.id, side, started_at], |row| row.get(0))
                .optional()?;
            match known {
                Some(id) => conn.execute(
                    "UPDATE spans SET reason = ?2, ended_at = coalesce(?3, ended_at)
                     WHERE id = ?1",
                    params![id, reason, to],
                )?,
                None => conn.execute(
                    "INSERT INTO spans
                       (kind, reason, started_at, ended_at, utc_offset, call_id, side)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        StretchKind::Gap,
                        reason,
                        started_at,
                        to,
                        offset,
                        call.id,
                        side
                    ],
                )?,
            };
            Ok(())
        })
    }

    /// Ends a call, once everything both sides told is stored. What was mostly
    /// said after `at` is erased for good, on both sides: the call app may have
    /// let go of the microphone minutes before anybody could know. A gap ends
    /// with the call.
    ///
    /// A call in which nothing was heard at all is not kept. `false` when it
    /// had ended already, or is deleted.
    pub fn end_call(&mut self, call: Uuid, at: DateTime<Utc>, by: CallEnd) -> Result<bool> {
        let unread = self.has_unread_audio(call)?;
        let ended = self.write(|conn| {
            let row = find(conn, call)?.filter(|row| row.ended_at.is_none());
            row.map(|row| end(conn, &row, ms(at), by, unread))
                .transpose()
        })?;
        if let Some(Some(deletion)) = ended {
            let _ = self.erase(deletion)?;
        }
        Ok(ended.is_some())
    }

    // ---- After a crash ----

    /// The calls whose files have to be looked at after a start: those without
    /// an end, and those of the last days, since a file may have been held by
    /// another program at the start before. Call this before
    /// [`Self::recover`]. Deleted ones are not among them.
    pub fn calls_to_recover(&self) -> Result<Vec<Call>> {
        Call::list(
            &self.conn,
            "deletion_id IS NULL AND (ended_at IS NULL
               OR started_at > (SELECT max(started_at) FROM calls) - ?1)",
            [RECENT.num_milliseconds()],
        )
    }

    /// Ends a call that a crash cut off, once the phrases found in its folder
    /// are stored: at the last thing known of it. Does nothing to one that has
    /// an end.
    pub fn end_crashed_call(&mut self, call: Uuid) -> Result<()> {
        let unread = self.has_unread_audio(call)?;
        let deletion = self.write(|conn| {
            let Some(row) = find(conn, call)?.filter(|row| row.ended_at.is_none()) else {
                return Ok(None);
            };
            let last: Option<i64> = conn.query_row(
                "SELECT max(at) FROM
                   (SELECT max(ended_at) AS at FROM segments WHERE call_id = ?1
                    UNION ALL
                    SELECT max(coalesce(ended_at, started_at)) FROM spans WHERE call_id = ?1)",
                [row.id],
                |row| row.get(0),
            )?;
            let last = last.unwrap_or(row.started_at);
            end(conn, &row, last, CallEnd::Crashed, unread)
        })?;
        if let Some(deletion) = deletion {
            let _ = self.erase(deletion)?;
        }
        Ok(())
    }

    /// Whether a call's folder has a phrase that was never stored: one that
    /// could not be read, which must not go with a call that seems empty.
    fn has_unread_audio(&self, call: Uuid) -> Result<bool> {
        for (_, uuid, _) in self.call_files(call)? {
            if !self.knows(uuid)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    // ---- Reading ----

    /// The calls that reach into `from..to`, oldest first. The Timeline's own
    /// read has their conversations and phrases, but neither the app nor whose
    /// words they are.
    pub fn calls(&self, from: DateTime<Utc>, to: DateTime<Utc>) -> Result<Vec<Call>> {
        Call::list(
            &self.conn,
            &format!(
                "started_at < ?2 AND (ended_at IS NULL OR ended_at > ?1 OR started_at >= ?1)
                 AND {SHOWN}"
            ),
            [ms(from), ms(to)],
        )
    }

    /// `None` for one that is deleted.
    pub fn call(&self, call: Uuid) -> Result<Option<Call>> {
        load(&self.conn, call)
    }

    /// The call a conversation is, or `None` for one in the room.
    pub fn call_of(&self, conversation: ConversationId) -> Result<Option<Call>> {
        let calls = Call::list(
            &self.conn,
            &format!("id = (SELECT call_id FROM conversations WHERE id = ?1) AND {SHOWN}"),
            [conversation.0],
        )?;
        Ok(calls.into_iter().next())
    }

    /// The call a phrase is from, and whose words it has: for a line that a
    /// search found. `None` for one of the room.
    pub fn side_of(&self, phrase: PhraseId) -> Result<Option<(Uuid, Side)>> {
        place_of(&self.conn, phrase)
    }

    /// A call as one conversation of Me and Them, with what each side missed.
    pub fn whole_call(&self, call: Uuid) -> Result<Option<WholeCall>> {
        self.snapshot(|conn| {
            let Some(call) = load(conn, call)? else {
                return Ok(None);
            };
            let uuid = call.uuid.to_string();
            let (mut phrases, mut gaps) = (Vec::new(), Vec::new());
            for side in Side::BOTH {
                let of = "call_id = (SELECT id FROM calls WHERE uuid = ?1) AND side = ?2";
                let own = Phrase::list(
                    conn,
                    &format!("{of} AND deletion_id IS NULL AND state NOT IN ('held', 'covered')"),
                    params![uuid, side],
                )?;
                phrases.extend(own.into_iter().map(|phrase| CallPhrase { side, phrase }));
                let own = Stretch::list(conn, of, params![uuid, side])?;
                gaps.extend(own.into_iter().map(|gap| CallGap { side, gap }));
            }
            phrases.sort_by_key(|line| (line.phrase.started_at, line.phrase.id));
            gaps.sort_by_key(|line| (line.gap.started_at, line.gap.id));
            let conversation = match call.conversation {
                Some(id) => Conversation::load(conn, id)?,
                None => None,
            };
            Ok(Some(WholeCall {
                call,
                conversation,
                phrases,
                gaps,
            }))
        })
    }
}

fn load(conn: &Connection, call: Uuid) -> Result<Option<Call>> {
    let calls = Call::list(conn, &format!("uuid = ?1 AND {SHOWN}"), [call.to_string()])?;
    Ok(calls.into_iter().next())
}
