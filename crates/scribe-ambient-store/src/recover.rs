//! After a stop of any kind: finish what was being erased, and take in audio
//! that never got a row.

use std::path::Path;

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, Utc};
use rusqlite::OptionalExtension;
use uuid::Uuid;

use crate::{
    erase, erase::Fate, ms, Added, AmbientStore, Arrival, Erased, Error, Moment, NewPhrase, Phrase,
    PhraseId, Result, Source, State, AUDIO_FOLDER,
};

/// `20261228T140210123-0800`: the wall clock's time where it was said, and
/// its offset from UTC. No sign Windows forbids in a file name.
const FILE_TIME: &str = "%Y%m%dT%H%M%S%3f%z";
const FILE_TIME_LENGTH: usize = 23;

/// The path of a phrase's audio file, relative to the store's folder:
/// `audio/2026-12-28/20261228T140210123-0800-<uuid>.opus`. The name says when
/// it began and which phrase it is, so a file is never a riddle after a
/// crash. While a file is being written it may end differently, `.part` for
/// one.
pub fn audio_path(started_at: Moment, uuid: Uuid, extension: &str) -> String {
    format!(
        "{AUDIO_FOLDER}/{}/{}-{uuid}.{extension}",
        started_at.format("%Y-%m-%d"),
        started_at.format(FILE_TIME)
    )
}

/// An audio file that no phrase has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrayAudio {
    /// Relative to the store's folder.
    pub path: String,
    pub started_at: Moment,
    pub uuid: Uuid,
}

/// What the caller made of a stray file.
#[derive(Debug, Clone)]
pub struct Rescued {
    pub ended_at: DateTime<Utc>,
    pub source: Source,
    /// Where the audio is now, when repairing it gave it another name.
    pub audio: String,
}

/// What [`AmbientStore::recover`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recovered {
    /// Phrases taken in from their files. They wait for their text.
    pub taken_in: Vec<PhraseId>,
    /// Files of deleted phrases, which are erased now.
    pub deleted: usize,
    /// Files the caller could make nothing of. They are left where they are.
    pub unreadable: Vec<String>,
    /// Phrases whose audio was gone before they had text, and are now
    /// `failed`.
    pub lost: usize,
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

fn parse(folder: &str, file: &str) -> Option<StrayAudio> {
    NaiveDate::parse_from_str(folder, "%Y-%m-%d").ok()?;
    let (name, _) = file.split_once('.')?;
    let (time, uuid) = (name.get(..FILE_TIME_LENGTH)?, name.get(FILE_TIME_LENGTH..)?);
    let started_at = parse_time(time)?;
    if ms(started_at) < 0 {
        return None;
    }
    Some(StrayAudio {
        path: format!("{AUDIO_FOLDER}/{folder}/{file}"),
        started_at,
        uuid: Uuid::try_parse(uuid.strip_prefix('-')?).ok()?,
    })
}

/// By hand: chrono reads `%S%3f` without a separator as one number.
fn parse_time(text: &str) -> Option<Moment> {
    let (wall, offset) = (text.get(..18)?, text.get(18..)?);
    let millis: u32 = wall.get(15..)?.parse().ok()?;
    let wall = NaiveDateTime::parse_from_str(wall.get(..15)?, "%Y%m%dT%H%M%S").ok()?
        + chrono::TimeDelta::milliseconds(millis.into());
    let hours: i32 = offset.get(1..3)?.parse().ok()?;
    let minutes: i32 = offset.get(3..5)?.parse().ok()?;
    let seconds = (hours * 60 + minutes) * 60;
    let zone = match offset.get(..1)? {
        "+" => FixedOffset::east_opt(seconds),
        "-" => FixedOffset::west_opt(seconds),
        _ => None,
    }?;
    wall.and_local_timezone(zone).single()
}

impl AmbientStore {
    /// Call once after opening, before anything is added.
    ///
    /// Deletions that could still be undone are erased: quitting early
    /// finishes the job. Then the folders of `since` and later, or all of
    /// them, are looked through for audio that no phrase has. What was
    /// deleted is erased, and `rescue` is asked about the rest: it repairs
    /// the file if it must and says when the phrase ended, or `None` when it
    /// cannot. Nothing may be writing audio meanwhile.
    pub fn recover(
        &mut self,
        since: Option<NaiveDate>,
        mut rescue: impl FnMut(&StrayAudio) -> Option<Rescued>,
    ) -> Result<Recovered> {
        for deletion in self.unfinished_deletions()? {
            let _ = self.erase(deletion)?;
        }
        let _ = self.finish_erasing()?;

        // First: a phrase may have its audio under another name.
        let strays = self.strays(since)?;
        let mut recovered = Recovered {
            lost: self.give_up_lost_audio()?,
            ..Recovered::default()
        };
        for stray in strays {
            if self.is_deleted(&stray)? {
                self.write(|conn| erase::doom_file(conn, &stray.path, None))?;
                recovered.deleted += 1;
                continue;
            }
            let Some(rescued) = rescue(&stray) else {
                recovered.unreadable.push(stray.path);
                continue;
            };
            let phrase = NewPhrase {
                uuid: stray.uuid,
                source: rescued.source,
                started_at: stray.started_at,
                ended_at: rescued.ended_at,
                arrives: Arrival::Pending,
                audio: Some(rescued.audio),
            };
            match self.add_phrase(&phrase) {
                Ok(Added::Kept(id)) => recovered.taken_in.push(id),
                Ok(Added::Deleted) => recovered.deleted += 1,
                Err(Error::BadTimes | Error::BadAudioPath(_)) => {
                    recovered.unreadable.push(stray.path);
                }
                Err(error) => return Err(error),
            }
        }
        let erased: Erased = self.finish_erasing()?;
        recovered.erased = erased.finished;
        recovered.held = self.held()?.into_iter().map(|phrase| phrase.id).collect();
        Ok(recovered)
    }

