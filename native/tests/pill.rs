//! The floating pill on Slint's headless platform, driven by engine events
//! through the same controller the shell runs: the 13 states the Slint
//! trial matched against today's pill (`spikes/slint-trial/RESULTS.md`,
//! "The pill"), the window sizes, the waveform fed by microphone levels,
//! and the timers that hide "Done", the confirmation and "Copied". One
//! test, so the testing backend is set up on one thread only.

use std::time::Duration;

use i_slint_backend_testing::ElementHandle;
use scribe_core::{
    app_state::{AppErrorCode, AppErrorInfo, AppStateSnapshot, AppStatus},
    audio::{AudioLevelEvent, RecordingSessionInfo},
    core::CoreCell,
    dictation::{DictationResult, DictationStatus},
    events::CoreEvent,
    incremental::PartialTranscriptEvent,
    output::OutputFailedPayload,
    settings::{AppSettings, PillDisplayMode},
    transcript::Transcript,
};
use scribe_native::{pill_window, ui::PillWindow};
use slint::{ComponentHandle, Model};

const LONG: &str = "And so, my fellow Americans, ask not what your country can do for you; ask what you can do for your country. My fellow citizens of the world, ask not what America will do for you, but what together we can do for the freedom of man.";

fn advance(ms: u64) {
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(ms));
    slint::platform::update_timers_and_animations();
}

fn send(event: CoreEvent) {
    pill_window::with(|pill| pill.on_event(&event)).expect("the pill runs");
    // The text layout grows after the frame, as React waits for one.
    advance(0);
}

/// Every event the pill follows starts from settings: one per mode.
fn mode(mode: PillDisplayMode) {
    send(CoreEvent::SettingsChanged(AppSettings {
        show_floating_pill: true,
        pill_display_mode: mode,
        ..AppSettings::default()
    }));
}

static TICK: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// A new dictation state, each a moment after the last (as the engine
/// stamps them).
fn status(status: AppStatus) {
    let seconds = TICK.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    send(CoreEvent::AppState(AppStateSnapshot {
        error: (status == AppStatus::Error).then(|| AppErrorInfo {
            code: AppErrorCode::RecordingFailed,
            message: "The selected microphone is unavailable.".into(),
        }),
        status,
        updated_at: chrono::DateTime::<chrono::Utc>::default()
            + chrono::TimeDelta::seconds(seconds),
    }));
}

fn recording_started(is_note: bool) {
    send(CoreEvent::RecordingStarted(RecordingSessionInfo {
        session_id: "s".into(),
        microphone_id: "m".into(),
        microphone_name: "Mic".into(),
        sample_rate: 16_000,
        channels: 1,
        started_at: Default::default(),
        max_duration_ms: 60_000,
        is_test_clip: false,
        is_note,
        is_transform: false,
        microphone_fallback: false,
    }));
}

fn partial(text: &str) {
    send(CoreEvent::PartialTranscript(PartialTranscriptEvent {
        session_id: "s".into(),
        text: text.into(),
        segments: 1,
        finalized: false,
    }));
}

fn transcribed(text: &str) {
    let transcript: Transcript = serde_json::from_value(serde_json::json!({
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
    }))
    .unwrap();
    send(CoreEvent::DictationTranscribed(DictationResult {
        session_id: "s".into(),
        status: DictationStatus::Saved,
        transcript,
        model_id: "small.en-q5_1".into(),
        duration_ms: 1_000,
        transcription_latency_ms: 100,
    }));
}

fn level(rms: f32) {
    send(CoreEvent::AudioLevel(AudioLevelEvent {
        session_id: "s".into(),
        level: rms,
        peak: rms,
        rms,
    }));
}

fn ui() -> PillWindow {
    pill_window::with(|pill| pill.window().map(ComponentHandle::clone_strong))
        .flatten()
        .expect("the pill's window was made")
}

fn shown() -> bool {
    pill_window::with(|pill| pill.shown()).unwrap()
}

fn size() -> (u32, u32) {
    let size = ui().window().size();
    (size.width, size.height)
}

fn says(text: &str) -> bool {
    ElementHandle::find_by_accessible_label(&ui(), text)
        .next()
        .is_some()
}

/// Back to nothing on screen between states.
fn idle() {
    pill_window::with(|pill| pill.on_event(&CoreEvent::RecordingStarted(session())));
    status(AppStatus::Idle);
    assert!(!shown(), "the pill hides when Idle");
}

