//! What the History page asks of the engine: the commands today's History
//! view invokes (`app/src/views/History.tsx` through `app/src/backend.ts`),
//! and nothing else. [`CoreHistory`] is the real engine, each call the body
//! of the Tauri command it stands for (`app/src-tauri/src/commands/data.rs`,
//! `output.rs`, `sync.rs`); a proof run gets the fixture engine
//! (`fixtures::FixtureHistory`) and the tests their own.

use scribe_core::{
    core::Core,
    data_hygiene,
    error::CommandError,
    output,
    transcript::{Transcript, TranscriptSearchResult, TranscriptSort},
};

/// One page of the history, as `search_transcripts` takes it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchQuery {
    /// Trimmed; `None` when empty.
    pub query: Option<String>,
    pub notes_only: bool,
    /// The UTC instant of local midnight on the first day (inclusive).
    pub from: Option<String>,
    /// The UTC instant of local midnight after the last day (exclusive).
    pub to: Option<String>,
    pub sort: TranscriptSort,
    pub limit: u32,
    pub offset: u32,
}

/// The settings the page reads (`data.settings` in today's view).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistorySettings {
    pub history_enabled: bool,
    pub notes_analysis_enabled: bool,
}

impl Default for HistorySettings {
    fn default() -> Self {
        Self {
            history_enabled: true,
            notes_analysis_enabled: false,
        }
    }
}

/// The engine's commands behind the page. Every call blocks; the page runs
/// them on a thread of its own (`HistoryController`).
pub trait HistoryEngine: Send + Sync + 'static {
    fn settings(&self) -> Result<HistorySettings, CommandError>;
    /// `search_transcripts`.
    fn search(&self, query: &SearchQuery) -> Result<TranscriptSearchResult, CommandError>;
    /// `copy_transcript`.
    fn copy(&self, id: &str) -> Result<(), CommandError>;
    /// `paste_transcript` ("Insert into focused app"): the clipboard
    /// restore error, when the paste worked but the clipboard could not be
    /// put back.
    fn paste(&self, id: &str) -> Result<Option<String>, CommandError>;
    /// `open_transcript_externally` ("Open in external editor").
    fn open_externally(&self, id: &str) -> Result<(), CommandError>;
    /// `delete_transcript`.
    fn delete(&self, id: &str) -> Result<(), CommandError>;
    /// `clear_transcript_history` ("Clear all" on Dictations).
    fn clear_history(&self) -> Result<(), CommandError>;
    /// `clear_notes`.
    fn clear_notes(&self) -> Result<(), CommandError>;
    /// `get_transcript_audio`: the clip's WAV bytes (today's view gets them
    /// as base64 for the browser's player).
    fn clip(&self, id: &str) -> Result<Vec<u8>, CommandError>;
    /// `combine_transcripts`, with today's separator.
    fn combine(&self, ids: &[String]) -> Result<String, CommandError>;
    /// `save_combined_transcript`.
    fn save_combined(&self, text: &str) -> Result<(), CommandError>;
    /// `analyze_note`: the transcript with its new analysis.
    fn analyze(&self, id: &str) -> Result<Transcript, CommandError>;
    /// The combine preview's Copy (`navigator.clipboard.writeText` today):
    /// an ordinary clipboard write.
    fn copy_text(&self, text: &str) -> Result<(), CommandError>;
}

pub use scribe_core::db::transcript_audio_missing;

/// The real engine's answers.
pub struct CoreHistory(pub Core);

impl HistoryEngine for CoreHistory {
    fn settings(&self) -> Result<HistorySettings, CommandError> {
        let settings = self.0.backend().db()?.get_settings()?;
        Ok(HistorySettings {
            history_enabled: settings.history_enabled,
            notes_analysis_enabled: settings.notes_analysis_enabled,
        })
    }

    fn search(&self, query: &SearchQuery) -> Result<TranscriptSearchResult, CommandError> {
        self.0.backend().db()?.search_transcripts(
            query.query.as_deref(),
            query.notes_only,
            query.from.as_deref(),
            query.to.as_deref(),
            query.sort,
            query.limit.clamp(1, 100),
            query.offset,
        )
    }

