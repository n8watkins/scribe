//! After a stop of any kind: finish what was being erased, and settle what
//! the database and the audio folder say differently.
//!
//! Taking in phrases that never got a row is the audio crate's part
//! (`scribe_ambient_audio::recover`), since only it can finish a file. A
//! start does the two in this order:
//!
//! 1. The audio crate finds the phrases for which [`AmbientStore::knows`]
//!    says no. That is yes for deleted ones, so it never opens those.
//! 2. [`AmbientStore::add_phrase`] for each. One from deleted minutes is
//!    erased there.
//! 3. [`AmbientStore::recover`].
//!
//! The same goes for recorded calls, which the audio crate looks through one by
//! one (`recover_call`): [`AmbientStore::calls_to_recover`] says which, and
//! [`AmbientStore::end_crashed_call`] comes after the phrases of each. All of it
//! before the third step.

use std::path::Path;

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use uuid::Uuid;

use crate::{
    calls, erase, erase::Fate, ms, AmbientStore, Erased, Error, Moment, Phrase, PhraseId, Result,
    Side, AUDIO_FOLDER, CALLS_FOLDER,
};

/// `20261228T220210123Z`: UTC, so that names sort in the order things were
/// said, also when the clocks go back.
const FILE_TIME: &str = "%Y%m%dT%H%M%S%3fZ";
const FILE_TIME_LENGTH: usize = 19;

/// Day folders that are looked through, from the newest. The audio crate
/// looks for unknown phrases in as many.
const DAYS_BACK: usize = 3;

/// The path of a phrase's audio file, relative to the store's folder:
/// `audio/2026-12-28/20261228T220210123Z-<uuid>.opus`. The folder is the
/// local day it began on. The audio crate gives its files the same name.
pub fn audio_path(started_at: Moment, uuid: Uuid) -> String {
    format!(
        "{AUDIO_FOLDER}/{}/{}-{uuid}.opus",
        started_at.format("%Y-%m-%d"),
        started_at.to_utc().format(FILE_TIME)
    )
}

/// What [`AmbientStore::recover`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recovered {
    /// Files of deleted phrases that were still there.
    pub deleted: usize,
    /// Phrases whose audio was gone before they had text, and are now
    /// `failed`.
    pub lost: usize,
    /// Phrases that were given up like that at an earlier start, and whose
    /// audio is back. They wait for their text again.
    pub back: usize,
    /// Phrases held for a dictation or a call. The app covers, releases or
    /// deletes them: it knows what became of the dictation.
    pub held: Vec<PhraseId>,
    /// Whether everything deleted is erased.
    pub erased: bool,
}

/// Only `audio/<folder>/<file>`, or the same in the folder of one side of a
/// call: `calls/<uuid>/<me or them>/audio/<folder>/<file>`. So nothing outside is
/// ever removed. Says which call and side it is, `None` for the room.
pub(crate) fn check_path(path: &str) -> Result<Option<(Uuid, Side)>> {
    // Windows drops the dots and spaces at the end of a name, so more than
    // ".." could lead out of a folder.
    let good = |part: &str| {
        !part.is_empty() && !part.ends_with(['.', ' ']) && !part.contains(['\\', ':', '\0'])
    };
    let parts: Vec<&str> = path.split('/').collect();
    let place = match parts[..] {
        [AUDIO_FOLDER, folder, file] if good(folder) && good(file) => Some(None),
        [CALLS_FOLDER, call, side, AUDIO_FOLDER, folder, file] if good(folder) && good(file) => {
            let side = Side::BOTH.into_iter().find(|own| own.as_str() == side);
            call_name(call).zip(side).map(Some)
        }
        _ => None,
    };
    place.ok_or_else(|| Error::BadAudioPath(path.to_string()))
}

/// The call whose folder has this name. Only the one way Scribe writes a uuid:
/// others would be a second name for the same call.
fn call_name(name: &str) -> Option<Uuid> {
    let uuid = Uuid::try_parse(name).ok()?;
    (uuid.to_string() == name).then_some(uuid)
}

/// Whether a path that is to be erased is a call's whole folder.
pub(crate) fn is_call_folder(path: &str) -> bool {
    path.split_once('/')
        .is_some_and(|(folder, call)| folder == CALLS_FOLDER && call_name(call).is_some())
}

