//! The space History's recordings take and what a delete frees: the small
//! button in the archive's header with its menu, and the question a delete
//! asks when there is audio, "Audio only" or "Text and audio", with what it
//! does on the Timeline ([`OnTimeline`]). Not in the Tauri app. No toolkit
//! here, as in `model`.

use std::collections::HashMap;

use scribe_core::settings::DeleteFromTimelineToo;
use scribe_core::transcript::Transcript;

use super::engine::{Space, TimelineCopies};
use super::model::{Confirm, HistoryModel, delete_message, format_count, format_number, size_text};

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

/// What the Timeline has of the entries a question is about, and what
/// becomes of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OnTimeline {
    pub rule: DeleteFromTimelineToo,
    /// None when it could not be read.
    pub copies: Option<TimelineCopies>,
    /// The box is ticked: its copies go too. Never by itself.
    pub ticked: bool,
}

impl OnTimeline {
    /// Whether its copies go with the entries' text.
    fn goes_too(&self) -> bool {
        match self.rule {
            DeleteFromTimelineToo::Ask => self.ticked,
            DeleteFromTimelineToo::Never => false,
            // Not known: then it is tried.
            DeleteFromTimelineToo::Always => self.copies.is_none_or(|copies| copies.entries > 0),
        }
    }

    /// The box and the line under it, when it asks: of `all` entries.
    fn question(&self, all: usize) -> Option<(String, String)> {
        let copies = self.copies?.entries;
        if self.rule != DeleteFromTimelineToo::Ask || copies == 0 {
            return None;
        }
        let number = |n: usize| format_number(n as u64);
        Some(match (copies, all) {
            (_, 1) => (
                "Also delete it from the Timeline".into(),
                "The Timeline keeps its own copy.".into(),
            ),
            _ if copies == all => (
                "Also delete them from the Timeline".into(),
                "The Timeline keeps its own copies.".into(),
            ),
            _ => (
                format!("Also delete {} of them from the Timeline", number(copies)),
                format!(
                    "Only {} of the {} {} a copy there.",
                    number(copies),
                    number(all),
                    if copies == 1 { "has" } else { "have" }
                ),
            ),
        })
    }

    /// What is said without asking, of `all` entries; empty for nothing.
    fn line(&self, all: usize, with_text: bool) -> String {
        use DeleteFromTimelineToo::{Always, Ask, Never};
        let one = all == 1;
        let number = |n: usize| format_number(n as u64);
        let Some(copies) = self.copies else {
            return match (with_text, self.rule) {
                (false, _) => "The Timeline can't be read right now. Audio it has stays there.",
                (true, Ask) if one => "The Timeline can't be read right now. A copy there stays.",
                (true, Ask) => "The Timeline can't be read right now. Copies there stay.",
                (true, Always) if one => "If the Timeline has a copy, it goes too.",
                (true, Always) => "Copies on the Timeline go too.",
                (true, Never) => "",
            }
            .into();
        };
        if !with_text {
            return match copies.with_audio {
                0 => String::new(),
                _ if one => {
                    "The Timeline still has its own audio. You can delete that there.".into()
                }
                n => format!(
                    "The Timeline still has its own audio of {}. You can delete that there.",
                    if n == all {
                        "them".to_string()
                    } else {
                        format!("{} of them", number(n))
                    }
                ),
            };
        }
        match copies.entries {
            0 => String::new(),
            _ if self.rule != Always => String::new(),
            _ if one => "Its copy on the Timeline goes too.".into(),
            n if n == all => "Their copies on the Timeline go too.".into(),
            1 => "The Timeline's copy of 1 of them goes too.".into(),
            n => format!("The Timeline's copies of {} of them go too.", number(n)),
        }
    }
}

/// The open question. "Audio only" is chosen first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removal {
    pub target: Target,
    /// There is no audio, so there is nothing to choose: the text goes, and
    /// these words ask.
    pub plain: Option<Confirm>,
    pub with_text: bool,
    /// None: nothing is said of the Timeline.
    pub timeline: Option<OnTimeline>,
    /// It was answered, and the delete runs.
    pub busy: bool,
}

impl Removal {
    fn new(target: Target) -> Self {
        Self {
            target,
            plain: None,
            with_text: false,
            timeline: None,
            busy: false,
        }
    }

    /// Whether the Timeline's copies go with what is deleted here.
    pub fn timeline_too(&self) -> bool {
        self.with_text && self.timeline.is_some_and(|timeline| timeline.goes_too())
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
    /// In place of the two choices, when there is no audio; else empty.
    pub message: String,
    pub audio_note: String,
    pub text_note: String,
    /// The box under the choices, "Also delete it from the Timeline", and
    /// the line that goes with it; empty for none.
    pub also: String,
    pub also_note: String,
    pub also_on: bool,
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
        Some(Ask::Plain(self.plain_question(ids)))
    }

    /// Whether the Timeline must be asked about these entries before the
    /// user is: it is set up, and something is to be said of its copies.
    pub fn timeline_matters(&self, ids: &[String]) -> bool {
        let Some(rule) = self.settings.timeline else {
            return false;
        };
        let audio = !self.recordings_of(ids).is_empty();
        !ids.is_empty() && (audio || rule != DeleteFromTimelineToo::Never)
    }

    /// The question about these entries with what the Timeline has of them
    /// (`copies`, None when it could not be read): the page's own dialog
    /// also when there is no audio.
    pub fn ask_with_timeline(
        &self,
        ids: &[String],
        copies: Option<TimelineCopies>,
    ) -> Option<Removal> {
        let mut removal = match self.ask_delete(ids)? {
            Ask::Choice(removal) => removal,
            Ask::Plain(confirm) => Removal {
                plain: Some(confirm),
                with_text: true,
                ..Removal::new(Target::Entries(ids.to_vec()))
            },
        };
        removal.timeline = self.settings.timeline.map(|rule| OnTimeline {
            rule,
            copies,
            ticked: false,
        });
        Some(removal)
    }

    /// Today's question about entries without audio.
    fn plain_question(&self, ids: &[String]) -> Confirm {
        if let [id] = ids
            && let Some(t) = self.transcript(id)
        {
            let what = if t.is_note { "note" } else { "transcript" };
            return Confirm {
                title: format!("Delete this {what}?"),
                message: delete_message(t),
                confirm: format!("Delete {what}"),
            };
        }
        let what = noun(self.notes_among(ids), ids.len());
        Confirm {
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
        }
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
        let (mut title, audio_note, text_note, mut foot, mut confirm) = match &removal.target {
            Target::Entries(ids) => self.entries_words(ids, removal.with_text),
            Target::Tab => self.tab_words(removal.with_text),
        };
        let mut message = String::new();
        if let Some(plain) = &removal.plain {
            title = plain.title.clone();
            message = plain.message.clone();
            confirm = plain.confirm.clone();
        }
        let mut question = None;
        if let (Target::Entries(ids), Some(timeline)) = (&removal.target, &removal.timeline) {
            if removal.with_text {
                question = timeline.question(ids.len());
            }
            foot = timeline.line(ids.len(), removal.with_text);
        }
        let (also, also_note) = question.unwrap_or_default();
        Some(RemovalView {
            title,
            message,
            audio_note,
            text_note,
            also,
            also_note,
            also_on: removal.timeline.is_some_and(|timeline| timeline.ticked),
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
