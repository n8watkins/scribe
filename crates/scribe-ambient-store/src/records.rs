//! What is kept beside the talk: stretches nobody was heard in, what was made
//! from phrases, and what went to an assistant.

use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};

use crate::{
    erase, ms, stored_as_text, talk, AmbientStore, DeletionId, Dictation, DictationId, DraftId,
    Error, Item, Moment, Result, Stretch, StretchId, LONGEST_DICTATION,
};

stored_as_text!(
    StretchKind {
        /// The microphone should have been listening and was not.
        Gap = "gap",
        /// Scribe paused, or was paused.
        Away = "away",
        /// The PC itself was playing sound.
        Playback = "playback",
        /// "Not at the PC": Scribe asked whether anybody was still there, and
        /// nobody answered. The only kind that lies over talk. It has no
        /// reason, and what leaves the PC by itself must not have what was
        /// said in it.
        Unconfirmed = "unconfirmed",
    }
);

stored_as_text!(
    /// Why nothing was heard. A fixed list, so no words end up here.
    Reason {
        Unplugged = "unplugged",
        Muted = "muted",
        Asleep = "asleep",
        /// Scribe was not running.
        NotRunning = "not_running",
        DiskFull = "disk_full",
        Paused = "paused",
        Locked = "locked",
        NobodyAnswered = "nobody_answered",
        Call = "call",
        Guest = "guest",
        /// Anything else that went wrong.
        Problem = "problem",
    }
);

stored_as_text!(
    /// What was pressed in the guest check. All of it that is kept, with the
    /// time: no names, and nothing a guest said.
    GuestChoice {
        SomeoneIsHere = "someone_is_here",
        EveryoneSaidYes = "everyone_said_yes",
        StayPaused = "stay_paused",
    }
);

/// When a dictation on the Timeline was said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DictationSpan {
    pub id: DictationId,
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
}

/// A file that was written from phrases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub id: DraftId,
    pub file: String,
    /// What the caller gave to see later whether the file was edited.
    pub fingerprint: String,
}

/// Text that went to an assistant or a workflow: which time it was from and
/// how much, never the words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disclosure {
    pub at: DateTime<Utc>,
    pub recipient: String,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub phrases: usize,
    pub words: usize,
}

impl AmbientStore {
    /// Notes that nothing is heard from `at` on.
    pub fn begin_stretch(
        &mut self,
        kind: StretchKind,
        reason: Option<Reason>,
        at: Moment,
    ) -> Result<StretchId> {
        let (started_at, offset) = talk::columns(at);
        self.write(|conn| {
            conn.execute(
                "INSERT INTO spans (kind, reason, started_at, utc_offset) VALUES (?1, ?2, ?3, ?4)",
                params![kind, reason, started_at, offset],
            )?;
            Ok(StretchId(conn.last_insert_rowid()))
        })
    }

    pub fn end_stretch(&mut self, id: StretchId, at: DateTime<Utc>) -> Result<()> {
        self.write(|conn| {
            let ended = conn.execute(
                "UPDATE spans SET ended_at = max(?2, started_at)
                 WHERE id = ?1 AND ended_at IS NULL",
                [id.0, ms(at)],
            )?;
            if ended == 0 {
                return Err(Error::NotFound);
            }
            Ok(())
        })
    }

    /// Notes a stretch that is over, in one write. A stretch of this kind
    /// that began at the same moment is the same one, told again after a
    /// crash; it ends at the later of the two ends.
    pub fn add_stretch(
        &mut self,
        kind: StretchKind,
        reason: Option<Reason>,
        from: Moment,
        to: DateTime<Utc>,
    ) -> Result<()> {
        let (started_at, offset) = talk::columns(from);
        self.write(|conn| {
            let known: Option<(i64, Option<i64>)> = conn
                .query_row(
                    "SELECT id, ended_at FROM spans
                     WHERE kind = ?1 AND started_at = ?2 AND call_id IS NULL LIMIT 1",
                    params![kind, started_at],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let known_end = known.and_then(|(_, end)| end).unwrap_or(started_at);
            let ended_at = ms(to).max(known_end);
            match known {
                Some((id, _)) => conn.execute(
                    "UPDATE spans SET ended_at = ?2 WHERE id = ?1",
                    [id, ended_at],
                )?,
                None => conn.execute(
                    "INSERT INTO spans (kind, reason, started_at, ended_at, utc_offset)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![kind, reason, started_at, ended_at, offset],
                )?,
            };
            Ok(())
        })
    }

    /// Remembers something for the caller, over a crash and a power cut:
    /// whether listening is on, say. Never words that were said, for nothing
    /// here erases them. `None` forgets it.
    pub fn remember(&mut self, name: &str, value: Option<&str>) -> Result<()> {
        self.write(|conn| {
            match value {
                Some(value) => conn
                    .prepare_cached(
                        "INSERT OR REPLACE INTO remembered (name, value) VALUES (?1, ?2)",
                    )?
                    .execute([name, value])?,
                None => conn
                    .prepare_cached("DELETE FROM remembered WHERE name = ?1")?
                    .execute([name])?,
            };
            Ok(())
        })
    }

    pub fn recall(&self, name: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .prepare_cached("SELECT value FROM remembered WHERE name = ?1")?
            .query_row([name], |row| row.get(0))
            .optional()?)
    }

