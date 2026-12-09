//! The golden pictures of the Developer page (Stage 4): the whole main
//! window on Developer, in Midnight and Pewter, drawn headless by Slint's
//! software renderer in the bundled Inter, on the fixture engine, against
//! `native/tests/developer-goldens/<scene>-<theme>.png`. The same pattern
//! and tolerance as General's (`tests/general_pictures.rs`): a pixel differs
//! when a channel moves by more than 8 of 255, and a picture fails when more
//! than 0.1% of its pixels do.
//!
//! Scenes: `default` (Scribe Dev, both cards, 1120 x 760), `loaded` (after
//! "Load production defaults": today's line under the button, and every
//! "More" opened), `refused` (a load refused: its words in the error line),
//! `no-hotkeys` (a copy started without `--hotkeys`: the button off and the
//! line saying why), `stable` (a stable build: the resolution card alone, in
//! the first column), `compact` (960 x 660, the Compact window's tighter
//! cards) and `narrow` (860 x 660: one column).
//!
//! Refresh with `SCRIBE_DEVELOPER_GOLDENS=1 cargo test --test
//! developer_pictures`, then look at the pictures before committing them. A
//! failure writes the picture and a difference image to
//! `target/developer-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_core::settings::AppSettings;
use scribe_native::nav::Page;
use scribe_native::pages::developer::{fixtures::FixtureDeveloper, show};
use scribe_native::state::ShellState;
use scribe_native::ui::{Theme, ThemeName};
use scribe_native::update_fonts::UpdateFonts;
use scribe_native::window::MainWindow;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

const CHANNEL_TOLERANCE: u8 = 8;
const PIXEL_SHARE: f64 = 0.001;

/// The scenes and the window size each is drawn at.
const SCENES: [(&str, (u32, u32)); 7] = [
    ("default", (1120, 760)),
    ("loaded", (1120, 760)),
    ("refused", (1120, 760)),
    ("no-hotkeys", (1120, 760)),
    ("stable", (1120, 760)),
    ("compact", (960, 660)),
    ("narrow", (860, 660)),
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
        for (scene, size) in SCENES {
            let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
            let engine = Arc::new(FixtureDeveloper::new(None));
            engine.set_dev(scene != "stable");
            engine.set_hotkeys(scene != "no-hotkeys");
            main.use_developer(engine.clone());
            main.apply_settings(&AppSettings {
                developer_settings_enabled: true,
                ..AppSettings::default()
            });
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
            main.navigate(Page::Developer);
            let page = main.developer().expect("the page opened");
            let settle = || {
                page.wait_idle();
                show::show(&ui, &page.model());
                advance(Duration::from_secs(1));
            };
            settle();
            if scene == "loaded" {
                page.load_production_defaults();
                settle();
                for row in [
                    "Content size (CSS px)",
                    "Outer window (physical px)",
                    "Load my production defaults",
                ] {
                    ElementHandle::find_by_accessible_label(&ui, &format!("More about {row}"))
                        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
                        .unwrap_or_else(|| panic!("the More about {row} link"))
                        .invoke_accessible_default_action();
                }
                settle();
            }
            if scene == "refused" {
                engine.fail_next("The settings could not be saved.");
                page.load_production_defaults();
                settle();
            }
            render(&window, size);
            advance(Duration::from_secs(1));
            pictures.push((format!("{scene}-{theme_name}"), render(&window, size)));
            main.close();
            advance(Duration::from_millis(50));
        }
    }
    // With `SCRIBE_DEVELOPER_PICTURES=<folder>`: the default page's boxes
    // at 100, 125 and 150 percent, at the window sizes the Windows look
    // compares (`scripts/developer.ps1 -Look`), in the bundled Inter or,
    // with `SCRIBE_DEVELOPER_FONT=system`, the shell's own font (Segoe UI on
    // Windows), for the boxes beside today's real app.
    if let Some(folder) = std::env::var_os("SCRIBE_DEVELOPER_PICTURES").map(PathBuf::from) {
        let system_font = std::env::var("SCRIBE_DEVELOPER_FONT").is_ok_and(|f| f == "system");
        for (scale, w, h) in [
            (1.0f32, 1120u32, 760u32),
            (1.25, 1120, 760),
            (1.5, 960, 660),
        ] {
            let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
            main.use_developer(Arc::new(FixtureDeveloper::new(None)));
            main.apply_settings(&AppSettings {
                developer_settings_enabled: true,
                ..AppSettings::default()
            });
            main.open_without_focus().unwrap();
            let window = windows.borrow_mut().pop().expect("the window's adapter");
            let ui = main.window().unwrap();
            let t = ui.global::<Theme>();
            t.set_name(ThemeName::Midnight);
            if !system_font {
                t.set_font_family("Inter".into());
                t.set_ascent(1984.0 / 2048.0);
                t.set_descent(494.0 / 2048.0);
                t.set_static_weights(false);
            }
            window.dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
            window.set_size(PhysicalSize::new(
                (w as f32 * scale).round() as u32,
                (h as f32 * scale).round() as u32,
            ));
            main.navigate(Page::Developer);
            let page = main.developer().expect("the page opened");
            page.wait_idle();
            show::show(&ui, &page.model());
            advance(Duration::from_secs(1));
            // After the window took its size (which sets the scale itself).
            t.set_device_scale(scale);
            advance(Duration::from_secs(1));
            std::fs::create_dir_all(&folder).unwrap();
            write_geometry(
                &ui,
                &folder.join(format!("default-geometry-{}.json", (scale * 100.0) as u32)),
            );
            main.close();
            advance(Duration::from_millis(50));
        }
    }
    pictures
}

