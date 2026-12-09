//! Engine events that show notices, as the engine sends them, for the
//! tests and the golden pictures.

use scribe_core::{
    audio::{RecordingErrorEvent, RecordingResult, RecordingSessionInfo},
    dictation::{DictationEmptyPayload, DictationResult, DictationSaveFailedPayload},
    events::{CoreEvent, HotkeyRegistrationFailedPayload},
    hotkeys::{HotkeyAction, HotkeyRegistrationFailure},
    mic_check::{MicOff, MicrophoneOffPayload},
    model_manager::ModelDownloadProgress,
    models::ModelStatus,
    output::{OutputFailedPayload, OutputResult},
    settings::AppSettings,
    updates::{AvailableUpdate, UpdateActivity, UpdateSnapshot},
};
use serde_json::json;

pub fn recording_started(microphone: &str, fallback: bool) -> CoreEvent {
    CoreEvent::RecordingStarted(RecordingSessionInfo {
        session_id: "s1".into(),
        microphone_id: "m1".into(),
        microphone_name: microphone.into(),
        sample_rate: 16_000,
        channels: 1,
        started_at: Default::default(),
        max_duration_ms: 60_000,
        is_test_clip: false,
        is_note: false,
        is_transform: false,
        microphone_fallback: fallback,
    })
}

/// `audio://recording-stopped`; `reason` only for `too_short`.
pub fn recording_stopped(status: &str, reason: Option<&str>) -> CoreEvent {
    let result: RecordingResult = serde_json::from_value(json!({
        "sessionId": "s1",
        "status": status,
        "wavPath": null,
        "durationMs": 200,
        "sampleRate": 16000,
        "channels": 1,
        "bitsPerSample": 16,
        "bytesWritten": null,
        "reason": reason,
        "startedAt": "2026-12-08T10:00:00Z",
        "stoppedAt": "2026-12-08T10:00:01Z",
    }))
    .expect("a recording result");
    CoreEvent::RecordingStopped(result)
}

pub fn recording_error(code: &str, message: &str) -> CoreEvent {
    CoreEvent::RecordingError(RecordingErrorEvent {
        code: code.into(),
        message: message.into(),
    })
}

pub fn transcribed(text: &str) -> CoreEvent {
    let result = json!({
        "id": "t1",
        "text": text,
        "createdAt": "2026-12-08T10:00:00Z",
        "durationMs": null,
        "wordCount": 1,
        "characterCount": text.len(),
        "modelId": null,
        "language": null,
        "outputMode": null,
        "pasteMethod": null,
        "transcriptionLatencyMs": null,
    });
    CoreEvent::DictationTranscribed(DictationResult {
        session_id: "s1".into(),
        status: scribe_core::dictation::DictationStatus::Saved,
        transcript: serde_json::from_value(result).expect("a transcript"),
        model_id: "small.en-q5_1".into(),
        duration_ms: 1_000,
        transcription_latency_ms: 100,
    })
}

pub fn model_progress(status: ModelStatus) -> CoreEvent {
    CoreEvent::ModelDownloadProgress(ModelDownloadProgress {
        model_id: "small.en-q5_1".into(),
        bytes_downloaded: 100,
        total_bytes: Some(100),
        percent: Some(100.0),
        status,
    })
}

/// `scribe:output-completed` with `status` (`completed`, `paste_skipped`).
pub fn output(status: &str, message: &str) -> CoreEvent {
    let result: OutputResult = serde_json::from_value(json!({
        "transcriptId": "t1",
        "action": "paste",
        "status": status,
        "outputMode": "auto_paste",
        "pasteMethod": "clipboard_paste",
        "copied": false,
        "pasted": status == "completed",
        "clipboardRestored": null,
        "clipboardPreservation": "restored_after_paste",
        "clipboardRestoreError": null,
        "message": message,
    }))
    .expect("an output result");
    CoreEvent::OutputCompleted(result)
}

pub fn save_failed(message: &str) -> CoreEvent {
    CoreEvent::DictationSaveFailed(DictationSaveFailedPayload {
        transcript_id: "t1".into(),
        message: message.into(),
    })
}

pub fn nothing_heard(message: &str, recoverable: bool) -> CoreEvent {
    CoreEvent::DictationEmpty(DictationEmptyPayload {
        message: message.into(),
        recoverable,
    })
}

pub fn microphone_off(reason: MicOff, message: &str) -> CoreEvent {
    CoreEvent::MicrophoneOff(MicrophoneOffPayload {
        reason,
        message: message.into(),
    })
}

pub fn output_failed(message: &str) -> CoreEvent {
    CoreEvent::OutputFailed(OutputFailedPayload {
        transcript_id: "t1".into(),
        code: "paste_failed".into(),
        message: message.into(),
    })
}

pub fn hotkeys_failed(failures: &[(&str, &str)]) -> CoreEvent {
    CoreEvent::HotkeyRegistrationFailed(HotkeyRegistrationFailedPayload {
        failures: failures
            .iter()
            .map(|(shortcut, message)| HotkeyRegistrationFailure {
                action: HotkeyAction::ToggleDictation,
                shortcut: (*shortcut).into(),
                message: (*message).into(),
            })
            .collect(),
    })
}

/// `scribe:settings-changed` with "Notifications" and History as given.
pub fn settings(notifications: bool, history: bool) -> CoreEvent {
    CoreEvent::SettingsChanged(AppSettings {
        notifications_enabled: notifications,
        history_enabled: history,
        ..AppSettings::default()
    })
}

/// `scribe:update-state` offering `version`, announced or not.
pub fn update(version: &str, announced: bool, in_app: bool) -> CoreEvent {
    CoreEvent::UpdateState(UpdateSnapshot {
        current_version: "0.16.0".into(),
        install_in_app: in_app,
        manual_reason: None,
        beta_channel: false,
        last_checked: None,
        available: Some(AvailableUpdate {
            version: version.into(),
            notes: None,
            release_url: format!("https://github.com/n8watkins/scribe/releases/tag/v{version}"),
            announced,
        }),
        activity: UpdateActivity::Idle,
    })
}