/// When the phrase of a file began, and which it is. `None` for a file that
/// is not one of ours.
fn parse(file: &str) -> Option<(DateTime<Utc>, Uuid)> {
    let name = file.strip_suffix(".opus")?;
    let (time, uuid) = (name.get(..FILE_TIME_LENGTH)?, name.get(FILE_TIME_LENGTH..)?);
    let started_at = parse_time(time)?;
    let uuid = Uuid::try_parse(uuid.strip_prefix('-')?).ok()?;
    (ms(started_at) >= 0).then_some((started_at, uuid))
}

/// By hand: chrono reads `%S%3f` without a separator as one number.
fn parse_time(text: &str) -> Option<DateTime<Utc>> {
    let text = text.strip_suffix('Z')?;
    let millis: u32 = text.get(15..)?.parse().ok()?;
    let time = NaiveDateTime::parse_from_str(text.get(..15)?, "%Y%m%dT%H%M%S").ok()?;
    Some(time.and_utc() + chrono::TimeDelta::milliseconds(millis.into()))
}

impl AmbientStore {
    /// Whether this phrase was ever stored, also when it is deleted by now.
    /// Its file is then none to take in.
    pub fn knows(&self, uuid: Uuid) -> Result<bool> {
        let uuid = uuid.to_string();
        // What the Keep setting removed is in no list of deleted phrases,
        // but its file may still be held by another program.
        Ok(self
            .conn
            .prepare_cached(
                "SELECT 1 FROM segments WHERE uuid = ?1
                 UNION ALL SELECT 1 FROM deleted_items WHERE item = ?1
                 UNION ALL SELECT 1 FROM doomed_files WHERE instr(path, ?1) > 0",
            )?
            .exists([uuid])?)
    }

    /// Call once after opening, when the phrases a crash left behind were
    /// added (see the top of recover.rs) and before listening starts.
    ///
    /// Deletions that could still be undone are erased: quitting early
    /// finishes the job. So is audio from deleted minutes, whether it can be
    /// read or not. A phrase that waits for its text and has no audio is
    /// given up, until its audio is back: the folder may only have been out
    /// of reach.
    pub fn recover(&mut self) -> Result<Recovered> {
        for deletion in self.unfinished_deletions()? {
            let _ = self.erase(deletion)?;
        }
        let deleted = self.doom_deleted_audio()?;
        let back = self.take_back_audio()?;
        let lost = self.give_up_lost_audio()?;
        let erased: Erased = self.finish_erasing()?;
        Ok(Recovered {
            deleted,
            lost,
            back,
            held: self.held()?.into_iter().map(|phrase| phrase.id).collect(),
            erased: erased.finished,
        })
    }

    /// Lists the files of deleted phrases for erasing: from a backup that was
    /// put back, or damaged ones, which nobody could take in.
    fn doom_deleted_audio(&mut self) -> Result<usize> {
        let mut deleted = Vec::new();
        for (started_at, uuid, path) in self.files_in(AUDIO_FOLDER)? {
            if self.is_deleted_audio(started_at, uuid)? {
                deleted.push(path);
            }
        }
        for folder in names(&self.folder.join(CALLS_FOLDER), true)? {
            if call_name(&folder).is_some() && calls::is_deleted(&self.conn, &folder)? {
                deleted.push(format!("{CALLS_FOLDER}/{folder}"));
            }
        }
        for call in self.calls_to_recover()? {
            for (started_at, uuid, path) in self.call_files(call.uuid)? {
                if self.is_deleted_audio(started_at, uuid)? {
                    deleted.push(path);
                }
            }
        }
        if !deleted.is_empty() {
            self.write(|conn| {
                deleted
                    .iter()
                    .try_for_each(|path| erase::doom_file(conn, path, None))
            })?;
        }
        Ok(deleted.len())
    }

    /// Whether this file is of a phrase that is not stored since it was
    /// deleted, or its minutes were.
    fn is_deleted_audio(&self, started_at: DateTime<Utc>, uuid: Uuid) -> Result<bool> {
        let uuid = uuid.to_string();
        let stored = self
            .conn
            .prepare_cached("SELECT 1 FROM segments WHERE uuid = ?1")?
            .exists([&uuid])?;
        // The end is not known here. What reaches into deleted minutes from
        // before them is found when it is added.
        let at = ms(started_at);
        Ok(!stored && !matches!(erase::fate(&self.conn, &uuid, at, at + 1)?, Fate::Free))
    }

