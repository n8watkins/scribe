//! The golden pictures of the mark of all-day listening: every state, and
//! the ten seconds after the microphone opened, from the controller the shell
//! runs, drawn headless by Slint's software renderer in the bundled Inter over
//! a mid gray (the mark is see-through), against
//! `native/tests/listening-mark-goldens/<scene>.png`. The pattern, the
//! tolerance and the double size are the pill's (`tests/pill_pictures.rs`).
//!
//! It also counts what a still mark costs: once drawn, nothing asks for
//! another frame.
//!
//! Refresh with `SCRIBE_MARK_GOLDENS=1 cargo test --test
//! listening_mark_pictures`, then look at the pictures before committing
//! them. A failure writes the picture to `target/listening-mark-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use scribe_core::{
    ambient::shown::{Main, Mark, Shown},
    core::CoreCell,
    settings::AppSettings,
};
use scribe_native::made_up;
use scribe_native::mark_window::{self, OPENED_FOR};
use scribe_native::on_screen::Told;
use scribe_native::ui::Theme;
use scribe_native::update_fonts::UpdateFonts;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

const CHANNEL_TOLERANCE: u8 = 8;
/// Of a picture this small: one pixel in a hundred.
const PIXEL_SHARE: f64 = 0.01;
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

/// With its mark, or none for a recorded call.
const SCENES: [(&str, Option<Mark>); 15] = [
    ("off", Some(Mark::None)),
    ("recording-room", Some(Mark::Listening)),
    ("listening", Some(Mark::Listening)),
    ("paused", Some(Mark::Paused)),
    ("away", Some(Mark::Away)),
    ("answer", Some(Mark::Answer)),
    ("problem", Some(Mark::Problem)),
    // A recorded call (`src/made_up.rs`), 12 minutes and 4 seconds after its
    // start.
    ("recording", None),
    ("recording-browser", None),
    ("recording-silent", None),
    ("recording-still-on", None),
    ("recording-stopping", None),
    ("recording-long-name", None),
    ("recording-an-hour", None),
    ("recording-starts", None),
];

/// What the mark is told for a scene, and sets its clock.
fn told(name: &str, mark: Option<Mark>) -> Told {
    if let Some(mark) = mark {
        let shown = Shown {
            mark,
            text: name.into(),
            main: Main::Pause,
            hears: mark == Mark::Listening,
            asks_when_away: false,
            question: None,
            just_over: None,
        };
        return Told {
            listening: Some(shown),
            ..Told::default()
        };
    }
    let seconds = match name {
        "recording-an-hour" => 3600 + 2 * 60 + 4,
        "recording-starts" => 0,
        _ => 12 * 60 + 4,
    };
    mark_window::set_now(made_up::recorded_since().0 + seconds * 1_000_000);
    let mut told = made_up::listening(name)
        .or_else(|| made_up::listening("recording"))
        .expect("a state")
        .told;
    if name == "recording-long-name" {
        let recording = told.calls.recording.as_mut().expect("it records");
        recording.app = "A Meeting App With a Very Long Name".into();
    }
    told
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

    mark_window::start(CoreCell::new(), &AppSettings::default(), |_| {});
    let mut pictures = Vec::new();
    for (name, mark) in SCENES {
        if name == "listening" {
            // The words of the scene before are over.
            advance(OPENED_FOR);
        }
        for event in told(name, mark).events() {
            mark_window::with(|on| on.on_event(&event)).unwrap();
        }
        let window = windows.borrow().last().expect("the mark's adapter").clone();
        let ui = mark_window::with(|on| on.window().map(ComponentHandle::clone_strong))
            .flatten()
            .expect("the mark's window was made");
        ui.global::<Theme>().set_font_family("Inter".into());
        window.dispatch_event(WindowEvent::ScaleFactorChanged {
            scale_factor: SCALE as f32,
        });
        let words = name == "recording-room";
        assert_eq!(!ui.get_words().is_empty(), words, "{name}");
        let records = mark.is_none();
        if name == "recording-stopping" {
            ui.set_stopping(true);
        }
        // Measured in Inter now, not in the font it was first placed with.
        let width = if words || records {
            ui.get_wide().ceil()
        } else {
            32.0
        };
        window.set_size(PhysicalSize::new(width as u32 * SCALE, 32 * SCALE));
        let picture = render(&window);
        assert!(
            !window.has_active_animations(),
            "{name}: something moves while nothing changes"
        );
        advance(Duration::from_secs(1));
        // The red mark's clock is written once a second.
        assert!(
            records || !window.draw_if_needed(|_| {}),
            "{name}: drawn again while nothing changes"
        );
        if !words && !records {
            let timer = slint::platform::duration_until_next_timer_update();
            assert_eq!(timer, None, "{name}: a timer runs while nothing changes");
        }
        pictures.push((name.to_string(), picture));
    }
    pictures
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/listening-mark-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("target/listening-mark-golden-diffs")
        })
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_MARK_GOLDENS").is_ok_and(|u| u == "1") {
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
        if !SCENES.iter().any(|(name, _)| *name == scene) {
            failures.push(format!("{name} is no scene's picture"));
        }
    }
    assert!(
        failures.is_empty(),
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_MARK_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