    fn is_deleted(&self, stray: &StrayAudio) -> Result<bool> {
        let at = ms(stray.started_at);
        // The end is not known yet; `add_phrase` looks at all of it.
        let fate = erase::fate(&self.conn, &stray.uuid.to_string(), at, at + 1)?;
        Ok(!matches!(fate, Fate::Free))
    }

    /// Audio files without a phrase, oldest folder first. A second file of a
    /// phrase that has one is erased with the rest: nothing would ever
    /// delete it. But a phrase that failed for want of its audio
    /// ([`Self::give_up_lost_audio`]) gets the file back and waits for its
    /// text again: the folder may only have been out of reach.
    fn strays(&mut self, since: Option<NaiveDate>) -> Result<Vec<StrayAudio>> {
        let root = self.folder.join(AUDIO_FOLDER);
        let mut folders: Vec<String> = names(&root, true)?
            .into_iter()
            .filter(|name| {
                NaiveDate::parse_from_str(name, "%Y-%m-%d")
                    .is_ok_and(|day| since.is_none_or(|since| day >= since))
            })
            .collect();
        folders.sort_unstable();
        let (mut strays, mut seconds, mut adopted) = (Vec::new(), Vec::new(), Vec::new());
        for folder in folders {
            let mut files = names(&root.join(&folder), false)?;
            files.sort_unstable();
            for file in files {
                let Some(stray) = parse(&folder, &file) else {
                    continue;
                };
                let known: Option<(Option<String>, State)> = self
                    .conn
                    .prepare_cached("SELECT audio_path, state FROM segments WHERE uuid = ?1")?
                    .query_row([stray.uuid.to_string()], |row| {
                        Ok((row.get(0)?, row.get(1)?))
                    })
                    .optional()?;
                let doomed = self
                    .conn
                    .prepare_cached("SELECT 1 FROM doomed_files WHERE path = ?1")?
                    .exists([&stray.path])?;
                match known {
                    _ if doomed => {}
                    None => strays.push(stray),
                    Some((Some(path), _)) if path == stray.path => {}
                    Some((Some(path), _)) if !self.folder.join(&path).exists() => {
                        adopted.push(stray);
                    }
                    Some((None, State::Failed)) => adopted.push(stray),
                    Some(_) => seconds.push(stray),
                }
            }
        }
        if !seconds.is_empty() || !adopted.is_empty() {
            self.write(|conn| {
                for stray in &seconds {
                    erase::doom_file(conn, &stray.path, None)?;
                }
                for stray in &adopted {
                    conn.execute(
                        "UPDATE segments SET audio_path = ?2,
                           state = iif(state = 'failed' AND audio_path IS NULL, 'pending', state)
                         WHERE uuid = ?1",
                        [&stray.uuid.to_string(), &stray.path],
                    )?;
                }
                Ok(())
            })?;
        }
        Ok(strays)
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
            let path = audio_path(at, uuid, "opus");
            check_path(&path).unwrap();
            let parts: Vec<&str> = path.split('/').collect();
            let stray = parse(parts[1], parts[2]).unwrap();
            assert_eq!((stray.started_at, stray.uuid), (at, uuid));
            assert_eq!(stray.started_at.offset(), at.offset());
            assert_eq!(stray.path, path);
        }
        assert_eq!(
            audio_path(
                "2026-12-28T14:02:10.123-08:00".parse().unwrap(),
                uuid,
                "opus"
            ),
            "audio/2026-12-28/20261228T140210123-0800-00000000-0000-0000-0000-000000000007.opus"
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
        assert!(parse("2026-12-28", "notes.txt").is_none());
        assert!(parse("2026-12-28", "20261228T140210123-0800-é.opus").is_none());
        assert!(parse("2026-12-28", "éééééééééééééééééééé.opus").is_none());
    }
}
