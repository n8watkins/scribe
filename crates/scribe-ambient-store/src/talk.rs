//! Grouping phrases into conversations.
//!
//! Only talk counts: a phrase that waits for its text, has it, or failed to
//! get it. Sounds without words (`no_text`, `filtered`) lie inside a
//! conversation but never begin one or keep one going, and a dictation is no
//! part of any.

use rusqlite::{params, Connection, OptionalExtension};

use crate::{
    ms, offset_minutes, stored_as_text, AmbientStore, ConversationId, Error, Item, Moment,
    PhraseId, Result, State, LATELY, LONGEST, QUIET,
};

/// The states that are talk.
pub(crate) const TALK: &str = "state IN ('pending', 'done', 'failed') AND deletion_id IS NULL";

stored_as_text!(
    /// Who named a conversation.
    TitleBy {
        Hand = "hand",
        /// Scribe, from what was said, so it goes with the words.
        Scribe = "scribe",
    }
);

stored_as_text!(Seam {
    Split = "split",
    Join = "join",
});

pub(crate) fn is_talk(state: State) -> bool {
    matches!(state, State::Pending | State::Done | State::Failed)
}

struct Talk {
    id: i64,
    started_at: i64,
    ended_at: i64,
    seam: Option<Seam>,
}

fn talk(row: &rusqlite::Row<'_>) -> rusqlite::Result<Talk> {
    Ok(Talk {
        id: row.get(0)?,
        started_at: row.get(1)?,
        ended_at: row.get(2)?,
        seam: row.get(3)?,
    })
}

struct Bounds {
    id: i64,
    started_at: i64,
    ended_at: i64,
}

fn bounds(row: &rusqlite::Row<'_>) -> rusqlite::Result<Bounds> {
    Ok(Bounds {
        id: row.get(0)?,
        started_at: row.get(1)?,
        ended_at: row.get(2)?,
    })
}

fn quiet() -> i64 {
    QUIET.num_milliseconds()
}

/// The conversation that was going on, or had last ended, at `at`.
fn before(conn: &Connection, at: i64) -> Result<Option<Bounds>> {
    Ok(conn
        .prepare_cached(
            "SELECT id, started_at, ended_at FROM conversations
             WHERE started_at <= ?1 ORDER BY started_at DESC, id DESC LIMIT 1",
        )?
        .query_row([at], bounds)
        .optional()?)
}

/// The first conversation to begin after `at`.
fn after(conn: &Connection, at: i64) -> Result<Option<Bounds>> {
    Ok(conn
        .prepare_cached(
            "SELECT id, started_at, ended_at FROM conversations
             WHERE started_at > ?1 ORDER BY started_at, id LIMIT 1",
        )?
        .query_row([at], bounds)
        .optional()?)
}

fn first_talk(conn: &Connection, conversation: i64) -> Result<Option<Talk>> {
    Ok(conn
        .prepare_cached(&format!(
            "SELECT id, started_at, ended_at, seam FROM segments
             WHERE conversation_id = ?1 AND {TALK} ORDER BY started_at, id LIMIT 1"
        ))?
        .query_row([conversation], talk)
        .optional()?)
}

fn split_by_hand_before(conn: &Connection, conversation: i64) -> Result<bool> {
    Ok(first_talk(conn, conversation)?.is_some_and(|first| first.seam == Some(Seam::Split)))
}

/// Puts a phrase that is talk into the conversation it belongs to, or a new
/// one.
pub(crate) fn place(conn: &Connection, phrase: i64) -> Result<()> {
    let (started_at, ended_at, offset, seam) = conn
        .prepare_cached(
            "SELECT started_at, ended_at, utc_offset, seam FROM segments WHERE id = ?1",
        )?
        .query_row([phrase], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i32>(2)?,
                row.get::<_, Option<Seam>>(3)?,
            ))
        })?;
    let before = before(conn, started_at)?
        .filter(|before| started_at - before.ended_at < quiet() && seam != Some(Seam::Split));
    let conversation = match before {
        Some(before) => before.id,
        None => match after(conn, started_at)? {
            Some(after)
                if after.started_at - ended_at < quiet()
                    && !split_by_hand_before(conn, after.id)? =>
            {
                after.id
            }
            _ => {
                conn.prepare_cached("INSERT INTO conversations (utc_offset) VALUES (?1)")?
                    .execute([offset])?;
                conn.last_insert_rowid()
            }
        },
    };
    conn.prepare_cached(
        "UPDATE segments SET conversation_id = ?2, private = max(private,
           (SELECT private FROM conversations WHERE id = ?2)) WHERE id = ?1",
    )?
    .execute([phrase, conversation])?;
    refresh(conn, conversation)?;
    bridge(conn, conversation)?;
    split_when_long(conn, conversation, ended_at)
}

