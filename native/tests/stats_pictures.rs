//! The golden pictures of the Stats page: the whole main window on Stats, in
//! Midnight and Pewter, drawn headless by Slint's software renderer in the
//! bundled Inter, on the fixture engine (invented numbers and names, nothing
//! real is read), against `native/tests/stats-goldens/<scene>-<theme>.png`.
//! The same pattern and tolerance as General's (`tests/general_pictures.rs`):
//! a pixel differs when a channel moves by more than 8 of 255, and a picture
//! fails when more than 0.1% of its pixels do.
//!
//! Scenes, 1120 x 760 unless said: `year` (the approved picture), `week`
//! (its last 7 days, the rest of the map faded), `all` (more than a year),
//! `before` (days from History, without apps), `start` (the first two days),
//! `new` (nothing dictated yet), `off` (turned off, with the days before),
//! `off-empty` (turned off, nothing kept), `long` (names as long as they
//! come), `error` (a later read failed) and `failed` (the first one did),
//! `day` (the pointer on a day), `keys` (the keyboard on another), `compact`
//! (960 x 660), `narrow` (860 x 660, two cards to a row) and `wide`
//! (1600 x 1000).
//!
//! `-125` and `-150` are `year` on a scaled screen: at 125 percent
//! (1120 x 760 logical px) and 150 percent (960 x 660, the most a small
//! laptop leaves).
//!
//! Refresh with `SCRIBE_STATS_GOLDENS=1 cargo test --test stats_pictures`,
//! then look at the pictures before committing them. A failure writes the
//! picture (a new one too) and a difference image to
//! `target/stats-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_native::nav::Page;
use scribe_native::pages::stats::{
    fixtures::{FixtureStats, Scene},
    model::Range,
    show,
};
use scribe_native::state::ShellState;
use scribe_native::ui::{ScribeWindow, Theme, ThemeName};
use scribe_native::update_fonts::UpdateFonts;
use scribe_native::window::MainWindow;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Key, Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

const CHANNEL_TOLERANCE: u8 = 8;
const PIXEL_SHARE: f64 = 0.001;

const WINDOW: (u32, u32) = (1120, 760);
const COMPACT: (u32, u32) = (960, 660);

/// Each picture: its name, what is kept, the days chosen and the window's
/// size.
const SCENES: [(&str, Scene, Range, (u32, u32)); 16] = [
    ("year", Scene::Year, Range::Year, WINDOW),
    ("week", Scene::Year, Range::Week, WINDOW),
    ("all", Scene::Years, Range::All, WINDOW),
    ("before", Scene::Before, Range::Year, WINDOW),
    ("start", Scene::Start, Range::Year, WINDOW),
    ("new", Scene::New, Range::Year, WINDOW),
    ("off", Scene::Off, Range::Year, WINDOW),
    ("off-empty", Scene::OffEmpty, Range::Year, WINDOW),
    ("long", Scene::Long, Range::Year, WINDOW),
    ("error", Scene::Year, Range::Year, WINDOW),
    ("failed", Scene::Year, Range::Year, WINDOW),
    ("day", Scene::Year, Range::Year, WINDOW),
    ("keys", Scene::Year, Range::Year, WINDOW),
    ("compact", Scene::Year, Range::Year, COMPACT),
    ("narrow", Scene::Year, Range::Year, (860, 660)),
    ("wide", Scene::Year, Range::Year, (1600, 1000)),
];

/// The scaled screens drawn: the scale and the window's size (logical px).
const SCALED: [(f32, (u32, u32)); 2] = [(1.25, WINDOW), (1.5, COMPACT)];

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
        for (name, scene, range, size) in SCENES {
            let (main, window) =
                open_scene(&windows, &advance, name, (scene, range), theme, 1.0, size);
            render(&window, size);
            advance(Duration::from_secs(1));
            pictures.push((format!("{name}-{theme_name}"), render(&window, size)));
            main.close();
            advance(Duration::from_millis(50));
        }
        // The layout on a scaled screen.
        for (scale, (w, h)) in SCALED {
            let year = (Scene::Year, Range::Year);
            let (main, window) = open_scene(&windows, &advance, "year", year, theme, scale, (w, h));
            let size = (
                (w as f32 * scale).round() as u32,
                (h as f32 * scale).round() as u32,
            );
            render(&window, size);
            advance(Duration::from_secs(1));
            pictures.push((
                format!("year-{theme_name}-{}", (scale * 100.0).round() as u32),
                render(&window, size),
            ));
            main.close();
            advance(Duration::from_millis(50));
        }
    }
    pictures
}

