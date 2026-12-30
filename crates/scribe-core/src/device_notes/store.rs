//! The database part of sharing notes between devices (`docs/NOTE-SYNC.md`,
//! sections 3 to 5): what came from the other devices, and what this one
//! sent.
//!
//! - `device_notes` holds the notes of other devices, apart from
//!   `transcripts`, so code that doesn't know them can't upload, count or
//!   delete them. A row whose `state` is `removed` or `hidden` has no words
//!   left; it only keeps the note from coming back.
//! - `sent_notes` has a row for every own note that is in a folder of the
//!   repository, and for every own note the user deleted. Its file and time
//!   are fixed there.
//! - `note_files` has the files that are known to hold what they should, by
//!   `sha`. One that is not in it is read again, and one of this device's own
//!   is sent again.
//!
//! Nothing here changes a row of `transcripts`.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Local, NaiveDate, Offset, TimeZone, Utc};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    db::{optional_date, window_start, Database},
    error::CommandError,
    note_file::{
        day_path, device_name, new_folder, parse_path, path_of, readme_path, render, valid_folder,
        DayNotes, DeviceKind, NoteEntry, NotePath, Unfit, MAX_FILE_BYTES, MAX_NAME_CHARACTERS,
    },
    transcript::{metadata_for_text, Transcript},
};

/// The most other devices whose notes are brought in.
pub const MAX_DEVICES: u32 = 50;
/// The most of their notes this PC shows. Rows without words don't count:
/// leaving one out could bring a deleted note back.
pub const MAX_DEVICE_NOTES: u32 = 100_000;

/// This device's folder and name, as JSON. Not one of the app's settings, so
/// saving those never changes it.
const DEVICE_KEY: &str = "note_device";
/// GitHub's number of the repository `note_files` is about.
const REPOSITORY_KEY: &str = "note_repository";
/// The last commit whose files were all read.
const COMMIT_KEY: &str = "note_commit";
/// "Keep notes for" as it was in the last round.
const WINDOW_KEY: &str = "note_window";
/// A device's name until its `README.md` was read, as in the view.
const UNNAMED: &str = "Another device";
const FIRST_NAME: &str = "PC";
/// What a row that is no longer shown loses.
const NO_WORDS: &str = "text = '', analysis = NULL, saved_by = NULL, origin = NULL, \
     started_at = NULL, stopped_at = NULL, word_count = 0, character_count = 0";

type Sql<T> = rusqlite::Result<T>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteDevice {
    pub folder: String,
    pub name: String,
}

/// A file as it is in the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileHere {
    pub path: String,
    pub sha: String,
}

/// What a file changed here.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BroughtIn {
    /// Notes that are now shown and were not.
    pub new: u32,
    /// Notes with new words.
    pub changed: u32,
    /// Notes that were shown and are gone.
    pub removed: u32,
    /// Notes left out because "Keep notes for" would delete them at once.
    pub too_old: u32,
    /// Notes left out by [`MAX_DEVICES`] or [`MAX_DEVICE_NOTES`].
    pub no_room: u32,
    /// The file showed that another PC writes in this device's folder: this
    /// data folder is a copy of another, or was restored. From here on this
    /// device writes in this new one.
    pub moved_to: Option<NoteDevice>,
}

/// One of this device's files that has to be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayToSend {
    pub path: String,
    pub day: NaiveDate,
    pub notes: Vec<NoteEntry>,
    pub removed: Vec<String>,
}

impl DayToSend {
    /// What to write in place of `there`, the file as it is on GitHub and as
    /// [`Database::bring_in`] last saw it: with the notes in it that an age
    /// limit or "Clear all notes" took off this PC. That can be too large
    /// (`MAX_FILE_BYTES`) where this day alone is not.
    pub fn over(&self, there: &DayNotes) -> DayNotes {
        let ours: HashSet<&str> = self.notes.iter().map(|note| note.id.as_str()).collect();
        let mut notes = self.notes.clone();
        let kept = there.notes.iter();
        notes.extend(
            kept.filter(|note| !ours.contains(note.id.as_str()))
                .cloned(),
        );
        let mut removed = self.removed.clone();
        removed.extend(there.removed.iter().cloned());
        removed.sort_unstable();
        removed.dedup();
        notes.retain(|note| removed.binary_search(&note.id).is_err());
        DayNotes {
            notes,
            removed,
            unread: 0,
        }
    }
}

