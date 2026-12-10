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

    let new_db = new_data_dir.join("scribe.sqlite3");
    // Track whether every step succeeded; the marker is only written if so, so
    // an incomplete migration retries on the next launch.
    let mut complete = true;

    // Copy the DB only when the destination has none yet. Stage to a temp file
    // and atomically rename into place, so a crash or failed copy can never
    // leave a truncated scribe.sqlite3 that the app would then try to open.
    if !new_db.exists() {
        let old_db = old_data_dir.join("localdictate.sqlite3");
        if old_db.is_file() {
            let staging = new_data_dir.join("scribe.sqlite3.migrating");
            let _ = std::fs::remove_file(&staging);
            match std::fs::copy(&old_db, &staging) {
                Ok(_) => {
                    // Sidecars first (SQLite recovers if they're stale), then
                    // the main DB is renamed in last as the atomic commit point.
                    for (old_name, new_name) in [
                        ("localdictate.sqlite3-wal", "scribe.sqlite3-wal"),
                        ("localdictate.sqlite3-shm", "scribe.sqlite3-shm"),
                    ] {
                        let src = old_data_dir.join(old_name);
                        if src.exists() {
                            let _ = std::fs::copy(&src, new_data_dir.join(new_name));
                        }
                    }
                    if let Err(error) = std::fs::rename(&staging, &new_db) {
                        log::warn!("Could not finalize migrated database: {}", error);
                        let _ = std::fs::remove_file(&staging);
                        complete = false;
                    }
                }
                Err(error) => {
                    log::warn!(
                        "Could not copy database during rebrand migration: {}",
                        error
                    );
                    let _ = std::fs::remove_file(&staging);
                    complete = false;
                }
            }
        }
    }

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
        write(&old.join("localdictate.sqlite3"), "old db");
        write(&old.join("clips/a.wav"), "old clip");
        write(&new.join("scribe.sqlite3"), "new db");
        write(&new.join("clips/a.wav"), "new clip");

        migrate_pre_rebrand_data(DEV, &new);
        assert_eq!(read(&new.join("scribe.sqlite3")), "new db");
        assert_eq!(read(&new.join("clips/a.wav")), "new clip");
        assert!(migration_complete(&new));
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
