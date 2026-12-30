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
];

pub(crate) const VERSION: i32 = 4;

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
            assert_eq!(indexes, 2);
        }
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
