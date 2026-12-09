//! The golden pictures of the Microphone page (Stage 4): the whole main
//! window on Microphone in each state the proofs picture beside today's
//! (`scripts/microphone.ps1 -Look`), in Midnight and Daylight, drawn headless
//! by Slint's software renderer in the bundled Inter, on the fixture engine,
//! against `native/tests/microphone-goldens/<scene>-<theme>.png`. The same
//! pattern and tolerance as History's (`tests/history_pictures.rs`): a pixel
//! differs when a channel moves by more than 8 of 255, and a picture fails
//! when more than 0.1% of its pixels do.
//!
//! Scenes: `default` (the two fixture devices, the default one used, 1120 x
//! 760), `advanced` ("Advanced timing" open), `blocked` (Live transcription
//! and Auto-stop on silence off, "Advanced timing" open: the "Off because"
//! notes), `fallback` (a saved device that is not connected), `error` (the
//! devices could not be listed), `testing` (a test clip recording, the
//! level and the waveform moving), `compact` (960 x 660) and `narrow` (860 x
//! 660: one column, the badge under the title).
//!
//! With `SCRIBE_MICROPHONE_PICTURES=<folder>` it also writes each picture
//! there and the page's boxes (`<scene>-geometry.json`, Midnight), and the
//! default and advanced scenes' boxes at 100, 125 and 150 percent at the
//! Windows look's window sizes (`<scene>-geometry-<percent>.json`), in the
//! shell's own font with `SCRIBE_MICROPHONE_FONT=system` (Segoe UI on
//! Windows), for `scripts/microphone.ps1 -Look`.
//!
//! Refresh with `SCRIBE_MICROPHONE_GOLDENS=1 cargo test --test
//! microphone_pictures`, then look at the pictures before committing them. A
//! failure writes the picture and a difference image to
//! `target/microphone-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use scribe_core::{audio::AudioLevelEvent, events::CoreEvent};
use scribe_native::nav::Page;
use scribe_native::pages::microphone::{
    MicrophoneController,
    engine::{Change, Switch},
    fixtures::FixtureMicrophone,
    show,
};
use scribe_native::state::ShellState;
use scribe_native::ui::{MicrophoneData, Theme, ThemeName};
use scribe_native::update_fonts::UpdateFonts;
use scribe_native::window::MainWindow;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

const CHANNEL_TOLERANCE: u8 = 8;
const PIXEL_SHARE: f64 = 0.001;

/// The scenes and the window size each is drawn at.
pub const SCENES: [(&str, (u32, u32)); 8] = [
    ("default", (1120, 760)),
    ("advanced", (1120, 760)),
    ("blocked", (1120, 760)),
    ("fallback", (1120, 760)),
    ("error", (1120, 760)),
    ("testing", (1120, 760)),
    ("compact", (960, 660)),
    ("narrow", (860, 660)),
];

/// The levels the `testing` scene's recording sends, oldest first (the
/// microphone's RMS; the meter shows the last one's level): the same ones
/// today's page is sent (`native/gallery/web/microphone-scenes.mjs`).
pub const LEVELS: [f32; 15] = [
    0.010, 0.022, 0.035, 0.050, 0.065, 0.040, 0.028, 0.055, 0.070, 0.045, 0.030, 0.060, 0.048,
    0.025, 0.043,
];

type Windows = Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>;

struct Headless {
    windows: Windows,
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

fn render(window: &MinimalSoftwareWindow, (width, height): (u32, u32)) -> Picture {
    let mut pixels = vec![Rgb8Pixel::new(0, 0, 0); (width * height) as usize];
    window.request_redraw();
    window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width as usize);
    });
    Picture {
        width,
        height,
        rgb: pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect(),
    }
}

/// The page brought to `scene`, as a person brings it there.
fn stage(
    scene: &str,
    engine: &FixtureMicrophone,
    page: &MicrophoneController,
    ui: &scribe_native::ui::ScribeWindow,
) {
    match scene {
        "advanced" => ui.global::<MicrophoneData>().set_advanced(true),
        "blocked" => {
            page.set(Change::Switch(Switch::Live, false));
            page.wait_idle();
            page.set(Change::Switch(Switch::AutoStop, false));
            page.wait_idle();
            ui.global::<MicrophoneData>().set_advanced(true);
        }
        "error" => {
            engine.set_scene("failing");
            page.load_microphones();
            page.wait_idle();
        }
        "testing" => {
            engine.hold();
            page.record();
            for rms in LEVELS {
                page.on_event(&CoreEvent::AudioLevel(AudioLevelEvent {
                    session_id: "fixture".into(),
                    level: rms / 0.07,
                    peak: rms / 0.07,
                    rms,
                }));
            }
        }
        _ => {}
    }
}