/// Why a note, or its newest words, can't be sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotSent {
    Unfit(Unfit),
    /// Its `rev` can't go up any more.
    LastRev,
    /// Its day's file would be over `MAX_FILE_BYTES`.
    DayFull,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsentNote {
    pub id: String,
    pub why: NotSent,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotesToSend {
    /// The newest day first.
    pub days: Vec<DayToSend>,
    /// Named every time, until the user changes them.
    pub unsent: Vec<UnsentNote>,
}

/// A row of `sent_notes`.
struct Sent {
    /// None when the folder of another device holds the note.
    path: Option<String>,
    /// 0 for a deleted note that no folder is known to have.
    rev: u32,
    /// Of the words sent ([`hash_of`]). Empty when they have to be sent again
    /// with a higher `rev`, and for a deleted note.
    hash: String,
    removed: bool,
    created_at: Option<DateTime<Utc>>,
    offset: Option<i32>,
}

/// An own note as another device's folder has it.
struct Elsewhere {
    folder: String,
    rev: u32,
    removed: bool,
    offset: Option<i32>,
}

/// An own note as it is to be in its file.
struct Planned {
    entry: NoteEntry,
    hash: String,
    /// Not in `sent_notes` like this yet.
    changed: bool,
}

/// The device.
impl Database {
    /// This device's folder and name. None before it first shared notes.
    pub fn note_device(&self) -> Result<Option<NoteDevice>, CommandError> {
        device(&self.conn).map_err(CommandError::database)
    }

    /// The same, and gives it both when it has none. Best after the other
    /// devices' names were read, because it takes one that is free.
    pub fn ensure_note_device(&mut self) -> Result<NoteDevice, CommandError> {
        self.write(ensure_device)
    }

    /// Renames this device; its `README.md` then has to be sent again.
    pub fn rename_note_device(&mut self, name: &str) -> Result<NoteDevice, CommandError> {
        let Some(name) = device_name(name) else {
            return Err(CommandError::new(
                "invalid_device_name",
                format!("Give this PC a name of up to {MAX_NAME_CHARACTERS} characters."),
            ));
        };
        self.write(|conn| {
            let folder = ensure_device(conn)?.folder;
            forget_file(conn, &readme_path(&folder))?;
            let device = NoteDevice { folder, name };
            save_setting(conn, DEVICE_KEY, &device)?;
            Ok(device)
        })
    }
}

/// The repository's files.
impl Database {
    /// Begins a round with the connected repository, by GitHub's number for
    /// it. In another one than last time every file is still to be read, and
    /// this device's are still to be written. The other devices' are also
    /// read again once "Keep notes for" is longer than it was, for the notes
    /// that were too old then.
    pub fn begin_note_round(&mut self, repository: u64) -> Result<(), CommandError> {
        let window = self.get_settings()?.notes_retention_days;
        self.write(|conn| {
            let before: Option<Option<u16>> = setting(conn, WINDOW_KEY)?;
            let another = setting(conn, REPOSITORY_KEY)? != Some(repository);
            let longer = matches!(before, Some(Some(days)) if window.is_none_or(|now| now > days));
            if another {
                conn.execute("DELETE FROM note_files", [])?;
                save_setting(conn, REPOSITORY_KEY, &repository)?;
            } else if longer {
                let own = device(conn)?.map(|own| own.folder).unwrap_or_default();
                conn.execute(
                    "DELETE FROM note_files WHERE path NOT LIKE 'notes/' || ?1 || '/%'",
                    [own],
                )?;
            }
            if another || longer {
                conn.execute("DELETE FROM settings WHERE key = ?1", [COMMIT_KEY])?;
            }
            if before != Some(window) {
                save_setting(conn, WINDOW_KEY, &window)?;
            }
            Ok(())
        })
    }

    /// The last commit whose files were all read.
    pub fn seen_note_commit(&self) -> Result<Option<String>, CommandError> {
        setting(&self.conn, COMMIT_KEY).map_err(CommandError::database)
    }

    pub fn note_commit_was_seen(&self, commit: &str) -> Result<(), CommandError> {
        save_setting(&self.conn, COMMIT_KEY, &commit).map_err(CommandError::database)
    }

    /// The files that need no look, by path, with their `sha`.
    pub fn note_files(&self) -> Result<HashMap<String, String>, CommandError> {
        files(&self.conn).map_err(CommandError::database)
    }

    /// Keeps a file's `sha` though nothing was brought in from it: one that
    /// can't be read, or this device's `README.md` once it is sent. Not for a
    /// file of a newer format, which an update of Scribe could read.
    pub fn keep_note_file(&self, file: &FileHere) -> Result<(), CommandError> {
        keep_file(&self.conn, file).map_err(CommandError::database)
    }

    /// Forgets the files that are not in the repository's whole listing. The
    /// notes stay, and this device's own files are written again.
    pub fn forget_other_note_files(
        &mut self,
        listed: &HashSet<String>,
    ) -> Result<(), CommandError> {
        self.write(|conn| {
            for path in files(conn)?.keys().filter(|path| !listed.contains(*path)) {
                forget_file(conn, path)?;
            }
            Ok(())
        })
    }
}

/// Bringing in.
impl Database {
    /// The name in a device's `README.md`.
    pub fn bring_in_device_name(
        &mut self,
        file: &FileHere,
        name: &str,
    ) -> Result<(), CommandError> {
        let (Some(NotePath::Readme { folder }), Some(name)) =
            (parse_path(&file.path), device_name(name))
        else {
            return Err(not_a_note_file());
        };
        self.write(|conn| {
            if let Some(own) = device(conn)?.filter(|own| own.folder == folder) {
                // Changed there, by hand or by a copy: it is sent again.
                return if own.name == name {
                    keep_file(conn, file)
                } else {
                    forget_file(conn, &file.path)
                };
            }
            if has_place(conn, &folder)? {
                conn.execute(
                    "UPDATE note_devices SET name = ?2 WHERE folder = ?1",
                    [&folder, &name],
                )?;
            }
            keep_file(conn, file)
        })
    }

    /// Takes in one day's file as it was read, all of it or nothing, and
    /// keeps its `sha`. Doing it twice changes nothing.
    ///
    /// This device's own files go through here too: one that is not as it was
    /// sent is sent again by [`Self::notes_to_send`], and one that shows that
    /// another PC writes there gives this device a new folder
    /// ([`BroughtIn::moved_to`]).
    pub fn bring_in(
        &mut self,
        file: &FileHere,
        notes: &DayNotes,
    ) -> Result<BroughtIn, CommandError> {
        self.bring_in_up_to(file, notes, MAX_DEVICE_NOTES)
    }

    fn bring_in_up_to(
        &self,
        file: &FileHere,
        notes: &DayNotes,
        most: u32,
    ) -> Result<BroughtIn, CommandError> {
        let Some(NotePath::Day { folder, .. }) = parse_path(&file.path) else {
            return Err(not_a_note_file());
        };
        let window = self.get_settings()?.notes_retention_days;
        let oldest = window.map(|days| window_start(days).to_rfc3339());
        self.write(|conn| {
            let mut brought = BroughtIn::default();
            if let Some(own) = device(conn)?.filter(|own| own.folder == folder) {
                if !another_writes_here(conn, notes)? {
                    if is_as_sent(conn, &file.path, notes)? {
                        keep_file(conn, file)?;
                    } else {
                        forget_file(conn, &file.path)?;
                    }
                    return Ok(brought);
                }
                brought.moved_to = Some(move_out(conn, own)?);
            }
            remove_all(conn, &folder, &notes.removed, &mut brought)?;
            let place = has_place(conn, &folder)?;
            let mut room = most.saturating_sub(conn.query_row(
                "SELECT COUNT(*) FROM device_notes WHERE state = 'shown'",
                [],
                |row| row.get(0),
            )?);
            for note in &notes.notes {
                let added = take_in(
                    conn,
                    &folder,
                    note,
                    oldest.as_deref(),
                    place && room > 0,
                    &mut brought,
                )?;
                room -= u32::from(added);
            }
            keep_file(conn, file)?;
            Ok(brought)
        })
    }

    /// "Remove from this PC": drops an imported note's words here. It stays
    /// on the other devices, and doesn't come back.
    pub fn hide_device_note(&self, id: &str) -> Result<(), CommandError> {
        hide_device_notes(&self.conn, Hide::One(id)).map_err(CommandError::database)
    }
}

/// Sending.
impl Database {
    /// This device's files that have to be written when it is `now`. Each
    /// note's new `rev` is saved first, and its file's `sha` forgotten, so
    /// after a crash the file is looked at and sent again.
    ///
    /// To be called once the other devices' files are brought in: a note that
    /// another folder holds is not written here until it is edited here.
    pub fn notes_to_send(&mut self, now: DateTime<Utc>) -> Result<NotesToSend, CommandError> {
        self.notes_to_send_in(now, &Local)
    }

    fn notes_to_send_in<Z: TimeZone>(
        &self,
        now: DateTime<Utc>,
        zone: &Z,
    ) -> Result<NotesToSend, CommandError> {
        let transaction = begin(&self.conn)?;
        // It leaves out the ones still held for an assistant's 10 minutes.
        let notes = self.notes_for_backup(now)?;
        let to_send = plan(&transaction, notes, zone).map_err(CommandError::database)?;
        transaction.commit().map_err(CommandError::database)?;
        Ok(to_send)
    }

    /// `day` is in the repository now, and its file has this `sha`.
    pub fn note_day_was_sent(&mut self, day: &DayToSend, sha: &str) -> Result<(), CommandError> {
        self.write(|conn| {
            let mut removed = conn
                .prepare("SELECT id FROM sent_notes WHERE path = ?1 AND removed = 1 AND rev > 0")?;
            let removed = removed.query_map([&day.path], |row| row.get::<_, String>(0))?;
            for id in removed {
                // Deleted while the file was on its way: it must go again.
                if !day.removed.contains(&id?) {
                    return Ok(());
                }
            }
            keep_file(
                conn,
                &FileHere {
                    path: day.path.clone(),
                    sha: sha.to_string(),
                },
            )
        })
    }

    fn write<T>(&self, work: impl FnOnce(&Connection) -> Sql<T>) -> Result<T, CommandError> {
        let transaction = begin(&self.conn)?;
        let done = work(&transaction).map_err(CommandError::database)?;
        transaction.commit().map_err(CommandError::database)?;
        Ok(done)
    }
}

/// Takes the write lock at once: a transaction that reads first can't wait
/// for another Scribe that is writing.
fn begin(conn: &Connection) -> Result<Transaction<'_>, CommandError> {
    Transaction::new_unchecked(conn, TransactionBehavior::Immediate).map_err(CommandError::database)
}

