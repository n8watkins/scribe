//! The database's settings and its migrations.

use std::time::Duration;

use rusqlite::Connection;

use crate::{Error, Result};

/// How long a write waits for another connection's.
pub(crate) const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Each runs in one transaction with the `user_version` it brings the
/// database to, so an interrupted one runs again at the next start.
const MIGRATIONS: &[(i32, &str)] = &[
    (1, include_str!("../migrations/001_initial.sql")),
    (2, include_str!("../migrations/002_remembered.sql")),
    (3, include_str!("../migrations/003_guest_checks.sql")),
    (4, include_str!("../migrations/004_unconfirmed.sql")),
    (5, include_str!("../migrations/005_calls.sql")),
];

pub(crate) const VERSION: i32 = 5;

pub(crate) fn prepare(conn: &Connection) -> Result<()> {
    conn.busy_timeout(BUSY_TIMEOUT)?;
    let version = version(conn)?;
    if version > VERSION {
        return Err(Error::NewerVersion(version));
    }
    // WAL: the Timeline reads while listening writes. FULL: a deletion that
    // was confirmed is still there after a power cut.
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "FULL")?;
    // Clears the pages of a dropped table, which erasing builds on (words.rs).
    conn.pragma_update(None, "secure_delete", "ON")?;
    // No words in temporary files outside the folder.
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    for (target, sql) in MIGRATIONS {
        upgrade(conn, *target, sql)?;
    }
    Ok(())
}

fn version(conn: &Connection) -> rusqlite::Result<i32> {
    conn.pragma_query_value(None, "user_version", |row| row.get(0))
}