    /// Writes down what was pressed in the guest check. Deleting talk leaves
    /// these alone: they say nothing about it.
    pub fn add_guest_check(&mut self, choice: GuestChoice, at: DateTime<Utc>) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO guest_checks (at, choice) VALUES (?1, ?2)",
                params![ms(at), choice],
            )?;
            Ok(())
        })
    }

    /// The last thing pressed. Listening has to wait unless it is
    /// [`GuestChoice::EveryoneSaidYes`], or nothing was ever pressed.
    pub fn last_guest_check(&self) -> Result<Option<(GuestChoice, DateTime<Utc>)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT choice, at FROM guest_checks ORDER BY id DESC LIMIT 1",
                [],
                |row| {
                    let at = DateTime::from_timestamp_millis(row.get(1)?);
                    Ok((row.get(0)?, at.unwrap_or_default()))
                },
            )
            .optional()?)
    }

    /// The dictations that overlap a stretch of time, for a phrase that
    /// arrives after they were stored. Also ones that are being deleted: the
    /// phrase then goes, or comes back, with them.
    pub fn dictations_over(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Vec<DictationSpan>> {
        let found = self
            .conn
            .prepare_cached(
                "SELECT id, started_at, ended_at FROM spans
                 WHERE kind = 'dictation' AND started_at < ?2 AND ended_at > ?1
                   AND started_at > ?3 ORDER BY started_at, id",
            )?
            .query_map(
                [
                    ms(from),
                    ms(to),
                    ms(from) - LONGEST_DICTATION.num_milliseconds(),
                ],
                |row| {
                    let time = |at| DateTime::from_timestamp_millis(at).unwrap_or_default();
                    Ok(DictationSpan {
                        id: DictationId(row.get(0)?),
                        started_at: time(row.get(1)?),
                        ended_at: time(row.get(2)?),
                    })
                },
            )?
            .collect::<rusqlite::Result<_>>()?;
        Ok(found)
    }

    /// The room's stretches that have not ended: after a crash, the app ends
    /// them or lets them go on. Those of a call end with it.
    pub fn open_stretches(&self) -> Result<Vec<Stretch>> {
        Stretch::list(
            &self.conn,
            "ended_at IS NULL AND call_id IS NULL ORDER BY started_at, id",
            [],
        )
    }

    /// Whether nothing is left to show, keep or erase: no phrase, no call and
    /// no dictation, and no delete that is not finished. When it listened is
    /// no such thing.
    pub fn is_empty(&self) -> Result<bool> {
        let something: bool = self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM segments)
                 OR EXISTS (SELECT 1 FROM calls)
                 OR EXISTS (SELECT 1 FROM spans WHERE kind = 'dictation')
                 OR EXISTS (SELECT 1 FROM doomed_files)
                 OR EXISTS (SELECT 1 FROM deletions WHERE state <> 'erased')",
            [],
            |row| row.get(0),
        )?;
        Ok(!something)
    }

    /// Remembers a file Scribe wrote, and what was sent to make it.
    pub fn add_draft(
        &mut self,
        file: &str,
        fingerprint: &str,
        made_at: DateTime<Utc>,
        items: &[Item],
    ) -> Result<DraftId> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO drafts (made_at, file, fingerprint) VALUES (?1, ?2, ?3)",
                params![ms(made_at), file, fingerprint],
            )?;
            link(conn, items).map(DraftId)
        })
    }

    /// Remembers which phrases a note in History was made from
    /// ([`Self::copy_of`]).
    pub fn note_made(
        &mut self,
        history_id: &str,
        made_at: DateTime<Utc>,
        items: &[Item],
    ) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO drafts (made_at, history_id) VALUES (?1, ?2)",
                params![ms(made_at), history_id],
            )?;
            link(conn, items)?;
            Ok(())
        })
    }

    /// What the Timeline has of a dictation or a note in History: its copy,
    /// or the phrases a note was made from. Empty when it has nothing.
    /// Deleting in History does not touch any of it by itself, and offers
    /// only the copies ([`Self::copies_of`]).
    pub fn copy_of(&self, history_id: &str) -> Result<Vec<Item>> {
        self.snapshot(|conn| {
            let copy: Option<i64> = conn
                .query_row(
                    "SELECT id FROM spans WHERE history_id = ?1 AND deletion_id IS NULL",
                    [history_id],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(id) = copy {
                return Ok(vec![Item::Dictation(DictationId(id))]);
            }
            let made_from = conn
                .prepare_cached(
                    "SELECT l.item FROM drafts n JOIN draft_segments l ON l.draft_id = n.id
                     LEFT JOIN segments s ON s.id = l.item
                     LEFT JOIN spans d ON d.id = -l.item
                     WHERE n.history_id = ?1 AND coalesce(s.id, d.id) IS NOT NULL
                       AND coalesce(s.deletion_id, d.deletion_id) IS NULL
                     ORDER BY coalesce(s.started_at, d.started_at), l.item",
                )?
                .query_map([history_id], |row| Ok(Item::from_key(row.get(0)?)))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(made_from)
        })
    }

    /// The Timeline's own copies of these entries of History, each a
    /// dictation, a note or pasted audio. Not the talk a note was made from,
    /// and none that is being deleted.
    pub fn copies_of(&self, history_ids: &[String]) -> Result<Vec<Dictation>> {
        self.snapshot(|conn| {
            let mut copies = Vec::new();
            for id in history_ids {
                copies.extend(Dictation::list(conn, "history_id = ?1", [id])?);
            }
            Ok(copies)
        })
    }

    /// The drafts something was deleted from that they were made of. The
    /// app deletes the unchanged ones and asks about the others, then calls
    /// [`Self::forget_draft`]: until then the file's name is still here.
    pub fn drafts_to_settle(&self) -> Result<Vec<Draft>> {
        let drafts = self
            .conn
            .prepare_cached(
                "SELECT id, file, coalesce(fingerprint, '') FROM drafts
                 WHERE lost_source AND file IS NOT NULL ORDER BY id",
            )?
            .query_map([], |row| {
                Ok(Draft {
                    id: DraftId(row.get(0)?),
                    file: row.get(1)?,
                    fingerprint: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(drafts)
    }

    /// Erases what the store knows of a draft, its file name too.
    pub fn forget_draft(&mut self, id: DraftId) -> Result<()> {
        self.write(|conn| {
            conn.execute("DELETE FROM draft_segments WHERE draft_id = ?1", [id.0])?;
            conn.execute("DELETE FROM drafts WHERE id = ?1", [id.0])?;
            erase::write_table_again(conn, "drafts")?;
            // An empty deletion, so the log is cleared even after a crash.
            erase::begin_clearing(conn)
        })?;
        let _ = self.finish_erasing()?;
        Ok(())
    }

    pub fn disclose(&mut self, disclosure: &Disclosure) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO disclosures (at, recipient, from_at, to_at, phrases, words)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    ms(disclosure.at),
                    disclosure.recipient,
                    ms(disclosure.from),
                    ms(disclosure.to),
                    disclosure.phrases as i64,
                    disclosure.words as i64
                ],
            )?;
            Ok(())
        })
    }
}