    /// The files of phrases in the newest day folders of `root`, a folder
    /// relative to the store's: when each began, which it is, and its path.
    fn files_in(&self, root: &str) -> Result<Vec<(DateTime<Utc>, Uuid, String)>> {
        let mut folders = names(&self.folder.join(root), true)?;
        folders.retain(|name| NaiveDate::parse_from_str(name, "%Y-%m-%d").is_ok());
        folders.sort_unstable();
        let mut files = Vec::new();
        for folder in folders.iter().rev().take(DAYS_BACK) {
            for file in names(&self.folder.join(root).join(folder), false)? {
                if let Some((started_at, uuid)) = parse(&file) {
                    files.push((started_at, uuid, format!("{root}/{folder}/{file}")));
                }
            }
        }
        Ok(files)
    }

    /// Those of both sides of a call.
    pub(crate) fn call_files(&self, call: Uuid) -> Result<Vec<(DateTime<Utc>, Uuid, String)>> {
        let mut files = Vec::new();
        for side in Side::BOTH {
            let folder = calls::call_folder(call, side);
            files.extend(self.files_in(&format!("{folder}/{AUDIO_FOLDER}"))?);
        }
        Ok(files)
    }

    /// The other way round of [`Self::give_up_lost_audio`].
    fn take_back_audio(&mut self) -> Result<usize> {
        let failed = self.snapshot(|conn| {
            Phrase::list(
                conn,
                "state = 'failed' AND audio_path IS NULL AND deletion_id IS NULL",
                [],
            )
        })?;
        let mut back = Vec::new();
        for phrase in failed {
            let Ok(uuid) = Uuid::try_parse(&phrase.uuid) else {
                continue;
            };
            let path = match calls::place_of(&self.conn, phrase.id)? {
                Some((call, side)) => calls::call_audio_path(call, side, phrase.started_at, uuid),
                None => audio_path(phrase.started_at, uuid),
            };
            let doomed = self
                .conn
                .prepare_cached("SELECT 1 FROM doomed_files WHERE path = ?1")?
                .exists([&path])?;
            if !doomed && self.folder.join(&path).exists() {
                back.push((phrase.id, path));
            }
        }
        if !back.is_empty() {
            self.write(|conn| {
                for (id, path) in &back {
                    conn.prepare_cached(
                        "UPDATE segments SET state = 'pending', audio_path = ?2 WHERE id = ?1",
                    )?
                    .execute(rusqlite::params![id.0, path])?;
                }
                Ok(())
            })?;
        }
        Ok(back.len())
    }

    /// A phrase that waits for its text and has no audio will never get one.
    fn give_up_lost_audio(&mut self) -> Result<usize> {
        let waiting = self
            .snapshot(|conn| Phrase::list(conn, "state = 'pending' AND deletion_id IS NULL", []))?;
        let mut lost = Vec::new();
        for phrase in waiting {
            let there = phrase
                .audio
                .as_ref()
                .is_some_and(|path| self.folder.join(path).exists());
            if !there {
                lost.push(phrase.id);
            }
        }
        if lost.is_empty() {
            return Ok(0);
        }
        self.write(|conn| {
            for id in &lost {
                conn.prepare_cached(
                    "UPDATE segments SET state = 'failed', audio_path = NULL WHERE id = ?1",
                )?
                .execute([id.0])?;
            }
            Ok(lost.len())
        })
    }
}