/// Puts a sound without words into the conversation around it, if there is
/// one. It changes nothing about the conversation.
pub(crate) fn attach(conn: &Connection, phrase: i64, started_at: i64) -> Result<()> {
    let around = before(conn, started_at)?.filter(|before| started_at - before.ended_at < quiet());
    if let Some(around) = around {
        conn.prepare_cached(
            "UPDATE segments SET conversation_id = ?2, private = max(private,
               (SELECT private FROM conversations WHERE id = ?2)) WHERE id = ?1",
        )?
        .execute([phrase, around.id])?;
    }
    Ok(())
}

/// Sets a conversation's start and end from its talk, and removes it when
/// there is none left.
pub(crate) fn refresh(conn: &Connection, conversation: i64) -> Result<()> {
    let first = first_talk(conn, conversation)?;
    if first.is_some() {
        conn.prepare_cached(&format!(
            "UPDATE conversations SET
               (started_at, ended_at) = (SELECT min(started_at), max(ended_at) FROM segments
                 WHERE conversation_id = ?1 AND {TALK}),
               utc_offset = (SELECT utc_offset FROM segments
                 WHERE conversation_id = ?1 AND {TALK} ORDER BY started_at, id LIMIT 1)
             WHERE id = ?1"
        ))?
        .execute([conversation])?;
        return Ok(());
    }
    let hidden: bool = conn
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM segments
             WHERE conversation_id = ?1 AND deletion_id IS NOT NULL)",
        )?
        .query_row([conversation], |row| row.get(0))?;
    if hidden {
        // Undo may bring it back, with its title.
        conn.prepare_cached(
            "UPDATE conversations SET started_at = NULL, ended_at = NULL WHERE id = ?1",
        )?
        .execute([conversation])?;
    } else {
        conn.prepare_cached(
            "UPDATE segments SET conversation_id = NULL WHERE conversation_id = ?1",
        )?
        .execute([conversation])?;
        conn.prepare_cached("DELETE FROM conversations WHERE id = ?1")?
            .execute([conversation])?;
    }
    Ok(())
}

/// Joins `conversation` with the next one when the pause between them is no
/// longer one: a phrase came back that was said in it.
pub(crate) fn bridge(conn: &Connection, conversation: i64) -> Result<()> {
    let Some(this) = conn
        .prepare_cached(
            "SELECT id, started_at, ended_at FROM conversations
             WHERE id = ?1 AND started_at IS NOT NULL",
        )?
        .query_row([conversation], bounds)
        .optional()?
    else {
        return Ok(());
    };
    let Some(next) = after(conn, this.started_at)? else {
        return Ok(());
    };
    if next.started_at - this.ended_at >= quiet()
        || next.ended_at - this.started_at > LONGEST.num_milliseconds()
        || split_by_hand_before(conn, next.id)?
    {
        return Ok(());
    }
    merge(conn, this.id, next.id)
}

/// Moves everything of `second` into `first`.
fn merge(conn: &Connection, first: i64, second: i64) -> Result<()> {
    conn.execute(
        "UPDATE segments SET conversation_id = ?1 WHERE conversation_id = ?2",
        [first, second],
    )?;
    conn.execute(
        "UPDATE conversations SET
           (title, title_by) = (SELECT iif(a.title IS NULL, b.title, a.title),
                                       iif(a.title IS NULL, b.title_by, a.title_by)
             FROM conversations a, conversations b WHERE a.id = ?1 AND b.id = ?2),
           private = (SELECT max(private) FROM conversations WHERE id IN (?1, ?2))
         WHERE id = ?1",
        [first, second],
    )?;
    conn.execute("DELETE FROM conversations WHERE id = ?1", [second])?;
    refresh(conn, first)
}

