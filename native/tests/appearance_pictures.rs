//! The golden pictures of the Appearance page (Stage 4): the whole main
//! window on Appearance, drawn headless by Slint's software renderer in the
//! bundled Inter, on the fixture engine, against
//! `native/tests/appearance-goldens/<scene>-<theme>.png`. The same pattern
//! and tolerance as History's and General's: a pixel differs when a channel
//! moves by more than 8 of 255, and a picture fails when more than 0.1% of
//! its pixels do.
//!
//! Scenes, in Midnight and Pewter (the theme chosen on the page is the
//! window's): `default` (1120 x 760), `error` (a refused save and the error
//! line), `compact` (960 x 660, the Compact window's tighter cards), `narrow`
//! (860 x 660: the lower cards in one column) and `large` (1320 x 880, the
//! Large window's thicker theme cards); and `custom` in the custom theme the
//! gallery and the frame's look use, with its five colors open.
//!
//! With `SCRIBE_APPEARANCE_PICTURES=<folder>` it also writes the pictures
//! and the page's boxes there: each scene's (`<scene>-geometry.json`, in
//! Inter) and the default and custom scenes' at 100, 125 and 150 percent at
//! the window sizes the Windows look compares (`scripts/appearance.ps1
//! -Look`), in the shell's own font with `SCRIBE_APPEARANCE_FONT=system`
//! (`<scene>-geometry-<percent>.json`).
//!
//! Refresh with `SCRIBE_APPEARANCE_GOLDENS=1 cargo test --test
//! appearance_pictures`, then look at the pictures before committing them.
//! A failure writes the picture and a difference image to
//! `target/appearance-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use scribe_core::settings::{AppSettings, CustomTheme};
use scribe_native::nav::Page;
use scribe_native::pages::appearance::{fixtures::FixtureAppearance, show};
use scribe_native::state::ShellState;
use scribe_native::ui::{Theme, ThemeName};
use scribe_native::update_fonts::UpdateFonts;
use scribe_native::window::{MainWindow, custom_colors};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

const CHANNEL_TOLERANCE: u8 = 8;
const PIXEL_SHARE: f64 = 0.001;

/// Each scene, the themes it is drawn in and the window size.
const SCENES: [(&str, &[&str], (u32, u32)); 6] = [
    ("default", &["midnight", "daylight"], (1120, 760)),
    ("error", &["midnight", "daylight"], (1120, 760)),
    ("compact", &["midnight", "daylight"], (960, 660)),
    ("narrow", &["midnight", "daylight"], (860, 660)),
    ("large", &["midnight", "daylight"], (1320, 880)),
    ("custom", &["custom"], (1120, 760)),
];

/// The custom theme of the gallery and the frame's look
/// (`gallery/web/frame-capture.mjs`, `CUSTOM`).
pub fn look_custom() -> CustomTheme {
    CustomTheme {
        background: "#1a1410".into(),
        surface: "#2a2018".into(),
        accent: "#f59e0b".into(),
        text: "#fef3c7".into(),
        text_muted: "#d6b98c".into(),
    }
}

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

fn theme_name(theme: &str) -> ThemeName {
    match theme {
        "daylight" => ThemeName::Daylight,
        "custom" => ThemeName::Custom,
        _ => ThemeName::Midnight,
    }
}

/// The page's stored settings for a theme: that theme chosen, the look's
/// custom colors.
fn settings_for(theme: &str) -> AppSettings {
    AppSettings {
        theme: theme.into(),
        custom_theme: look_custom(),
        ..AppSettings::default()
    }
}