/// The main window open on Stats with `scene` kept and `range` chosen, at
/// `size` (logical px) and `scale`, in Inter, and brought to what the
/// picture `name` shows.
fn open_scene(
    windows: &Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>,
    advance: &dyn Fn(Duration),
    name: &str,
    (scene, range): (Scene, Range),
    theme: ThemeName,
    scale: f32,
    size: (u32, u32),
) -> (MainWindow, Rc<MinimalSoftwareWindow>) {
    let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
    let engine = Arc::new(FixtureStats::showing(scene));
    if name == "failed" {
        engine.fail_next("The database is locked.");
    }
    main.use_stats(engine.clone());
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
    window.dispatch_event(WindowEvent::ScaleFactorChanged {
        scale_factor: scale,
    });
    window.set_size(PhysicalSize::new(
        (size.0 as f32 * scale).round() as u32,
        (size.1 as f32 * scale).round() as u32,
    ));
    main.navigate(Page::Stats);
    let page = main.stats().expect("the page opened");
    page.choose(range);
    page.wait_idle();
    if name == "error" {
        engine.fail_next("The database is locked.");
        page.refresh();
        page.wait_idle();
    }
    // `show::bind` draws through the event loop, which this platform has
    // none of.
    show::show(&ui, &page.model());
    advance(Duration::from_secs(1));
    // After the window took its size (which sets the scale itself): the
    // borders as whole device pixels, as the shell draws them.
    if scale != 1.0 {
        t.set_device_scale(scale);
        advance(Duration::from_secs(1));
    }
    match name {
        // A day in the map's last quarter, whatever its numbers.
        "day" => {
            let map = map(&ui);
            let (at, size) = (map.absolute_position(), map.size());
            window.dispatch_event(WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(
                    at.x + size.width * 0.8,
                    at.y + size.height * 0.8,
                ),
            });
            advance(Duration::from_secs(1));
        }
        // The page's last stop is the window's last one: two weeks and a
        // day before today.
        "keys" => {
            let shift: slint::SharedString = Key::Shift.into();
            window.dispatch_event(WindowEvent::KeyPressed {
                text: shift.clone(),
            });
            press(&window, Key::Tab);
            window.dispatch_event(WindowEvent::KeyReleased { text: shift });
            let today = map(&ui).accessible_value();
            for key in [Key::LeftArrow, Key::LeftArrow, Key::UpArrow] {
                press(&window, key);
            }
            assert_ne!(map(&ui).accessible_value(), today, "the keys moved it");
            advance(Duration::from_secs(1));
        }
        _ => {}
    }
    (main, window)
}

fn map(ui: &ScribeWindow) -> ElementHandle {
    ElementHandle::find_by_accessible_label(ui, "Words by day")
        .find(|e| e.accessible_role() == Some(AccessibleRole::Slider))
        .expect("the map of the days")
}

fn press(window: &MinimalSoftwareWindow, key: Key) {
    let text: slint::SharedString = key.into();
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/stats-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target/stats-golden-diffs"))
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_STATS_GOLDENS").is_ok_and(|u| u == "1") {
        actual.write(&path);
        return None;
    }
    let golden = match Picture::read(&path) {
        Ok(golden) => golden,
        Err(e) => {
            // A new picture, to be looked at and kept.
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
fn every_state_matches_its_golden_pictures() {
    let pictures = draw_all();
    let mut failures = Vec::new();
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
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_STATS_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
