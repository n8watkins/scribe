//! Carry forward a pre-rebrand install's data after the LocalDictate->Scribe
//! rename, for every shell.
//!
//! The per-app data folder is named after the app identifier
//! (`%APPDATA%\<identifier>\`). Renaming the identifier from
//! `com.natkins.localdictate` to `com.natkins.scribe` therefore points the
//! app at a brand-new, empty folder and would strand the user's existing
//! SQLite DB, recorded clips, and downloaded Whisper models in the old one.
//! [`migrate_pre_rebrand_data`] copies that data across on first run, and
//! `data_hygiene::run_startup_maintenance` later repairs the paths that still
//! point at the old folder ([`pre_rebrand_data_dir`],
//! [`migration_complete`]).
//!
//! The old folder is looked for next to the data folder, so a shell whose
//! data folder is a test folder of its own (the native shell before the
//! switch) only ever looks inside that folder's parent.

use std::path::{Path, PathBuf};

/// Written into the data folder once a migration finished every step.
pub const MIGRATED_MARKER: &str = ".rebrand-migrated";
/// Written once the old database is in place, whatever else is left to do.
const DATABASE_COPIED: &str = ".rebrand-database-copied";
/// Written when the old database could not be copied: the one Scribe then
/// started with is an empty one of its own.
const DATABASE_NOT_COPIED: &str = ".rebrand-database-not-copied";
/// What that empty database is renamed to when the old one takes its place.
const REPLACED_DATABASE: &str = "scribe.sqlite3.replaced";
/// The old database's name, and the new one's.
const OLD_DATABASE: &str = "localdictate.sqlite3";
const NEW_DATABASE: &str = "scribe.sqlite3";

/// How a log line names a folder or file: the migration's and the clean-up's
/// folders here, and an update's setup (`updates::launch_pending_logged`,
/// `updates::start_safe_mode_install_logged`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogPaths {
    /// Their full paths, the lines unchanged (the Tauri shell).
    Full,
    /// Only what each folder is ("the old data folder", "the data folder"),
    /// or a setup's file name, so the log holds no path (the native shell).
    ByKind,
}

/// The pre-rename data folder (`com.natkins.localdictate`, or `.dev` for the
/// Dev flavor) next to `new_data_dir`, or `None` when `identifier` was never
/// renamed.
pub fn pre_rebrand_data_dir(identifier: &str, new_data_dir: &Path) -> Option<PathBuf> {
    let old_identifier = identifier.replace(".scribe", ".localdictate");
    if old_identifier == identifier {
        return None;
    }
    // The data dir lives directly under %APPDATA%; the old install used the
    // same parent with the old identifier as the folder name.
    Some(new_data_dir.parent()?.join(old_identifier))
}

/// Whether a migration into `new_data_dir` finished every step.
pub fn migration_complete(new_data_dir: &Path) -> bool {
    new_data_dir.join(MIGRATED_MARKER).exists()
}

/// Copies the database, clips and models of the pre-rebrand folder for
/// `identifier` into `new_data_dir`, once.
///
/// Best-effort by design: any failure is logged and swallowed so a migration
/// hiccup can never block app startup.
pub fn migrate_pre_rebrand_data(identifier: &str, new_data_dir: &Path) {
    migrate_pre_rebrand_data_logged(identifier, new_data_dir, LogPaths::Full);
}

/// The line that says a migration starts, naming the folders as `log_paths`
/// says.
fn migrating_line(log_paths: LogPaths, old_data_dir: &Path, new_data_dir: &Path) -> String {
    match log_paths {
        LogPaths::Full => format!(
            "Migrating pre-rebrand data from {} to {}",
            old_data_dir.display(),
            new_data_dir.display()
        ),
        LogPaths::ByKind => {
            "Migrating pre-rebrand data from the old data folder to the data folder".to_string()
        }
    }
}

