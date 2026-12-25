//! What the Transcribe a file page shows, decided as today's
//! `FileTranscribeCard` (`app/src/views/Transcribe.tsx`) decides it, with
//! no toolkit in it: the typed path, Transcribe (waiting while one runs),
//! the error line, the result with "Done in", Copy ("Copied") and Save
//! ("Saving...", "Saved to ..."). Browse and a file dropped on the page are
//! this app's own: both put a path in the field, and nothing starts.
//!
//! A refusal's line is today's `commandErrorMessage` on Windows, through
//! the shell's one table ([`friendly_message`]).

use std::path::{Path, PathBuf};

use scribe_core::{
    error::CommandError,
    file_transcribe::{is_known_media, typed_path},
};

use super::engine::FileText;
use crate::friendly_error::friendly_message;

/// Today's `formatMsReadable` (`app/src/lib/format.ts`): "0 s", "3.2 s",
/// "2 min 5 s", "3 min".
pub fn readable_ms(ms: u32) -> String {
    if ms == 0 {
        return "0 s".into();
    }
    let seconds = f64::from(ms) / 1000.0;
    if seconds < 60.0 {
        // `Number(x.toFixed(1))`: one decimal, a trailing ".0" dropped.
        let tenths = (seconds * 10.0).round() / 10.0;
        return if tenths.fract() == 0.0 {
            format!("{tenths:.0} s")
        } else {
            format!("{tenths:.1} s")
        };
    }
    let minutes = (seconds / 60.0).floor();
    let rest = (seconds - minutes * 60.0).round();
    if rest > 0.0 {
        format!("{minutes:.0} min {rest:.0} s")
    } else {
        format!("{minutes:.0} min")
    }
}

/// What a drop is told when it cannot be taken: one line under the field.
pub const DROP_SEVERAL: &str = "Scribe transcribes one file at a time. Drop just one.";
pub const DROP_FOLDER: &str = "That is a folder. Drop one audio or video file from it.";
pub const DROP_BUSY: &str =
    "Scribe is still transcribing a file. Drop the next one when it is done.";
/// Browse's file came back while a transcription ran.
pub const PICK_BUSY: &str =
    "Scribe is still transcribing a file. Choose the next one when it is done.";

/// The refusal of a dropped file whose type Scribe does not know. ffmpeg may
/// still read it, and a typed path of any type is tried, so it says that way.
pub fn unknown_type(path: &Path) -> String {
    let what = match path.extension() {
        Some(extension) => format!(".{} files", extension.to_string_lossy().to_lowercase()),
        None => "this type of file".to_string(),
    };
    format!("Scribe does not know {what}. If this is audio or video, type its path or use Browse.")
}

/// What is being dragged over the page, told by its names alone: the disk
/// is asked only once it is let go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dragged {
    /// One file of a type Scribe knows.
    Media,
    /// One thing whose name is no audio or video file's: another type, or a
    /// folder.
    Other,
    Several,
}

/// The sign over the page during a drag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DropSign {
    /// Letting go here chooses the file.
    pub welcome: bool,
    pub title: &'static str,
    pub detail: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TranscribeModel {
    /// What is typed in the path field.
    pub path: String,
    /// A transcription is running: the field and Transcribe wait.
    pub busy: bool,
    pub error: Option<String>,
    /// Why the last file dropped was not taken. Apart from `error`, so a
    /// drop refused while a transcription runs goes when that one ends.
    pub refused: Option<String>,
    /// What is dragged over the page now.
    pub dragged: Option<Dragged>,
    /// What was dragged over the page until the mouse moved in the window.
    /// That drag is over, and a drop that comes now is still its own.
    pub let_go: Option<Dragged>,
    /// The folder of the last file used, where Browse starts.
    pub folder: Option<PathBuf>,
    /// Counts what the field was given (typed, picked, dropped), so a
    /// dropped file still being looked at never replaces something newer.
    pub choice: u64,
    pub result: Option<FileText>,
    /// The path the result came from, so Save writes beside it even after
    /// the field is edited.
    pub result_path: String,
    pub copied: bool,
    pub saving: bool,
    pub saved_path: Option<String>,
    /// Which transcription the result is: each start adds one. A Copy or a
    /// Save carries the generation it was asked in, and an answer from an
    /// older one is dropped, so "Copied" or "Saved to" never lands on a
    /// newer result than the one copied or saved.
    pub generation: u64,
}

impl TranscribeModel {
    /// Transcribe can be pressed: a path is typed and nothing runs.
    pub fn can_start(&self) -> bool {
        !self.busy && !self.path.trim().is_empty()
    }

    pub fn edit(&mut self, path: &str) {
        self.path = path.to_string();
        self.refused = None;
        self.choice += 1;
    }

    /// The line under the field: a refused drop, else the last failure.
    pub fn problem(&self) -> Option<&str> {
        self.refused.as_deref().or(self.error.as_deref())
    }

    fn fail(&mut self, error: &CommandError) {
        self.refused = None;
        self.error = Some(friendly_message(error));
    }

    /// A file was not taken. The last failure goes: typing clears only this
    /// line, and would bring that one back.
    fn refuse(&mut self, why: impl Into<String>) {
        self.error = None;
        self.refused = Some(why.into());
    }

    /// Puts a chosen file in the field, as if its path had been typed.
    /// Nothing starts, and the last result stays until something does.
    fn choose(&mut self, path: &Path) {
        self.edit(&path.to_string_lossy());
        self.error = None;
        self.remember_folder(path);
    }

    fn remember_folder(&mut self, path: &Path) {
        if let Some(folder) = path.parent().filter(|folder| folder.is_absolute()) {
            self.folder = Some(folder.to_path_buf());
        }
    }

