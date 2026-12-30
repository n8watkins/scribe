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

use std::path::Path;

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use uuid::Uuid;

use crate::{
    erase, erase::Fate, ms, AmbientStore, Erased, Error, Moment, Phrase, PhraseId, Result,
    AUDIO_FOLDER,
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

/// Only `audio/<folder>/<file>`, so nothing outside is ever removed.
pub(crate) fn check_path(path: &str) -> Result<()> {
    let bad = |part: &str| {
        part.is_empty()
            || part == "."
            || part == ".."
            || part.contains(['\\', ':'])
            || part.contains('\0')
    };
    let parts: Vec<&str> = path.split('/').collect();
    match parts[..] {
        [AUDIO_FOLDER, folder, file] if !bad(folder) && !bad(file) => Ok(()),
        _ => Err(Error::BadAudioPath(path.to_string())),
    }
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
        let root = self.folder.join(AUDIO_FOLDER);
        let mut folders = names(&root, true)?;
        folders.retain(|name| NaiveDate::parse_from_str(name, "%Y-%m-%d").is_ok());
        folders.sort_unstable();
        let mut deleted = Vec::new();
        for folder in folders.iter().rev().take(DAYS_BACK) {
            for file in names(&root.join(folder), false)? {
                let Some((started_at, uuid)) = parse(&file) else {
                    continue;
                };
                let uuid = uuid.to_string();
                let stored = self
                    .conn
                    .prepare_cached("SELECT 1 FROM segments WHERE uuid = ?1")?
                    .exists([&uuid])?;
                // The end is not known here. What reaches into deleted
                // minutes from before them is found when it is added.
                let at = ms(started_at);
                if !stored && !matches!(erase::fate(&self.conn, &uuid, at, at + 1)?, Fate::Free) {
                    deleted.push(format!("{AUDIO_FOLDER}/{folder}/{file}"));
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
            let path = audio_path(phrase.started_at, uuid);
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
fn names(folder: &Path, folders: bool) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(folder)? {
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
