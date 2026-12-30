//! The golden pictures of the pill when a dictation goes out as voice: the
//! controller the shell runs, fed engine events, drawn headless by Slint's
//! software renderer in the bundled Inter over a mid gray (the pill is
//! see-through), against `native/tests/pill-goldens/<scene>.png`. The same
//! pattern and tolerance as the notices' (`tests/toasts_pictures.rs`), at
//! twice the size, since the pill is small.
//!
//! Scenes: a text recording to compare with (`text`), the same as audio in
//! each display mode (`voice-bar`, `voice-dot`, `voice-text`), what follows
//! the stop (`sending`), and how it ended (`sent`, `sent-text`, and one
//! `typed-*` for each reason text went out instead). `note-bar`, `note-dot`
//! and `note-text` are an audio made a note with Q. `again` and `again-text`
//! are the last audio pasted again when its recording is gone.
//!
//! Refresh with `SCRIBE_PILL_GOLDENS=1 cargo test --test pill_pictures`,
//! then look at the pictures before committing them. A failure writes the
//! picture to `target/pill-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use scribe_core::{
    app_state::{AppStateSnapshot, AppStatus},
    audio::{AudioLevelEvent, RecordingSessionInfo},
    core::CoreCell,
    dictation::{DictationResult, DictationStatus},
    events::{CoreEvent, RecordingNotePayload},
    incremental::PartialTranscriptEvent,
    letter_keys::Works,
    send_voice::{NoVoice, VoiceSendEvent},
    settings::{AppSettings, PillDisplayMode},
    transcript::Transcript,
};
use scribe_native::pill_window;
use scribe_native::ui::Theme;
use scribe_native::update_fonts::UpdateFonts;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

const CHANNEL_TOLERANCE: u8 = 8;
const PIXEL_SHARE: f64 = 0.001;
const SCALE: u32 = 2;

struct Headless {
    windows: Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>,
    clock: Rc<StdCell<Duration>>,
}

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        self.windows.borrow_mut().push(window.clone());
        Ok(window)
    }

    fn duration_since_start(&self) -> Duration {
        self.clock.get()
    }
}

struct Picture {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
}

impl Picture {
    fn write(&self, path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = std::fs::File::create(path).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), self.width, self.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&self.rgb)
            .unwrap();
    }

    fn read(path: &Path) -> Result<Picture, String> {
        let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
        let mut buffer = vec![0; reader.output_buffer_size().ok_or("too large")?];
        let info = reader.next_frame(&mut buffer).map_err(|e| e.to_string())?;
        buffer.truncate(info.buffer_size());
        Ok(Picture {
            width: info.width,
            height: info.height,
            rgb: buffer,
        })
    }
}

fn render(window: &MinimalSoftwareWindow) -> Picture {
    let size = window.size();
    let gray = Rgb8Pixel::new(128, 128, 128);
    let mut pixels = vec![gray; (size.width * size.height) as usize];
    window.request_redraw();
    window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, size.width as usize);
    });
    Picture {
        width: size.width,
        height: size.height,
        rgb: pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect(),
    }
}

fn send(event: CoreEvent) {
    pill_window::with(|pill| pill.on_event(&event)).expect("the pill runs");
}

fn status(status: AppStatus) {
    send(CoreEvent::AppState(AppStateSnapshot {
        error: None,
        status,
        updated_at: Default::default(),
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
        duration_ms: 12_000,
        transcription_latency_ms: 100,
    }));
}

const SAID: &str = "Can you check the login flow and tell me why it signs me out?";

const SCENES: [&str; 17] = [
    "text",
    "voice-bar",
    "voice-dot",
    "voice-text",
    "sending",
    "sent",
    "sent-text",
    "typed-app",
    "typed-terminal",
    "typed-not-kept",
    "typed-failed",
    "typed-unsure",
    "note-bar",
    "note-dot",
    "note-text",
    "again",
    "again-text",
];