/// [`migrate_pre_rebrand_data`], with its log lines naming the folders as
/// `log_paths` says.
pub fn migrate_pre_rebrand_data_logged(identifier: &str, new_data_dir: &Path, log_paths: LogPaths) {
    // Derive the old identifier from the current one. If they match, this build
    // wasn't renamed (or is the old flavor) and there's nothing to migrate.
    let Some(old_data_dir) = pre_rebrand_data_dir(identifier, new_data_dir) else {
        return;
    };
    if !old_data_dir.is_dir() {
        return;
    }

    // Idempotency is gated on a completion marker written ONLY after a full,
    // successful migration, not merely on the new DB existing. If migration is
    // interrupted after the DB lands but before clips/models copy, guarding on
    // the DB alone would skip those forever; the marker lets the next launch
    // resume the (skip-existing) clips/models copy instead.
    let marker = new_data_dir.join(MIGRATED_MARKER);
    if marker.exists() {
        return;
    }

    log::info!("{}", migrating_line(log_paths, &old_data_dir, new_data_dir));

    // Track whether every step succeeded; the marker is only written if so, so
    // an incomplete migration retries on the next launch, and the old folder is
    // never deleted (`data_hygiene::repair_rebrand_paths`).
    let mut complete = carry_database(&old_data_dir, new_data_dir);

    // Clips and models: resumable (skip-existing), so re-running after an
    // interrupted migration just fills in whatever is missing.
    for subdir in ["clips", "models"] {
        let src = old_data_dir.join(subdir);
        if src.is_dir() {
            if let Err(error) = copy_dir_skip_existing(&src, &new_data_dir.join(subdir)) {
                log::warn!(
                    "Could not copy {} directory during rebrand migration: {}",
                    subdir,
                    error
                );
                complete = false;
            }
        }
    }

    if complete {
        let _ = std::fs::write(&marker, b"migrated\n");
        log::info!("Pre-rebrand data migration complete");
    } else {
        log::warn!("Rebrand migration incomplete; it will retry on the next launch");
    }
}

/// Brings the old database across, once; whether the new folder has it. A
/// database already in the new folder counts only when it is known to be the
/// old one ([`DATABASE_COPIED`]) or shows it ([`holds_entries_of`]): after a
/// copy that failed, Scribe started with an empty one of its own, and taking
/// that for the old one would delete the history with the old folder.
fn carry_database(old_dir: &Path, new_dir: &Path) -> bool {
    let old_db = old_dir.join(OLD_DATABASE);
    let new_db = new_dir.join(NEW_DATABASE);
    let copied = new_dir.join(DATABASE_COPIED);
    let not_copied = new_dir.join(DATABASE_NOT_COPIED);
    if !old_db.is_file() || copied.exists() {
        return true;
    }
    if new_db.exists() {
        if holds_entries_of(&new_db, &old_db) {
            return true;
        }
        if !not_copied.exists() || entries(&new_db) != Some(0) {
            log::warn!(
                "The old database was not carried forward and Scribe has one of its own by now; the old data folder is kept"
            );
            return false;
        }
        log::info!("Trying again to carry the old database forward");
    }
    match copy_database(old_dir, new_dir) {
        Ok(()) => {
            let _ = std::fs::write(&copied, b"copied\n");
            let _ = std::fs::remove_file(&not_copied);
            true
        }
        Err(error) => {
            log::warn!(
                "Could not copy database during rebrand migration: {}",
                error
            );
            let _ = std::fs::write(&not_copied, b"the next start tries again\n");
            false
        }
    }
}