/// The names in a folder: of folders, or of plain files. Links are neither.
/// None when there is no such folder.
fn names(folder: &Path, folders: bool) -> Result<Vec<String>> {
    let mut names = Vec::new();
    let entries = match std::fs::read_dir(folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(names),
        entries => entries?,
    };
    for entry in entries {
        let entry = entry?;
        let kind = entry.file_type()?;
        let wanted = if folders {
            kind.is_dir()
        } else {
            kind.is_file()
        };
        if let (true, Ok(name)) = (wanted, entry.file_name().into_string()) {
            names.push(name);
        }
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_says_when_and_which() {
        let uuid = Uuid::from_u128(7);
        for text in [
            "2026-12-28T14:02:10.123-08:00",
            "2026-12-29T03:32:10.004+05:30",
            "2026-06-01T00:00:00+00:00",
        ] {
            let at: Moment = text.parse().unwrap();
            let path = audio_path(at, uuid);
            check_path(&path).unwrap();
            let (folder, file) = path["audio/".len()..].split_once('/').unwrap();
            assert_eq!(folder, &text[..10]);
            assert_eq!(parse(file), Some((at.to_utc(), uuid)));
        }
        assert_eq!(
            audio_path("2026-12-28T14:02:10.123-08:00".parse().unwrap(), uuid),
            "audio/2026-12-28/20261228T220210123Z-00000000-0000-0000-0000-000000000007.opus"
        );
    }

    #[test]
    fn a_path_in_a_call_says_which_call_and_side() {
        let (call, uuid) = (Uuid::from_u128(5), Uuid::from_u128(7));
        let at: Moment = "2026-12-28T14:02:10.123-08:00".parse().unwrap();
        for side in Side::BOTH {
            let path = calls::call_audio_path(call, side, at, uuid);
            assert_eq!(check_path(&path).unwrap(), Some((call, side)));
        }
        assert_eq!(
            calls::call_audio_path(call, Side::Them, at, uuid),
            "calls/00000000-0000-0000-0000-000000000005/them/audio/2026-12-28/\
             20261228T220210123Z-00000000-0000-0000-0000-000000000007.opus"
        );
        assert_eq!(check_path(&audio_path(at, uuid)).unwrap(), None);
    }

    #[test]
    fn nothing_else_of_a_call_is_a_path() {
        let call = "3f2b8a10-55aa-4c1e-9d7e-0123456789ab";
        check_path(&format!("calls/{call}/me/audio/day/a.opus")).unwrap();
        let bad = [
            "calls/CALL",
            "calls/CALL/me",
            "calls/CALL/me/a.opus",
            "calls/CALL/me/audio",
            "calls/CALL/me/audio/a.opus",
            "calls/CALL/me/audio/day/more/a.opus",
            "calls/CALL/me/audio/../a.opus",
            "calls/CALL/me/audio/day/..",
            "calls/CALL/me/audio/day/",
            "calls/CALL/me/audio//a.opus",
            "calls/CALL/me/audio/day/C:a.opus",
            "calls/CALL/me/audio/day/a\\..\\..\\b",
            "calls/CALL/me/../audio/day/a.opus",
            "calls/CALL/me/other/day/a.opus",
            "calls/CALL/us/audio/day/a.opus",
            "calls/CALL/Me/audio/day/a.opus",
            "calls/CALL//audio/day/a.opus",
            "calls/CALL/audio/day/a.opus",
            "Calls/CALL/me/audio/day/a.opus",
            "/calls/CALL/me/audio/day/a.opus",
            "audio/calls/CALL/me/audio/day/a.opus",
            "calls/../me/audio/day/a.opus",
            "calls/notes/me/audio/day/a.opus",
        ];
        for bad in bad.map(|bad| bad.replace("CALL", call)) {
            assert!(
                matches!(check_path(&bad), Err(Error::BadAudioPath(_))),
                "{bad}"
            );
        }
        // Other ways to write the same uuid.
        for name in [
            call.to_uppercase(),
            call.replace('-', ""),
            format!("{{{call}}}"),
            format!("urn:uuid:{call}"),
        ] {
            assert!(
                check_path(&format!("calls/{name}/me/audio/day/a.opus")).is_err(),
                "{name}"
            );
            assert!(!is_call_folder(&format!("calls/{name}")), "{name}");
        }
        // The only folder that is ever erased whole.
        assert!(is_call_folder(&format!("calls/{call}")));
        for other in ["calls", "calls/", "calls/..", "calls/.", "audio", ""] {
            assert!(!is_call_folder(other), "{other}");
        }
        for other in [
            "calls/CALL/me",
            "calls/CALL/",
            "audio/CALL",
            "calls/CALL/..",
        ] {
            assert!(!is_call_folder(&other.replace("CALL", call)), "{other}");
        }
    }

    #[test]
    fn only_files_of_the_audio_folder_are_paths() {
        for bad in [
            "",
            "ambient.sqlite3",
            "audio/x.opus",
            "audio/../ambient.sqlite3",
            "audio/2026-12-28/..",
            "audio/2026-12-28/a/b.opus",
            "/audio/2026-12-28/a.opus",
            "audio/2026-12-28/C:a.opus",
            "audio/2026-12-28\\..\\..\\x",
            "audio//a.opus",
            "audio/2026-12-28/...",
            "audio/.. /a.opus",
        ] {
            assert!(
                matches!(check_path(bad), Err(Error::BadAudioPath(_))),
                "{bad}"
            );
        }
        for bad in [
            "notes.txt",
            "20261228T140210123Z-é.opus",
            "éééééééééééééééééééé.opus",
            // The wall clock's time with its offset, from an early build.
            "20261228T140210123-0800-00000000-0000-0000-0000-000000000007.opus",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}
