//! A room that listens: a store in a folder of its own, with audio files that
//! hold a few bytes.
#![allow(dead_code)]

use std::path::PathBuf;

use chrono::{DateTime, TimeDelta, Utc};
use scribe_ambient_store::*;
use uuid::Uuid;

pub struct Room {
    pub store: AmbientStore,
    folder: tempfile::TempDir,
}

/// A time on December 28, 2026 in California: `"14:02"` or `"14:02:10"`.
pub fn at(time: &str) -> Moment {
    let seconds = if time.len() == 5 { ":00" } else { "" };
    format!("2026-12-28T{time}{seconds}-08:00").parse().unwrap()
}

pub fn utc(time: &str) -> DateTime<Utc> {
    at(time).to_utc()
}

impl Room {
    pub fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        Self {
            store: AmbientStore::open(folder.path()).unwrap(),
            folder,
        }
    }

    /// The app stops, however it does, and starts again.
    pub fn restart(self) -> Self {
        let Self { store, folder } = self;
        drop(store);
        Self {
            store: AmbientStore::open(folder.path()).unwrap(),
            folder,
        }
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        self.folder.path().join(relative)
    }

    /// Writes an audio file as the recorder does.
    pub fn record(&self, started_at: Moment, uuid: Uuid) -> String {
        let path = audio_path(started_at, uuid);
        self.write_sound(&path);
        path
    }

    /// A call everyone agreed to have recorded, from now on.
    pub fn call(&mut self, time: &str) -> Uuid {
        let uuid = Uuid::new_v4();
        self.store
            .begin_call(&NewCall {
                uuid,
                app_key: "C:/Apps/Chatter.exe",
                app_name: "Chatter",
                agreed_at: utc(time) - TimeDelta::seconds(2),
                started_at: at(time),
            })
            .unwrap();
        uuid
    }

    /// A phrase of a call, with its audio file where the recorder puts it.
    pub fn call_phrase(
        &self,
        call: Uuid,
        side: Side,
        started_at: Moment,
        seconds: i64,
    ) -> NewPhrase {
        let uuid = Uuid::new_v4();
        let path = call_audio_path(call, side, started_at, uuid);
        self.write_sound(&path);
        NewPhrase {
            uuid,
            source: Source::Call,
            started_at,
            ended_at: started_at.to_utc() + TimeDelta::seconds(seconds),
            arrives: Arrival::Pending,
            audio: Some(path),
        }
    }

    /// One side says something for some seconds, and it has its text.
    pub fn tell(
        &mut self,
        call: Uuid,
        side: Side,
        time: &str,
        seconds: i64,
        text: &str,
    ) -> PhraseId {
        let phrase = self.call_phrase(call, side, at(time), seconds);
        let Added::Kept(id) = self.store.add_call_phrase(call, side, &phrase).unwrap() else {
            panic!("{time} was deleted")
        };
        assert!(self
            .store
            .finish_phrase(id, &Outcome::Text(text.into()))
            .unwrap());
        id
    }

    /// The lines of a call as a page shows them.
    pub fn lines(&self, call: Uuid) -> Vec<(Side, String)> {
        let call = self.store.whole_call(call).unwrap().unwrap();
        call.phrases
            .into_iter()
            .filter_map(|line| Some((line.side, line.phrase.text?)))
            .collect()
    }

    pub fn write_sound(&self, path: &str) {
        let file = self.path(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"sound").unwrap();
    }

    pub fn phrase(&self, started_at: Moment, seconds: i64, arrives: Arrival) -> NewPhrase {
        let uuid = Uuid::new_v4();
        NewPhrase {
            uuid,
            source: Source::Room,
            started_at,
            ended_at: started_at.to_utc() + TimeDelta::seconds(seconds),
            arrives,
            audio: Some(self.record(started_at, uuid)),
        }
    }

    /// A phrase of 10 seconds.
    pub fn hear(&mut self, time: &str, arrives: Arrival) -> PhraseId {
        let phrase = self.phrase(at(time), 10, arrives);
        match self.store.add_phrase(&phrase).unwrap() {
            Added::Kept(id) => id,
            Added::Deleted => panic!("{time} was deleted"),
        }
    }

    /// A phrase of 10 seconds that has its text.
    pub fn say(&mut self, time: &str, text: &str) -> PhraseId {
        let id = self.hear(time, Arrival::Pending);
        assert!(self
            .store
            .finish_phrase(id, &Outcome::Text(text.into()))
            .unwrap());
        id
    }

    pub fn dictate(
        &mut self,
        history_id: &str,
        from: &str,
        to: &str,
        text: &str,
        phrases: &[PhraseId],
    ) -> DictationId {
        let dictation = NewDictation {
            history_id: history_id.into(),
            saved_as: SavedAs::Text,
            started_at: at(from),
            ended_at: utc(to),
            text: text.into(),
        };
        match self.store.cover(&dictation, phrases).unwrap() {
            Added::Kept(id) => id,
            Added::Deleted => panic!("{history_id} was deleted"),
        }
    }

    /// The whole day.
    pub fn day(&self) -> Timeline {
        self.store
            .read(utc("00:00"), utc("00:00") + TimeDelta::days(1))
            .unwrap()
    }

    pub fn get(&self, id: PhraseId) -> Phrase {
        self.store.phrase(id).unwrap().unwrap()
    }

    /// The texts of the day's phrases.
    pub fn texts(&self) -> Vec<String> {
        self.day()
            .phrases
            .into_iter()
            .filter_map(|phrase| phrase.text)
            .collect()
    }

    /// The day's conversations, as the texts in each.
    pub fn talks(&self) -> Vec<Vec<String>> {
        let day = self.day();
        day.conversations
            .iter()
            .map(|conversation| {
                self.store
                    .conversation_phrases(conversation.id)
                    .unwrap()
                    .into_iter()
                    .filter_map(|phrase| phrase.text)
                    .collect()
            })
            .collect()
    }

    pub fn find(&self, words: &str) -> Vec<String> {
        self.store
            .search(&Search {
                words,
                from: None,
                to: None,
                private: true,
                limit: 100,
            })
            .unwrap()
            .into_iter()
            .map(|found| found.text)
            .collect()
    }

    pub fn delete(&mut self, items: &[Item]) -> Deletion {
        self.store
            .delete(What::Items(items), utc("23:00"))
            .unwrap()
            .unwrap()
    }

    pub fn delete_range(&mut self, from: &str, to: &str) -> Deletion {
        self.store
            .delete(What::Range(utc(from), utc(to)), utc("23:00"))
            .unwrap()
            .unwrap()
    }

    /// Whether `words` are in any file of the folder.
    pub fn on_disk(&self, words: &str) -> bool {
        fn look(folder: &std::path::Path, words: &[u8]) -> bool {
            std::fs::read_dir(folder).unwrap().any(|entry| {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    return look(&path, words);
                }
                // The log's index is in use on Windows, and has no words.
                if path.to_string_lossy().ends_with("-shm") {
                    return false;
                }
                std::fs::read(&path)
                    .unwrap()
                    .windows(words.len())
                    .any(|bytes| bytes.eq_ignore_ascii_case(words))
            })
        }
        look(self.folder.path(), words.as_bytes())
    }
}