fn not_a_note_file() -> CommandError {
    CommandError::new(
        "not_a_note_file",
        "This is not a file of notes from a device.",
    )
}

// ---------------------------------------------------------------------------
// For `db.rs`: what the user does with notes here
// ---------------------------------------------------------------------------

/// The user deleted the own note `note`, so its other copies go too, and it
/// never comes back. In the transaction that deletes it, also while nothing
/// is shared: the other devices are told once something is.
pub(crate) fn mark_note_deleted(conn: &Connection, note: &Transcript) -> Sql<()> {
    mark_deleted_in(conn, note, &Local)
}

fn mark_deleted_in<Z: TimeZone>(conn: &Connection, note: &Transcript, zone: &Z) -> Sql<()> {
    // The `rev` says whether a `removed` line is needed: 0 when no folder is
    // known to have the note, until `take_in` finds it in one.
    conn.execute(
        "INSERT INTO sent_notes (id, path, rev, hash, removed, created_at, utc_offset_minutes)
         VALUES (?1, NULL,
                 COALESCE((SELECT MAX(rev, 1) FROM device_notes
                           WHERE id = ?1 AND state <> 'removed'), 0),
                 '', 1, ?2, ?3)
         ON CONFLICT (id) DO UPDATE SET removed = 1, hash = '', rev = MAX(rev, excluded.rev)",
        params![
            note.id,
            note.created_at.to_rfc3339(),
            offset_of(note).unwrap_or_else(|| offset_in(zone, note.created_at)),
        ],
    )?;
    conn.execute(
        "DELETE FROM note_files WHERE path = (SELECT path FROM sent_notes WHERE id = ?1)",
        [&note.id],
    )?;
    conn.execute(
        &format!("UPDATE device_notes SET state = 'removed', {NO_WORDS} WHERE id = ?1"),
        [&note.id],
    )?;
    Ok(())
}

