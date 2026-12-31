//! Deleting, for every case from one phrase to the Keep setting.
//!
//! 1. [`AmbientStore::delete`] hides: one write, and no read shows any of it.
//! 2. [`AmbientStore::undo`] takes that back, until
//! 3. [`AmbientStore::erase`] removes the rows, writes the words around them
//!    again (words.rs), and lists the audio files to remove. One write, so a
//!    crash leaves all of it or none.
//! 4. [`AmbientStore::finish_erasing`] empties the write-ahead log, which has
//!    the old pages, and removes the files. What does not work now is written
//!    down, and tried again at the next call and the next start.

use std::collections::BTreeSet;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::{
    calls, ms, records, recover, talk, words, AmbientStore, DeletionId, Disclosure, Error, Item,
    PhraseId, Result, SavedAs, LONGEST_PHRASE,
};

/// How long to wait for a reader before the log is left for later.
const LOG_TIMEOUT: Duration = Duration::from_millis(250);

/// What to delete.
#[derive(Debug, Clone, Copy)]
pub enum What<'a> {
    /// Phrases and dictations. For a conversation, use
    /// [`AmbientStore::conversation_items`].
    Items(&'a [Item]),
    /// Everything said in a stretch of time, whole phrases where it cuts
    /// through one, and what is still being transcribed or not yet added.
    /// Never later than now. Of a call it takes both sides, and the call too
    /// when that is over and nothing of it is left.
    Range(DateTime<Utc>, DateTime<Utc>),
    /// A recorded call: both sides, what each missed, the call itself and its
    /// folder. A dictation made during it stays, without the call's sound of
    /// it. End its recording first: what still comes of it is erased.
    Call(Uuid),
}

/// A deletion that can still be undone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deletion {
    pub id: DeletionId,
    /// How many phrases it hides, those of dictations too.
    pub phrases: usize,
    /// The dictations whose Timeline copy goes. History still has them, and
    /// the app offers to delete them there.
    pub dictations: Vec<HistoryCopy>,
    /// The notes in History that were made from any of it. They stay, unless
    /// the app is told to delete them too.
    pub notes: Vec<String>,
    /// What went to an assistant from the same minutes, which nothing
    /// recalls.
    pub sent: Vec<Disclosure>,
}

/// A dictation or note as History knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryCopy {
    pub history_id: String,
    pub saved_as: SavedAs,
}

/// How far erasing got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "what is not finished has to be tried again"]
pub struct Erased {
    /// Nothing deleted is left in the folder.
    pub finished: bool,
    /// Audio files another program holds, or folders of calls with one in it.
    pub files_held: usize,
    /// Another connection is reading, so the write-ahead log still has old
    /// pages.
    pub log_held: bool,
}

/// How long something is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepFor {
    Forever,
    Days(u32),
}

/// The Keep setting. Audio never outlives its text, as in History.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keep {
    pub text: KeepFor,
    /// `Days(0)` when audio is not saved: a file goes once its text exists.
    pub audio: KeepFor,
}

/// What became of the time something new was said in.
pub(crate) enum Fate {
    Free,
    /// Deleted, and it can still be undone.
    Hidden(DeletionId),
    /// `None` when no deletion says so: it was said after its call ended.
    Erased(Option<DeletionId>),
}

/// The key of a dictation in `deleted_items`, which no uuid can be.
pub(crate) fn history_key(history_id: &str) -> String {
    format!("history:{history_id}")
}

