//! The golden pictures of the Dictation page (Stage 4): the whole main
//! window on Dictation, in Midnight and Daylight (named Pewter in today's
//! app), drawn headless by Slint's
//! software renderer in the bundled Inter, on the fixture engine, against
//! `native/tests/dictation_page-goldens/<scene>-<theme>.png`. The same
//! pattern and tolerance as General's (`tests/general_pictures.rs`): a pixel
//! differs when a channel moves by more than 8 of 255, and a picture fails
//! when more than 0.1% of its pixels do.
//!
//! Scenes (`pages::dictation_page::fixtures::SCENES`, 1120 x 760):
//! `default` (Insert at cursor, pasting with the clipboard put back, the
//! pill as the waveform and text), `keep`, `type`, `copy`, `save` and
//! `pill-off`; and `error` (a refused save and the error line), `compact`
//! (960 x 660, the Compact window's tighter cards) and `open` (the Insert
//! method list open).
//!
//! With `SCRIBE_DICTATION_PAGE_PICTURES=<folder>` it also writes the
//! pictures there, and the page's boxes (logical px, by what a screen
//! reader calls each control) for the scenes the Windows look compares
//! (`LOOK_SCENES`) at 100, 125 and 150 percent and the window sizes it uses:
//! `<scene>-geometry-<percent>.json`, in the shell's own font when
//! `SCRIBE_DICTATION_PAGE_FONT=system` (Segoe UI on Windows,
//! `scripts/dictation_page.ps1 -Look`), else in Inter.
//!
//! Refresh with `SCRIBE_DICTATION_PAGE_GOLDENS=1 cargo test --test
//! dictation_page_pictures`, then look at the pictures before committing
//! them. A failure writes the picture and a difference image to
//! `target/dictation_page-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use scribe_native::nav::Page;
use scribe_native::pages::dictation_page::{
    engine::{Change, Method},
    fixtures::{FixtureDictation, SCENES, scene},
    show,
};
use scribe_native::state::ShellState;
use scribe_native::ui::{Theme, ThemeName};
use scribe_native::update_fonts::UpdateFonts;
use scribe_native::window::MainWindow;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

const CHANNEL_TOLERANCE: u8 = 8;
const PIXEL_SHARE: f64 = 0.001;
/// The scenes the Windows look pictures beside today's and measures.
const LOOK_SCENES: [&str; 4] = ["default", "type", "copy", "pill-off"];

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

/// The golden scenes and the window size each is drawn at.
fn golden_scenes() -> Vec<(&'static str, (u32, u32))> {
    let mut scenes: Vec<_> = SCENES.iter().map(|s| (*s, (1120, 760))).collect();
    scenes.extend([
        ("error", (1120, 760)),
        ("compact", (960, 660)),
        ("open", (1120, 760)),
    ]);
    scenes
}