/// Lets the page settle: its engine calls answered (unless a test clip is
/// held), drawn, and the waveform eased to where it goes.
fn settle(
    scene: &str,
    page: &MicrophoneController,
    ui: &scribe_native::ui::ScribeWindow,
    advance: &dyn Fn(Duration),
) {
    if scene != "testing" {
        page.wait_idle();
    } else {
        // The held test clip records on a thread of its own (and set
        // "Testing..." before it started); the reads are waited for.
        page.wait_jobs();
    }
    show::show(ui, &page.model());
    let mut scales = page.tick().0;
    for _ in 0..180 {
        scales = page.tick().0;
    }
    show::show_bars(ui, &scales);
    advance(Duration::from_secs(1));
}

fn set_inter(t: &Theme<'_>) {
    t.set_font_family("Inter".into());
    t.set_ascent(1984.0 / 2048.0);
    t.set_descent(494.0 / 2048.0);
    t.set_static_weights(false);
    t.set_mono_family("DejaVu Sans Mono".into());
    t.set_mono_ascent(1901.0 / 2048.0);
    t.set_mono_descent(483.0 / 2048.0);
}

fn draw_all() -> Vec<(String, Picture)> {
    let windows: Windows = Rc::default();
    let clock: Rc<StdCell<Duration>> = Rc::default();
    slint::platform::set_platform(Box::new(Headless {
        windows: windows.clone(),
        clock: clock.clone(),
    }))
    .expect("the headless platform is set once");
    let fonts = UpdateFonts::new().expect("the fonts window is made");
    std::mem::forget(fonts);
    windows.borrow_mut().clear();
    let advance = |by: Duration| {
        clock.set(clock.get() + by);
        slint::platform::update_timers_and_animations();
    };
    let folder = std::env::var_os("SCRIBE_MICROPHONE_PICTURES").map(PathBuf::from);

    let mut pictures = Vec::new();
    for (theme_name, theme) in [
        ("midnight", ThemeName::Midnight),
        ("daylight", ThemeName::Daylight),
    ] {
        for (scene, size) in SCENES {
            let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
            let engine = Arc::new(FixtureMicrophone::new(None));
            if scene == "fallback" {
                engine.set_scene("fallback");
            }
            main.use_microphone(engine.clone(), engine.player());
            main.open_without_focus().unwrap();
            let window = windows.borrow_mut().pop().expect("the window's adapter");
            let ui = main.window().unwrap();
            let t = ui.global::<Theme>();
            t.set_name(theme);
            set_inter(&t);
            window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.0 });
            window.set_size(PhysicalSize::new(size.0, size.1));
            main.navigate(Page::Microphone);
            let page = main.microphone().expect("the page opened");
            settle("", &page, &ui, &advance);
            stage(scene, &engine, &page, &ui);
            settle(scene, &page, &ui, &advance);
            render(&window, size);
            advance(Duration::from_secs(1));
            pictures.push((format!("{scene}-{theme_name}"), render(&window, size)));
            if theme_name == "midnight"
                && let Some(folder) = &folder
            {
                write_geometry(&ui, &folder.join(format!("{scene}-geometry.json")));
            }
            engine.release();
            main.close();
            advance(Duration::from_millis(50));
        }
    }

    // The default and advanced scenes' boxes at 100, 125 and 150 percent, at
    // the window sizes the Windows look compares.
    if let Some(folder) = &folder {
        for scene in ["default", "advanced"] {
            for (scale, w, h) in [
                (1.0f32, 1120u32, 760u32),
                (1.25, 1120, 760),
                (1.5, 960, 660),
            ] {
                let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
                let engine = Arc::new(FixtureMicrophone::new(None));
                main.use_microphone(engine.clone(), engine.player());
                main.open_without_focus().unwrap();
                let window = windows.borrow_mut().pop().expect("the window's adapter");
                let ui = main.window().unwrap();
                let t = ui.global::<Theme>();
                if std::env::var("SCRIBE_MICROPHONE_FONT").map_or(true, |f| f != "system") {
                    set_inter(&t);
                }
                window.dispatch_event(WindowEvent::ScaleFactorChanged {
                    scale_factor: scale,
                });
                window.set_size(PhysicalSize::new(
                    (w as f32 * scale).round() as u32,
                    (h as f32 * scale).round() as u32,
                ));
                main.navigate(Page::Microphone);
                let page = main.microphone().expect("the page opened");
                settle("", &page, &ui, &advance);
                stage(scene, &engine, &page, &ui);
                settle(scene, &page, &ui, &advance);
                // After the window took its size (which sets the scale).
                t.set_device_scale(scale);
                advance(Duration::from_secs(1));
                write_geometry(
                    &ui,
                    &folder.join(format!(
                        "{scene}-geometry-{}.json",
                        (scale * 100.0).round() as u32
                    )),
                );
                main.close();
                advance(Duration::from_millis(50));
            }
        }
    }
    pictures
}

