//! The golden pictures of the History page (Stage 4): the whole main
//! window on History in each state the proofs picture beside today's
//! (`scripts/history.ps1 -Look`), in Midnight and Pewter, drawn headless by
//! Slint's software renderer in the bundled Inter, on the fixture engine,
//! with dates in UTC, against `native/tests/history-goldens/<scene>-<theme>.png`.
//!
//! As the update screens' golden pictures: a pixel differs when a channel
//! moves by more than 8 of 255, and a picture fails when more than 0.1% of
//! its pixels do.
//!
//! Refresh with `SCRIBE_HISTORY_GOLDENS=1 cargo test --test history_pictures`,
//! then look at the pictures before committing them. A failure writes the
//! picture and a difference image to `target/history-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use chrono::FixedOffset;
use scribe_native::nav::Page;
use scribe_native::pages::history::{
    fixtures::{FixtureHistory, FixturePlayer},
    model::{Tab, Zone},
    show,
};
use scribe_native::state::ShellState;
use scribe_native::ui::{HistoryData, Theme, ThemeName};
use scribe_native::update_fonts::UpdateFonts;
use scribe_native::window::MainWindow;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

const SIZE: (u32, u32) = (1120, 760);
const CHANNEL_TOLERANCE: u8 = 8;
const PIXEL_SHARE: f64 = 0.001;