/// Copies the old database, with its write-ahead log, under names of their
/// own first, and only once both are whole puts them in place, the database
/// last: a crash or a failed copy never leaves a truncated scribe.sqlite3, nor
/// one without the log's newest entries. An empty database Scribe made for
/// itself meanwhile is renamed ([`REPLACED_DATABASE`]).
fn copy_database(old_dir: &Path, new_dir: &Path) -> std::io::Result<()> {
    let new_db = new_dir.join(NEW_DATABASE);
    let new_log = new_dir.join(format!("{NEW_DATABASE}-wal"));
    let staged_db = new_dir.join(format!("{NEW_DATABASE}.migrating"));
    let staged_log = new_dir.join(format!("{NEW_DATABASE}-wal.migrating"));
    let copied = (|| {
        std::fs::copy(old_dir.join(OLD_DATABASE), &staged_db)?;
        let old_log = old_dir.join(format!("{OLD_DATABASE}-wal"));
        let has_log = old_log.try_exists()?;
        if has_log {
            std::fs::copy(&old_log, &staged_log)?;
        }
        if new_db.exists() {
            std::fs::rename(&new_db, new_dir.join(REPLACED_DATABASE))?;
        }
        // The log's index is rebuilt by SQLite; one of another database, or
        // that one's log, must not be there.
        for left in [new_log.clone(), new_dir.join(format!("{NEW_DATABASE}-shm"))] {
            match std::fs::remove_file(left) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        if has_log {
            std::fs::rename(&staged_log, &new_log)?;
        }
        std::fs::rename(&staged_db, &new_db)
    })();
    if copied.is_err() {
        let _ = std::fs::remove_file(&staged_db);
        let _ = std::fs::remove_file(&staged_log);
    }
    copied
}

fn read_only(path: &Path) -> rusqlite::Result<rusqlite::Connection> {
    use rusqlite::OpenFlags;
    rusqlite::Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
}

/// How many entries the database at `path` holds; `None` when it cannot be
/// read.
fn entries(path: &Path) -> Option<i64> {
    let conn = read_only(path).ok()?;
    conn.query_row("SELECT COUNT(*) FROM transcripts", [], |row| row.get(0))
        .ok()
}

/// Whether the new database shows it came from the old one: it has one of its
/// entries, or the old one has none to lose. A database that cannot be read
/// shows nothing.
fn holds_entries_of(new_db: &Path, old_db: &Path) -> bool {
    let shown = || -> rusqlite::Result<bool> {
        let (new, old) = (read_only(new_db)?, read_only(old_db)?);
        let mut known = new.prepare("SELECT 1 FROM transcripts WHERE id = ?1")?;
        let mut ids = old.prepare("SELECT id FROM transcripts ORDER BY created_at DESC")?;
        let mut any = false;
        for id in ids.query_map([], |row| row.get::<_, String>(0))? {
            any = true;
            if known.exists([id?])? {
                return Ok(true);
            }
        }
        Ok(!any)
    };
    shown().unwrap_or(false)
}

/// Recursively copy `from` into `to`, creating `to` (and subdirectories) as
/// needed and skipping any destination file that already exists. std-only.
fn copy_dir_skip_existing(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let src = entry.path();
        let dst = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_skip_existing(&src, &dst)?;
        } else if !dst.exists() {
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const STABLE: &str = "com.natkins.scribe";
    const DEV: &str = "com.natkins.scribe.dev";

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn the_old_folder_sits_beside_the_new_one_under_the_old_name() {
        let parent = Path::new("/appdata");
        assert_eq!(
            pre_rebrand_data_dir(STABLE, &parent.join(STABLE)),
            Some(parent.join("com.natkins.localdictate"))
        );
        assert_eq!(
            pre_rebrand_data_dir(DEV, &parent.join(DEV)),
            Some(parent.join("com.natkins.localdictate.dev"))
        );
        // An identifier that was never renamed has no old folder.
        assert_eq!(
            pre_rebrand_data_dir("com.example.other", &parent.join("x")),
            None
        );
        // Nor does a data folder with no parent.
        assert_eq!(pre_rebrand_data_dir(STABLE, Path::new("")), None);
    }

    #[test]
    fn the_database_clips_and_models_are_copied_once() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("com.natkins.localdictate");
        let new = dir.path().join(STABLE);
        std::fs::create_dir_all(&new).unwrap();
        write(&old.join("localdictate.sqlite3"), "db");
        write(&old.join("localdictate.sqlite3-wal"), "wal");
        write(&old.join("clips/a.wav"), "clip");
        write(&old.join("models/m/ggml.bin"), "model");

        assert!(!migration_complete(&new));
        migrate_pre_rebrand_data(STABLE, &new);
        assert_eq!(read(&new.join("scribe.sqlite3")), "db");
        assert_eq!(read(&new.join("scribe.sqlite3-wal")), "wal");
        assert!(!new.join("scribe.sqlite3-shm").exists());
        assert!(!new.join("scribe.sqlite3.migrating").exists());
        assert_eq!(read(&new.join("clips/a.wav")), "clip");
        assert_eq!(read(&new.join("models/m/ggml.bin")), "model");
        assert!(migration_complete(&new));
        // The old folder is only read.
        assert_eq!(read(&old.join("localdictate.sqlite3")), "db");

        // Once: a later run with new data in the old folder copies nothing.
        write(&old.join("clips/b.wav"), "later");
        migrate_pre_rebrand_data(STABLE, &new);
        assert!(!new.join("clips/b.wav").exists());
    }

    #[test]
    fn what_the_new_folder_already_has_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("com.natkins.localdictate.dev");
        let new = dir.path().join(DEV);
        write(&old.join("clips/a.wav"), "old clip");
        write(&new.join("clips/a.wav"), "new clip");
        database(&old.join(OLD_DATABASE), &["carried"]);
        // Carried by an earlier version, which left no word of it.
        std::fs::copy(old.join(OLD_DATABASE), new.join(NEW_DATABASE)).unwrap();
        database(&new.join(NEW_DATABASE), &["dictated since"]);

        migrate_pre_rebrand_data(DEV, &new);
        assert_eq!(
            texts(&new.join(NEW_DATABASE)),
            ["carried", "dictated since"]
        );
        assert_eq!(read(&new.join("clips/a.wav")), "new clip");
        assert!(migration_complete(&new));
    }

    /// Saves dictations saying `texts` in the database at `path`.
    fn database(path: &Path, texts: &[&str]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let db = crate::db::Database::open(path).unwrap();
        for text in texts {
            let entry =
                crate::transcript::Transcript::new_last_buffer(*text, None, None, None).unwrap();
            db.save_note_transcript(&entry).unwrap();
        }
    }

    fn texts(path: &Path) -> Vec<String> {
        let db = crate::db::Database::open(path).unwrap();
        let mut texts: Vec<_> = db
            .list_recent_transcripts(100)
            .unwrap()
            .into_iter()
            .map(|entry| entry.text)
            .collect();
        texts.sort();
        texts
    }

    /// The first copy of the database fails and Scribe starts with an empty
    /// one: the old folder stays, and the next start brings the history
    /// across.
    #[test]
    fn a_database_that_could_not_be_copied_is_carried_at_the_next_start() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("com.natkins.localdictate");
        let new = dir.path().join(STABLE);
        database(&old.join(OLD_DATABASE), &["only in the old folder"]);
        // The staged copy's name is taken by a folder: the copy fails.
        let staging = new.join("scribe.sqlite3.migrating");
        std::fs::create_dir_all(staging.join("x")).unwrap();

        migrate_pre_rebrand_data(STABLE, &new);
        assert!(!migration_complete(&new));
        database(&new.join(NEW_DATABASE), &[]);
        migrate_pre_rebrand_data(STABLE, &new);
        assert!(!migration_complete(&new), "still failing, still not done");

        std::fs::remove_dir_all(&staging).unwrap();
        migrate_pre_rebrand_data(STABLE, &new);
        assert!(migration_complete(&new));
        assert_eq!(texts(&new.join(NEW_DATABASE)), ["only in the old folder"]);
        assert!(new.join(REPLACED_DATABASE).exists());
        assert!(old.join(OLD_DATABASE).exists(), "only read here");
    }

    /// Dictated into since: Scribe's own database is never replaced, and the
    /// old folder is never taken for copied.
    #[test]
    fn a_database_dictated_into_since_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("com.natkins.localdictate");
        let new = dir.path().join(STABLE);
        database(&old.join(OLD_DATABASE), &["only in the old folder"]);
        database(&new.join(NEW_DATABASE), &["dictated since"]);
        for not_copied in [false, true] {
            if not_copied {
                write(&new.join(DATABASE_NOT_COPIED), "");
            }
            migrate_pre_rebrand_data(STABLE, &new);
            assert!(!migration_complete(&new));
            assert_eq!(texts(&new.join(NEW_DATABASE)), ["dictated since"]);
        }
    }

    /// The write-ahead log holds the newest entries: a copy without it is not
    /// a copy.
    #[test]
    fn a_log_that_cannot_be_copied_fails_the_copy() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("com.natkins.localdictate");
        let new = dir.path().join(STABLE);
        std::fs::create_dir_all(&new).unwrap();
        write(&old.join(OLD_DATABASE), "db");
        std::fs::create_dir(old.join("localdictate.sqlite3-wal")).unwrap();
        migrate_pre_rebrand_data(STABLE, &new);
        assert!(!migration_complete(&new));
        assert!(!new.join(NEW_DATABASE).exists());
    }

    #[test]
    fn an_interrupted_migration_resumes_and_marks_only_when_complete() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("com.natkins.localdictate");
        let new = dir.path().join(STABLE);
        std::fs::create_dir_all(&new).unwrap();
        write(&old.join("clips/a.wav"), "clip");
        // A file where the models folder must go: that step fails.
        write(&new.join("models"), "in the way");
        write(&old.join("models/m.bin"), "model");

        migrate_pre_rebrand_data(STABLE, &new);
        assert_eq!(read(&new.join("clips/a.wav")), "clip");
        assert!(!migration_complete(&new), "a failed step leaves no marker");

        std::fs::remove_file(new.join("models")).unwrap();
        migrate_pre_rebrand_data(STABLE, &new);
        assert_eq!(read(&new.join("models/m.bin")), "model");
        assert!(migration_complete(&new));
    }

    #[test]
    fn the_start_line_names_folders_by_kind_or_keeps_the_full_paths() {
        let old = Path::new("/home/someone/appdata/com.natkins.localdictate");
        let new = Path::new("/home/someone/appdata/com.natkins.scribe");
        let by_kind = migrating_line(LogPaths::ByKind, old, new);
        assert_eq!(
            by_kind,
            "Migrating pre-rebrand data from the old data folder to the data folder"
        );
        assert!(!by_kind.contains("someone"));
        // The Tauri shell's line is unchanged.
        assert_eq!(
            migrating_line(LogPaths::Full, old, new),
            format!(
                "Migrating pre-rebrand data from {} to {}",
                old.display(),
                new.display()
            )
        );
    }

    #[test]
    fn nothing_happens_without_an_old_folder() {
        let dir = tempfile::tempdir().unwrap();
        let new = dir.path().join(STABLE);
        std::fs::create_dir_all(&new).unwrap();
        migrate_pre_rebrand_data(STABLE, &new);
        assert!(!migration_complete(&new));
        assert_eq!(std::fs::read_dir(&new).unwrap().count(), 0);
    }
}
