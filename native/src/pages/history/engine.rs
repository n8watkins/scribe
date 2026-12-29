//! What the History page asks of the engine: the commands today's History
//! view invokes (`app/src/views/History.tsx` through `app/src/backend.ts`),
//! and nothing else. [`CoreHistory`] is the real engine, each call the body
//! of the Tauri command it stands for (`app/src-tauri/src/commands/data.rs`,
//! `output.rs`, `sync.rs`); a proof run gets the fixture engine
//! (`fixtures::FixtureHistory`) and the tests their own.

use chrono::{DateTime, Utc};
#[cfg(not(target_arch = "wasm32"))]
use scribe_core::assistants::suggestions;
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

// Fixing a word (`scribe_core::assistants::suggestions`), in types of the
// page's own: the web demo has no such module.

/// Words in an entry's text, to change just these.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// Where they begin, in bytes.
    pub start: usize,
    pub text: String,
}

/// What writing a fix every time would do.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EveryTime {
    /// It is a rule already: there is nothing to ask.
    pub is_rule: bool,
    /// It would have changed this many of the last `of` dictations.
    pub changed: u32,
    pub of: u32,
    /// What to look at before saying yes, a sentence each.
    pub warnings: Vec<String>,
}

/// An approved rule that can have written a word.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WrittenBy {
    pub suggestion_id: String,
    pub heard: String,
    pub written: String,
    pub place: Place,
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
    /// `clear_transcript_history` ("Clear all" on Dictations): what was
    /// there when the user agreed to it, at `confirmed`.
    fn clear_history(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError>;
    /// `clear_notes`, the same.
    fn clear_notes(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError>;
    /// `get_transcript_audio`: the clip's WAV bytes (today's view gets them
    /// as base64 for the browser's player).
    fn clip(&self, id: &str) -> Result<Vec<u8>, CommandError>;
    /// The clip on the clipboard as a file. Not in the Tauri app.
    fn copy_audio(&self, id: &str) -> Result<(), CommandError>;
    /// `combine_transcripts`, with today's separator.
    fn combine(&self, ids: &[String]) -> Result<String, CommandError>;
    /// `save_combined_transcript`.
    fn save_combined(&self, text: &str) -> Result<(), CommandError>;
    /// `analyze_note`: the transcript with its new analysis.
    fn analyze(&self, id: &str) -> Result<Transcript, CommandError>;
    /// The combine preview's Copy (`navigator.clipboard.writeText` today):
    /// an ordinary clipboard write.
    fn copy_text(&self, text: &str) -> Result<(), CommandError>;
    /// Writes `written` in place of these words, in this entry only.
    fn fix(&self, id: &str, place: &Place, written: &str) -> Result<Transcript, CommandError>;
    /// What writing it every time would do; the error `not_a_replacement`
    /// when these two can't be a rule.
    fn preview(&self, heard: &str, written: &str) -> Result<EveryTime, CommandError>;
    /// The fix becomes a rule.
    fn every_time(&self, id: &str, heard: &str, written: &str) -> Result<(), CommandError>;
    /// The rules that can have written the word at `at`, in bytes.
    fn written_by(&self, id: &str, at: usize) -> Result<Vec<WrittenBy>, CommandError>;
    /// Puts back what was heard; true when that turned the rule off.
    fn put_back(&self, id: &str, word: &WrittenBy) -> Result<(Transcript, bool), CommandError>;
    /// Turns a rule on again.
    fn turn_on(&self, suggestion_id: &str) -> Result<(), CommandError>;
}

pub use scribe_core::db::transcript_audio_missing;

/// The real engine's answers.
pub struct CoreHistory(pub Core);

// Not in the web demo (`native/web-demo`), which has no engine.
#[cfg(not(target_arch = "wasm32"))]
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
        data_hygiene::delete_transcript(self.0.backend(), id)
    }

    fn clear_history(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError> {
        data_hygiene::clear_history_confirmed(self.0.backend(), confirmed)
    }

    fn clear_notes(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError> {
        data_hygiene::clear_notes_confirmed(self.0.backend(), confirmed)
    }

    fn clip(&self, id: &str) -> Result<Vec<u8>, CommandError> {
        output::transcript_audio(&self.0, id)
    }

    fn copy_audio(&self, id: &str) -> Result<(), CommandError> {
        output::copy_transcript_audio(&self.0, id).map(|_| ())
    }

    fn combine(&self, ids: &[String]) -> Result<String, CommandError> {
        self.0.backend().db()?.combine_transcripts(ids, "\n\n")
    }

    fn save_combined(&self, text: &str) -> Result<(), CommandError> {
        data_hygiene::save_combined_transcript(self.0.backend(), text).map(|_| ())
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

    fn fix(&self, id: &str, place: &Place, written: &str) -> Result<Transcript, CommandError> {
        suggestions::fix(&self.0, id, &place.into(), written)
    }

    fn preview(&self, heard: &str, written: &str) -> Result<EveryTime, CommandError> {
        let preview = suggestions::preview(&self.0, heard, written)?;
        Ok(EveryTime {
            is_rule: preview.is_rule,
            changed: preview.replay.changed,
            of: preview.replay.of,
            warnings: preview.warnings.iter().map(|w| w.text()).collect(),
        })
    }

    fn every_time(&self, id: &str, heard: &str, written: &str) -> Result<(), CommandError> {
        suggestions::every_time(&self.0, id, heard, written, Utc::now()).map(|_| ())
    }

    fn written_by(&self, id: &str, at: usize) -> Result<Vec<WrittenBy>, CommandError> {
        let found = suggestions::written_by(&self.0, id, at)?;
        Ok(found
            .into_iter()
            .map(|word| WrittenBy {
                suggestion_id: word.suggestion_id,
                heard: word.heard,
                written: word.written,
                place: Place {
                    start: word.place.start,
                    text: word.place.text,
                },
            })
            .collect())
    }

    fn put_back(&self, id: &str, word: &WrittenBy) -> Result<(Transcript, bool), CommandError> {
        let word = suggestions::WrittenBy {
            suggestion_id: word.suggestion_id.clone(),
            heard: word.heard.clone(),
            written: word.written.clone(),
            place: (&word.place).into(),
        };
        let done = suggestions::put_back(&self.0, id, &word, Utc::now())?;
        Ok((done.transcript, done.rule_is_off))
    }

    fn turn_on(&self, suggestion_id: &str) -> Result<(), CommandError> {
        suggestions::approve(&self.0, &[suggestion_id.to_string()], Utc::now()).map(|_| ())
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl From<&Place> for suggestions::Place {
    fn from(place: &Place) -> Self {
        Self {
            start: place.start,
            text: place.text.clone(),
        }
    }
}
