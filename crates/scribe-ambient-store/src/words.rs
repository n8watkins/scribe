//! The words themselves, and the search over them.
//!
//! Every week (counted from 1970, in UTC) with words has one FTS5 table that
//! holds both the text and its index. A phrase's week follows from its start,
//! which never changes, so its words are never in another table.
//!
//! To erase, the week is written again without the deleted rows and the old
//! table is dropped ([`write_again`]). Deleting rows in place is not enough:
//! when SQLite moves rows between pages it leaves their old copies in the
//! free part of a page (`rebuildPage` in sqlite3.c), where `secure_delete`
//! does not look, and FTS5 can keep the start of a word in its `_idx` table.
//! The new table only ever saw the rows that stay, and every page of the old
//! one is cleared as it is freed.

use rusqlite::{params, Connection, OptionalExtension};

use crate::{Item, Result};

const WEEK_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// What a phrase or a dictation says now, and what it said before an edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Words {
    pub text: String,
    pub original: Option<String>,
}

pub(crate) fn week_of(started_at: i64) -> i64 {
    started_at.div_euclid(WEEK_MS)
}

/// The first instant after the week `at` is in.
pub(crate) fn week_end(at: i64) -> i64 {
    (week_of(at) + 1) * WEEK_MS
}

fn name(week: i64, copy: i64) -> String {
    format!("words_{week}_{copy}")
}

fn make(conn: &Connection, table: &str) -> Result<()> {
    // `columnsize = 0`: only ranking needs the sizes, and results are by time.
    conn.execute_batch(&format!(
        "CREATE VIRTUAL TABLE {table} USING fts5(
           text, original UNINDEXED,
           tokenize = 'unicode61 remove_diacritics 2', columnsize = 0
         )"
    ))?;
    Ok(())
}

/// The table of `week`, if it has words.
pub(crate) fn table(conn: &Connection, week: i64) -> Result<Option<String>> {
    Ok(conn
        .prepare_cached("SELECT copy FROM shelves WHERE week = ?1")?
        .query_row([week], |row| row.get(0))
        .optional()?
        .map(|copy| name(week, copy)))
}

/// The weeks from `first` to `last` that have words, newest first.
pub(crate) fn tables(conn: &Connection, first: i64, last: i64) -> Result<Vec<String>> {
    let mut statement = conn.prepare_cached(
        "SELECT week, copy FROM shelves WHERE week BETWEEN ?1 AND ?2 ORDER BY week DESC",
    )?;
    let tables = statement
        .query_map([first, last], |row| Ok(name(row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(tables)
}

pub(crate) fn read(conn: &Connection, item: Item, started_at: i64) -> Result<Option<Words>> {
    let Some(table) = table(conn, week_of(started_at))? else {
        return Ok(None);
    };
    Ok(conn
        .prepare_cached(&format!(
            "SELECT text, original FROM {table} WHERE rowid = ?1"
        ))?
        .query_row([item.key()], |row| {
            Ok(Words {
                text: row.get(0)?,
                original: row.get(1)?,
            })
        })
        .optional()?)
}

/// Sets the words of `item`, and marks it as having had some.
pub(crate) fn set(conn: &Connection, item: Item, started_at: i64, words: &Words) -> Result<()> {
    let week = week_of(started_at);
    let table = match table(conn, week)? {
        Some(table) => {
            conn.prepare_cached(&format!("DELETE FROM {table} WHERE rowid = ?1"))?
                .execute([item.key()])?;
            table
        }
        None => {
            let table = name(week, 0);
            make(conn, &table)?;
            conn.execute("INSERT INTO shelves (week, copy) VALUES (?1, 0)", [week])?;
            table
        }
    };
    conn.prepare_cached(&format!(
        "INSERT INTO {table} (rowid, text, original) VALUES (?1, ?2, ?3)"
    ))?
    .execute(params![item.key(), words.text, words.original])?;
    let (rows, id) = item.row();
    conn.prepare_cached(&format!("UPDATE {rows} SET worded = 1 WHERE id = ?1"))?
        .execute([id])?;
    Ok(())
}

/// Takes the words of `item` out of every read. Only [`write_again`] erases
/// them.
pub(crate) fn unset(conn: &Connection, item: Item, started_at: i64) -> Result<()> {
    if let Some(table) = table(conn, week_of(started_at))? {
        conn.prepare_cached(&format!("DELETE FROM {table} WHERE rowid = ?1"))?
            .execute([item.key()])?;
    }
    Ok(())
}

/// Writes `week` again without the rows in `temp.gone`, and drops the old
/// table.
pub(crate) fn write_again(conn: &Connection, week: i64) -> Result<()> {
    let Some(copy) = conn
        .query_row("SELECT copy FROM shelves WHERE week = ?1", [week], |row| {
            row.get::<_, i64>(0)
        })
        .optional()?
    else {
        return Ok(());
    };
    let (old, new) = (name(week, copy), name(week, copy + 1));
    make(conn, &new)?;
    // In the order of the row ids: a table that only grows at its end moves
    // no row, so the new one starts without old copies.
    let kept = conn.execute(
        &format!(
            "INSERT INTO {new} (rowid, text, original)
             SELECT rowid, text, original FROM {old}
             WHERE rowid NOT IN (SELECT item FROM temp.gone) ORDER BY rowid"
        ),
        [],
    )?;
    conn.execute_batch(&format!("DROP TABLE {old}"))?;
    if kept == 0 {
        conn.execute_batch(&format!("DROP TABLE {new}"))?;
        conn.execute("DELETE FROM shelves WHERE week = ?1", [week])?;
    } else {
        conn.execute(
            "UPDATE shelves SET copy = ?2 WHERE week = ?1",
            [week, copy + 1],
        )?;
    }
    Ok(())
}

/// What was typed into a search box as an FTS5 query: every word must be
/// there, and the last one may be only the start of a word. `None` when
/// nothing typed is a word.
pub(crate) fn query(typed: &str) -> Option<String> {
    let words: Vec<String> = typed
        .split_whitespace()
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .map(|word| format!("\"{}\"", word.replace('"', "\"\"")))
        .collect();
    (!words.is_empty()).then(|| format!("{}*", words.join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_typed_is_never_query_syntax() {
        assert_eq!(query("red  kite").unwrap(), "\"red\" \"kite\"*");
        assert_eq!(
            query("a\"b OR NOT text:").unwrap(),
            "\"a\"\"b\" \"OR\" \"NOT\" \"text:\"*"
        );
        assert_eq!(query(" - \" * "), None);
        assert_eq!(query(""), None);
    }
}