pub(crate) fn fate(conn: &Connection, item: &str, started_at: i64, ended_at: i64) -> Result<Fate> {
    let alone: Option<i64> = conn
        .prepare_cached("SELECT deletion_id FROM deleted_items WHERE item = ?1")?
        .query_row([item], |row| row.get(0))
        .optional()?;
    if let Some(deletion) = alone {
        return Ok(Fate::Erased(Some(DeletionId(deletion))));
    }
    // An erased time comes before one that can be undone.
    let range: Option<(i64, bool)> = conn
        .prepare_cached(
            "SELECT id, state = 'open' AS open FROM deletions
             WHERE kind = 'range' AND from_at < ?2 AND to_at > ?1 ORDER BY open LIMIT 1",
        )?
        .query_row([started_at, ended_at], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    Ok(match range {
        None => Fate::Free,
        Some((id, true)) => Fate::Hidden(DeletionId(id)),
        Some((id, false)) => Fate::Erased(Some(DeletionId(id))),
    })
}

pub(crate) fn doom_file(conn: &Connection, path: &str, by: Option<DeletionId>) -> Result<()> {
    conn.prepare_cached("INSERT OR IGNORE INTO doomed_files (path, deletion_id) VALUES (?1, ?2)")?
        .execute(params![path, by.map(|deletion| deletion.0)])?;
    Ok(())
}

/// A deletion that is past undoing from the start.
pub(crate) fn begin_doomed(conn: &Connection) -> Result<DeletionId> {
    begin(conn, "items", None, "doomed")
}

/// A deletion of its own for held phrases, past undoing.
pub(crate) fn doom_phrases(conn: &Connection, phrases: &[PhraseId]) -> Result<DeletionId> {
    let deletion = begin_doomed(conn)?;
    for phrase in phrases {
        conn.prepare_cached(
            "UPDATE segments SET deletion_id = ?2 WHERE id = ?1 AND state = 'held'",
        )?
        .execute([phrase.0, deletion.0])?;
    }
    Ok(deletion)
}

/// Something with words was rewritten outside a deletion: the log is to be
/// cleared too.
pub(crate) fn begin_clearing(conn: &Connection) -> Result<()> {
    begin(conn, "keep", None, "clearing").map(|_| ())
}

fn begin(
    conn: &Connection,
    kind: &str,
    range: Option<(i64, i64)>,
    state: &str,
) -> Result<DeletionId> {
    conn.execute(
        "INSERT INTO deletions (kind, from_at, to_at, state) VALUES (?1, ?2, ?3, ?4)",
        params![
            kind,
            range.map(|(from, _)| from),
            range.map(|(_, to)| to),
            state
        ],
    )?;
    Ok(DeletionId(conn.last_insert_rowid()))
}

fn hide_range(conn: &Connection, deletion: DeletionId, from: i64, to: i64) -> Result<()> {
    conn.execute(
        "UPDATE spans SET deletion_id = ?1 WHERE kind = 'dictation' AND deletion_id IS NULL
         AND started_at < ?3 AND ended_at > ?2",
        [deletion.0, from, to],
    )?;
    conn.execute(
        "UPDATE segments SET deletion_id = ?1 WHERE deletion_id IS NULL
         AND started_at > ?4 AND started_at < ?3 AND ended_at > ?2",
        [
            deletion.0,
            from,
            to,
            from - LONGEST_PHRASE.num_milliseconds() - 1,
        ],
    )?;
    hide_whole_dictations(conn, deletion)
}

/// Hides a call and all that was said on it. `false` when there is none.
fn hide_call(conn: &Connection, deletion: DeletionId, call: Uuid) -> Result<bool> {
    let id: Option<i64> = conn
        .query_row(
            "UPDATE calls SET deletion_id = ?2 WHERE uuid = ?1 AND deletion_id IS NULL
             RETURNING id",
            params![call.to_string(), deletion.0],
            |row| row.get(0),
        )
        .optional()?;
    let Some(id) = id else {
        return Ok(false);
    };
    conn.execute(
        "UPDATE segments SET deletion_id = ?2 WHERE call_id = ?1 AND deletion_id IS NULL",
        [id, deletion.0],
    )?;
    Ok(true)
}

/// A dictation is one thing: part of it takes all of it.
fn hide_whole_dictations(conn: &Connection, deletion: DeletionId) -> Result<()> {
    conn.execute(
        "UPDATE spans SET deletion_id = ?1 WHERE deletion_id IS NULL AND id IN
           (SELECT dictation FROM segments WHERE deletion_id = ?1 AND dictation IS NOT NULL)",
        [deletion.0],
    )?;
    conn.execute(
        "UPDATE segments SET deletion_id = ?1 WHERE deletion_id IS NULL AND dictation IN
           (SELECT id FROM spans WHERE deletion_id = ?1)",
        [deletion.0],
    )?;
    Ok(())
}

pub(crate) fn conversations_of(conn: &Connection, deletion: DeletionId) -> Result<Vec<i64>> {
    let conversations = conn
        .prepare_cached(
            "SELECT DISTINCT conversation_id FROM segments
             WHERE deletion_id = ?1 AND conversation_id IS NOT NULL",
        )?
        .query_map([deletion.0], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(conversations)
}

pub(crate) fn refresh_all(conn: &Connection, conversations: &[i64]) -> Result<()> {
    for conversation in conversations {
        talk::refresh(conn, *conversation)?;
    }
    Ok(())
}

/// What the Keep setting looks for. A call goes with its last phrase; one
/// without any is only left when its sound could not be read.
const OLD: [(&str, &str); 3] = [
    ("segments", ""),
    ("spans", "AND kind = 'dictation'"),
    (
        "calls",
        "AND ended_at IS NOT NULL
         AND NOT EXISTS (SELECT 1 FROM segments WHERE call_id = calls.id)",
    ),
];

/// Dooms what is left of the oldest week that has something from before
/// `before`. `None` when nothing is that old.
fn doom_oldest_week(conn: &Connection, before: i64) -> Result<Option<DeletionId>> {
    conn.execute(
        "DELETE FROM spans WHERE kind <> 'dictation' AND ended_at < ?1",
        [before],
    )?;
    let mut oldest = None;
    for (table, only) in OLD {
        let first: Option<i64> = conn
            .query_row(
                &format!(
                    "SELECT started_at FROM {table}
                     WHERE started_at < ?1 AND deletion_id IS NULL {only}
                     ORDER BY started_at LIMIT 1"
                ),
                [before],
                |row| row.get(0),
            )
            .optional()?;
        oldest = [oldest, first].into_iter().flatten().min();
    }
    let Some(oldest) = oldest else {
        return Ok(None);
    };
    let until = before.min(words::week_end(oldest));
    let deletion = begin(conn, "keep", None, "doomed")?;
    for (table, only) in OLD {
        conn.execute(
            &format!(
                "UPDATE {table} SET deletion_id = ?1
                 WHERE started_at < ?2 AND deletion_id IS NULL {only}"
            ),
            [deletion.0, until],
        )?;
    }
    hide_whole_dictations(conn, deletion)?;
    Ok(Some(deletion))
}

/// Writes a small table with words in it again, so that no old copy of a row
/// is left in its pages: emptying a table clears every page of it. The rows
/// are in memory meanwhile (`temp_store`).
pub(crate) fn write_table_again(conn: &Connection, table: &str) -> Result<()> {
    conn.execute_batch(&format!(
        "CREATE TEMP TABLE kept AS SELECT * FROM main.{table};
         DELETE FROM main.{table};
         INSERT INTO main.{table} SELECT * FROM temp.kept ORDER BY id;
         DROP TABLE temp.kept;"
    ))?;
    Ok(())
}

/// The one write that removes everything a deletion hides.
fn erase_rows(
    conn: &Connection,
    deletion: DeletionId,
    step: &mut dyn FnMut(&'static str),
) -> Result<()> {
    let kind: Option<String> = conn
        .query_row(
            "SELECT kind FROM deletions WHERE id = ?1 AND state IN ('open', 'doomed')",
            [deletion.0],
            |row| row.get(0),
        )
        .optional()?;
    let Some(kind) = kind else {
        return Ok(());
    };
    let id = deletion.0;
    // Of a call that goes whole, also what another deletion hides.
    conn.execute(
        "UPDATE segments SET deletion_id = ?1
         WHERE call_id IN (SELECT id FROM calls WHERE deletion_id = ?1)",
        [id],
    )?;
    let conversations = conversations_of(conn, deletion)?;
    let calls = calls::touched_by(conn, deletion)?;
    let mut weeks = BTreeSet::new();
    for table in ["segments", "spans"] {
        let mut statement = conn.prepare(&format!(
            "SELECT started_at FROM {table} WHERE deletion_id = ?1 AND worded"
        ))?;
        for started_at in statement.query_map([id], |row| row.get(0))? {
            weeks.insert(words::week_of(started_at?));
        }
    }

    conn.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS gone (item INTEGER PRIMARY KEY); DELETE FROM temp.gone;",
    )?;
    conn.execute(
        "INSERT INTO temp.gone SELECT id FROM segments WHERE deletion_id = ?1
         UNION ALL SELECT -id FROM spans WHERE deletion_id = ?1",
        [id],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO doomed_files (path, deletion_id)
         SELECT audio_path, ?1 FROM segments WHERE deletion_id = ?1 AND audio_path IS NOT NULL",
        [id],
    )?;
    // What the Keep setting removes needs no guard against coming back: it is
    // too old wherever it turns up.
    if kind != "keep" {
        conn.execute(
            "INSERT OR IGNORE INTO deleted_items (item, deletion_id)
             SELECT uuid, ?1 FROM segments WHERE deletion_id = ?1
             UNION ALL SELECT 'history:' || history_id, ?1 FROM spans WHERE deletion_id = ?1",
            [id],
        )?;
    }
    step("listed");

    // A draft was asked for, so it does not end with the Keep setting of what
    // it was made from.
    if kind != "keep" {
        conn.execute_batch(
            "UPDATE drafts SET lost_source = 1 WHERE id IN
               (SELECT draft_id FROM draft_segments WHERE item IN (SELECT item FROM temp.gone))",
        )?;
    }
    conn.execute_batch(
        "DELETE FROM draft_segments WHERE item IN (SELECT item FROM temp.gone);
         DELETE FROM drafts WHERE file IS NULL
           AND id NOT IN (SELECT draft_id FROM draft_segments);",
    )?;
    conn.execute(
        "UPDATE conversations SET title = NULL, title_by = NULL
         WHERE title_by = 'scribe' AND id IN
           (SELECT conversation_id FROM segments WHERE deletion_id = ?1)",
        [id],
    )?;
    conn.execute("DELETE FROM segments WHERE deletion_id = ?1", [id])?;
    conn.execute("DELETE FROM spans WHERE deletion_id = ?1", [id])?;
    refresh_all(conn, &conversations)?;
    let calls_gone = calls::forget(conn, &calls, deletion)?;
    step("rows gone");

    for week in weeks {
        words::write_again(conn, week)?;
    }
    write_table_again(conn, "conversations")?;
    if calls_gone {
        // For the app's name. No test has found a copy left without this, but
        // SQLite does not promise that there is none.
        write_table_again(conn, "calls")?;
    }
    conn.execute(
        "UPDATE deletions SET state = 'clearing' WHERE id = ?1",
        [id],
    )?;
    conn.execute_batch("DELETE FROM temp.gone")?;
    step("words gone");
    Ok(())
}

impl AmbientStore {
    /// Hides `what` from every read. Nothing is erased until
    /// [`Self::erase`], which the caller calls when the time to undo is over,
    /// or at once. `None` when there is nothing to delete; a stretch of time
    /// is always deleted, for what was said in it and is still to come.
    pub fn delete(&mut self, what: What<'_>, now: DateTime<Utc>) -> Result<Option<Deletion>> {
        self.write(|conn| {
            let id = match what {
                What::Range(from, to) => {
                    let (from, to) = (ms(from), ms(to.min(now)));
                    if from >= to {
                        return Err(Error::BadTimes);
                    }
                    let id = begin(conn, "range", Some((from, to)), "open")?;
                    hide_range(conn, id, from, to)?;
                    id
                }
                What::Items(items) => {
                    let id = begin(conn, "items", None, "open")?;
                    for item in items {
                        let (rows, row) = item.row();
                        conn.prepare_cached(&format!(
                            "UPDATE {rows} SET deletion_id = ?2 WHERE id = ?1
                             AND deletion_id IS NULL"
                        ))?
                        .execute([row, id.0])?;
                    }
                    hide_whole_dictations(conn, id)?;
                    id
                }
                What::Call(call) => {
                    let id = begin(conn, "items", None, "open")?;
                    if !hide_call(conn, id, call)? {
                        conn.execute("DELETE FROM deletions WHERE id = ?1", [id.0])?;
                        return Ok(None);
                    }
                    id
                }
            };
            let phrases: i64 = conn.query_row(
                "SELECT count(*) FROM segments WHERE deletion_id = ?1",
                [id.0],
                |row| row.get(0),
            )?;
            let dictations = conn
                .prepare(
                    "SELECT history_id, saved_as FROM spans WHERE deletion_id = ?1
                     ORDER BY started_at, id",
                )?
                .query_map([id.0], |row| {
                    Ok(HistoryCopy {
                        history_id: row.get(0)?,
                        saved_as: row.get(1)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if phrases == 0 && dictations.is_empty() && matches!(what, What::Items(_)) {
                conn.execute("DELETE FROM deletions WHERE id = ?1", [id.0])?;
                return Ok(None);
            }
            let notes = conn
                .prepare(
                    "SELECT DISTINCT n.history_id FROM drafts n
                     JOIN draft_segments l ON l.draft_id = n.id
                     WHERE n.history_id IS NOT NULL AND l.item IN
                       (SELECT id FROM segments WHERE deletion_id = ?1
                        UNION ALL SELECT -id FROM spans WHERE deletion_id = ?1)
                     ORDER BY n.id",
                )?
                .query_map([id.0], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            refresh_all(conn, &conversations_of(conn, id)?)?;
            Ok(Some(Deletion {
                id,
                phrases: phrases as usize,
                dictations,
                notes,
                sent: records::disclosures_of(conn, id)?,
            }))
        })
    }

    /// Brings back what a deletion hides, except what another one covers too.
    /// `false` when it is too late.
    pub fn undo(&mut self, id: DeletionId) -> Result<bool> {
        let (undone, late) = self.write(|conn| {
            let open = conn
                .prepare("SELECT 1 FROM deletions WHERE id = ?1 AND state = 'open'")?
                .exists([id.0])?;
            if !open {
                return Ok((false, Vec::new()));
            }
            let conversations = conversations_of(conn, id)?;
            let phrases: Vec<i64> = conn
                .prepare("SELECT id FROM segments WHERE deletion_id = ?1 ORDER BY started_at, id")?
                .query_map([id.0], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            for table in ["segments", "spans", "calls"] {
                conn.execute(
                    &format!("UPDATE {table} SET deletion_id = NULL WHERE deletion_id = ?1"),
                    [id.0],
                )?;
            }
            conn.execute("DELETE FROM deletions WHERE id = ?1", [id.0])?;

            // Another deleted stretch of time may have covered it as well.
            let ranges: Vec<(i64, i64, i64, bool)> = conn
                .prepare(
                    "SELECT id, from_at, to_at, state = 'open' FROM deletions
                     WHERE kind = 'range' ORDER BY id",
                )?
                .query_map([], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                })?
                .collect::<rusqlite::Result<_>>()?;
            let mut late = Vec::new();
            for (range, from, to, open) in ranges {
                let range = DeletionId(range);
                hide_range(conn, range, from, to)?;
                let hides = conn
                    .prepare_cached(
                        "SELECT 1 FROM segments WHERE deletion_id = ?1
                         UNION ALL SELECT 1 FROM spans WHERE deletion_id = ?1",
                    )?
                    .exists([range.0])?;
                if !open && hides {
                    conn.execute(
                        "UPDATE deletions SET state = 'doomed' WHERE id = ?1",
                        [range.0],
                    )?;
                    late.push(range);
                }
            }

            // And one of these may be from a call that was deleted since.
            conn.execute(
                "UPDATE segments SET deletion_id =
                   (SELECT deletion_id FROM calls WHERE id = segments.call_id)
                 WHERE deletion_id IS NULL AND call_id IN
                   (SELECT id FROM calls WHERE deletion_id IS NOT NULL)",
                [],
            )?;

            refresh_all(conn, &conversations)?;
            for phrase in phrases {
                let alone = conn
                    .prepare_cached(&format!(
                        "SELECT 1 FROM segments WHERE id = ?1 AND conversation_id IS NULL AND {}",
                        talk::TALK
                    ))?
                    .exists([phrase])?;
                if alone {
                    talk::place(conn, phrase)?;
                }
                // A sound that arrived while its call was being deleted.
                let sound: Option<i64> = conn
                    .prepare_cached(
                        "SELECT started_at FROM segments
                         WHERE id = ?1 AND conversation_id IS NULL AND call_id IS NOT NULL
                           AND deletion_id IS NULL AND state IN ('no_text', 'filtered')",
                    )?
                    .query_row([phrase], |row| row.get(0))
                    .optional()?;
                if let Some(started_at) = sound {
                    talk::attach(conn, phrase, started_at)?;
                }
            }
            for conversation in conversations {
                talk::bridge(conn, conversation)?;
            }
            Ok((true, late))
        })?;
        for range in late {
            let _ = self.erase(range)?;
        }
        Ok(undone)
    }

    /// Erases what a deletion hides: from here on there is no undo. Calling
    /// it again is harmless.
    pub fn erase(&mut self, id: DeletionId) -> Result<Erased> {
        #[cfg(test)]
        {
            let mut on_step = self.on_step.take();
            let erased = self.write(|conn| {
                erase_rows(conn, id, &mut |step| {
                    if let Some(on_step) = &mut on_step {
                        on_step(step);
                    }
                })
            });
            self.on_step = on_step;
            erased?;
        }
        #[cfg(not(test))]
        self.write(|conn| erase_rows(conn, id, &mut |_| {}))?;
        self.finish_erasing()
    }

    /// Does what is left of every erase: empties the write-ahead log and
    /// removes the audio files. Cheap when nothing is left.
    pub fn finish_erasing(&mut self) -> Result<Erased> {
        let clearing = self
            .conn
            .prepare_cached("SELECT 1 FROM deletions WHERE state = 'clearing'")?
            .exists([])?;
        let doomed: Vec<String> = self
            .conn
            .prepare_cached("SELECT path FROM doomed_files")?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        if !clearing && doomed.is_empty() {
            return Ok(Erased {
                finished: true,
                files_held: 0,
                log_held: false,
            });
        }
        self.step("committed");
        let log_held = clearing && !self.empty_log()?;
        self.step("log empty");
        let mut gone = Vec::new();
        for path in &doomed {
            let file = self.folder.join(path);
            // A call's folder goes whole: it holds nothing but the call.
            let removed = if recover::is_call_folder(path) {
                std::fs::remove_dir_all(file)
            } else {
                std::fs::remove_file(file)
            };
            match removed {
                Ok(()) => gone.push(path),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => gone.push(path),
                // Held by a player, a virus scanner or a backup: next time.
                Err(_) => {}
            }
        }
        self.step("files gone");
        self.write(|conn| {
            for path in &gone {
                conn.prepare_cached("DELETE FROM doomed_files WHERE path = ?1")?
                    .execute([path])?;
            }
            if !log_held {
                conn.execute(
                    "UPDATE deletions SET state = 'erased' WHERE state = 'clearing' AND NOT EXISTS
                       (SELECT 1 FROM doomed_files WHERE deletion_id = deletions.id)",
                    [],
                )?;
                conn.execute(
                    "DELETE FROM deletions WHERE kind = 'keep' AND state = 'erased'",
                    [],
                )?;
            }
            Ok(())
        })?;
        self.step("finished");
        let files_held = doomed.len() - gone.len();
        Ok(Erased {
            finished: files_held == 0 && !log_held,
            files_held,
            log_held,
        })
    }

    /// Moves everything into the database file and cuts the write-ahead log
    /// to nothing. `false` when another connection is reading.
    pub(crate) fn empty_log(&self) -> Result<bool> {
        self.conn.busy_timeout(LOG_TIMEOUT)?;
        let busy = self
            .conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                row.get::<_, i64>(0)
            });
        self.conn.busy_timeout(crate::schema::BUSY_TIMEOUT)?;
        match busy {
            Ok(busy) => Ok(busy == 0),
            Err(error) if error.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy) => {
                Ok(false)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Follows the Keep setting: erases, without undo, what is older. Call it
    /// at start, once a day and when the setting changes, and after each text
    /// when audio is not saved.
    ///
    /// Text that is too old goes with its audio, its phrase and all that was
    /// made from it. Audio that is too old goes alone, but never while its
    /// text is still to be made.
    pub fn keep(&mut self, keep: Keep, now: DateTime<Utc>) -> Result<Erased> {
        loop {
            if let Some(erased) = self.keep_step(keep, now)? {
                return Ok(erased);
            }
        }
    }

    /// One week of [`Self::keep`], the oldest: after months, all of it at
    /// once would hold up listening for many seconds. `None` when there may
    /// be more to do.
    pub fn keep_step(&mut self, keep: Keep, now: DateTime<Utc>) -> Result<Option<Erased>> {
        if let KeepFor::Days(days) = keep.text {
            let before = ms(now - TimeDelta::days(days.max(1).into()));
            if let Some(deletion) = self.write(|conn| doom_oldest_week(conn, before))? {
                let _ = self.erase(deletion)?;
                return Ok(None);
            }
        }
        if let KeepFor::Days(days) = keep.audio {
            let before = ms(now - TimeDelta::days(days.into()));
            // With audio off, one that failed is kept to be tried again.
            let waiting = if days == 0 {
                "('pending', 'held', 'failed')"
            } else {
                "('pending', 'held')"
            };
            let old = format!(
                "audio_path IS NOT NULL AND started_at <= ?1 AND ended_at <= ?1
                 AND deletion_id IS NULL AND state NOT IN {waiting}"
            );
            let any = self
                .conn
                .prepare_cached(&format!("SELECT 1 FROM segments WHERE {old}"))?
                .exists([before])?;
            if any {
                self.write(|conn| {
                    conn.execute(
                        &format!(
                            "INSERT OR IGNORE INTO doomed_files (path)
                             SELECT audio_path FROM segments WHERE {old}"
                        ),
                        [before],
                    )?;
                    conn.execute(
                        &format!("UPDATE segments SET audio_path = NULL WHERE {old}"),
                        [before],
                    )?;
                    Ok(())
                })?;
            }
        }
        self.finish_erasing().map(Some)
    }

    /// Erases the audio of these phrases where there is text instead: the
    /// drive is nearly full. The others keep theirs, whatever the voice
    /// detector or the speech engine made of them.
    pub fn drop_audio(&mut self, phrases: &[PhraseId]) -> Result<()> {
        self.write(|conn| {
            for phrase in phrases {
                let path: Option<String> = conn
                    .prepare_cached(
                        "SELECT audio_path FROM segments s WHERE id = ?1 AND audio_path IS NOT NULL
                           AND (state = 'done' OR state = 'covered' AND EXISTS
                             (SELECT 1 FROM spans d WHERE d.id = s.dictation
                                AND d.worded AND d.saved_as <> 'audio'))",
                    )?
                    .query_row([phrase.0], |row| row.get(0))
                    .optional()?;
                if let Some(path) = path {
                    doom_file(conn, &path, None)?;
                    conn.prepare_cached("UPDATE segments SET audio_path = NULL WHERE id = ?1")?
                        .execute([phrase.0])?;
                }
            }
            Ok(())
        })?;
        let _ = self.finish_erasing()?;
        Ok(())
    }

    /// The deletions that a stop left unfinished.
    pub(crate) fn unfinished_deletions(&self) -> Result<Vec<DeletionId>> {
        let deletions = self
            .conn
            .prepare("SELECT id FROM deletions WHERE state IN ('open', 'doomed') ORDER BY id")?
            .query_map([], |row| Ok(DeletionId(row.get(0)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(deletions)
    }

    #[cfg(test)]
    fn step(&mut self, name: &'static str) {
        if let Some(on_step) = &mut self.on_step {
            on_step(name);
        }
    }

    #[cfg(not(test))]
    fn step(&mut self, _name: &'static str) {}
}