/// Brings the pill to `name`. Microphone levels are fed through `advance`.
fn scene(name: &str, advance: &dyn Fn(u64)) {
    let mode = match name {
        "voice-dot" | "note-dot" => PillDisplayMode::Dot,
        "voice-text" | "note-text" | "sent-text" | "again-text" => {
            PillDisplayMode::VisualizerWithText
        }
        _ => PillDisplayMode::Visualizer,
    };
    send(CoreEvent::SettingsChanged(AppSettings {
        show_floating_pill: true,
        pill_display_mode: mode,
        ..AppSettings::default()
    }));
    if name.starts_with("again") {
        status(AppStatus::Ready);
        send(CoreEvent::VoiceSend(VoiceSendEvent::TextInstead {
            transcript_id: "t1".into(),
            why: NoVoice::Gone,
        }));
        status(AppStatus::Pasting);
        status(AppStatus::Ready);
        return;
    }
    send(CoreEvent::RecordingStarted(RecordingSessionInfo {
        session_id: "s".into(),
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
    }));
    status(AppStatus::Recording);
    send(CoreEvent::LetterKeys(Works {
        note: true,
        voice: true,
    }));
    if name != "text" {
        send(CoreEvent::VoiceSend(VoiceSendEvent::Recording {
            voice: true,
        }));
    }
    if name.starts_with("note-") {
        send(CoreEvent::RecordingNote(RecordingNotePayload {
            note: true,
        }));
    }
    for step in 0..30 {
        let rms = [0.01, 0.05, 0.09, 0.03, 0.06][step % 5];
        send(CoreEvent::AudioLevel(AudioLevelEvent {
            session_id: "s".into(),
            level: rms,
            peak: rms,
            rms,
        }));
        advance(40);
    }
    if name == "voice-text" || name == "note-text" {
        send(CoreEvent::PartialTranscript(PartialTranscriptEvent {
            session_id: "s".into(),
            text: SAID.into(),
            segments: 1,
            finalized: false,
        }));
    }
    let transcript_id = "t1".to_string();
    let why = match name {
        "text" | "voice-bar" | "voice-dot" | "voice-text" => return,
        "note-bar" | "note-dot" | "note-text" => return,
        "sending" => {
            status(AppStatus::Pasting);
            return;
        }
        "sent" | "sent-text" => {
            send(CoreEvent::VoiceSend(VoiceSendEvent::Sent {
                transcript_id,
                duration_ms: 12_000,
                bytes: 384_044,
            }));
            transcribed(SAID);
            return;
        }
        "typed-app" => NoVoice::NotTaken,
        "typed-terminal" => NoVoice::Terminal,
        "typed-not-kept" => NoVoice::NotKept,
        "typed-failed" => NoVoice::Failed,
        "typed-unsure" => NoVoice::Unsure,
        _ => unreachable!("{name}"),
    };
    send(CoreEvent::VoiceSend(VoiceSendEvent::TextInstead {
        transcript_id,
        why,
    }));
    transcribed(SAID);
}

fn draw_all() -> Vec<(String, Picture)> {
    let windows: Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>> = Rc::default();
    let clock: Rc<StdCell<Duration>> = Rc::default();
    slint::platform::set_platform(Box::new(Headless {
        windows: windows.clone(),
        clock: clock.clone(),
    }))
    .expect("the headless platform is set once");
    let fonts = UpdateFonts::new().expect("the fonts window is made");
    std::mem::forget(fonts);
    windows.borrow_mut().clear();
    let advance = |ms: u64| {
        clock.set(clock.get() + Duration::from_millis(ms));
        slint::platform::update_timers_and_animations();
    };

    pill_window::start(CoreCell::new(), None, None);
    let mut pictures = Vec::new();
    for name in SCENES {
        scene(name, &advance);
        let window = windows.borrow().last().expect("the pill's adapter").clone();
        let ui = pill_window::with(|pill| pill.window().map(ComponentHandle::clone_strong))
            .flatten()
            .expect("the pill's window was made");
        ui.global::<Theme>().set_font_family("Inter".into());
        let logical = pill_window::with(|pill| pill.view().layout.size()).unwrap();
        // The pill was sized at the scale it was made at.
        window.dispatch_event(WindowEvent::ScaleFactorChanged {
            scale_factor: SCALE as f32,
        });
        // One line of text fits; the pill itself grows for more.
        window.set_size(PhysicalSize::new(
            logical.0 as u32 * SCALE,
            logical.1 as u32 * SCALE,
        ));
        render(&window);
        // Past the 140 ms the border takes to change its color, and at the
        // same point of the pulse in every scene.
        let into = clock.get().as_millis() as u64 % 1100;
        advance(if into > 900 { 2200 - into } else { 1100 - into });
        pictures.push((name.to_string(), render(&window)));
        pill_window::with(|pill| pill.on_event(&CoreEvent::AppState(idle())));
        advance(9_000);
    }
    pictures
}

fn idle() -> AppStateSnapshot {
    AppStateSnapshot {
        error: None,
        status: AppStatus::Idle,
        updated_at: Default::default(),
    }
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pill-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target/pill-golden-diffs"))
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_PILL_GOLDENS").is_ok_and(|u| u == "1") {
        actual.write(&path);
        return None;
    }
    let golden = match Picture::read(&path) {
        Ok(golden) => golden,
        Err(e) => {
            actual.write(&diffs().join(format!("{name}-actual.png")));
            return Some(format!("{name}: {e}"));
        }
    };
    let same_size = (golden.width, golden.height) == (actual.width, actual.height);
    let different = golden
        .rgb
        .chunks(3)
        .zip(actual.rgb.chunks(3))
        .filter(|(g, a)| {
            let mut channels = g.iter().zip(*a);
            channels.any(|(x, y)| x.abs_diff(*y) > CHANNEL_TOLERANCE)
        })
        .count();
    let share = different as f64 / f64::from(golden.width * golden.height);
    if same_size && share <= PIXEL_SHARE {
        return None;
    }
    actual.write(&diffs().join(format!("{name}-actual.png")));
    Some(if same_size {
        format!("{name}: {different} pixels differ ({:.3}%)", share * 100.0)
    } else {
        format!("{name}: the size changed")
    })
}

/// One test: Slint's platform is per thread.
#[test]
fn every_scene_matches_its_golden_picture() {
    let mut failures = Vec::new();
    for (name, picture) in &draw_all() {
        failures.extend(check(name, picture));
    }
    for file in std::fs::read_dir(goldens()).into_iter().flatten().flatten() {
        let name = file.file_name().to_string_lossy().to_string();
        let scene = name.strip_suffix(".png").unwrap_or(&name);
        if !SCENES.contains(&scene) {
            failures.push(format!("{name} is no scene's picture"));
        }
    }
    assert!(
        failures.is_empty(),
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_PILL_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
