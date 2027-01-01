//! Takes the engine's types the web demo needs out of the engine's own
//! source (`crates/scribe-core/src`), by name, at every build: so the
//! demo's copies are the engine's definitions, never a hand-kept copy that
//! could drift. Each entry of [`PICKS`] names a file and the items wanted
//! from it; `impl X` takes every `impl` block whose type is `X` (inherent
//! and trait impls). An item that is gone fails the build, and so does an
//! item that now needs something the demo has not taken.
//!
//! The modules that are free of the engine's runtime as a whole (settings,
//! transcripts, the app state, models, errors) are not picked here:
//! `src/lib.rs` compiles those files whole.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// (module, file, items).
const PICKS: &[(&str, &str, &[&str])] = &[
    (
        "audio",
        "audio.rs",
        &[
            "AudioLevelEvent",
            "RecordingSessionInfo",
            "RecordingResult",
            "RecordingResultStatus",
            "RecordingErrorEvent",
            "start_cue_played_by_default",
        ],
    ),
    ("assistants", "assistants/store.rs", &["Action", "Activity"]),
    // The engine's error, without its conversion from the database's
    // (`DROPPED`).
    ("error", "error.rs", &["CommandError", "impl CommandError"]),
    (
        "dictation",
        "dictation.rs",
        &[
            "DictationResult",
            "DictationEmptyPayload",
            "DictationSaveFailedPayload",
            "DictationStatus",
        ],
    ),
    (
        "events",
        "events.rs",
        &[
            "UPDATE_STATE_EVENT",
            "HotkeyRegistrationFailedPayload",
            "NavigatePayload",
            "RecordingNotePayload",
            "CoreEvent",
        ],
    ),
    // Whether all-day listening is set up.
    ("ambient", "ambient/mod.rs", &["is_set_up"]),
    // What it is doing, which the engine tells with an event.
    (
        "shown",
        "ambient/shown.rs",
        &["Mark", "Main", "Shown", "Asking", "Question"],
    ),
    // What it asks about calls, and the one it records.
    (
        "on_calls",
        "ambient/on_calls.rs",
        &[
            "Calls",
            "CallQuestion",
            "CallAnswer",
            "Choice",
            "Recording",
            "Notice",
            "NoticeKind",
        ],
    ),
    (
        "hotkeys",
        "hotkeys.rs",
        &[
            "HotkeyAction",
            "impl HotkeyAction",
            "HOTKEY_ACTIONS",
            "actions",
            "HotkeyStatus",
            "PortalState",
            "HotkeyBindingStatus",
            "HotkeyRegistrationFailure",
            "LISTENING_NOT_SET_UP",
        ],
    ),
    (
        "hotkey_uses",
        "hotkey_uses.rs",
        &["HotkeyUse", "HotkeyUseCount", "HotkeyUses"],
    ),
    ("incremental", "incremental.rs", &["PartialTranscriptEvent"]),
    ("letter_keys", "letter_keys.rs", &["Works"]),
    (
        "mic_check",
        "mic_check.rs",
        &["MicOff", "impl MicOff", "MicrophoneOffPayload"],
    ),
    (
        "model_manager",
        "model_manager.rs",
        &["ModelDownloadProgress"],
    ),
    (
        "output",
        "output.rs",
        &[
            "ClipboardPreservation",
            "OutputAction",
            "OutputStatus",
            "OutputResult",
            "OutputStartedPayload",
            "OutputFailedPayload",
        ],
    ),
    (
        "process_info",
        "process_info.rs",
        &["ProcessMemory", "impl ProcessMemory"],
    ),
    (
        "replacements_file",
        "replacements_file.rs",
        &[
            "REPLACEMENTS_CHANGED_EVENT",
            "READ_FAILED",
            "AddReport",
            "ReplacementsInfo",
        ],
    ),
    (
        "send_voice",
        "send_voice.rs",
        &["VoiceSendEvent", "NoVoice", "impl NoVoice"],
    ),
    ("gpu", "gpu.rs", &["GpuProbe", "VulkanDevice"]),
    ("db", "db.rs", &["transcript_audio_missing"]),
    ("settings_store", "settings_store.rs", &["merge_patch"]),
    (
        "updates",
        "updates.rs",
        &[
            "UpdateSnapshot",
            "UpdateActivity",
            "UpdateCheckResult",
            "AvailableUpdate",
            "ManualReason",
        ],
    ),
    (
        "usage_stats",
        "usage_stats.rs",
        &[
            "Kind",
            "impl Kind",
            "Sent",
            "impl Sent",
            "DayTotal",
            "UsageStats",
            "DictatedDays",
        ],
    ),
];

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let engine = manifest.join("../../../crates/scribe-core/src");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    for (module, file, items) in PICKS {
        let path = engine.join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        let text = pick(&path, items);
        std::fs::write(out.join(format!("{module}.rs")), text).expect("OUT_DIR is writable");
    }
}

