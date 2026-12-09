//! What the notices ask of the engine: "Transcribe anyway", the body of
//! today's `transcribe_nothing_heard` command
//! (`app/src-tauri/src/commands/audio.rs`). [`CoreToasts`] is the real
//! engine; the tests get `fixtures::FixtureToasts`.

use scribe_core::{
    core::CoreCell,
    dictation_worker::{DictationCommand, Outcome},
    error::CommandError,
};

use super::model::Transcribed;

pub trait ToastEngine: Send + Sync {
    /// Transcribes the kept "Nothing heard" recording. Blocks: call it off
    /// the interface thread.
    fn transcribe_anyway(&self) -> Result<Transcribed, CommandError>;
}

/// The refusal before the engine runs (the window opens first).
pub fn not_ready() -> CommandError {
    CommandError::new(
        "engine_not_ready",
        "Scribe is still starting. Try again in a moment.",
    )
}

/// The running engine, once it runs.
pub struct CoreToasts(pub CoreCell);

impl ToastEngine for CoreToasts {
    fn transcribe_anyway(&self) -> Result<Transcribed, CommandError> {
        let core = self.0.get().ok_or_else(not_ready)?;
        // On the dictation worker, as today's command, so it never runs
        // beside a dictation.
        match core
            .dictation_worker()
            .call(DictationCommand::TranscribeNothingHeard)?
        {
            Outcome::Transcribed(result) => Ok(Transcribed::Text {
                text: result.transcript.text,
                note: result.transcript.is_note,
            }),
            Outcome::Skipped => Err(CommandError::new(
                "recording_unavailable",
                "Scribe is busy with a dictation. Try again when it is done.",
            )),
            _ => Ok(Transcribed::Nothing),
        }
    }
}
