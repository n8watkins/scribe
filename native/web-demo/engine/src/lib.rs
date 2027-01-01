//! Scribe's engine types for the web demo (see `Cargo.toml`). Every module
//! here is the engine's own source: whole files where the engine keeps
//! them free of its runtime, and items taken by name from the rest
//! (`build.rs`). The one thing written here is [`core::Core`].
#![allow(dead_code, unused_imports, clippy::all)]

// Whole files: free of the engine's runtime.
#[path = "../../../../crates/scribe-core/src/app_state.rs"]
pub mod app_state;
#[path = "../../../../crates/scribe-core/src/local_day.rs"]
pub mod local_day;
#[path = "../../../../crates/scribe-core/src/models.rs"]
pub mod models;
#[path = "../../../../crates/scribe-core/src/prompt_budget.rs"]
pub mod prompt_budget;
#[path = "../../../../crates/scribe-core/src/settings.rs"]
pub mod settings;
#[path = "../../../../crates/scribe-core/src/speech_engine.rs"]
pub mod speech_engine;
#[path = "../../../../crates/scribe-core/src/stats.rs"]
pub mod stats;
#[path = "../../../../crates/scribe-core/src/text_replace.rs"]
pub mod text_replace;
#[path = "../../../../crates/scribe-core/src/transcript.rs"]
pub mod transcript;

/// The engine itself is not in the demo: `Core` has no value, so the
/// shell's adapters onto the real engine (`CoreHistory(Core)` and the like)
/// still compile but can never be made. The demo's pages run on the
/// shell's own fixture engines instead.
pub mod core {
    #[derive(Clone)]
    pub enum Core {}
}

// Items taken by name from the engine's runtime files (`build.rs`).
pub mod error {
    use serde::Serialize;
    include!(concat!(env!("OUT_DIR"), "/error.rs"));
}

pub mod audio {
    use chrono::{DateTime, Utc};
    use serde::{Deserialize, Serialize};

    use crate::mic_check::MicOff;
    use crate::transcript::RecordingTimes;
    include!(concat!(env!("OUT_DIR"), "/audio.rs"));
}

pub mod assistants {
    use chrono::{DateTime, NaiveDate, Utc};
    use serde::Serialize;
    include!(concat!(env!("OUT_DIR"), "/assistants.rs"));
}

pub mod dictation {
    use chrono::{DateTime, Utc};
    use serde::Serialize;

    use crate::audio::{RecordingResult, RecordingResultStatus};
    use crate::output::OutputResult;
    use crate::transcript::Transcript;
    include!(concat!(env!("OUT_DIR"), "/dictation.rs"));
}

pub mod events {
    use serde::Serialize;

    use crate::{
        ambient::{on_calls::Calls, shown::Shown},
        app_state::AppStateSnapshot,
        assistants::Activity,
        audio::{AudioLevelEvent, RecordingErrorEvent, RecordingResult, RecordingSessionInfo},
        dictation::{DictationEmptyPayload, DictationResult, DictationSaveFailedPayload},
        hotkeys::HotkeyRegistrationFailure,
        incremental::PartialTranscriptEvent,
        letter_keys::Works,
        mic_check::MicrophoneOffPayload,
        model_manager::ModelDownloadProgress,
        output::{OutputFailedPayload, OutputResult, OutputStartedPayload},
        replacements_file::ReplacementsInfo,
        send_voice::VoiceSendEvent,
        settings::AppSettings,
        speech_engine::EngineStatus,
        updates::UpdateSnapshot,
    };
    include!(concat!(env!("OUT_DIR"), "/events.rs"));
}

pub mod ambient {
    use crate::settings::AppSettings;
    include!(concat!(env!("OUT_DIR"), "/ambient.rs"));

    pub mod shown {
        use serde::Serialize;
        include!(concat!(env!("OUT_DIR"), "/shown.rs"));
    }

    pub mod on_calls {
        use serde::Serialize;
        use uuid::Uuid;
        include!(concat!(env!("OUT_DIR"), "/on_calls.rs"));
    }
}

pub mod hotkeys {
    use std::str::FromStr;

    use serde::Serialize;

    use crate::error::CommandError;
    use crate::settings::{HotkeySettings, TriggerEdge};
    include!(concat!(env!("OUT_DIR"), "/hotkeys.rs"));

    /// The engine checks a set of shortcuts with the shortcut parser, which
    /// belongs to its hotkey runtime and is not in the demo. The demo
    /// accepts every set: its Hotkeys page shows the sample bindings and
    /// registers nothing.
    pub fn validate_hotkeys(_hotkeys: &HotkeySettings) -> Result<(), CommandError> {
        Ok(())
    }
}

pub mod hotkey_uses {
    use chrono::{DateTime, NaiveDate, Utc};
    use serde::{Deserialize, Serialize};
    include!(concat!(env!("OUT_DIR"), "/hotkey_uses.rs"));
}

pub mod incremental {
    use serde::Serialize;
    include!(concat!(env!("OUT_DIR"), "/incremental.rs"));
}

pub mod letter_keys {
    use serde::Serialize;
    include!(concat!(env!("OUT_DIR"), "/letter_keys.rs"));
}

pub mod mic_check {
    use serde::{Deserialize, Serialize};

    use crate::error::CommandError;
    include!(concat!(env!("OUT_DIR"), "/mic_check.rs"));
}

pub mod model_manager {
    use serde::Serialize;

    use crate::models::ModelStatus;
    include!(concat!(env!("OUT_DIR"), "/model_manager.rs"));
}

pub mod output {
    use serde::{Deserialize, Serialize};

    use crate::settings::{OutputMode, PasteMethod};
    include!(concat!(env!("OUT_DIR"), "/output.rs"));
}

pub mod process_info {
    use serde::{Deserialize, Serialize};
    include!(concat!(env!("OUT_DIR"), "/process_info.rs"));
}

pub mod replacements_file {
    use serde::Serialize;

    use crate::text_replace::TextReplacement;
    include!(concat!(env!("OUT_DIR"), "/replacements_file.rs"));
}

pub mod send_voice {
    use serde::Serialize;
    include!(concat!(env!("OUT_DIR"), "/send_voice.rs"));
}

pub mod gpu {
    use serde::{Deserialize, Serialize};
    include!(concat!(env!("OUT_DIR"), "/gpu.rs"));
}

pub mod db {
    use crate::error::CommandError;
    include!(concat!(env!("OUT_DIR"), "/db.rs"));
}

pub mod settings_store {
    use serde_json::{Map, Value};

    use crate::error::CommandError;
    use crate::settings::AppSettings;
    include!(concat!(env!("OUT_DIR"), "/settings_store.rs"));
}

pub mod updates {
    use chrono::{DateTime, Utc};
    use serde::{Deserialize, Serialize};
    include!(concat!(env!("OUT_DIR"), "/updates.rs"));
}

pub mod usage_stats {
    use std::collections::HashMap;

    use chrono::{DateTime, NaiveDate, Utc};

    use crate::hotkey_uses::HotkeyUses;
    include!(concat!(env!("OUT_DIR"), "/usage_stats.rs"));
}

// Module names the shell's real engine adapters import from; the adapters
// are not compiled into the demo (`#[cfg(not(target_arch = "wasm32"))]` on
// each), so the names only need to exist.
pub mod data_hygiene {}
