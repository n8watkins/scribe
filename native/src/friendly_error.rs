#![forbid(unsafe_code)]
//! The sentence a page shows for a refused command: today's
//! `commandErrorMessage` (`app/src/backend.ts`), on Windows.
//!
//! Every page and the update card show a [`CommandError`] through
//! [`friendly_message`]. The texts live here once, in [`FRIENDLY`]; a test
//! reads `backend.ts` and fails when a code or its Windows text there is
//! missing from this table or differs, so the two cannot drift.

use scribe_core::error::CommandError;

/// What is shown when an error has neither a mapped code, a message nor a
/// code. Today's page shows "[object Object]" for such an error, which the
/// engine never sends; the native shell says something readable instead.
pub const NOTHING_TO_SHOW: &str = "Something went wrong.";

/// The 21 engine codes `friendlyCommandErrorMessage` maps, in `backend.ts`
/// order, with the text it shows on Windows.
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
        "The selected speech model is missing. Re-download the model or choose another downloaded model.",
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
            "The selected speech model is missing. Re-download the model or choose another downloaded model.",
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
    fn the_codes_are_unique() {
        for (index, (code, _)) in FRIENDLY.iter().enumerate() {
            assert!(
                FRIENDLY[..index].iter().all(|(other, _)| other != code),
                "{code} appears twice"
            );
        }
    }

    /// The text of a string literal (`"..."` or a template) starting at the
    /// first quote at or after `from`.
    fn literal_after(source: &str, from: usize) -> String {
        let rest = &source[from..];
        let start = rest.find(['"', '`']).expect("a string literal follows");
        let quote = rest.as_bytes()[start] as char;
        let body = &rest[start + 1..];
        let end = body.find(quote).expect("the literal ends");
        body[..end].to_string()
    }

    /// The `friendlyCommandErrorMessage` map of `backend.ts`, cut into
    /// `(code, text of that entry)` pieces.
    ///
    /// Also returns the whisper program's path on Windows, read from the
    /// `whisperCli` line above the map. A line of the map that is not an
    /// entry key, a closing bracket or a deeper line of an entry fails the
    /// test, so a quoted key or one with a dash cannot be skipped silently.
    fn typescript_entries() -> (Vec<(String, String)>, String) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../app/src/backend.ts");
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
        let function = source
            .find("function friendlyCommandErrorMessage")
            .expect("backend.ts still has friendlyCommandErrorMessage");
        let body = &source[function..];
        let map_start = body.find("const messages").expect("the messages map");
        // `const whisperCli =\n currentPlatform() === "windows" ? "<Windows>" : ...`
        let before_map = &body[..map_start];
        let cli = before_map
            .find("const whisperCli")
            .expect("backend.ts still builds whisperCli");
        let question = before_map[cli..]
            .find("? ")
            .expect("whisperCli still picks its Windows path with `? `");
        let whisper_cli = literal_after(before_map, cli + question);

        let map = &body[map_start..];
        let map_end = map.find("\n  };").expect("the messages map ends");
        let map = &map[..map_end];

        let mut entries: Vec<(String, String)> = Vec::new();
        for line in map.lines().skip(1) {
            if line.trim().is_empty() {
                continue;
            }
            // An entry's key sits at four spaces; the Windows/macOS/Linux
            // lines inside one sit deeper.
            let rest = line
                .strip_prefix("    ")
                .unwrap_or_else(|| panic!("cannot read this line of the messages map: {line}"));
            if rest.starts_with(' ') || rest.starts_with('}') {
                let last = entries
                    .last_mut()
                    .unwrap_or_else(|| panic!("a continuation line before any entry: {line}"));
                last.1.push('\n');
                last.1.push_str(line);
                continue;
            }
            let (key, after) = rest
                .split_once(':')
                .unwrap_or_else(|| panic!("cannot read this line of the messages map: {line}"));
            assert!(
                !key.is_empty() && key.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
                "cannot read the key of this line of the messages map: {line}"
            );
            entries.push((key.to_string(), after.to_string()));
        }
        (entries, whisper_cli)
    }

    /// The text `backend.ts` shows on Windows for one entry.
    fn windows_text(entry: &str, whisper_cli: &str) -> String {
        let text = if let Some(at) = entry.find("windows:") {
            literal_after(entry, at)
        } else if let Some(at) = entry.find("? ") {
            // `currentPlatform() === "windows" ? "<Windows>" : "<other>"`
            literal_after(entry, at)
        } else {
            literal_after(entry, 0)
        };
        text.replace("${whisperCli}", whisper_cli)
    }

    #[test]
    fn the_table_matches_the_web_view_source() {
        let (entries, whisper_cli) = typescript_entries();
        let ts_codes: Vec<&str> = entries.iter().map(|(code, _)| code.as_str()).collect();
        let rust_codes: Vec<&str> = FRIENDLY.iter().map(|(code, _)| *code).collect();
        assert_eq!(
            ts_codes, rust_codes,
            "backend.ts and friendly_error.rs map different codes (or in another order)"
        );
        for ((code, text), (ts_code, entry)) in FRIENDLY.iter().zip(&entries) {
            assert_eq!(code, ts_code);
            assert_eq!(
                *text,
                windows_text(entry, &whisper_cli),
                "the Windows text of {code} differs from backend.ts"
            );
        }
    }
}
