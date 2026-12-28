#![forbid(unsafe_code)]
//! The sentence a page shows for a refused command.
//!
//! Every page and the update card show a [`CommandError`] through
//! [`friendly_message`]. The texts live here once, in [`FRIENDLY`]; a test
//! reads the engine's source and fails on an error that has neither a
//! sentence here nor a message of its own. The table began as a copy of the
//! Tauri app's (`app/src/backend.ts`), which may differ.

use scribe_core::error::CommandError;

/// What is shown when an error has neither a mapped code, a message nor a
/// code. Today's page shows "[object Object]" for such an error, which the
/// engine never sends; the native shell says something readable instead.
pub const NOTHING_TO_SHOW: &str = "Something went wrong.";

/// The engine codes with a sentence of their own, shown in place of the
/// engine's message.
pub const FRIENDLY: [(&str, &str); 21] = [
    (
        "no_microphone_selected",
        "Choose a microphone before recording, or switch back to the default input device.",
    ),
    (
        "microphone_permission_denied",
        "Windows denied microphone access. Enable microphone permission for Scribe in Windows privacy settings.",
    ),
    (
        "microphone_unavailable",
        "The selected microphone is unavailable. Reconnect it or choose another input device.",
    ),
    (
        "recording_failed",
        "Recording failed. Check the selected microphone, then try again.",
    ),
    (
        "recording_not_active",
        "No recording is currently active. Start a new dictation first.",
    ),
    (
        "recording_not_transcribable",
        "This recording cannot be transcribed. Record again and let the capture finish normally.",
    ),
    (
        "audio_too_short",
        "The recording was too short. Hold the hotkey a little longer and try again.",
    ),
    (
        "whisper_model_missing",
        "The speech model you chose is missing. Download it again, or choose another model, on the Models & language page.",
    ),
    (
        "missing_whisper_executable",
        "The bundled whisper.cpp executable is missing. Install a build that includes resources/bin/windows/whisper-cli.exe.",
    ),
    (
        "whisper_transcription_failed",
        "Whisper transcription failed. Try again or choose another model.",
    ),
    (
        "empty_transcript",
        "Whisper returned an empty transcript. The previous Last Transcript Buffer was preserved.",
    ),
    (
        "model_download_failed",
        "Model download failed. Check your connection and retry the download.",
    ),
    (
        "model_checksum_mismatch",
        "The downloaded model failed verification. Delete it and retry the download.",
    ),
    (
        "model_download_in_progress",
        "That model is already downloading. Wait for it to finish or cancel it first.",
    ),
    (
        "autostart_failed",
        "Windows rejected the startup registration, so Launch at startup was not changed. Try again or check Windows startup settings.",
    ),
    (
        "autostart_dev_build",
        "This is a development build, so Launch at startup was not changed. Install Scribe to use it.",
    ),
    (
        "hotkey_registration_failed",
        "Could not register the hotkey. Another app may be using it; choose a different shortcut.",
    ),
    (
        "paste_failed",
        "Paste failed. Focus the target app and try again, or switch paste method in Settings.",
    ),
    (
        "clipboard_restore_failed",
        "The transcript was pasted, but clipboard restore failed. Check your clipboard contents before continuing.",
    ),
    (
        "app_database_error",
        "Scribe could not access its local database. Restart the app; if it persists, inspect the app data folder.",
    ),
    (
        "app_data_dir_unavailable",
        "Scribe could not locate its app data folder. Check Windows profile permissions and restart.",
    ),
];

/// The friendly text for an engine code, when it has one.
pub fn friendly_text(code: &str) -> Option<&'static str> {
    FRIENDLY
        .iter()
        .find(|(known, _)| *known == code)
        .map(|(_, text)| *text)
}