/// Links the draft just inserted to what it was made from.
fn link(conn: &Connection, items: &[Item]) -> Result<i64> {
    let draft = conn.last_insert_rowid();
    for item in items {
        conn.prepare_cached(
            "INSERT OR IGNORE INTO draft_segments (draft_id, item) VALUES (?1, ?2)",
        )?
        .execute([draft, item.key()])?;
    }
    Ok(draft)
}

/// What was sent from the minutes of what `deletion` hides.
pub(crate) fn disclosures_of(conn: &Connection, deletion: DeletionId) -> Result<Vec<Disclosure>> {
    let at = |ms: i64| DateTime::<Utc>::from_timestamp_millis(ms).unwrap_or_default();
    let disclosures = conn
        .prepare_cached(
            "SELECT at, recipient, from_at, to_at, phrases, words FROM disclosures
             WHERE EXISTS (SELECT 1 FROM segments WHERE deletion_id = ?1
                           AND started_at < to_at AND ended_at > from_at)
                OR EXISTS (SELECT 1 FROM spans WHERE deletion_id = ?1
                           AND started_at < to_at AND ended_at > from_at)
             ORDER BY at, id",
        )?
        .query_map([deletion.0], |row| {
            Ok(Disclosure {
                at: at(row.get(0)?),
                recipient: row.get(1)?,
                from: at(row.get(2)?),
                to: at(row.get(3)?),
                phrases: row.get::<_, i64>(4)? as usize,
                words: row.get::<_, i64>(5)? as usize,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(disclosures)
}