/// Whether the entry `id`, which is to be a note, can have that id. It can't
/// when it was one before and another device was told that it is gone, which
/// holds for good. A mark that no device was told of goes.
pub(crate) fn can_be_a_note_again(conn: &Connection, id: &str) -> Sql<bool> {
    let told = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sent_notes WHERE id = ?1 AND removed = 1 AND rev > 0)
             OR EXISTS (SELECT 1 FROM device_notes WHERE id = ?1 AND state = 'removed')",
        [id],
        |row| row.get(0),
    )?;
    if told {
        return Ok(false);
    }
    conn.execute("DELETE FROM sent_notes WHERE id = ?1 AND removed = 1", [id])?;
    Ok(true)
}

/// Which imported notes leave this PC, here only.
pub(crate) enum Hide<'a> {
    One(&'a str),
    /// All but those made after the first time and up to the second.
    AllButBetween(&'a str, &'a str),
    Before(&'a str),
}

pub(crate) fn hide_device_notes(conn: &Connection, which: Hide) -> Sql<()> {
    let hide = |which: &str, values: &[&str]| {
        conn.execute(
            &format!(
                "UPDATE device_notes SET state = 'hidden', {NO_WORDS}
                 WHERE state = 'shown' AND {which}"
            ),
            rusqlite::params_from_iter(values),
        )
    };
    match which {
        Hide::One(id) => hide("id = ?1", &[id]),
        Hide::AllButBetween(after, to) => {
            hide("NOT (created_at > ?1 AND created_at <= ?2)", &[after, to])
        }
        Hide::Before(time) => hide("created_at < ?1", &[time]),
    }?;
    Ok(())
}

// ---------------------------------------------------------------------------
// The device
// ---------------------------------------------------------------------------

fn setting<T: DeserializeOwned>(conn: &Connection, key: &str) -> Sql<Option<T>> {
    let value: Option<String> = conn
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()?;
    // One that can't be read counts as none: everything is looked at again.
    Ok(value.and_then(|value| serde_json::from_str(&value).ok()))
}

fn save_setting(conn: &Connection, key: &str, value: &impl Serialize) -> Sql<()> {
    let value = serde_json::to_string(value).expect("strings and numbers always serialize");
    conn.execute(
        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (key) DO UPDATE SET
             value = excluded.value, updated_at = excluded.updated_at",
        params![key, value, Utc::now().to_rfc3339()],
    )?;
    Ok(())
}

fn device(conn: &Connection) -> Sql<Option<NoteDevice>> {
    let device: Option<NoteDevice> = setting(conn, DEVICE_KEY)?;
    Ok(device.filter(|device| valid_folder(&device.folder)))
}

fn ensure_device(conn: &Connection) -> Sql<NoteDevice> {
    match device(conn)? {
        Some(device) => Ok(device),
        None => new_device(conn, FIRST_NAME),
    }
}

/// Gives this device a new folder, and `name` or one like it that is free.
/// Its notes are in no file of that folder yet.
fn new_device(conn: &Connection, name: &str) -> Sql<NoteDevice> {
    let mut random = [0; 5];
    // The first bytes of a version 4 UUID are all random.
    random.copy_from_slice(&Uuid::new_v4().as_bytes()[..5]);
    let device = NoteDevice {
        folder: new_folder(DeviceKind::Pc, random),
        name: free_name(conn, name)?,
    };
    save_setting(conn, DEVICE_KEY, &device)?;
    conn.execute("UPDATE sent_notes SET path = NULL", [])?;
    Ok(device)
}

/// Leaves this device's folder to the other PC that writes in it. From here
/// on that is another device's, so its files are all read again.
fn move_out(conn: &Connection, own: NoteDevice) -> Sql<NoteDevice> {
    conn.execute(
        "INSERT INTO note_devices (folder, name) VALUES (?1, ?2)
         ON CONFLICT (folder) DO UPDATE SET name = excluded.name",
        [&own.folder, &own.name],
    )?;
    for path in files(conn)?.keys() {
        if folder_of(path).as_deref() == Some(&own.folder) {
            forget_file(conn, path)?;
        }
    }
    new_device(conn, &own.name)
}

/// `name`, or with the first number from 2 that makes it free: "PC 2".
fn free_name(conn: &Connection, name: &str) -> Sql<String> {
    let mut taken = conn.prepare("SELECT name FROM note_devices")?;
    let taken = taken.query_map([], |row| row.get::<_, String>(0))?;
    let taken: HashSet<String> = taken
        .map(|name| Ok(name?.to_lowercase()))
        .collect::<Sql<_>>()?;
    let is_free = |name: &str| !taken.contains(&name.to_lowercase());
    if is_free(name) {
        return Ok(name.to_string());
    }
    let base = match name.rsplit_once(' ') {
        Some((base, number)) if number.bytes().all(|byte| byte.is_ascii_digit()) => base,
        _ => name,
    };
    let numbered = (2_u32..)
        .map(|number| {
            let number = format!(" {number}");
            let most = MAX_NAME_CHARACTERS - number.len();
            let base: String = base.chars().take(most).collect();
            base.trim_end().to_string() + &number
        })
        .find(|name| is_free(name));
    Ok(numbered.expect("there are more numbers than devices"))
}

/// Whether the device of `folder` is known or can be: it then is.
fn has_place(conn: &Connection, folder: &str) -> Sql<bool> {
    conn.execute(
        "INSERT INTO note_devices (folder, name)
         SELECT ?1, ?2 WHERE (SELECT COUNT(*) FROM note_devices) < ?3
         ON CONFLICT (folder) DO NOTHING",
        params![folder, UNNAMED, MAX_DEVICES],
    )?;
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM note_devices WHERE folder = ?1)",
        [folder],
        |row| row.get(0),
    )
}

