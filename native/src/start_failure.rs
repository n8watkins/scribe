//! What the message box says when Scribe cannot start: what went wrong in
//! plain words, what to do about it, and where the data and the log are. A
//! release build has no console, so without it a start that fails looks as
//! if nothing happened (`main.rs`, `say_failed_start`).
#![forbid(unsafe_code)]

use std::path::Path;

use scribe_core::before_native;

/// What stands between Scribe and its data, as far as the error says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// The database is not one any more, or its pages do not add up.
    Damaged,
    DiskFull,
    /// Another program holds the database.
    InUse,
    /// Windows refused the file or the folder.
    NoAccess,
    Other,
}

impl Trouble {
    /// SQLite's own words for its error codes (`sqlite3_errstr`, fixed since
    /// SQLite 3), which is how a database error reaches the shell
    /// (`CommandError::database`), and the system's for a folder. The tests
    /// make the real errors.
    pub fn of(error: &str) -> Self {
        let error = error.to_ascii_lowercase();
        let says = |words: &[&str]| words.iter().any(|word| error.contains(word));
        if says(&["file is not a database", "malformed"]) {
            Self::Damaged
        } else if says(&["disk is full", "no space left", "not enough space"]) {
            Self::DiskFull
        } else if says(&["is locked", "being used by another process"]) {
            Self::InUse
        } else if says(&[
            "unable to open database file",
            "readonly database",
            "permission denied",
            "access is denied",
        ]) {
            Self::NoAccess
        } else {
            Self::Other
        }
    }
}

/// The message box's text for a start that failed with `error`.
pub fn message(error: &str, data_dir: &Path, log_dir: &Path) -> String {
    let what = match Trouble::of(error) {
        Trouble::Damaged => {
            let copy = if before_native::has_copy(data_dir) {
                format!(
                    "\n\nA copy of your history from before the last big update is in the {} folder there.",
                    before_native::FOLDER
                )
            } else {
                String::new()
            };
            format!(
                "Scribe could not start: its history file is damaged.\n\n\
                 What to do:\n\
                 1. Copy the whole data folder below to a safe place.\n\
                 2. Move {db}, and any file next to it whose name starts with {db}, out of the data folder.\n\
                 3. Start Scribe again. It begins with an empty history and default settings; your copy keeps everything.{copy}",
                db = before_native::DATABASE,
            )
        }
        Trouble::DiskFull => "Scribe could not start: the disk is full.\n\n\
             What to do: free some space on the drive that holds the data folder below, then start Scribe again."
            .to_string(),
        Trouble::InUse => "Scribe could not start: another program is using its history file.\n\n\
             What to do: close programs that may be reading the data folder below, such as a backup or sync program, or restart the computer. Then start Scribe again."
            .to_string(),
        Trouble::NoAccess => "Scribe could not start: Windows did not let it open its data folder.\n\n\
             What to do: check that the folder below is not read-only and that no security program blocks Scribe, then start Scribe again."
            .to_string(),
        Trouble::Other => format!(
            "Scribe could not start.\n\n{}\n\n\
             What to do: restart the computer, then start Scribe again. If it still does not start, send the log below with a report at github.com/n8watkins/scribe/issues.",
            error.trim()
        ),
    };
    format!(
        "{what}\n\nNothing was deleted.\n\nYour data: {}\nThe log: {}",
        data_dir.display(),
        log_dir.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use scribe_core::db::Database;

    fn open_error(path: &Path) -> String {
        Database::open(path)
            .err()
            .expect("it does not open")
            .message
    }

    /// The words are matched on errors SQLite really gives.
    #[test]
    fn real_database_errors_are_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scribe.sqlite3");
        std::fs::write(&path, [0x41_u8; 8192]).unwrap();
        assert_eq!(Trouble::of(&open_error(&path)), Trouble::Damaged);

        // A folder where the file goes: Windows and Linux both refuse it.
        let folder = dir.path().join("folder.sqlite3");
        std::fs::create_dir(&folder).unwrap();
        assert_eq!(Trouble::of(&open_error(&folder)), Trouble::NoAccess);

        let path = dir.path().join("used.sqlite3");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE t (x); PRAGMA max_page_count = 2;")
            .unwrap();
        let full = conn
            .execute("INSERT INTO t VALUES (zeroblob(100000))", [])
            .unwrap_err();
        assert_eq!(Trouble::of(&full.to_string()), Trouble::DiskFull);
        conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        let other = Connection::open(&path).unwrap();
        other.busy_timeout(std::time::Duration::ZERO).unwrap();
        let locked = other.execute_batch("BEGIN IMMEDIATE").unwrap_err();
        assert_eq!(Trouble::of(&locked.to_string()), Trouble::InUse);

        assert_eq!(Trouble::of("The hotkeys: taken"), Trouble::Other);
    }

    /// Every message says what happened, what to do, that nothing was
    /// deleted, and where the data and the log are.
    #[test]
    fn every_message_says_what_to_do_and_where_the_data_is() {
        let dir = tempfile::tempdir().unwrap();
        let log = Path::new("the-log-folder");
        for error in [
            "The database: App database error. file is not a database",
            "Saving the settings: App database error. database or disk is full",
            "The database: App database error. database is locked",
            "The data folder: Permission denied (os error 13)",
            "The hotkeys: something else",
        ] {
            let text = message(error, dir.path(), log);
            assert!(text.starts_with("Scribe could not start"), "{text}");
            for part in [
                "What to do",
                "Nothing was deleted.",
                &dir.path().display().to_string(),
                "the-log-folder",
            ] {
                assert!(text.contains(part), "{part}: {text}");
            }
            assert!(!text.contains("before-native"), "{text}");
        }
        // The cause itself is shown only when Scribe has no words for it.
        assert!(message("The hotkeys: something else", dir.path(), log).contains("something else"));

        // A copy from before the switch is worth knowing about.
        let folder = dir.path().join(before_native::FOLDER);
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join(before_native::DATABASE), "copy").unwrap();
        let text = message("file is not a database", dir.path(), log);
        assert!(text.contains("before-native"), "{text}");
    }
}