fn inter(t: &Theme<'_>) {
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
    let folder = std::env::var_os("SCRIBE_DICTATION_PAGE_PICTURES").map(PathBuf::from);

    let mut pictures = Vec::new();
    for (theme_name, theme) in [
        ("midnight", ThemeName::Midnight),
        ("daylight", ThemeName::Daylight),
    ] {
        for (name, size) in golden_scenes() {
            let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
            let engine = Arc::new(FixtureDictation::new(None));
            engine.set_settings(scene(name).unwrap_or_else(|| scene("default").unwrap()));
            main.use_dictation_page(engine.clone());
            main.open_without_focus().unwrap();
            let window = windows.borrow_mut().pop().expect("the window's adapter");
            let ui = main.window().unwrap();
            let t = ui.global::<Theme>();
            t.set_name(theme);
            inter(&t);
            window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.0 });
            window.set_size(PhysicalSize::new(size.0, size.1));
            main.navigate(Page::Dictation);
            let page = main.dictation_page().expect("the page opened");
            let settle = || {
                page.wait_idle();
                show::show(&ui, &page.model());
                advance(Duration::from_secs(1));
            };
            settle();
            if name == "error" {
                engine.fail_next("The settings could not be saved.");
                page.change(Change::Method(Method::Type));
                settle();
            }
            if name == "open" {
                use i_slint_backend_testing::{AccessibleRole, ElementHandle};
                ElementHandle::find_by_accessible_label(&ui, "Insert method")
                    .find(|e| e.accessible_role() == Some(AccessibleRole::Combobox))
                    .expect("the Insert method list")
                    .invoke_accessible_default_action();
                advance(Duration::from_secs(1));
            }
            render(&window, size);
            advance(Duration::from_secs(1));
            pictures.push((format!("{name}-{theme_name}"), render(&window, size)));
            main.close();
            advance(Duration::from_millis(50));
        }
    }

    // The boxes the Windows look compares with today's, at each scale and
    // window size of the look (`scripts/dictation_page.ps1 -Look`).
    if let Some(folder) = &folder {
        for name in LOOK_SCENES {
            for (scale, w, h) in [
                (1.0f32, 1120u32, 760u32),
                (1.25, 1120, 760),
                (1.5, 960, 660),
            ] {
                let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
                let engine = Arc::new(FixtureDictation::new(None));
                engine.set_settings(scene(name).expect("a look scene"));
                main.use_dictation_page(engine);
                main.open_without_focus().unwrap();
                let window = windows.borrow_mut().pop().expect("the window's adapter");
                let ui = main.window().unwrap();
                let t = ui.global::<Theme>();
                if std::env::var("SCRIBE_DICTATION_PAGE_FONT").map_or(true, |f| f != "system") {
                    inter(&t);
                }
                window.dispatch_event(WindowEvent::ScaleFactorChanged {
                    scale_factor: scale,
                });
                window.set_size(PhysicalSize::new(
                    (w as f32 * scale).round() as u32,
                    (h as f32 * scale).round() as u32,
                ));
                main.navigate(Page::Dictation);
                let page = main.dictation_page().expect("the page opened");
                page.wait_idle();
                show::show(&ui, &page.model());
                advance(Duration::from_secs(1));
                // After the window took its size (which sets the scale itself).
                t.set_device_scale(scale);
                advance(Duration::from_secs(1));
                write_geometry(
                    &ui,
                    &folder.join(format!("{name}-geometry-{}.json", (scale * 100.0) as u32)),
                );
                main.close();
                advance(Duration::from_millis(50));
            }
        }
    }
    pictures
}

/// Where the page's cards, rows and controls are (logical px), by what a
/// screen reader calls them: `"<label> (<role>)"`. Today's side
/// (`gallery/web/dictation_page-scenes.mjs`) writes the same names.
fn write_geometry(ui: &scribe_native::ui::ScribeWindow, path: &Path) {
    use i_slint_backend_testing::ElementHandle;
    let mut found = serde_json::Map::new();
    for label in [
        "After you dictate",
        "Floating pill",
        "After dictation",
        "Insert method",
        "Show floating pill",
        "Pill style",
        "Insert at cursor",
        "Copy only",
        "Save only",
    ] {
        for e in ElementHandle::find_by_accessible_label(ui, label) {
            let role = e
                .accessible_role()
                .map(|r| format!("{r:?}"))
                .unwrap_or_default();
            let (p, s) = (e.absolute_position(), e.size());
            found.insert(
                format!("{label} ({role})"),
                serde_json::json!([p.x, p.y, s.width, s.height]),
            );
        }
    }
    for (i, e) in ElementHandle::find_by_element_type_name(ui, "Segmented").enumerate() {
        let (p, s) = (e.absolute_position(), e.size());
        found.insert(
            format!("Segmented {i}"),
            serde_json::json!([p.x, p.y, s.width, s.height]),
        );
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_string_pretty(&found).unwrap()).unwrap();
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/dictation_page-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("target/dictation_page-golden-diffs")
        })
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    if let Some(folder) = std::env::var_os("SCRIBE_DICTATION_PAGE_PICTURES") {
        actual.write(&Path::new(&folder).join(format!("{name}.png")));
    }
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_DICTATION_PAGE_GOLDENS").is_ok_and(|u| u == "1") {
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
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_DICTATION_PAGE_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
