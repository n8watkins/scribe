//! What the Transcribe a file page shows, decided as today's
//! `FileTranscribeCard` (`app/src/views/Transcribe.tsx`) decides it, with
//! no toolkit in it: the typed path, Transcribe (waiting while one runs),
//! the error line, the result with "Done in", Copy ("Copied") and Save
//! ("Saving...", "Saved to ...").

use scribe_core::error::CommandError;

use super::engine::FileText;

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

/// Today's `commandErrorMessage` (`app/src/backend.ts`) for the codes the
/// file commands can give: its friendly sentence (the Windows one where
/// it differs per system), else the engine's message, else the code.
pub fn error_text(error: &CommandError) -> String {
    let friendly = match error.code.as_str() {
        "whisper_model_missing" => Some(
            "The selected speech model is missing. Re-download the model or choose another downloaded model.",
        ),
        "missing_whisper_executable" => Some(
            "The bundled whisper.cpp executable is missing. Install a build that includes resources/bin/windows/whisper-cli.exe.",
        ),
        "whisper_transcription_failed" => {
            Some("Whisper transcription failed. Try again or choose another model.")
        }
        "empty_transcript" => Some(
            "Whisper returned an empty transcript. The previous Last Transcript Buffer was preserved.",
        ),
        "app_database_error" => Some(
            "Scribe could not access its local database. Restart the app; if it persists, inspect the app data folder.",
        ),
        "app_data_dir_unavailable" => Some(
            "Scribe could not locate its app data folder. Check Windows profile permissions and restart.",
        ),
        _ => None,
    };
    match friendly {
        Some(text) => text.to_string(),
        None if !error.message.is_empty() => error.message.clone(),
        None => error.code.clone(),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TranscribeModel {
    /// What is typed in the path field.
    pub path: String,
    /// A transcription is running: the field and Transcribe wait.
    pub busy: bool,
    pub error: Option<String>,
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
    }

    /// Transcribe (or Enter in the field): the trimmed path to transcribe,
    /// or `None` when there is none or one already runs. The last result,
    /// error and saved line go.
    pub fn start(&mut self) -> Option<String> {
        if !self.can_start() {
            return None;
        }
        let path = self.path.trim().to_string();
        self.busy = true;
        self.error = None;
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
        match answer {
            Ok(result) => {
                self.result = Some(result);
                self.result_path = path;
            }
            Err(error) => self.error = Some(error_text(&error)),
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
            Err(error) => self.error = Some(error_text(&error)),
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
            Err(error) => self.error = Some(error_text(&error)),
        }
    }
}