/// Where the page's parts are (logical px), in the shape of today's
/// geometry (`gallery/web/developer-scenes.mjs`, `geometry`): the two cards,
/// the three rows, the two sizes, the three "More" links, the hint, the
/// button and the line under it.
fn write_geometry(ui: &scribe_native::ui::ScribeWindow, path: &Path) {
    use serde_json::{Value, json};
    let b = |e: &ElementHandle| {
        let (p, s) = (e.absolute_position(), e.size());
        json!([p.x, p.y, s.width, s.height])
    };
    // Where the second card starts: what lies at or right of it is the
    // second card's.
    let second = ElementHandle::find_by_element_type_name(ui, "HotkeysCard")
        .next()
        .map_or(f32::INFINITY, |e| e.absolute_position().x);
    let sorted = |kind: &str| {
        let mut all: Vec<ElementHandle> =
            ElementHandle::find_by_element_type_name(ui, kind).collect();
        // Today's order (the document's): the first card's, top to bottom,
        // then the second's.
        let key = |e: &ElementHandle| {
            let p = e.absolute_position();
            (p.x >= second, p.y, p.x)
        };
        all.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap());
        all
    };
    let first = |kind: &str| sorted(kind).first().map(b).unwrap_or(Value::Null);
    let boxes = |kind: &str| Value::Array(sorted(kind).iter().map(b).collect());
    let button = |label: &str| {
        ElementHandle::find_by_accessible_label(ui, label)
            .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
            .map(|e| b(&e))
            .unwrap_or(Value::Null)
    };
    let geometry = json!({
        "resolutionCard": first("ResolutionCard"),
        "hotkeysCard": first("HotkeysCard"),
        "rows": boxes("MoreSetting"),
        "values": boxes("Value"),
        "mores": Value::Array(
            [
                "Content size (CSS px)",
                "Outer window (physical px)",
                "Load my production defaults",
            ]
            .iter()
            .map(|row| button(&format!("More about {row}")))
            .collect(),
        ),
        "hint": first("Hint"),
        "load": button("Load production defaults"),
        "notice": Value::Null,
    });
    std::fs::write(path, serde_json::to_string_pretty(&geometry).unwrap()).unwrap();
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/developer-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("target/developer-golden-diffs")
        })
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_DEVELOPER_GOLDENS").is_ok_and(|u| u == "1") {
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
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_DEVELOPER_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