    /// Browse answered: a file, nothing (Cancel), or why no dialog opened.
    pub fn picked(&mut self, answer: Result<Option<PathBuf>, CommandError>) {
        match answer {
            Ok(None) => {}
            Ok(Some(_)) if self.busy => self.refuse(PICK_BUSY),
            Ok(Some(path)) => self.choose(&path),
            Err(error) => self.fail(&error),
        }
    }

    /// One more file is dragged in (Windows names them one by one). True
    /// when what is shown changed.
    pub fn drag_over(&mut self, path: &Path) -> bool {
        self.let_go = None;
        let dragged = match self.dragged {
            Some(_) => Dragged::Several,
            None if is_known_media(path) => Dragged::Media,
            None => Dragged::Other,
        };
        self.dragged.replace(dragged) != Some(dragged)
    }

    /// The drag left. True when what is shown changed.
    pub fn drag_left(&mut self) -> bool {
        self.let_go = None;
        self.dragged.take().is_some()
    }

    /// The mouse moved in the window, so nothing is held over it: the sign
    /// goes, and the drop may still come. True when what is shown changed.
    pub fn mouse_moved(&mut self) -> bool {
        let dragged = self.dragged.take();
        self.let_go = dragged.or(self.let_go);
        dragged.is_some()
    }

    /// A drop now would end a drag the page saw come in.
    pub fn awaits_drop(&self) -> bool {
        self.dragged.or(self.let_go).is_some()
    }

    /// The first file of a drop, which ends the drag. Gives the choice to
    /// look at on the disk ([`Self::dropped`] hears the answer), or `None`
    /// when the drop is refused already.
    pub fn drop_first(&mut self) -> Option<u64> {
        let let_go = self.let_go.take();
        let dragged = self.dragged.take().or(let_go)?;
        let refusal = if self.busy {
            DROP_BUSY
        } else if dragged == Dragged::Several {
            DROP_SEVERAL
        } else {
            self.choice += 1;
            return Some(self.choice);
        };
        self.refuse(refusal);
        None
    }

    /// The one file dropped, looked at: taken, or refused in plain words. An
    /// answer older than what the field was given since goes unheard.
    pub fn dropped(&mut self, choice: u64, path: &Path, is_folder: bool) {
        if choice != self.choice {
            return;
        }
        if self.busy {
            self.refuse(DROP_BUSY);
        } else if is_folder {
            self.refuse(DROP_FOLDER);
        } else if !is_known_media(path) {
            self.refuse(unknown_type(path));
        } else {
            self.choose(path);
        }
    }

    /// The sign over the page while something is dragged over it.
    pub fn drop_sign(&self) -> Option<DropSign> {
        let sign = |welcome, title, detail| DropSign {
            welcome,
            title,
            detail,
        };
        Some(match self.dragged? {
            _ if self.busy => sign(
                false,
                "Scribe is still transcribing a file",
                "Drop the next one when it is done.",
            ),
            Dragged::Media => sign(
                true,
                "Drop the file here",
                "Then press Transcribe to turn it into text.",
            ),
            Dragged::Several => sign(
                false,
                "One file at a time",
                "Drop just one audio or video file.",
            ),
            Dragged::Other => sign(
                false,
                "Scribe does not know this type",
                "If this is audio or video, type its path or use Browse.",
            ),
        })
    }

    /// Transcribe (or Enter in the field): the trimmed path to transcribe,
    /// or `None` when there is none or one already runs. The last result,
    /// error and saved line go.
    pub fn start(&mut self) -> Option<String> {
        if !self.can_start() {
            return None;
        }
        let path = self.path.trim().to_string();
        self.remember_folder(&typed_path(&path));
        self.busy = true;
        self.error = None;
        self.refused = None;
        self.result = None;
        self.saved_path = None;
        self.copied = false;
        // A save of the last result may still be writing; its answer
        // belongs to that result and is dropped, so Save waits for nothing.
        self.saving = false;
        self.generation += 1;
        Some(path)
    }

    pub fn finished(&mut self, path: String, answer: Result<FileText, CommandError>) {
        self.busy = false;
        self.refused = None;
        match answer {
            Ok(result) => {
                self.result = Some(result);
                self.result_path = path;
            }
            Err(error) => self.fail(&error),
        }
    }

    /// Copy: the generation asked in and the text to put on the clipboard.
    pub fn copy(&self) -> Option<(u64, String)> {
        self.result
            .as_ref()
            .map(|r| (self.generation, r.text.clone()))
    }

    /// The clipboard answered a Copy asked in `generation`; an answer for
    /// an older result than the one shown is dropped.
    pub fn copied(&mut self, generation: u64, answer: Result<(), CommandError>) {
        if generation != self.generation {
            return;
        }
        match answer {
            Ok(()) => self.copied = true,
            Err(error) => self.fail(&error),
        }
    }

    /// Save: the generation asked in, the source path and the text, or
    /// `None` while a save runs.
    pub fn save(&mut self) -> Option<(u64, String, String)> {
        let result = self.result.as_ref()?;
        if self.saving {
            return None;
        }
        let save = (
            self.generation,
            self.result_path.clone(),
            result.text.clone(),
        );
        self.saving = true;
        self.error = None;
        self.refused = None;
        Some(save)
    }

    /// The engine answered a Save asked in `generation`; an answer for an
    /// older result than the one shown is dropped.
    pub fn saved(&mut self, generation: u64, answer: Result<String, CommandError>) {
        if generation != self.generation {
            return;
        }
        self.saving = false;
        match answer {
            Ok(path) => self.saved_path = Some(path),
            Err(error) => self.fail(&error),
        }
    }
}