fn session() -> RecordingSessionInfo {
    RecordingSessionInfo {
        session_id: "reset".into(),
        microphone_id: "m".into(),
        microphone_name: "Mic".into(),
        sample_rate: 16_000,
        channels: 1,
        started_at: Default::default(),
        max_duration_ms: 60_000,
        is_test_clip: false,
        is_note: false,
        is_transform: false,
        microphone_fallback: false,
    }
}

#[test]
fn the_pill_follows_a_dictation_in_all_thirteen_states() {
    i_slint_backend_testing::init_no_event_loop();
    pill_window::start(CoreCell::new(), None, None);
    // Nothing known yet: no window at all.
    assert!(pill_window::with(|pill| pill.window().is_none()).unwrap());

    // 1. dot: recording in dot mode, a pulsing dot.
    mode(PillDisplayMode::Dot);
    recording_started(false);
    status(AppStatus::Recording);
    assert!(shown());
    assert_eq!(size(), (58, 56));
    assert!(says("Stop dictation"));
    assert_eq!(
        ui().get_hint(),
        "Click to stop - drag to move",
        "the hover hint"
    );

    // 2. dot-error: the error's message is the pill's name (no label room).
    status(AppStatus::Error);
    assert_eq!(size(), (58, 56));
    assert!(says("The selected microphone is unavailable."));
    assert_eq!(ui().get_hint(), "The selected microphone is unavailable.");
    idle();

    // 3. bar: the waveform, fed by the microphone's levels.
    mode(PillDisplayMode::Visualizer);
    recording_started(false);
    status(AppStatus::Recording);
    assert_eq!(size(), (158, 56));
    let rest: Vec<f32> = ui().get_bars().iter().collect();
    for _ in 0..10 {
        level(0.07);
        advance(40);
    }
    let loud: Vec<f32> = ui().get_bars().iter().collect();
    assert!(
        loud[14] > rest[14] + 0.2,
        "the newest bar rises with the level: {rest:?} then {loud:?}"
    );
    assert!(
        loud[14] > loud[0],
        "the envelope keeps the edges low: {loud:?}"
    );
    assert!(!ui().get_note_tone());
    idle();

    // 4. note: the same, in the note color.
    recording_started(true);
    status(AppStatus::Recording);
    assert!(ui().get_note_tone());
    assert!(says("Stop and save the note"));
    assert_eq!(
        ui().get_hint(),
        "Click to stop and save the note - drag to move"
    );
    idle();

    // 5. text: "Listening..." until the first words.
    mode(PillDisplayMode::VisualizerWithText);
    recording_started(false);
    status(AppStatus::Recording);
    // One line is CSS's 12 px times 1.45 in whatever font the system has,
    // so one line fits the 80 px the text layout starts at.
    // (Slint rounds a text's height up to a whole pixel, the browser's
    // offsetHeight to the nearest one.)
    let line = ui().get_live_natural();
    assert!(
        (17.4..18.4).contains(&line),
        "one line of live text is 17.4 px tall: {line}"
    );
    assert_eq!(size(), (320, 80), "one line of live text is {line} px tall");
    assert!(says("Listening..."));

    // 6. text-full: the live text grows the pill upward, by whole lines of
    // 17.4 px as the browser measures them, up to 150.
    partial(
        "And so, my fellow Americans, ask not what your country can do for you; ask what you can do.",
    );
    advance(16);
    let natural = ui().get_live_natural();
    let lines = (natural / 17.4).round();
    assert!(lines >= 2.0, "the text wraps: {natural}");
    assert_eq!(
        size(),
        (320, (64.0 + (lines * 17.4).round()) as u32),
        "{lines} lines ({natural} px in Slint)"
    );
    partial(LONG);
    advance(16);
    let (width, height) = size();
    assert_eq!(width, 320);
    assert!(
        height > 80 && height <= 150,
        "the text layout grows with its text: {height}"
    );
    assert!(says(LONG));

    // 8. pending-text: Transcribing keeps the text layout (no bounce).
    status(AppStatus::Transcribing);
    assert_eq!(size().0, 320);
    assert!(says("Transcribing..."));
    idle();

    // 7. pending: the bar with "Transcribing...".
    mode(PillDisplayMode::Visualizer);
    status(AppStatus::Transcribing);
    assert_eq!(size(), (158, 56));
    assert!(says("Transcribing..."));
    status(AppStatus::Stopping);
    assert!(says("Saving..."));
    status(AppStatus::Pasting);
    assert!(says("Inserting..."));

    // 9. ready: "Done", which hides itself after 2 s.
    status(AppStatus::Ready);
    assert!(says("Done") && shown());
    advance(1_900);
    assert!(shown());
    advance(200);
    assert!(!shown(), "Done hides itself after 2 s");
    // A new state shows the pill again.
    status(AppStatus::Ready);
    assert!(shown());
    idle();

    // 10. error: the message beside the red dot.
    status(AppStatus::Error);
    assert_eq!(size(), (158, 56));
    assert!(says("The selected microphone is unavailable."));
    idle();

    // 11. confirm: check, "Transcribed" and Copy.
    recording_started(false);
    status(AppStatus::Recording);
    status(AppStatus::Transcribing);
    transcribed("Ask not what your country can do for you.");
    status(AppStatus::Ready);
    assert!(says("Transcribed") && says("Copy"));
    assert_eq!(size(), (158, 56));

    // 12. confirm-copied: "Copied", back to "Copy" after 1.5 s.
    pill_window::with(|pill| pill.copied());
    assert!(says("Copied"));
    advance(1_600);
    assert!(says("Copy") && !says("Copied"));

    // The confirmation outlasts Idle, then goes after 8 s.
    status(AppStatus::Idle);
    assert!(shown());
    advance(8_000);
    assert!(!shown(), "the confirmation goes after 8 s");

    // Not one of today's states: a dictation whose paste failed keeps its
    // text and Copy, and does not say "Transcribed".
    recording_started(false);
    status(AppStatus::Recording);
    status(AppStatus::Transcribing);
    status(AppStatus::Ready);
    send(CoreEvent::OutputFailed(OutputFailedPayload {
        transcript_id: "t1".into(),
        code: "paste_failed".into(),
        message: "Could not send the paste shortcut.".into(),
    }));
    assert!(says("Not pasted") && !says("Done"));
    transcribed("Ask not what your country can do for you.");
    assert!(says("Not pasted") && says("Copy") && !says("Transcribed"));
    status(AppStatus::Idle);
    advance(8_000);
    assert!(!shown());

    // 13. confirm-text: the transcript under the head, grown to fit.
    mode(PillDisplayMode::VisualizerWithText);
    recording_started(false);
    status(AppStatus::Recording);
    status(AppStatus::Transcribing);
    transcribed(LONG);
    status(AppStatus::Ready);
    advance(16);
    assert!(says("Transcribed") && says(LONG));
    let (width, height) = size();
    assert!(
        width == 320 && height > 80 && height <= 150,
        "{width}x{height}"
    );
    advance(8_000);
    status(AppStatus::Idle);
    assert!(!shown());

    // The same with a transcript of two or three lines: the pill is the
    // head and the lines, not the full 150.
    const MID: &str = "And so, my fellow Americans, ask not what your country can do for you. Ask what you can do for your country.";
    recording_started(false);
    status(AppStatus::Recording);
    status(AppStatus::Transcribing);
    transcribed(MID);
    status(AppStatus::Ready);
    advance(16);
    let natural = ui().get_confirm_natural();
    let lines = (natural / 17.4).round();
    // The head (11 px text, 1.3 line, 8 px of button) and its 6 px gap, the
    // 30 px of padding and border, the 8 px margin, then the lines.
    let chrome = 8.0 + 2.0 + 20.0 + (11.0 * 1.3 + 8.0) + 6.0;
    assert!((2.0..=3.0).contains(&lines), "{natural}");
    assert_eq!(
        size(),
        (320, (chrome + (lines * 17.4).round()).round() as u32),
        "{lines} lines of transcript ({natural} px in Slint)"
    );
    advance(8_000);
    status(AppStatus::Idle);
    assert!(!shown());

    // Switched off in Settings: nothing shows.
    send(CoreEvent::SettingsChanged(AppSettings {
        show_floating_pill: false,
        ..AppSettings::default()
    }));
    status(AppStatus::Recording);
    assert!(!shown(), "Show floating pill is off");

    pill_window::stop();
    assert!(pill_window::with(|_| ()).is_none());
}