/// Where the page's parts are (logical px), by what a screen reader calls
/// them, for the comparison with today's geometry.
fn write_geometry(ui: &scribe_native::ui::ScribeWindow, path: &Path) {
    use i_slint_backend_testing::ElementHandle;
    let mut found = serde_json::Map::new();
    let mut put = |key: String, e: &ElementHandle| {
        let (p, s) = (e.absolute_position(), e.size());
        found.insert(key, serde_json::json!([p.x, p.y, s.width, s.height]));
    };
    for label in [
        "Input",
        "Recording",
        "Microphone",
        "Record test",
        "Testing...",
        "Play test",
        "Refresh",
        "Silence trim",
        "Auto-stop on silence",
        "Live transcription",
        "Advanced timing",
        "Split on pause",
        "Auto-stop pause (ms)",
        "Pause before splitting (ms)",
        "Longest phrase (ms)",
        "Shortest recording (ms)",
        "Silence stops any recording after (ms)",
        "Hard stop (ms)",
        "Auto-stop pause length in milliseconds",
        "Hard stop length in milliseconds",
        "Microphone level",
    ] {
        for e in ElementHandle::find_by_accessible_label(ui, label) {
            let role = e
                .accessible_role()
                .map(|r| format!("{r:?}"))
                .unwrap_or_default();
            put(format!("{label} ({role})"), &e);
        }
    }
    for kind in ["InputBadge", "MsField", "TextField"] {
        for (i, e) in ElementHandle::find_by_element_type_name(ui, kind).enumerate() {
            put(format!("{kind} {i}"), &e);
        }
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_string_pretty(&found).unwrap()).unwrap();
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/microphone-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("target/microphone-golden-diffs")
        })
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    if let Some(folder) = std::env::var_os("SCRIBE_MICROPHONE_PICTURES") {
        actual.write(&Path::new(&folder).join(format!("{name}.png")));
    }
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_MICROPHONE_GOLDENS").is_ok_and(|u| u == "1") {
        actual.write(&path);
        return None;
    }
    let golden = match Picture::read(&path) {
        Ok(golden) => golden,
        Err(e) => return Some(format!("{name}: {e}")),
    };
    if (golden.width, golden.height) != (actual.width, actual.height) {
        actual.write(&diffs().join(format!("{name}-actual.png")));
        return Some(format!("{name}: the size changed"));
    }
    let mut different = 0usize;
    let mut rgb = Vec::with_capacity(golden.rgb.len());
    for (g, a) in golden.rgb.chunks(3).zip(actual.rgb.chunks(3)) {
        if g.iter()
            .zip(a)
            .any(|(x, y)| x.abs_diff(*y) > CHANNEL_TOLERANCE)
        {
            different += 1;
            rgb.extend([255, 0, 0]);
        } else {
            rgb.extend(g.iter().map(|v| 160 + v / 3));
        }
    }
    let share = different as f64 / f64::from(golden.width * golden.height);
    if share > PIXEL_SHARE {
        actual.write(&diffs().join(format!("{name}-actual.png")));
        Picture {
            width: golden.width,
            height: golden.height,
            rgb,
        }
        .write(&diffs().join(format!("{name}-diff.png")));
        return Some(format!(
            "{name}: {different} pixels differ ({:.3}%, at most {:.1}% may)",
            share * 100.0,
            PIXEL_SHARE * 100.0
        ));
    }
    None
}

/// One test: Slint's platform is per thread.
#[test]
fn every_state_matches_its_golden_pictures() {
    let mut failures = Vec::new();
    let pictures = draw_all();
    let names: Vec<String> = pictures.iter().map(|(n, _)| format!("{n}.png")).collect();
    for (name, picture) in &pictures {
        failures.extend(check(name, picture));
    }
    if let Ok(files) = std::fs::read_dir(goldens()) {
        for file in files.flatten() {
            let name = file.file_name().to_string_lossy().to_string();
            if !names.contains(&name) {
                failures.push(format!("{name} is no scene's picture"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_MICROPHONE_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