/// What `commandErrorMessage` shows for this error: the friendly text for its
/// code, else its message, else its code (else [`NOTHING_TO_SHOW`]).
///
/// Show errors through this and nowhere else; log only the code.
pub fn friendly_message(error: &CommandError) -> String {
    if let Some(text) = friendly_text(&error.code) {
        text.to_string()
    } else if !error.message.is_empty() {
        error.message.clone()
    } else if !error.code.is_empty() {
        error.code.clone()
    } else {
        NOTHING_TO_SHOW.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every code's text, spelled out a second time on purpose: a change to
    /// the table has to change this list too.
    const PINNED: [(&str, &str); 21] = [
        (
            "no_microphone_selected",
            "Choose a microphone before recording, or switch back to the default input device.",
        ),
        (
            "microphone_permission_denied",
            "Windows denied microphone access. Enable microphone permission for Scribe in Windows privacy settings.",
        ),
        (
            "microphone_unavailable",
            "The selected microphone is unavailable. Reconnect it or choose another input device.",
        ),
        (
            "recording_failed",
            "Recording failed. Check the selected microphone, then try again.",
        ),
        (
            "recording_not_active",
            "No recording is currently active. Start a new dictation first.",
        ),
        (
            "recording_not_transcribable",
            "This recording cannot be transcribed. Record again and let the capture finish normally.",
        ),
        (
            "audio_too_short",
            "The recording was too short. Hold the hotkey a little longer and try again.",
        ),
        (
            "whisper_model_missing",
            "The speech model you chose is missing. Download it again, or choose another model, on the Models & language page.",
        ),
        (
            "missing_whisper_executable",
            "The bundled whisper.cpp executable is missing. Install a build that includes resources/bin/windows/whisper-cli.exe.",
        ),
        (
            "whisper_transcription_failed",
            "Whisper transcription failed. Try again or choose another model.",
        ),
        (
            "empty_transcript",
            "Whisper returned an empty transcript. The previous Last Transcript Buffer was preserved.",
        ),
        (
            "model_download_failed",
            "Model download failed. Check your connection and retry the download.",
        ),
        (
            "model_checksum_mismatch",
            "The downloaded model failed verification. Delete it and retry the download.",
        ),
        (
            "model_download_in_progress",
            "That model is already downloading. Wait for it to finish or cancel it first.",
        ),
        (
            "autostart_failed",
            "Windows rejected the startup registration, so Launch at startup was not changed. Try again or check Windows startup settings.",
        ),
        (
            "autostart_dev_build",
            "This is a development build, so Launch at startup was not changed. Install Scribe to use it.",
        ),
        (
            "hotkey_registration_failed",
            "Could not register the hotkey. Another app may be using it; choose a different shortcut.",
        ),
        (
            "paste_failed",
            "Paste failed. Focus the target app and try again, or switch paste method in Settings.",
        ),
        (
            "clipboard_restore_failed",
            "The transcript was pasted, but clipboard restore failed. Check your clipboard contents before continuing.",
        ),
        (
            "app_database_error",
            "Scribe could not access its local database. Restart the app; if it persists, inspect the app data folder.",
        ),
        (
            "app_data_dir_unavailable",
            "Scribe could not locate its app data folder. Check Windows profile permissions and restart.",
        ),
    ];

    #[test]
    fn every_code_shows_its_pinned_text_whatever_the_engine_said() {
        assert_eq!(FRIENDLY, PINNED);
        for (code, text) in PINNED {
            let error = CommandError::new(code, "the engine's own words");
            assert_eq!(friendly_message(&error), text, "{code}");
            let bare = CommandError::new(code, "");
            assert_eq!(friendly_message(&bare), text, "{code} without a message");
        }
    }

    #[test]
    fn an_unmapped_code_falls_back_to_the_message_then_the_code() {
        let with_message = CommandError::new("disk_full", "The disk is full.");
        assert_eq!(friendly_message(&with_message), "The disk is full.");
        let code_only = CommandError::new("disk_full", "");
        assert_eq!(friendly_message(&code_only), "disk_full");
        let nothing = CommandError::new("", "");
        assert_eq!(friendly_message(&nothing), NOTHING_TO_SHOW);
        let message_only = CommandError::new("", "Just words.");
        assert_eq!(friendly_message(&message_only), "Just words.");
    }

    #[test]
    fn every_code_is_there_once_with_a_sentence_of_its_own() {
        for (index, (code, text)) in FRIENDLY.iter().enumerate() {
            assert!(!text.is_empty(), "{code} has no text");
            for (other, other_text) in &FRIENDLY[..index] {
                assert_ne!(other, code, "{code} appears twice");
                assert_ne!(other_text, text, "{other} and {code} say the same");
            }
        }
    }

    /// The Rust files under `folder`, folders inside it included.
    fn rust_files(folder: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        let entries = std::fs::read_dir(folder)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", folder.display()));
        for entry in entries {
            let path = entry.expect("a folder entry").path();
            if path.is_dir() {
                rust_files(&path, found);
            } else if path.extension().is_some_and(|e| e == "rs") {
                found.push(path);
            }
        }
    }

    /// Every error the engine makes says something of its own: its code has
    /// a sentence in [`FRIENDLY`], or it carries a message. A bare code would
    /// reach the page as `like_this`. Read from the engine's source, where
    /// each error is a `CommandError::new("code", message)`; one whose code
    /// is worked out at run time is not seen here.
    #[test]
    fn every_engine_error_has_a_message() {
        let engine =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/scribe-core/src");
        let mut files = Vec::new();
        rust_files(&engine, &mut files);
        let mut codes = std::collections::BTreeSet::new();
        for file in files {
            let source = std::fs::read_to_string(&file)
                .unwrap_or_else(|e| panic!("cannot read {}: {e}", file.display()));
            for call in ["CommandError::new(", "Self::new("] {
                for (at, _) in source.match_indices(call) {
                    let Some(rest) = source[at + call.len()..].trim_start().strip_prefix('"')
                    else {
                        continue;
                    };
                    let Some((code, rest)) = rest.split_once('"') else {
                        continue;
                    };
                    let Some(message) = rest.trim_start().strip_prefix(',') else {
                        continue;
                    };
                    let message = message.trim_start();
                    let bare = message.starts_with("\"\"") || message.starts_with("String::new()");
                    assert!(
                        !bare || friendly_text(code).is_some(),
                        "{code} ({}) has no sentence in FRIENDLY and no message",
                        file.display()
                    );
                    codes.insert(code.to_string());
                }
            }
        }
        // Far fewer means the reading broke, not that the errors went.
        assert!(codes.len() >= 80, "only {} codes were read", codes.len());
    }
}
