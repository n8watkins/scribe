//! The space History's recordings take and what a delete frees: the small
//! button in the archive's header with its menu, and the question a delete
//! asks when there is audio, "Audio only" or "Text and audio". Not in the
//! Tauri app. No toolkit here, as in `model`.

use std::collections::HashMap;

use scribe_core::transcript::Transcript;

use super::engine::Space;
use super::model::{Confirm, HistoryModel, delete_message, format_count, size_text};

/// What is known of the space History takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpaceRead {
    #[default]
    NotYet,
    Failed,
    Read(Space),
}

/// What is known of an entry's recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recording {
    None,
    /// It has one, not looked at yet.
    Unread,
    /// Its file is gone.
    Missing,
    Bytes(u64),
}

/// An entry that was on a page: a ticked one can be on another page by the
/// time it is deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    pub is_note: bool,
    pub recording: Recording,
}

pub type SeenEntries = HashMap<String, Seen>;

/// What a delete is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Entries(Vec<String>),
    /// Everything on the tab ("Clear all").
    Tab,
}

/// The open question. "Audio only" is chosen first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removal {
    pub target: Target,
    pub with_text: bool,
    /// It was answered, and the delete runs.
    pub busy: bool,
}

impl Removal {
    fn new(target: Target) -> Self {
        Self {
            target,
            with_text: false,
            busy: false,
        }
    }
}

/// How to ask before a delete.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// There is audio: the two choices.
    Choice(Removal),
    /// There is none: the frame's confirm dialog, as today.
    Plain(Confirm),
}

/// The header's button and its menu.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpaceView {
    /// "1.8 GB", empty until it is read.
    pub size: String,
    /// "audio, kept 30 days".
    pub about: String,
    pub audio_size: String,
    pub audio_rule: String,
    pub text_size: String,
    pub text_rule: String,
}

/// The question, as it is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovalView {
    pub title: String,
    pub audio_note: String,
    pub text_note: String,
    /// A line under the choices; empty for none.
    pub foot: String,
    pub confirm: String,
    pub with_text: bool,
    pub busy: bool,
}

/// "dictation", "note", or "entry" for some of each; more than one of them
/// in the plural.
fn noun(notes: usize, all: usize) -> String {
    let one = match notes {
        0 => "dictation",
        n if n == all => "note",
        _ => return "entries".into(),
    };
    if all == 1 {
        one.into()
    } else {
        format!("{one}s")
    }
}

fn days(window: u16) -> String {
    format_count(u64::from(window), "day")
}

impl HistoryModel {
    /// Remembers the entries of a page that arrived. A size read before
    /// stays until it is read again, so the details do not flicker.
    pub fn see(&mut self, transcripts: &[Transcript]) {
        for t in transcripts {
            let before = self.seen.get(&t.id).map(|seen| seen.recording);
            let recording = match (&t.audio_path, before) {
                (None, _) => Recording::None,
                (Some(_), None | Some(Recording::None)) => Recording::Unread,
                (Some(_), Some(known)) => known,
            };
            let is_note = t.is_note;
            self.seen.insert(t.id.clone(), Seen { is_note, recording });
        }
    }

    /// The sizes of these entries' recordings were read.
    pub fn sized(&mut self, ids: &[String], sizes: &[Option<u64>]) {
        for (id, size) in ids.iter().zip(sizes) {
            if let Some(seen) = self.seen.get_mut(id) {
                seen.recording = size.map_or(Recording::Missing, Recording::Bytes);
            }
        }
    }

    /// The recording's size in an entry's details; None when there is none
    /// to say.
    pub fn recording_size(&self, id: &str) -> Option<String> {
        match self.seen.get(id)?.recording {
            Recording::Bytes(bytes) => Some(size_text(bytes)),
            _ => None,
        }
    }

    /// The bytes of audio on this tab, and of what else "Clear all" takes.
    fn tab_audio(&self, space: &Space) -> (u64, u64) {
        if self.notes_only() {
            (space.note_audio, 0)
        } else {
            (space.dictation_audio, space.loose_audio)
        }
    }

    pub fn space_view(&self) -> SpaceView {
        let keep = &self.settings.keep;
        let (audio, text) = if self.notes_only() {
            (keep.note_audio, keep.notes)
        } else {
            (keep.dictation_audio, keep.dictations)
        };
        let kept = match audio {
            Some(window) => format!("kept {}", days(window)),
            None => "kept forever".into(),
        };
        let rule = |window: Option<u16>| match window {
            Some(window) => format!("Deleted after {}", days(window)),
            None => "Kept forever".into(),
        };
        let (audio_size, text_size) = match &self.space {
            SpaceRead::NotYet => ("\u{2026}".into(), "\u{2026}".into()),
            SpaceRead::Failed => ("Unknown".into(), "Unknown".into()),
            SpaceRead::Read(space) => (size_text(self.tab_audio(space).0), size_text(space.text)),
        };
        let read = matches!(self.space, SpaceRead::Read(_));
        SpaceView {
            size: if read {
                audio_size.clone()
            } else {
                String::new()
            },
            about: format!("{}, {kept}", if read { "audio" } else { "Audio" }),
            audio_size,
            audio_rule: rule(audio),
            text_size,
            text_rule: rule(text),
        }
    }