// ---------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------

fn files(conn: &Connection) -> Sql<HashMap<String, String>> {
    let mut files = conn.prepare("SELECT path, sha FROM note_files")?;
    let files = files.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    files.collect()
}

fn keep_file(conn: &Connection, file: &FileHere) -> Sql<()> {
    conn.execute(
        "INSERT INTO note_files (path, sha) VALUES (?1, ?2)
         ON CONFLICT (path) DO UPDATE SET sha = excluded.sha",
        [&file.path, &file.sha],
    )?;
    Ok(())
}

fn forget_file(conn: &Connection, path: &str) -> Sql<()> {
    conn.execute("DELETE FROM note_files WHERE path = ?1", [path])?;
    Ok(())
}

fn folder_of(path: &str) -> Option<String> {
    match parse_path(path)? {
        NotePath::Readme { folder } | NotePath::Day { folder, .. } => Some(folder),
    }
}

// ---------------------------------------------------------------------------
// Bringing in
// ---------------------------------------------------------------------------

/// Whether a file in this device's own folder holds what this device never
/// wrote.
fn another_writes_here(conn: &Connection, notes: &DayNotes) -> Sql<bool> {
    for note in &notes.notes {
        let sent = sent_note(conn, &note.id)?.filter(|sent| sent.path.is_some());
        if sent.is_none_or(|sent| note.rev > sent.rev) {
            return Ok(true);
        }
    }
    for id in &notes.removed {
        if sent_note(conn, id)?.is_none_or(|sent| !sent.removed) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether one of this device's own files holds what was sent. If not, for a
/// crash or a change by hand, it is to be sent again.
fn is_as_sent(conn: &Connection, path: &str, notes: &DayNotes) -> Sql<bool> {
    let there: HashMap<&str, &NoteEntry> = notes
        .notes
        .iter()
        .map(|note| (note.id.as_str(), note))
        .collect();
    let removed: HashSet<&str> = notes.removed.iter().map(String::as_str).collect();
    // Not those that an age limit or "Clear all notes" took off this PC, and
    // not one that was removed elsewhere: neither can be written from here.
    let mut sent = conn.prepare_cached(
        "SELECT id, rev, hash, removed FROM sent_notes AS s
         WHERE path = ?1 AND CASE WHEN removed = 1 THEN rev > 0 ELSE
             EXISTS (SELECT 1 FROM transcripts AS t WHERE t.id = s.id AND t.is_note = 1)
             AND NOT EXISTS (SELECT 1 FROM device_notes AS n
                             WHERE n.id = s.id AND n.state = 'removed') END",
    )?;
    let sent = sent.query_map([path], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, u32>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, bool>(3)?,
        ))
    })?;
    let sent: Vec<_> = sent.collect::<Sql<_>>()?;
    let mut as_sent = true;
    for (id, rev, hash, is_removed) in sent {
        let id = id.as_str();
        if is_removed {
            as_sent &= removed.contains(id);
            continue;
        }
        match there.get(id) {
            Some(note) if note.rev == rev && hash_of(note) == hash => {}
            Some(note) if note.rev == rev && rev < u32::MAX => {
                // A device that first saw these words keeps them until a
                // higher `rev` comes, so ours need one.
                conn.execute("UPDATE sent_notes SET hash = '' WHERE id = ?1", [id])?;
                as_sent = false;
            }
            _ => as_sent = false,
        }
    }
    Ok(as_sent)
}