fn upgrade(conn: &Connection, target: i32, sql: &str) -> Result<()> {
    if version(conn)? >= target {
        return Ok(());
    }
    conn.execute_batch("BEGIN IMMEDIATE")?;
    // Read again now that no one else can write.
    let upgraded = version(conn).and_then(|version| {
        if version < target {
            conn.execute_batch(sql)?;
            conn.pragma_update(None, "user_version", target)?;
        }
        conn.execute_batch("COMMIT")
    });
    if upgraded.is_err() {
        let _ = conn.execute_batch("ROLLBACK");
    }
    Ok(upgraded?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AmbientStore, StretchKind, DATABASE_FILE};

    #[test]
    fn opening_twice_keeps_the_version_and_the_settings() {
        let folder = tempfile::tempdir().unwrap();
        for _ in 0..2 {
            let store = AmbientStore::open(folder.path()).unwrap();
            assert_eq!(version(&store.conn).unwrap(), VERSION);
            let setting = |name| -> String {
                store
                    .conn
                    .pragma_query_value(None, name, |row| {
                        row.get::<_, rusqlite::types::Value>(0)
                            .map(|value| match value {
                                rusqlite::types::Value::Text(text) => text,
                                rusqlite::types::Value::Integer(number) => number.to_string(),
                                other => panic!("{other:?}"),
                            })
                    })
                    .unwrap()
            };
            assert_eq!(setting("journal_mode"), "wal");
            assert_eq!(setting("secure_delete"), "1");
            assert_eq!(setting("temp_store"), "2");
            assert_eq!(setting("synchronous"), "2");
        }
    }

    /// Each version a database can have goes on to the newest one, with what
    /// is in it.
    #[test]
    fn an_older_database_is_brought_up_to_date() {
        for from in 1..VERSION {
            let folder = tempfile::tempdir().unwrap();
            let conn = Connection::open(folder.path().join(DATABASE_FILE)).unwrap();
            for (target, sql) in &MIGRATIONS[..from as usize] {
                upgrade(&conn, *target, sql).unwrap();
            }
            conn.execute(
                "INSERT INTO spans (id, kind, reason, started_at, utc_offset)
                 VALUES (3, 'away', 'guest', 5, 0), (9, 'gap', 'muted', 7, 0)",
                [],
            )
            .unwrap();
            // Its id is not given to another one.
            conn.execute("DELETE FROM spans WHERE id = 9", []).unwrap();
            drop(conn);
            let mut store = AmbientStore::open(folder.path()).unwrap();
            assert_eq!(version(&store.conn).unwrap(), VERSION);
            assert_eq!(store.last_guest_check().unwrap(), None);
            let at = |ms| crate::moment(ms, 0);
            store
                .add_stretch(StretchKind::Unconfirmed, None, at(8), at(20).to_utc())
                .unwrap();
            let spans: Vec<(i64, String, Option<String>, i64)> = store
                .conn
                .prepare("SELECT id, kind, reason, started_at FROM spans ORDER BY id")
                .unwrap()
                .query_map([], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                })
                .unwrap()
                .map(rusqlite::Result::unwrap)
                .collect();
            let guest = Some("guest".to_string());
            assert_eq!(
                spans,
                [
                    (3, "away".into(), guest, 5),
                    (10, "unconfirmed".into(), None, 8)
                ]
            );
            let indexes: i64 = store
                .conn
                .query_row(
                    "SELECT count(*) FROM sqlite_master
                     WHERE type = 'index' AND tbl_name = 'spans' AND name LIKE 'spans\\_%' ESCAPE '\\'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(indexes, 3);
        }
    }

    /// A database of version 4 as the released app leaves it: what it holds
    /// reads the same after the step to calls, can be searched, joined by new
    /// talk and erased, and calls live beside it.
    #[test]
    fn a_store_from_before_calls_keeps_all_it_has() {
        use crate::*;
        const BEFORE: &str = "INSERT INTO conversations
              (id, started_at, ended_at, utc_offset, title, title_by, private)
            VALUES (4, 1798441200000, 1798441270000, -480, 'Turnips', 'hand', 0),
              (6, 1798444800000, 1798444810000, -480, NULL, NULL, 1);
            INSERT INTO segments
              (id, uuid, source, started_at, ended_at, utc_offset, state, held_from, edited,
               private, conversation_id, seam, audio_path, dictation, worded, deletion_id)
            VALUES
              (11, '00000000-0000-0000-0000-00000000000b', 'room', 1798441200000, 1798441210000,
               -480, 'done', NULL, 1, 0, 4, NULL, 'audio/2026-12-28/one.opus', NULL, 1, NULL),
              (12, '00000000-0000-0000-0000-00000000000c', 'room', 1798441220000, 1798441225000,
               -480, 'no_text', NULL, 0, 0, 4, NULL, NULL, NULL, 0, NULL),
              (13, '00000000-0000-0000-0000-00000000000d', 'call', 1798441260000, 1798441270000,
               -480, 'pending', NULL, 0, 0, 4, 'join', 'audio/2026-12-28/two.opus', NULL, 0, NULL),
              (14, '00000000-0000-0000-0000-00000000000e', 'room', 1798441300000, 1798441310000,
               -480, 'covered', NULL, 0, 0, NULL, NULL, 'audio/2026-12-28/three.opus', 21, 0, NULL),
              (15, '00000000-0000-0000-0000-00000000000f', 'room', 1798444800000, 1798444810000,
               -480, 'done', NULL, 0, 1, 6, NULL, NULL, NULL, 1, NULL),
              (16, '00000000-0000-0000-0000-000000000010', 'room', 1798444900000, 1798444910000,
               -480, 'held', 'no_text', 0, 0, NULL, NULL, NULL, NULL, 0, NULL),
              (17, '00000000-0000-0000-0000-000000000011', 'room', 1798445000000, 1798445010000,
               -480, 'done', NULL, 0, 0, 6, NULL, NULL, NULL, 1, 3);
            INSERT INTO spans
              (id, kind, reason, started_at, ended_at, utc_offset, history_id, saved_as, worded)
            VALUES (20, 'gap', 'muted', 1798442000000, 1798442060000, -480, NULL, NULL, 0),
              (21, 'dictation', NULL, 1798441300000, 1798441310000, -480, 'h1', 'text', 1),
              (22, 'away', 'paused', 1798446000000, NULL, -480, NULL, NULL, 0);
            INSERT INTO deletions (id, kind, from_at, to_at, state)
            VALUES (2, 'range', 1798440000000, 1798440060000, 'erased'),
              (3, 'items', NULL, NULL, 'open');
            INSERT INTO deleted_items VALUES ('00000000-0000-0000-0000-000000000009', 2);
            INSERT INTO drafts (id, made_at, history_id) VALUES (1, 1798447000000, 'n1');
            INSERT INTO draft_segments VALUES (1, 11), (1, -21);
            INSERT INTO remembered VALUES ('mode', 'on');";
        let folder = tempfile::tempdir().unwrap();
        let conn = Connection::open(folder.path().join(DATABASE_FILE)).unwrap();
        for (target, sql) in &MIGRATIONS[..4] {
            upgrade(&conn, *target, sql).unwrap();
        }
        conn.execute_batch(BEFORE).unwrap();
        for (item, words, original) in [
            (11, "leeks and turnips", Some("leaks and turnips")),
            (15, "private leeks", None),
            (17, "deleted leeks", None),
            (-21, "dictated leeks", None),
        ] {
            let words = words::Words {
                text: words.into(),
                original: original.map(str::to_string),
            };
            let item = Item::from_key(item);
            words::set(&conn, item, 1_798_441_200_000, &words).unwrap();
        }
        // All columns of every table, old ones only.
        let dump = |conn: &Connection| -> Vec<String> {
            let mut rows = Vec::new();
            for (table, columns) in [
                (
                    "conversations",
                    "id, started_at, ended_at, utc_offset, title, title_by, private",
                ),
                (
                    "segments",
                    "id, uuid, source, started_at, ended_at, utc_offset, state, held_from,
                     edited_from, edited, private, conversation_id, seam, audio_path, dictation,
                     worded, deletion_id",
                ),
                (
                    "spans",
                    "id, kind, reason, started_at, ended_at, utc_offset, history_id, saved_as,
                     edited, private, worded, deletion_id",
                ),
                ("deletions", "id, kind, from_at, to_at, state"),
                ("deleted_items", "item, deletion_id"),
                ("drafts", "id, made_at, history_id"),
                ("draft_segments", "draft_id, item"),
                ("remembered", "name, value"),
                ("shelves", "week, copy"),
            ] {
                let mut statement = conn
                    .prepare(&format!("SELECT {columns} FROM {table} ORDER BY 1, 2"))
                    .unwrap();
                let count = statement.column_count();
                let mut found = statement.query([]).unwrap();
                while let Some(row) = found.next().unwrap() {
                    let values: Vec<rusqlite::types::Value> =
                        (0..count).map(|at| row.get(at).unwrap()).collect();
                    rows.push(format!("{table} {values:?}"));
                }
            }
            rows
        };
        let before = dump(&conn);
        assert_eq!(before.len(), 20);
        drop(conn);

        let mut store = AmbientStore::open(folder.path()).unwrap();
        assert_eq!(version(&store.conn).unwrap(), VERSION);
        assert_eq!(dump(&store.conn), before);
        let of_calls: i64 = store
            .conn
            .query_row(
                "SELECT (SELECT count(*) FROM segments WHERE call_id IS NOT NULL OR side IS NOT NULL)
                   + (SELECT count(*) FROM spans WHERE call_id IS NOT NULL OR side IS NOT NULL)
                   + (SELECT count(*) FROM conversations WHERE call_id IS NOT NULL)
                   + (SELECT count(*) FROM calls)",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(of_calls, 0);

        let day = |store: &AmbientStore| {
            let at = |ms| moment(ms, 0).to_utc();
            store
                .read(at(1_798_430_000_000), at(1_798_470_000_000))
                .unwrap()
        };
        let shown = day(&store);
        let ids: Vec<i64> = shown.phrases.iter().map(|phrase| phrase.id.0).collect();
        assert_eq!(ids, [11, 12, 13, 15]);
        assert_eq!(shown.phrases[0].text.as_deref(), Some("leeks and turnips"));
        assert_eq!(
            shown.phrases[0].original.as_deref(),
            Some("leaks and turnips")
        );
        assert_eq!(shown.conversations[0].title.as_deref(), Some("Turnips"));
        assert_eq!(shown.dictations[0].text, "dictated leeks");
        assert_eq!((shown.stretches.len(), shown.conversations.len()), (2, 2));
        let leeks = Search {
            words: "leeks",
            from: None,
            to: None,
            private: true,
            limit: 9,
        };
        assert_eq!(store.search(&leeks).unwrap().len(), 3);
        assert_eq!(store.next_pending().unwrap().unwrap().id.0, 13);

        // A deletion from before can still be undone, and a call beside old
        // talk does not touch it.
        assert!(store.undo(DeletionId(3)).unwrap());
        assert_eq!(store.search(&leeks).unwrap().len(), 4);
        let old = day(&store);
        let call = Uuid::from_u128(99);
        let started_at = moment(1_798_441_280_000, -480);
        store
            .begin_call(&NewCall {
                uuid: call,
                app_key: "chatter",
                app_name: "Chatter",
                agreed_at: started_at.to_utc(),
                started_at,
            })
            .unwrap();
        let phrase = NewPhrase {
            uuid: Uuid::from_u128(100),
            source: Source::Call,
            started_at,
            ended_at: started_at.to_utc() + chrono::TimeDelta::seconds(5),
            arrives: Arrival::Pending,
            audio: None,
        };
        let added = store.add_call_phrase(call, Side::Them, &phrase).unwrap();
        let Added::Kept(id) = added else { panic!() };
        // Ids go on where they were.
        assert_eq!(id.0, 18);
        assert_eq!(day(&store).conversations.len(), 3);
        let now = started_at.to_utc() + chrono::TimeDelta::days(1);
        let deletion = store.delete(What::Call(call), now).unwrap().unwrap();
        assert!(store.erase(deletion.id).unwrap().finished);
        assert_eq!(day(&store), old);
    }

    /// The database itself refuses half a call.
    #[test]
    fn a_side_and_a_call_come_together() {
        let folder = tempfile::tempdir().unwrap();
        let store = AmbientStore::open(folder.path()).unwrap();
        let add = |call: &str, side: &str| {
            let phrase = store.conn.execute(
                &format!(
                    "INSERT INTO segments
                       (uuid, source, started_at, ended_at, utc_offset, state, call_id, side)
                     VALUES (hex(randomblob(8)), 'call', 5, 6, 0, 'pending', {call}, {side})"
                ),
                [],
            );
            let gap = store.conn.execute(
                &format!(
                    "INSERT INTO spans (kind, started_at, utc_offset, call_id, side)
                     VALUES ('gap', 5, 0, {call}, {side})"
                ),
                [],
            );
            assert_eq!(phrase.is_ok(), gap.is_ok());
            phrase.is_ok()
        };
        assert!(add("NULL", "NULL") && add("1", "'me'") && add("1", "'them'"));
        assert!(!add("1", "NULL") && !add("NULL", "'me'") && !add("1", "'us'"));
        let talk = || {
            store.conn.execute(
                "INSERT INTO conversations (utc_offset, call_id) VALUES (0, 1)",
                [],
            )
        };
        assert!(talk().is_ok());
        assert!(talk().is_err());
    }

    #[test]
    fn a_newer_database_is_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        drop(AmbientStore::open(folder.path()).unwrap());
        let conn = Connection::open(folder.path().join(DATABASE_FILE)).unwrap();
        conn.pragma_update(None, "user_version", VERSION + 1)
            .unwrap();
        assert!(matches!(
            AmbientStore::open(folder.path()),
            Err(Error::NewerVersion(found)) if found == VERSION + 1
        ));
    }

    #[test]
    fn a_migration_that_fails_leaves_nothing_behind() {
        let conn = Connection::open_in_memory().unwrap();
        assert!(upgrade(&conn, 1, "CREATE TABLE a (b); CREATE TABLE a (b);").is_err());
        assert_eq!(version(&conn).unwrap(), 0);
        upgrade(&conn, 1, "CREATE TABLE a (b);").unwrap();
        assert_eq!(version(&conn).unwrap(), 1);
    }
}