fn inter(t: &Theme) {
    t.set_font_family("Inter".into());
    t.set_ascent(1984.0 / 2048.0);
    t.set_descent(494.0 / 2048.0);
    t.set_static_weights(false);
    t.set_mono_family("DejaVu Sans Mono".into());
    t.set_mono_ascent(1901.0 / 2048.0);
    t.set_mono_descent(483.0 / 2048.0);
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
    let folder = std::env::var_os("SCRIBE_APPEARANCE_PICTURES").map(PathBuf::from);

    let mut pictures = Vec::new();
    for (scene, themes, size) in SCENES {
        for &theme in themes {
            let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
            let engine = Arc::new(FixtureAppearance::new(None));
            engine.set_settings(settings_for(theme));
            main.use_appearance(engine.clone());
            main.open_without_focus().unwrap();
            let window = windows.borrow_mut().pop().expect("the window's adapter");
            let ui = main.window().unwrap();
            let t = ui.global::<Theme>();
            t.set_name(theme_name(theme));
            t.set_custom(custom_colors(&look_custom()));
            inter(&t);
            window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.0 });
            window.set_size(PhysicalSize::new(size.0, size.1));
            main.navigate(Page::Appearance);
            let page = main.appearance().expect("the page opened");
            let settle = || {
                advance(Duration::from_millis(50));
                page.wait_idle();
                show::show(&ui, &page.model());
                advance(Duration::from_secs(1));
            };
            settle();
            if scene == "error" {
                engine.fail_next("The settings could not be saved.");
                page.pick_theme("ocean");
                settle();
            }
            // The first drawing makes the page, which then reports the
            // window's size ("Now ..."); draw what that changed.
            render(&window, size);
            show::show(&ui, &page.model());
            advance(Duration::from_secs(1));
            let name = format!("{scene}-{theme}");
            if theme != "daylight"
                && let Some(folder) = &folder
            {
                write_geometry(&ui, &folder.join(format!("{scene}-geometry.json")));
            }
            pictures.push((name, render(&window, size)));
            main.close();
            advance(Duration::from_millis(50));
        }
    }

    // The default and custom scenes' boxes at 100, 125 and 150 percent, at
    // the window sizes the Windows look compares.
    if let Some(folder) = &folder {
        for scene in ["default", "custom"] {
            let theme = if scene == "custom" {
                "custom"
            } else {
                "midnight"
            };
            for (scale, w, h) in [
                (1.0f32, 1120u32, 760u32),
                (1.25, 1120, 760),
                (1.5, 960, 660),
            ] {
                let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
                let engine = Arc::new(FixtureAppearance::new(None));
                engine.set_settings(settings_for(theme));
                main.use_appearance(engine);
                main.open_without_focus().unwrap();
                let window = windows.borrow_mut().pop().expect("the window's adapter");
                let ui = main.window().unwrap();
                let t = ui.global::<Theme>();
                t.set_name(theme_name(theme));
                t.set_custom(custom_colors(&look_custom()));
                // `SCRIBE_APPEARANCE_FONT=system`: the shell's own font
                // (Segoe UI on Windows), for the boxes beside today's real
                // app; otherwise the bundled Inter.
                if std::env::var("SCRIBE_APPEARANCE_FONT").map_or(true, |f| f != "system") {
                    inter(&t);
                }
                window.dispatch_event(WindowEvent::ScaleFactorChanged {
                    scale_factor: scale,
                });
                window.set_size(PhysicalSize::new(
                    (w as f32 * scale).round() as u32,
                    (h as f32 * scale).round() as u32,
                ));
                main.navigate(Page::Appearance);
                let page = main.appearance().expect("the page opened");
                advance(Duration::from_millis(50));
                page.wait_idle();
                show::show(&ui, &page.model());
                advance(Duration::from_secs(1));
                render(
                    &window,
                    (
                        (w as f32 * scale).round() as u32,
                        (h as f32 * scale).round() as u32,
                    ),
                );
                show::show(&ui, &page.model());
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
        "Color theme",
        "Midnight",
        "Ocean",
        "Slate",
        "Emerald",
        "Violet",
        "Pewter",
        "Custom",
        "Background",
        "Surface",
        "Accent",
        "Text",
        "Muted text",
        "Pill colors",
        "Pill color",
        "Note pill color",
        "Pill background",
        "Window size",
        "Compact 960 x 660",
        "Standard 1120 x 760",
        "Large 1320 x 880",
        "Keep the current size",
    ] {
        for e in ElementHandle::find_by_accessible_label(ui, label) {
            let role = e
                .accessible_role()
                .map(|r| format!("{r:?}"))
                .unwrap_or_default();
            put(format!("{label} ({role})"), &e);
        }
    }
    for kind in ["CustomField", "ThemeCard", "SizePreset", "PillSetting"] {
        for (i, e) in ElementHandle::find_by_element_type_name(ui, kind).enumerate() {
            put(format!("{kind} {i}"), &e);
        }
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_string_pretty(&found).unwrap()).unwrap();
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/appearance-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("target/appearance-golden-diffs")
        })
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    if let Some(folder) = std::env::var_os("SCRIBE_APPEARANCE_PICTURES") {
        actual.write(&Path::new(&folder).join(format!("{name}.png")));
    }
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_APPEARANCE_GOLDENS").is_ok_and(|u| u == "1") {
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
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_APPEARANCE_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