    fn copy(&self, id: &str) -> Result<(), CommandError> {
        output::copy_transcript(&self.0, id).map(|_| ())
    }

    fn paste(&self, id: &str) -> Result<Option<String>, CommandError> {
        output::paste_transcript(&self.0, id).map(|result| result.clipboard_restore_error)
    }

    fn open_externally(&self, id: &str) -> Result<(), CommandError> {
        data_hygiene::open_transcript_externally(&self.0, id)
    }

    fn delete(&self, id: &str) -> Result<(), CommandError> {
        let state = self.0.backend();
        state.db()?.delete_transcript(id)?;
        // "Open in editor" may have left a plain-text copy; it goes with the
        // transcript.
        let _ = std::fs::remove_file(state.dirs().editor_copy(id));
        Ok(())
    }

    fn clear_history(&self) -> Result<(), CommandError> {
        let state = self.0.backend();
        state.set_unsaved_last_transcript(None);
        let db = state.db()?;
        db.clear_transcript_history()?;
        data_hygiene::clear_history_leftovers(&db, state.dirs())
    }

    fn clear_notes(&self) -> Result<(), CommandError> {
        let db = self.0.backend().db()?;
        db.clear_notes()?;
        // A note recording kept after "Nothing heard" goes with the notes.
        scribe_core::nothing_heard::forget_note(self.0.backend().dirs());
        db.vacuum()
    }

    fn clip(&self, id: &str) -> Result<Vec<u8>, CommandError> {
        let path = {
            let db = self.0.backend().db()?;
            let transcript = match db.get_transcript_by_id(id)? {
                Some(transcript) => Some(transcript),
                // With history off the dictation lives only in the Last
                // Transcript Buffer, which can still carry a clip.
                None => db.get_last_transcript()?.filter(|last| last.id == id),
            };
            transcript
                .and_then(|transcript| transcript.audio_path)
                .ok_or_else(transcript_audio_missing)?
        };
        std::fs::read(&path).map_err(|_| transcript_audio_missing())
    }

    fn combine(&self, ids: &[String]) -> Result<String, CommandError> {
        self.0.backend().db()?.combine_transcripts(ids, "\n\n")
    }

    fn save_combined(&self, text: &str) -> Result<(), CommandError> {
        let transcript = Transcript::new_last_buffer(text, None, None, None).ok_or_else(|| {
            CommandError::new(
                "empty_transcript",
                "Cannot save an empty combined transcript.",
            )
        })?;
        let db = self.0.backend().db()?;
        let settings = db.get_settings()?;
        db.save_last_transcript_with_history(&transcript, settings.history_enabled)?;
        // The save trimmed History to its window; the kept "Nothing heard"
        // recording follows the same window.
        scribe_core::nothing_heard::expire(
            self.0.backend().dirs(),
            settings.history_retention_days,
        );
        Ok(())
    }

    fn analyze(&self, id: &str) -> Result<Transcript, CommandError> {
        let state = self.0.backend();
        // Read first and let go of the database before the long request.
        let (settings, transcript) = {
            let db = state.db()?;
            let settings = db.get_settings()?;
            let transcript = db.get_transcript_by_id(id)?.ok_or_else(|| {
                CommandError::new(
                    "transcript_not_found",
                    format!("Transcript {id} was not found in local history."),
                )
            })?;
            (settings, transcript)
        };
        if !settings.notes_analysis_enabled {
            return Err(CommandError::new(
                "note_analysis_disabled",
                "Notes analysis is turned off in Settings.",
            ));
        }
        let outcome = scribe_core::note_analysis::analyze_text(
            &settings.notes_analysis_endpoint,
            &settings.notes_analysis_model,
            &settings.notes_analysis_prompt,
            &transcript.text,
        )?;
        state
            .db()?
            .save_note_analysis(id, &outcome.analysis, &outcome.model)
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