/// `removed` lines: they win over every note with the same id, for good.
fn remove_all(conn: &Connection, folder: &str, ids: &[String], brought: &mut BroughtIn) -> Sql<()> {
    let mut remove = conn.prepare_cached(&format!(
        "UPDATE device_notes SET state = 'removed', {NO_WORDS} WHERE id = ?1"
    ))?;
    // Also of a note never seen here, which another file may still hold.
    let mut remember = conn.prepare_cached(
        "INSERT INTO device_notes
             (id, folder, rev, state, text, created_at, word_count, character_count)
         VALUES (?1, ?2, 0, 'removed', '', '', 0, 0)
         ON CONFLICT (id) DO NOTHING",
    )?;
    for id in ids {
        brought.removed += u32::from(is_shown(conn, id)?);
        remove.execute([id])?;
        remember.execute([id, folder])?;
    }
    Ok(())
}

/// Whether the imported note `id` is in the view.
fn is_shown(conn: &Connection, id: &str) -> Sql<bool> {
    conn.prepare_cached(
        "SELECT EXISTS (SELECT 1 FROM device_notes WHERE id = ?1 AND state = 'shown')
             AND NOT EXISTS (SELECT 1 FROM transcripts WHERE id = ?1)",
    )?
    .query_row([id], |row| row.get(0))
}

/// One note of another device. Says whether it takes up room now.
fn take_in(
    conn: &Connection,
    folder: &str,
    note: &NoteEntry,
    oldest: Option<&str>,
    room: bool,
    brought: &mut BroughtIn,
) -> Sql<bool> {
    let sent = sent_note(conn, &note.id)?;
    if let Some(sent) = sent.as_ref().filter(|sent| sent.removed) {
        if sent.rev == 0 {
            // Deleted here before anybody knew of a copy: now one is known,
            // so it needs a `removed` line.
            conn.execute(
                "UPDATE sent_notes SET rev = ?2 WHERE id = ?1",
                params![note.id, note.rev.max(1)],
            )?;
        }
        return Ok(false);
    }

    let words = metadata_for_text(&note.text);
    let origin = note.from.map(|from| from.name());
    let here = conn
        .prepare_cached("SELECT state, rev FROM device_notes WHERE id = ?1")?
        .query_row([&note.id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?))
        })
        .optional()?;
    if let Some((state, rev)) = here {
        if note.rev <= rev || state == "removed" {
            return Ok(false);
        }
        if state == "shown" {
            brought.changed += u32::from(is_shown(conn, &note.id)?);
            // Its time stays as it first came, and an origin that is combined
            // or not known stays for good: an assistant's Today only limit
            // goes by both.
            conn.prepare_cached(
                "UPDATE device_notes SET
                     text = ?2, word_count = ?3, character_count = ?4, analysis = ?5,
                     saved_by = ?6,
                     origin = CASE WHEN origin IN ('spoken', 'assistant') THEN ?7 ELSE origin END
                 WHERE id = ?1",
            )?
            .execute(params![
                note.id,
                note.text,
                words.word_count,
                words.character_count,
                note.summary,
                note.saved_by,
                origin,
            ])?;
        }
        conn.execute(
            "UPDATE device_notes SET rev = ?2, folder = ?3 WHERE id = ?1",
            params![note.id, note.rev, folder],
        )?;
        return Ok(false);
    }

    let own: bool = conn
        .prepare_cached("SELECT EXISTS (SELECT 1 FROM transcripts WHERE id = ?1)")?
        .query_row([&note.id], |row| row.get(0))?;
    let made = note.made.to_rfc3339();
    if sent.is_some() && !own {
        // An own note that was cleared here, or fell to the age limit.
        conn.execute(
            "INSERT INTO device_notes
                 (id, folder, rev, state, text, created_at, word_count, character_count)
             VALUES (?1, ?2, ?3, 'hidden', '', ?4, 0, 0)",
            params![note.id, folder, note.rev, made],
        )?;
        return Ok(false);
    }
    if oldest.is_some_and(|oldest| made.as_str() < oldest) {
        brought.too_old += 1;
        return Ok(false);
    }
    if !room {
        brought.no_room += 1;
        return Ok(false);
    }
    conn.prepare_cached(
        "INSERT INTO device_notes
             (id, folder, rev, state, text, created_at, utc_offset_minutes, started_at,
              stopped_at, word_count, character_count, analysis, origin, saved_by)
         VALUES (?1, ?2, ?3, 'shown', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
    )?
    .execute(params![
        note.id,
        folder,
        note.rev,
        note.text,
        made,
        note.offset,
        note.started.map(|at| at.to_rfc3339()),
        note.stopped.map(|at| at.to_rfc3339()),
        words.word_count,
        words.character_count,
        note.summary,
        origin,
        note.saved_by,
    ])?;
    brought.new += u32::from(!own);
    Ok(true)
}

