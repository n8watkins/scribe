//! "Transcribe anyway" (`CoreToasts`) on the real engine started headless in
//! a temporary folder, as `main` starts it: before the engine runs it says
//! so; once it runs, with no kept recording, the dictation worker answers
//! `nothing_heard_missing` in time; and with one kept, the call goes through
//! the database, the model pin and the transcription to
//! `whisper_model_missing` (no model is installed there), in time too. A
//! lock taken twice (the worker waiting on itself) would hang here, which a
//! fixture engine cannot show, so each call runs on a thread of its own
//! with a deadline.

use std::sync::{Arc, mpsc};
use std::time::Duration;

use scribe_core::{
    error::CommandError,
    host::Flavor,
    nothing_heard::{self, Keeping, KeptRecording},
};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    shutdown::EngineShutdown,
    state::ShellState,
    toasts::{
        engine::{CoreToasts, ToastEngine},
        model::Transcribed,
    },
};

/// `engine.transcribe_anyway()` on a thread of its own, within `deadline`.
fn within(engine: Arc<CoreToasts>, deadline: Duration) -> Result<Transcribed, CommandError> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(engine.transcribe_anyway());
    });
    receive
        .recv_timeout(deadline)
        .expect("\"Transcribe anyway\" answered in time")
}

/// A one second 440 Hz tone at `path`, so nothing takes it for silence.
fn tone(path: &std::path::Path) {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec).unwrap();
    for n in 0..16_000_u16 {
        let phase = f32::from(n) * 440.0 * std::f32::consts::TAU / 16_000.0;
        #[allow(clippy::cast_possible_truncation)]
        writer.write_sample((phase.sin() * 8_000.0) as i16).unwrap();
    }
    writer.finalize().unwrap();
}

#[test]
fn transcribe_anyway_runs_on_the_real_engine() {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(
        NativeHost::new(
            Folders::under(dir.path()).paths(),
            Flavor::Dev,
            Arc::new(ShellState::new()),
            Box::new(NoWindow),
            false,
        )
        .unwrap(),
    );
    let toasts = Arc::new(CoreToasts(host.cell().clone()));

    // The window opens before the engine runs.
    let early = within(toasts.clone(), Duration::from_secs(5)).unwrap_err();
    assert_eq!(early.code, "engine_not_ready");

    let core = engine::start(host).expect("the engine starts");
    // Nothing was kept: the worker says so, and does not hang.
    let missing = within(toasts.clone(), Duration::from_secs(20)).unwrap_err();
    assert_eq!(missing.code, "nothing_heard_missing", "{}", missing.message);

    // A kept recording, as a dictation that heard nothing keeps it: the call
    // takes the database, pins the model and transcribes, and stops at the
    // missing model.
    let dirs = core.backend().dirs().clone();
    let wav = dir.path().join("heard.wav");
    tone(&wav);
    assert!(nothing_heard::keep(
        &dirs,
        Keeping::ThisRunOnly,
        &wav,
        &KeptRecording {
            recorded_at: chrono::Utc::now(),
            duration_ms: 1_000,
            is_note: false,
        },
    ));
    let no_model = within(toasts, Duration::from_secs(20)).unwrap_err();
    assert_eq!(
        no_model.code, "whisper_model_missing",
        "{}",
        no_model.message
    );
    assert!(
        nothing_heard::last(&dirs).is_some(),
        "a failed transcription keeps the recording"
    );

    let shutdown = EngineShutdown::new(move || core.shutdown());
    let _ = shutdown.run("test");
}
