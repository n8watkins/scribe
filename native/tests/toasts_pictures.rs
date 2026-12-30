//! The golden pictures of the main window's notices: the whole window on
//! Home, in Midnight and Daylight (the notice keeps its dark face in every
//! theme), drawn headless by Slint's software renderer in the
//! bundled Inter, fed engine events through the shell's state, against
//! `native/tests/toasts-goldens/<scene>-<theme>.png`. The same pattern and
//! tolerance as General's (`tests/general_pictures.rs`): a pixel differs
//! when a channel moves by more than 8 of 255, and a picture fails when more
//! than 0.1% of its pixels do.
//!
//! Scenes: `pair` (a success over an error, the stack's two), `offer` (a
//! plain notice over "Nothing heard" with "Transcribe anyway" and Dismiss),
//! `undo` (a page's delete over a page's error, with Undo and Dismiss),
//! `long` (a hotkey failure that wraps at the 380 px cap, over the offer)
//! and `focus` (the offer's button reached by Shift+Tab, with today's
//! `outline` ring), at 1120 x 760; and `long` again in the Compact window
//! (`compact`, 960 x 660), a narrow one (`narrow`, 860 x 660) and the
//! smallest the window allows (`minimum`, 820 x 540).
//!
//! Refresh with `SCRIBE_TOASTS_GOLDENS=1 cargo test --test toasts_pictures`,
//! then look at the pictures before committing them. A failure writes the
//! picture and a difference image to `target/toasts-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use scribe_core::events::CoreEvent;
use scribe_native::state::ShellState;
use scribe_native::toasts::{fixtures as f, model::Tone};
use scribe_native::ui::{Theme, ThemeName};
use scribe_native::update_fonts::UpdateFonts;
use scribe_native::window::MainWindow;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Key, Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

const CHANNEL_TOLERANCE: u8 = 8;
const PIXEL_SHARE: f64 = 0.001;

const OFFER: &str = "Nothing heard. The recording was kept.";

/// Each scene's events, oldest first; `undo`'s notices are a page's own.
fn scene(name: &str) -> Vec<CoreEvent> {
    match name {
        "undo" => Vec::new(),
        "pair" => vec![
            f::transcribed("hello"),
            f::recording_stopped("too_short", None),
        ],
        "offer" | "focus" => vec![
            f::output("completed", "Pasted into the active app."),
            f::nothing_heard(OFFER, true),
        ],
        "long" | "compact" | "narrow" | "minimum" => vec![
            f::nothing_heard(OFFER, true),
            f::hotkeys_failed(&[
                ("Ctrl+Backquote", "Another app already uses this shortcut."),
                (
                    "Ctrl+Shift+Space",
                    "Another app already uses this shortcut.",
                ),
            ]),
        ],
        _ => unreachable!("{name}"),
    }
}

/// The scenes and the window size each is drawn at.
const SCENES: [(&str, (u32, u32)); 8] = [
    ("pair", (1120, 760)),
    ("offer", (1120, 760)),
    ("undo", (1120, 760)),
    ("long", (1120, 760)),
    ("focus", (1120, 760)),
    ("compact", (960, 660)),
    ("narrow", (860, 660)),
    ("minimum", (820, 540)),
];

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
    let advance = |by: Duration| {
        clock.set(clock.get() + by);
        slint::platform::update_timers_and_animations();
    };

    let mut pictures = Vec::new();
    for (theme_name, theme) in [
        ("midnight", ThemeName::Midnight),
        ("daylight", ThemeName::Daylight),
    ] {
        for (name, size) in SCENES {
            let state = Arc::new(ShellState::new());
            let main = MainWindow::new(false, state.clone(), None);
            main.open_without_focus().unwrap();
            let window = windows.borrow_mut().pop().expect("the window's adapter");
            let ui = main.window().unwrap();
            let t = ui.global::<Theme>();
            t.set_name(theme);
            t.set_font_family("Inter".into());
            t.set_ascent(1984.0 / 2048.0);
            t.set_descent(494.0 / 2048.0);
            t.set_static_weights(false);
            t.set_mono_family("DejaVu Sans Mono".into());
            t.set_mono_ascent(1901.0 / 2048.0);
            t.set_mono_descent(483.0 / 2048.0);
            window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.0 });
            window.set_size(PhysicalSize::new(size.0, size.1));
            state.apply(&f::settings(true, true));
            for event in scene(name) {
                state.apply(&event);
            }
            if name == "undo" {
                let toasts = main.toasts();
                toasts.say(Tone::Error, "The note could not be saved.");
                toasts.offer_undo("2 phrases deleted.", || {});
            }
            if name == "focus" {
                // Shift+Tab twice from the window: Dismiss, then the button.
                for _ in 0..2 {
                    let shift: slint::SharedString = Key::Shift.into();
                    let tab: slint::SharedString = Key::Tab.into();
                    ui.window().dispatch_event(WindowEvent::KeyPressed {
                        text: shift.clone(),
                    });
                    ui.window()
                        .dispatch_event(WindowEvent::KeyPressed { text: tab.clone() });
                    ui.window()
                        .dispatch_event(WindowEvent::KeyReleased { text: tab });
                    ui.window()
                        .dispatch_event(WindowEvent::KeyReleased { text: shift });
                }
            }
            advance(Duration::from_millis(500));
            render(&window, size);
            advance(Duration::from_millis(500));
            pictures.push((format!("{name}-{theme_name}"), render(&window, size)));
            main.close();
            advance(Duration::from_millis(50));
        }
    }
    pictures
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/toasts-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target/toasts-golden-diffs"))
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_TOASTS_GOLDENS").is_ok_and(|u| u == "1") {
        actual.write(&path);
        return None;
    }
    let golden = match Picture::read(&path) {
        Ok(golden) => golden,
        Err(e) => {
            // A new scene: its picture is there to look at and commit.
            actual.write(&diffs().join(format!("{name}-actual.png")));
            return Some(format!("{name}: {e}"));
        }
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
fn every_scene_matches_its_golden_pictures() {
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
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_TOASTS_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