/// The states pictured: the window opened on History, then what the scene
/// does to it.
pub const SCENES: [&str; 7] = [
    "empty",
    "filled",
    "search",
    "search-none",
    "open",
    "combine",
    "delete",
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

type Windows = Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>;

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
    let (width, height) = SIZE;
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

/// Draws every scene in both themes.
fn draw_all() -> Vec<(String, Picture)> {
    let windows: Windows = Rc::new(RefCell::new(Vec::new()));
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
        for scene in SCENES {
            let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
            let count = if scene == "empty" { 0 } else { 12 };
            let engine = Arc::new(FixtureHistory::new(count, None));
            main.use_history(engine, Arc::new(FixturePlayer::new(None, true)));
            main.set_history_zone(Zone::Fixed(FixedOffset::east_opt(0).unwrap()));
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
            window.set_size(PhysicalSize::new(SIZE.0, SIZE.1));
            main.navigate(Page::History);
            let page = main.history().expect("the page opened");
            let settle = || {
                page.wait_idle();
                show::show(&ui, &page.model().view());
                advance(Duration::from_secs(1));
            };
            settle();
            let data = ui.global::<HistoryData>();
            match scene {
                "search" => {
                    data.set_query("two".into());
                    page.set_query("two");
                    std::thread::sleep(Duration::from_millis(250));
                }
                "search-none" => {
                    data.set_query("nothing like this".into());
                    page.set_query("nothing like this");
                    std::thread::sleep(Duration::from_millis(250));
                }
                // The entry with line breaks, alone, open.
                "open" => {
                    data.set_query("Recipe".into());
                    page.set_query("Recipe");
                    std::thread::sleep(Duration::from_millis(250));
                    page.toggle_expanded("fx00007");
                }
                "combine" => {
                    page.toggle_select("fx00001");
                    page.toggle_select("fx00002");
                    page.combine();
                }
                "delete" => data.invoke_delete("fx00001".into()),
                _ => {}
            }
            settle();
            assert_eq!(page.model().tab, Tab::Dictations);
            render(&window);
            advance(Duration::from_secs(1));
            pictures.push((format!("{scene}-{theme_name}"), render(&window)));
            if theme_name == "midnight"
                && let Some(folder) = std::env::var_os("SCRIBE_HISTORY_PICTURES")
            {
                write_geometry(
                    &ui,
                    &Path::new(&folder).join(format!("{scene}-geometry.json")),
                );
            }
            main.close();
            advance(Duration::from_millis(50));
        }
    }
    // The filled page's boxes at 100, 125 and 150 percent, at the window
    // sizes the Windows look compares (`scripts/history.ps1 -Look`), for the
    // comparison with today's in headless Chromium.
    if let Some(folder) = std::env::var_os("SCRIBE_HISTORY_PICTURES") {
        for (scale, w, h) in [
            (1.0f32, 1120u32, 760u32),
            (1.25, 1120, 760),
            (1.5, 960, 660),
        ] {
            let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
            main.use_history(
                Arc::new(FixtureHistory::new(12, None)),
                Arc::new(FixturePlayer::new(None, true)),
            );
            main.set_history_zone(Zone::Fixed(FixedOffset::east_opt(0).unwrap()));
            main.open_without_focus().unwrap();
            let window = windows.borrow_mut().pop().expect("the window's adapter");
            let ui = main.window().unwrap();
            let t = ui.global::<Theme>();
            // `SCRIBE_HISTORY_FONT=system`: the shell's own font (Segoe UI
            // on Windows), for the boxes beside today's real app
            // (`scripts/history.ps1 -Look`); otherwise the bundled Inter,
            // beside today's in headless Chromium.
            if std::env::var("SCRIBE_HISTORY_FONT").map_or(true, |f| f != "system") {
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
            // `SCRIBE_HISTORY_WHOLE_PIXEL_BORDERS=0`: the borders as they
            // were before Stage 4 (one logical pixel at every scale), for
            // the before-and-after numbers.
            let whole =
                std::env::var("SCRIBE_HISTORY_WHOLE_PIXEL_BORDERS").map_or(true, |v| v != "0");
            main.navigate(Page::History);
            let page = main.history().expect("the page opened");
            page.wait_idle();
            show::show(&ui, &page.model().view());
            advance(Duration::from_secs(1));
            // After the window took its size (which sets the scale itself).
            t.set_device_scale(if whole { scale } else { 1.0 });
            advance(Duration::from_secs(1));
            assert!((t.get_device_scale() - if whole { scale } else { 1.0 }).abs() < 1e-6);
            write_geometry(
                &ui,
                &Path::new(&folder)
                    .join(format!("filled-geometry-{}.json", (scale * 100.0) as u32)),
            );
            main.close();
            advance(Duration::from_millis(50));
        }
    }
    pictures
}

/// Where the page's controls and rows are (logical px), by what a screen
/// reader calls them, for the comparison with today's geometry
/// (`native/gallery/web/history-compare.mjs`).
fn write_geometry(ui: &scribe_native::ui::ScribeWindow, path: &Path) {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    let mut found = serde_json::Map::new();
    let mut put = |key: String, e: &ElementHandle| {
        let (p, s) = (e.absolute_position(), e.size());
        found.insert(key, serde_json::json!([p.x, p.y, s.width, s.height]));
    };
    for label in [
        "History",
        "Dictations",
        "Search transcripts",
        "Clear all",
        "Settings",
        "Filter from date",
        "Filter to date",
        "Sort transcripts",
        "Select all",
        "Transcript archive",
        "Previous",
        "Next",
        "Combined transcript preview",
        "Delete this transcript?",
    ] {
        for e in ElementHandle::find_by_accessible_label(ui, label) {
            let role = e
                .accessible_role()
                .map(|r| format!("{r:?}"))
                .unwrap_or_default();
            put(format!("{label} ({role})"), &e);
        }
    }
    for (i, e) in ElementHandle::find_by_element_type_name(ui, "HistoryItem").enumerate() {
        put(format!("row {i}"), &e);
    }
    // The boxes that have no name of their own: the page's two cards, the
    // tab strip, the fields.
    for kind in [
        "Panel",
        "Tabs",
        "SearchField",
        "DateFilter",
        "SortField",
        "SelectAll",
    ] {
        for (i, e) in ElementHandle::find_by_element_type_name(ui, kind).enumerate() {
            put(format!("{kind} {i}"), &e);
        }
    }
    for e in ElementHandle::find_by_element_type_name(ui, "Button")
        .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
    {
        if let Some(label) = e.accessible_label()
            && label.starts_with("Combine")
        {
            put(format!("{label} (Button)"), &e);
        }
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_string_pretty(&found).unwrap()).unwrap();
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/history-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("target/history-golden-diffs")
        })
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    if let Some(folder) = std::env::var_os("SCRIBE_HISTORY_PICTURES") {
        actual.write(&Path::new(&folder).join(format!("{name}.png")));
    }
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_HISTORY_GOLDENS").is_ok_and(|u| u == "1") {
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
    // No golden picture is left over from a scene that is gone.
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
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_HISTORY_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