// ---------------------------------------------------------------------------
// Sending
// ---------------------------------------------------------------------------

const SENT_COLUMNS: &str = "path, rev, hash, removed, created_at, utc_offset_minutes, id";

fn sent_from_row(row: &rusqlite::Row<'_>) -> Sql<Sent> {
    Ok(Sent {
        path: row.get(0)?,
        rev: row.get(1)?,
        hash: row.get(2)?,
        removed: row.get(3)?,
        created_at: optional_date(Some(row.get(4)?)),
        offset: row.get(5)?,
    })
}

fn sent_note(conn: &Connection, id: &str) -> Sql<Option<Sent>> {
    conn.prepare_cached(&format!(
        "SELECT {SENT_COLUMNS} FROM sent_notes WHERE id = ?1"
    ))?
    .query_row([id], sent_from_row)
    .optional()
}

/// Of a note's words and summary as a file holds them. Neither can have the
/// character between them.
fn hash_of(note: &NoteEntry) -> String {
    let summary = note.summary.as_deref().unwrap_or_default();
    format!("{:x}", Sha256::digest(format!("{}\0{summary}", note.text)))
}

fn offset_of(note: &Transcript) -> Option<i32> {
    // No place is more than 14 hours from UTC.
    const FURTHEST: i32 = 14 * 60;
    note.utc_offset_minutes
        .filter(|minutes| (-FURTHEST..=FURTHEST).contains(minutes))
}

fn offset_in<Z: TimeZone>(zone: &Z, at: DateTime<Utc>) -> i32 {
    let offset = zone.offset_from_utc_datetime(&at.naive_utc()).fix();
    offset.local_minus_utc() / 60
}

/// The own notes that another folder has too.
fn notes_elsewhere(conn: &Connection) -> Sql<HashMap<String, Elsewhere>> {
    let mut notes = conn.prepare(
        "SELECT n.id, n.folder, n.rev, n.state = 'removed', n.utc_offset_minutes
         FROM device_notes AS n JOIN transcripts AS t ON t.id = n.id",
    )?;
    let notes = notes.query_map([], |row| {
        let elsewhere = Elsewhere {
            folder: row.get(1)?,
            rev: row.get(2)?,
            removed: row.get(3)?,
            offset: row.get(4)?,
        };
        Ok((row.get(0)?, elsewhere))
    })?;
    notes.collect()
}

/// Compares the notes with what was sent, saves what will be, and gives the
/// files to write.
fn plan<Z: TimeZone>(conn: &Connection, notes: Vec<Transcript>, zone: &Z) -> Sql<NotesToSend> {
    let folder = ensure_device(conn)?.folder;
    let sent: HashMap<String, Sent> = conn
        .prepare(&format!("SELECT {SENT_COLUMNS} FROM sent_notes"))?
        .query_map([], |row| Ok((row.get(6)?, sent_from_row(row)?)))?
        .collect::<Sql<_>>()?;
    let elsewhere = notes_elsewhere(conn)?;
    let files = files(conn)?;
    let folders: HashSet<String> = files
        .keys()
        .filter_map(|path| match parse_path(path)? {
            NotePath::Day { folder, .. } => Some(folder),
            NotePath::Readme { .. } => None,
        })
        .collect();

    let mut to_send = NotesToSend::default();
    let mut days: BTreeMap<String, (Vec<Planned>, Vec<String>)> = BTreeMap::new();
    for note in notes {
        let before = sent.get(&note.id);
        let elsewhere = elsewhere.get(&note.id);
        if before.is_some_and(|sent| sent.removed) || elsewhere.is_some_and(|there| there.removed) {
            // Deleted once, and back from an export or a restored data
            // folder: from then on it lives on this PC only.
            continue;
        }
        let mut unsent = |id: String, why| to_send.unsent.push(UnsentNote { id, why });
        // Both are fixed the first time, also for a note that has no offset
        // of its own and whatever the PC's time zone is later.
        let (made, offset) = match before {
            Some(sent) => (sent.created_at.unwrap_or(note.created_at), sent.offset),
            None => {
                let known = offset_of(&note).or(elsewhere.and_then(|there| there.offset));
                let here = || offset_in(zone, note.created_at);
                (note.created_at, Some(known.unwrap_or_else(here)))
            }
        };
        let entry = NoteEntry {
            id: note.id,
            made,
            offset,
            rev: 1,
            from: note.origin,
            saved_by: note.saved_by,
            started: note.started_at,
            stopped: note.stopped_at,
            text: note.text,
            summary: note.analysis,
        };
        let mut entry = match entry.as_written() {
            Ok(entry) => entry,
            Err(why) => {
                unsent(entry.id, NotSent::Unfit(why));
                continue;
            }
        };
        let hash = hash_of(&entry);
        // A folder that is gone from the repository holds nothing.
        let held = elsewhere.filter(|there| folders.contains(&there.folder));
        let highest = before
            .map(|sent| sent.rev)
            .max(elsewhere.map(|there| there.rev))
            .unwrap_or(0);
        let edited = before.is_some_and(|sent| sent.hash != hash);
        let path = before.and_then(|sent| sent.path.clone());
        if !edited && path.is_none() {
            if let Some(there) = held {
                if before.is_none() {
                    // Known from now on, so that an edit here is seen.
                    save_sent(conn, None, &entry, there.rev, &hash)?;
                }
                continue;
            }
        }
        let changed = edited || path.is_none();
        entry.rev = match before {
            Some(sent) if !changed => sent.rev,
            _ if !edited => highest.max(1),
            _ => match highest.checked_add(1) {
                Some(rev) => rev,
                None => {
                    unsent(entry.id, NotSent::LastRev);
                    continue;
                }
            },
        };
        let path = path.unwrap_or_else(|| path_of(&folder, &entry));
        let planned = Planned {
            entry,
            hash,
            changed,
        };
        days.entry(path).or_default().0.push(planned);
    }

    let mut unsaved_paths = Vec::new();
    for (id, sent) in &sent {
        if !sent.removed || sent.rev == 0 {
            continue;
        }
        let path = sent.path.clone().or_else(|| {
            let path = removed_path(&folder, id, sent)?;
            unsaved_paths.push((id, path.clone()));
            Some(path)
        });
        if let Some(path) = path {
            days.entry(path).or_default().1.push(id.clone());
        }
    }
    for (id, path) in unsaved_paths {
        conn.execute("UPDATE sent_notes SET path = ?2 WHERE id = ?1", [id, &path])?;
        forget_file(conn, &path)?;
    }

    let kept = self::files(conn)?;
    // By path they are in the order of their dates.
    for (path, (mut notes, mut removed)) in days.into_iter().rev() {
        if kept.contains_key(&path) && notes.iter().all(|note| !note.changed) {
            continue;
        }
        let Some(NotePath::Day { day, .. }) = parse_path(&path) else {
            continue;
        };
        removed.sort_unstable();
        for id in take_out_what_is_too_much(day, &mut notes, &removed) {
            let why = NotSent::DayFull;
            to_send.unsent.push(UnsentNote { id, why });
        }
        if kept.contains_key(&path) && notes.iter().all(|note| !note.changed) {
            continue;
        }
        forget_file(conn, &path)?;
        for note in notes.iter().filter(|note| note.changed) {
            save_sent(conn, Some(&path), &note.entry, note.entry.rev, &note.hash)?;
        }
        let notes: Vec<NoteEntry> = notes.into_iter().map(|note| note.entry).collect();
        if !notes.is_empty() || !removed.is_empty() {
            to_send.days.push(DayToSend {
                path,
                day,
                notes,
                removed,
            });
        }
    }
    Ok(to_send)
}

