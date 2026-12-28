//! What the Transcribe a file page asks of the engine: today's
//! `transcribe_file` and `save_text_file` commands
//! (`app/src-tauri/src/commands/audio.rs`), whose bodies are the engine's
//! own `scribe_core::file_transcribe`, and the clipboard write today's page
//! does in the web view (`navigator.clipboard.writeText`). [`CoreTranscribe`]
//! is the real engine; a proof run gets the fixture engine
//! (`fixtures::FixtureTranscribe`) and the tests their own.
//!
//! Nothing here goes to the history: today's file transcription is not
//! saved as a transcript, and neither is this one.

use std::path::{Path, PathBuf};
#[cfg(any(windows, test))]
use std::time::Duration;

use scribe_core::{
    core::{CoreCell, CoreLookup},
    error::CommandError,
    file_transcribe,
};

/// A finished transcription: its text and how long it took.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileText {
    pub text: String,
    pub latency_ms: u32,
}

/// The engine's commands behind the page. Every call blocks; the page runs
/// each on a thread of its own (`TranscribeController`).
pub trait TranscribeEngine: Send + Sync + 'static {
    /// `transcribe_file`: the file at `path` (as typed; the engine trims
    /// it) to text. Long files take minutes.
    fn transcribe(&self, path: &str) -> Result<FileText, CommandError>;
    /// `save_text_file`: writes `text` to `<path>.txt`; the path written.
    fn save_text(&self, path: &str, text: &str) -> Result<String, CommandError>;
    /// Copy: an ordinary clipboard write.
    fn copy_text(&self, text: &str) -> Result<(), CommandError>;
    /// Browse: the system's file dialog, owned by the main window `parent`
    /// and starting in `folder`; `None` when it was closed with no file.
    fn pick_file(
        &self,
        parent: Option<isize>,
        folder: Option<&Path>,
    ) -> Result<Option<PathBuf>, CommandError>;
}

/// The real engine's answers. It holds the engine weakly (the shell's
/// [`CoreCell`]) and looks it up for each transcription, so a page kept for
/// the shell's life never keeps the engine from shutting down.
pub struct CoreTranscribe {
    cell: CoreCell,
}

impl CoreTranscribe {
    pub fn new(cell: CoreCell) -> Self {
        Self { cell }
    }
}

impl TranscribeEngine for CoreTranscribe {
    fn transcribe(&self, path: &str) -> Result<FileText, CommandError> {
        let core = match self.cell.lookup() {
            CoreLookup::Ready(core) => core,
            CoreLookup::NotFilled => {
                return Err(CommandError::new(
                    "engine_starting",
                    "Scribe is still starting. Try again in a moment.",
                ));
            }
            CoreLookup::Gone => {
                return Err(CommandError::new(
                    "engine_stopped",
                    "Scribe is closing, so it cannot transcribe the file.",
                ));
            }
        };
        let result = file_transcribe::transcribe_file(&core, path)?;
        Ok(FileText {
            text: result.text,
            latency_ms: result.latency_ms,
        })
    }

    fn save_text(&self, path: &str, text: &str) -> Result<String, CommandError> {
        file_transcribe::save_text_file(path, text)
    }

    fn copy_text(&self, text: &str) -> Result<(), CommandError> {
        let failed = |error: arboard::Error| {
            CommandError::new(
                "clipboard_write_failed",
                format!("Could not write the clipboard. {error}"),
            )
        };
        arboard::Clipboard::new()
            .map_err(failed)?
            .set_text(text.to_string())
            .map_err(failed)
    }

    fn pick_file(
        &self,
        parent: Option<isize>,
        folder: Option<&Path>,
    ) -> Result<Option<PathBuf>, CommandError> {
        pick_file(parent, folder)
    }
}

/// The longest Browse waits for the last file's folder before it opens
/// without it.
#[cfg(windows)]
const FOLDER_WAIT: Duration = Duration::from_secs(1);

/// Whether `ask` said yes within `limit`. It is asked on a thread of its own,
/// left to end by itself: a network drive that is offline answers only after
/// many seconds, and a mapped one looks like any other drive.
#[cfg(any(windows, test))]
pub(super) fn in_time(limit: Duration, ask: impl FnOnce() -> bool + Send + 'static) -> bool {
    let (say, said) = std::sync::mpsc::channel();
    let asked = std::thread::Builder::new()
        .name("transcribe-folder".into())
        .spawn(move || {
            // Nobody listens once the limit has passed.
            let _ = say.send(ask());
        });
    asked.is_ok() && said.recv_timeout(limit).unwrap_or(false)
}

/// The Windows file dialog, as Words' Import file opens it: on the calling
/// thread (never the interface's), over the main window, which waits under
/// it. It lists the types the engine reads, or every file for one that only
/// ffmpeg may know. With no `folder` yet, or one that is gone or does not answer,
/// Windows opens the folder Scribe's dialogs used last.
#[cfg(windows)]
fn pick_file(
    parent: Option<isize>,
    folder: Option<&Path>,
) -> Result<Option<PathBuf>, CommandError> {
    let media: Vec<&str> = file_transcribe::media_extensions().collect();
    let mut dialog = rfd::FileDialog::new()
        .set_title("Choose a file to transcribe")
        .add_filter("Audio and video files", &media)
        .add_filter("All files", &["*"]);
    if let Some(folder) = folder
        && in_time(FOLDER_WAIT, {
            let folder = folder.to_path_buf();
            move || folder.is_dir()
        })
    {
        dialog = dialog.set_directory(folder);
    }
    if let Some(hwnd) = parent {
        dialog = dialog.set_parent(&crate::win::DialogParent(crate::win::Hwnd(hwnd)));
    }
    Ok(dialog.pick_file())
}

/// The native shell runs on Windows only; elsewhere it builds for its
/// tests, which never reach the dialog.
#[cfg(not(windows))]
fn pick_file(
    _parent: Option<isize>,
    _folder: Option<&Path>,
) -> Result<Option<PathBuf>, CommandError> {
    Err(CommandError::new(
        "open_dialog_unsupported",
        "Choosing a file works on Windows only.",
    ))
}
