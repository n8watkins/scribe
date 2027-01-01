//! The golden pictures of listening's question on the screen: the questions,
//! and the cards of a recorded call, in a light and a dark theme at 100 and
//! 150 percent, from the
//! controller the shell runs and in the words scribe-core has for them, drawn
//! headless by Slint's software renderer in the bundled Inter over a mid gray
//! (the corners are see-through), against
//! `native/tests/listening-question-goldens/<scene>-<theme>-<percent>.png`.
//! The pattern is the mark's (`tests/listening_mark_pictures.rs`).
//!
//! It also counts what a waiting question costs: once drawn, nothing asks for
//! another frame.
//!
//! Refresh with `SCRIBE_QUESTION_GOLDENS=1 cargo test --test
//! listening_question_pictures`, then look at the pictures before committing
//! them. A failure writes the picture to
//! `target/listening-question-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use scribe_core::{ambient::Answered, core::CoreCell, events::CoreEvent, settings::AppSettings};
use scribe_native::floating::set_monitors;
use scribe_native::made_up::listening;
use scribe_native::on_screen::Told;
use scribe_native::place::Rect;
use scribe_native::question_window::{SETTLES_IN, WARNS_AFTER};
use scribe_native::ui::{QuestionWindow, Theme};
use scribe_native::update_fonts::UpdateFonts;
use scribe_native::{mark_window, question_window};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PlatformError, Rgb8Pixel};

const CHANNEL_TOLERANCE: u8 = 8;
const PIXEL_SHARE: f64 = 0.002;
const THEMES: [&str; 2] = ["daylight", "midnight"];
const PERCENT: [u32; 2] = [100, 150];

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

/// The states of `src/made_up.rs` that have a card, and `-failed` after a
/// question whose answer was not taken.
const SCENES: [&str; 19] = [
    "guest",
    "call",
    "still-here",
    "call-records",
    "call-records-failed",
    "call-browser",
    "call-alone",
    "call-alone-failed",
    "recording-second",
    "recording-silent",
    "recording-still-on",
    "recording-my-side",
    "recording-my-side-broken",
    "recording-their-side",
    "recording-their-side-broken",
    "recording-both-sides",
    "recording-everything",
    "recording-not-saved",
    "recording-waits",
];
/// "Stop" failed.
const NOT_STOPPED: &str = "not-stopped";

fn scenes() -> impl Iterator<Item = &'static str> {
    SCENES.into_iter().chain([NOT_STOPPED])
}

fn names() -> impl Iterator<Item = String> {
    scenes().flat_map(|scene| {
        THEMES.into_iter().flat_map(move |theme| {
            PERCENT
                .into_iter()
                .map(move |percent| format!("{scene}-{theme}-{percent}"))
        })
    })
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
    let advance = |time: Duration| {
        clock.set(clock.get() + time);
        slint::platform::update_timers_and_animations();
    };
    set_monitors(vec![Rect {
        x: 0,
        y: 0,
        w: 2560,
        h: 1440,
    }]);
    let settings = AppSettings {
        show_listening_mark: false,
        ..AppSettings::default()
    };
    mark_window::start(CoreCell::new(), &settings, |_| {});
    question_window::start(&settings, |_| {});
    let send = |event: CoreEvent| {
        question_window::with(|card| card.on_event(&event)).expect("the card runs");
    };

    let mut pictures = Vec::new();
    let mut number = 0;
    for scene in scenes() {
        for theme in THEMES {
            send(CoreEvent::SettingsChanged(AppSettings {
                theme: theme.into(),
                ..settings.clone()
            }));
            for percent in PERCENT {
                let name = format!("{scene}-{theme}-{percent}");
                number += 1;
                if scene == NOT_STOPPED {
                    question_window::not_stopped("Discord");
                } else {
                    let state = listening(scene.trim_end_matches("-failed"));
                    let mut told = state.expect("a state").told;
                    if let Some(asked) = &mut told.calls.question {
                        asked.number = number;
                    }
                    if let Some(now) = &mut told.listening
                        && let Some(asking) = &mut now.question
                    {
                        asking.number = number;
                    }
                    told.events().into_iter().for_each(send);
                    advance(WARNS_AFTER);
                }
                let window = windows.borrow().last().expect("its adapter").clone();
                let ui: QuestionWindow =
                    question_window::with(|card| card.window().map(ComponentHandle::clone_strong))
                        .flatten()
                        .expect("the card's window was made");
                if scene.ends_with("-failed") {
                    advance(SETTLES_IN);
                    // The record button, or the only other one.
                    ui.invoke_answer(0);
                    question_window::answered(number, Answered::Failed);
                }
                let look = ui.global::<Theme>();
                look.set_font_family("Inter".into());
                look.set_ascent(1984.0 / 2048.0);
                look.set_descent(494.0 / 2048.0);
                look.set_static_weights(false);
                window.dispatch_event(WindowEvent::ScaleFactorChanged {
                    scale_factor: percent as f32 / 100.0,
                });
                // Measured in Inter now, not in the font it was first placed
                // with.
                question_window::displays_changed();
                let picture = render(&window);
                assert!(
                    !window.has_active_animations(),
                    "{name}: something moves while nothing changes"
                );
                advance(SETTLES_IN);
                let timer = slint::platform::duration_until_next_timer_update();
                assert_eq!(timer, None, "{name}: a timer runs while nothing changes");
                pictures.push((name, picture));
                if scene == NOT_STOPPED {
                    ui.invoke_answer(0);
                }
                Told::default().events().into_iter().for_each(send);
            }
        }
    }
    pictures
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/listening-question-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("target/listening-question-golden-diffs")
        })
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_QUESTION_GOLDENS").is_ok_and(|u| u == "1") {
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
fn every_question_matches_its_golden_picture() {
    let mut failures = Vec::new();
    for (name, picture) in &draw_all() {
        failures.extend(check(name, picture));
    }
    for file in std::fs::read_dir(goldens()).into_iter().flatten().flatten() {
        let name = file.file_name().to_string_lossy().to_string();
        let scene = name.strip_suffix(".png").unwrap_or(&name);
        if !names().any(|name| name == scene) {
            failures.push(format!("{name} is no question's picture"));
        }
    }
    assert!(
        failures.is_empty(),
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_QUESTION_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