    fn notes_among(&self, ids: &[String]) -> usize {
        let is_note = |id: &&String| self.seen.get(*id).is_some_and(|seen| seen.is_note);
        ids.iter().filter(is_note).count()
    }

    fn recordings_of(&self, ids: &[String]) -> Vec<Recording> {
        ids.iter()
            .filter_map(|id| self.seen.get(id))
            .map(|seen| seen.recording)
            .filter(|recording| *recording != Recording::None)
            .collect()
    }

    /// How to ask before these entries are deleted; None when there are
    /// none.
    pub fn ask_delete(&self, ids: &[String]) -> Option<Ask> {
        if ids.is_empty() {
            return None;
        }
        if !self.recordings_of(ids).is_empty() {
            let target = Target::Entries(ids.to_vec());
            return Some(Ask::Choice(Removal::new(target)));
        }
        if let [id] = ids
            && let Some(t) = self.transcript(id)
        {
            let what = if t.is_note { "note" } else { "transcript" };
            return Some(Ask::Plain(Confirm {
                title: format!("Delete this {what}?"),
                message: delete_message(t),
                confirm: format!("Delete {what}"),
            }));
        }
        let what = noun(self.notes_among(ids), ids.len());
        Some(Ask::Plain(Confirm {
            title: self.delete_title(ids),
            message: format!(
                "{} removed from this device. {} can't be recovered.",
                if ids.len() == 1 {
                    "Its text is"
                } else {
                    "Their text is"
                },
                if ids.len() == 1 {
                    format!("This {what}")
                } else {
                    format!("These {what}")
                },
            ),
            confirm: format!("Delete {what}"),
        }))
    }

    fn delete_title(&self, ids: &[String]) -> String {
        let what = noun(self.notes_among(ids), ids.len());
        if ids.len() == 1 {
            format!("Delete this {what}?")
        } else {
            format!("Delete {} {what}?", ids.len())
        }
    }

    /// How to ask before the tab is cleared: as today when it is known to
    /// have no audio.
    pub fn ask_clear(&self) -> Ask {
        match &self.space {
            SpaceRead::Read(space) if self.tab_audio(space) == (0, 0) => {
                Ask::Plain(self.clear_confirm())
            }
            _ => Ask::Choice(Removal::new(Target::Tab)),
        }
    }

    pub fn removal_view(&self) -> Option<RemovalView> {
        let removal = self.removal.as_ref()?;
        let (title, audio_note, text_note, foot, confirm) = match &removal.target {
            Target::Entries(ids) => self.entries_words(ids, removal.with_text),
            Target::Tab => self.tab_words(removal.with_text),
        };
        Some(RemovalView {
            title,
            audio_note,
            text_note,
            foot,
            confirm,
            with_text: removal.with_text,
            busy: removal.busy,
        })
    }

    fn entries_words(
        &self,
        ids: &[String],
        with_text: bool,
    ) -> (String, String, String, String, String) {
        let what = noun(self.notes_among(ids), ids.len());
        let one = ids.len() == 1;
        let recordings = self.recordings_of(ids);
        let frees: u64 = recordings
            .iter()
            .map(|recording| match recording {
                Recording::Bytes(bytes) => *bytes,
                _ => 0,
            })
            .sum();
        let stays = if one {
            "The text stays in History."
        } else {
            "Every text stays in History."
        };
        let audio_note = if recordings.contains(&Recording::Unread) {
            // Asked before the sizes were read.
            stays.into()
        } else if frees > 0 {
            format!("Frees {}. {stays}", size_text(frees))
        } else if recordings.len() == 1 {
            format!("The recording's file is already gone. {stays}")
        } else {
            format!("The recordings' files are already gone. {stays}")
        };
        let text_note = if one {
            "The whole entry goes and can't be recovered.".into()
        } else {
            format!("All {} {what} go and can't be recovered.", ids.len())
        };
        let confirm = if !with_text {
            "Delete audio".into()
        } else if one {
            format!("Delete {what}")
        } else {
            format!("Delete {} {what}", ids.len())
        };
        (
            self.delete_title(ids),
            audio_note,
            text_note,
            String::new(),
            confirm,
        )
    }

    fn tab_words(&self, with_text: bool) -> (String, String, String, String, String) {
        let notes = self.notes_only();
        let (what, others) = if notes {
            ("note", "dictations")
        } else {
            ("dictation", "notes")
        };
        // No count: the list's total has the notes in it on Dictations, and
        // only what a search found while there is one.
        let stays = format!("The text of every {what} stays.");
        let (audio_note, loose) = match &self.space {
            SpaceRead::Read(space) => {
                let (audio, loose) = self.tab_audio(space);
                let frees = size_text(audio + loose);
                (format!("Frees about {frees}. {stays}"), loose > 0)
            }
            _ => (stays, !notes),
        };
        let kept = format!("Your {others} and their audio are kept either way.");
        (
            format!("Clear all {what}s?"),
            audio_note,
            if notes {
                "Every note goes and can't be recovered."
            } else {
                "Every dictation goes and can't be recovered, with your last transcript and the copies opened in an editor."
            }
            .into(),
            if loose {
                format!("Recordings without a dictation, such as failed ones, go too. {kept}")
            } else {
                kept
            },
            if with_text {
                format!("Delete all {what}s")
            } else {
                "Delete all audio".into()
            },
        )
    }
}