fn pick(path: &Path, wanted: &[&str]) -> String {
    let source = std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("{} is readable: {error}", path.display()));
    let file = syn::parse_file(&source)
        .unwrap_or_else(|error| panic!("{} parses: {error}", path.display()));
    let mut found = vec![false; wanted.len()];
    let mut kept = Vec::new();
    for item in file.items {
        let Some(name) = name_of(&item) else { continue };
        if converts_from_dropped(&item) {
            continue;
        }
        if let Some(i) = wanted.iter().position(|w| *w == name) {
            found[i] = true;
            kept.push(item);
        }
    }
    let missing: Vec<&str> = wanted
        .iter()
        .zip(&found)
        .filter(|(_, found)| !**found)
        .map(|(w, _)| *w)
        .collect();
    assert!(
        missing.is_empty(),
        "{} no longer has {}: update PICKS in native/web-demo/engine/build.rs",
        path.display(),
        missing.join(", ")
    );
    let mut text = String::new();
    writeln!(
        text,
        "// Taken from {} by native/web-demo/engine/build.rs. Do not edit.",
        path.file_name().unwrap().to_string_lossy()
    )
    .unwrap();
    // As tokens, one item a line: the compiler reads it, nobody edits it.
    for item in kept {
        use quote::ToTokens;
        writeln!(text, "{}", item.to_token_stream()).unwrap();
    }
    text
}

/// The engine's runtime crates the demo does not link: a trait impl that
/// names one (`impl From<rusqlite::Error> for CommandError`) is left out.
const DROPPED: &[&str] = &["rusqlite", "reqwest", "keyring"];

fn converts_from_dropped(item: &syn::Item) -> bool {
    let syn::Item::Impl(block) = item else {
        return false;
    };
    let Some((_, path, _)) = &block.trait_ else {
        return false;
    };
    let text = quote_path(path);
    DROPPED
        .iter()
        .any(|name| text.contains(&format!("{name}::")))
}

fn quote_path(path: &syn::Path) -> String {
    use quote::ToTokens;
    path.to_token_stream().to_string().replace(' ', "")
}

/// The name an item is picked by: its own, or `impl X` for an impl block.
fn name_of(item: &syn::Item) -> Option<String> {
    Some(match item {
        syn::Item::Struct(s) => s.ident.to_string(),
        syn::Item::Enum(e) => e.ident.to_string(),
        syn::Item::Const(c) => c.ident.to_string(),
        syn::Item::Static(s) => s.ident.to_string(),
        syn::Item::Fn(f) => f.sig.ident.to_string(),
        syn::Item::Type(t) => t.ident.to_string(),
        syn::Item::Impl(i) => match &*i.self_ty {
            syn::Type::Path(p) => format!("impl {}", p.path.segments.last()?.ident),
            _ => return None,
        },
        _ => return None,
    })
}