fn save_sent(
    conn: &Connection,
    path: Option<&str>,
    note: &NoteEntry,
    rev: u32,
    hash: &str,
) -> Sql<()> {
    conn.prepare_cached(
        "INSERT INTO sent_notes (id, path, rev, hash, created_at, utc_offset_minutes)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (id) DO UPDATE SET
             path = excluded.path, rev = excluded.rev, hash = excluded.hash",
    )?
    .execute(params![
        note.id,
        path,
        rev,
        hash,
        note.made.to_rfc3339(),
        note.offset,
    ])?;
    Ok(())
}

/// The file for the `removed` line of a note that was in another folder: the
/// day it would have had in this one.
fn removed_path(folder: &str, id: &str, sent: &Sent) -> Option<String> {
    let note = NoteEntry {
        id: id.to_string(),
        made: sent.created_at?,
        offset: sent.offset,
        rev: 1,
        from: None,
        saved_by: None,
        started: None,
        stopped: None,
        text: "-".to_string(),
        summary: None,
    };
    let note = note.as_written().ok()?;
    Some(day_path(folder, note.day()))
}

/// Takes out the notes with which the day's file would be too large, and
/// gives their ids. Those that are there already come first.
fn take_out_what_is_too_much(
    day: NaiveDate,
    notes: &mut Vec<Planned>,
    removed: &[String],
) -> Vec<String> {
    // The format can double a text and adds at most this for each line of its
    // own, so nearly every day is known to fit without writing it out.
    const LINE: usize = 4096;
    let words =
        |note: &Planned| note.entry.text.len() + note.entry.summary.as_ref().map_or(0, String::len);
    let at_most: usize = notes.iter().map(|note| 2 * words(note) + LINE).sum();
    if at_most + (removed.len() + 1) * LINE <= MAX_FILE_BYTES {
        return Vec::new();
    }
    let length = |notes: Vec<NoteEntry>, removed: &[String]| {
        let removed = removed.to_vec();
        let day_notes = DayNotes {
            notes,
            removed,
            unread: 0,
        };
        render(day, &day_notes).len()
    };
    let empty = length(Vec::new(), &[]);
    let mut total = length(Vec::new(), removed);
    let mut out = Vec::new();
    notes.sort_by_key(|note| (note.changed, note.entry.made));
    notes.retain(|note| {
        let with_it = total + length(vec![note.entry.clone()], &[]) - empty;
        let fits = with_it <= MAX_FILE_BYTES;
        if fits {
            total = with_it;
        } else {
            out.push(note.entry.id.clone());
        }
        fits
    });
    out
}

#[cfg(test)]
mod tests;