/// Gives `from` and everything after it in its conversation a conversation of
/// its own.
fn cut(conn: &Connection, conversation: i64, from: &Talk) -> Result<i64> {
    conn.execute(
        "INSERT INTO conversations (utc_offset, private)
         SELECT utc_offset, private FROM conversations WHERE id = ?1",
        [conversation],
    )?;
    let new = conn.last_insert_rowid();
    conn.execute(
        "UPDATE segments SET conversation_id = ?2
         WHERE conversation_id = ?1 AND (started_at, id) >= (?3, ?4)",
        [conversation, new, from.started_at, from.id],
    )?;
    refresh(conn, conversation)?;
    refresh(conn, new)?;
    Ok(new)
}

/// A phrase turned out to be no talk: its conversation may have ended before
/// it, and begun again after it.
pub(crate) fn hushed(conn: &Connection, phrase: i64) -> Result<()> {
    let (conversation, started_at): (Option<i64>, i64) = conn
        .prepare_cached("SELECT conversation_id, started_at FROM segments WHERE id = ?1")?
        .query_row([phrase], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let Some(conversation) = conversation else {
        return Ok(());
    };
    let last: Option<i64> = conn
        .prepare_cached(&format!(
            "SELECT max(ended_at) FROM segments
             WHERE conversation_id = ?1 AND (started_at, id) < (?2, ?3) AND {TALK}"
        ))?
        .query_row([conversation, started_at, phrase], |row| row.get(0))?;
    let next = conn
        .prepare_cached(&format!(
            "SELECT id, started_at, ended_at, seam FROM segments
             WHERE conversation_id = ?1 AND (started_at, id) > (?2, ?3) AND {TALK}
             ORDER BY started_at, id LIMIT 1"
        ))?
        .query_row([conversation, started_at, phrase], talk)
        .optional()?;
    if let (Some(last), Some(next)) = (last, next) {
        if next.started_at - last >= quiet() && next.seam != Some(Seam::Join) {
            cut(conn, conversation, &next)?;
            return Ok(());
        }
    }
    refresh(conn, conversation)
}

/// With a TV on, five quiet minutes may never come. `ended_at` is the end of
/// the phrase just added: only one at the end makes a conversation longer.
fn split_when_long(conn: &Connection, conversation: i64, ended_at: i64) -> Result<()> {
    let long = conn
        .prepare_cached(
            "SELECT 1 FROM conversations WHERE id = ?1 AND ended_at = ?2
             AND ended_at - started_at > ?3",
        )?
        .exists([conversation, ended_at, LONGEST.num_milliseconds()])?;
    if !long {
        return Ok(());
    }
    let mut statement = conn.prepare_cached(&format!(
        "SELECT id, started_at, ended_at, seam FROM segments
         WHERE conversation_id = ?1 AND started_at >= ?2 AND {TALK} ORDER BY started_at, id"
    ))?;
    let lately = statement
        .query_map([conversation, ended_at - LATELY.num_milliseconds()], talk)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // The latest of equally long ones.
    let at = lately
        .windows(2)
        .filter(|pair| pair[1].seam != Some(Seam::Join))
        .max_by_key(|pair| pair[1].started_at - pair[0].ended_at)
        .map(|pair| &pair[1]);
    if let Some(at) = at {
        cut(conn, conversation, at)?;
    }
    Ok(())
}

impl AmbientStore {
    /// Begins a new conversation at `phrase`, which must not be the first of
    /// its own. The part before it keeps the title.
    pub fn split_at(&mut self, phrase: PhraseId) -> Result<ConversationId> {
        self.write(|conn| {
            let (conversation, from) = conn
                .query_row(
                    &format!(
                        "SELECT id, started_at, ended_at, seam, conversation_id FROM segments
                         WHERE id = ?1 AND conversation_id IS NOT NULL AND {TALK}"
                    ),
                    [phrase.0],
                    |row| Ok((row.get::<_, i64>(4)?, talk(row)?)),
                )
                .optional()?
                .ok_or(Error::NotFound)?;
            if first_talk(conn, conversation)?.is_none_or(|first| first.id == from.id) {
                return Err(Error::NotFound);
            }
            conn.execute(
                "UPDATE segments SET seam = ?2 WHERE id = ?1",
                params![from.id, Seam::Split],
            )?;
            cut(conn, conversation, &from).map(ConversationId)
        })
    }

    /// Joins a conversation and the next one, whatever the pause between
    /// them. The earlier one's title stays, or the later one's when it has
    /// none; when one was private, what joins later is private.
    pub fn join(&mut self, one: ConversationId, other: ConversationId) -> Result<ConversationId> {
        self.write(|conn| {
            let find = |id: ConversationId| -> Result<Bounds> {
                conn.query_row(
                    "SELECT id, started_at, ended_at FROM conversations
                     WHERE id = ?1 AND started_at IS NOT NULL",
                    [id.0],
                    bounds,
                )
                .optional()?
                .ok_or(Error::NotFound)
            };
            let (mut first, mut second) = (find(one)?, find(other)?);
            if (second.started_at, second.id) < (first.started_at, first.id) {
                std::mem::swap(&mut first, &mut second);
            }
            let next: Option<i64> = conn
                .query_row(
                    "SELECT id FROM conversations WHERE (started_at, id) > (?1, ?2)
                     ORDER BY started_at, id LIMIT 1",
                    [first.started_at, first.id],
                    |row| row.get(0),
                )
                .optional()?;
            if first.id == second.id || next != Some(second.id) {
                return Err(Error::NotNeighbors);
            }
            if let Some(seam) = first_talk(conn, second.id)? {
                conn.execute(
                    "UPDATE segments SET seam = ?2 WHERE id = ?1",
                    params![seam.id, Seam::Join],
                )?;
            }
            merge(conn, first.id, second.id)?;
            Ok(ConversationId(first.id))
        })
    }

    /// Names a conversation. Scribe never replaces a title given by hand; an
    /// empty title removes it.
    pub fn set_title(&mut self, id: ConversationId, title: &str, by: TitleBy) -> Result<()> {
        let title = Some(title.trim()).filter(|title| !title.is_empty());
        self.write(|conn| {
            let found = conn.execute(
                "UPDATE conversations SET title = ?2, title_by = iif(?2 IS NULL, NULL, ?3)
                 WHERE id = ?1 AND (?3 = 'hand' OR title_by IS NOT 'hand')",
                params![id.0, title, by],
            )?;
            if found == 0 && !conversation_exists(conn, id)? {
                return Err(Error::NotFound);
            }
            Ok(())
        })
    }

    /// Marks a whole conversation, and what joins it later.
    pub fn set_conversation_private(&mut self, id: ConversationId, private: bool) -> Result<()> {
        self.write(|conn| {
            if !conversation_exists(conn, id)? {
                return Err(Error::NotFound);
            }
            conn.execute(
                "UPDATE conversations SET private = ?2 WHERE id = ?1",
                params![id.0, private],
            )?;
            conn.execute(
                "UPDATE segments SET private = ?2 WHERE conversation_id = ?1",
                params![id.0, private],
            )?;
            Ok(())
        })
    }

    /// Everything in a conversation, to delete it, mark it or make a note of
    /// it. Dictations said in between are no part of it.
    pub fn conversation_items(&self, id: ConversationId) -> Result<Vec<Item>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT id FROM segments WHERE conversation_id = ?1 AND deletion_id IS NULL
             ORDER BY started_at, id",
        )?;
        let items = statement
            .query_map([id.0], |row| Ok(Item::Phrase(PhraseId(row.get(0)?))))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(items)
    }
}

fn conversation_exists(conn: &Connection, id: ConversationId) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM conversations WHERE id = ?1")?
        .exists([id.0])?)
}

/// The columns a time is stored in: milliseconds, and the offset in minutes.
pub(crate) fn columns(at: Moment) -> (i64, i32) {
    (ms(at), offset_minutes(at))
}
