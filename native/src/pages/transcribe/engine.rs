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

use scribe_core::{core::Core, error::CommandError, file_transcribe};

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
}

/// The real engine's answers.
pub struct CoreTranscribe(pub Core);

impl TranscribeEngine for CoreTranscribe {
    fn transcribe(&self, path: &str) -> Result<FileText, CommandError> {
        let result = file_transcribe::transcribe_file(&self.0, path)?;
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
}
