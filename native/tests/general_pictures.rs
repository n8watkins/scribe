//! The golden pictures of the General page (Stage 4): the whole main window
//! on General, in Midnight and Pewter, drawn headless by Slint's software
//! renderer in the bundled Inter, on the fixture engine, against
//! `native/tests/general-goldens/<scene>-<theme>.png`. The same pattern and
//! tolerance as History's (`tests/history_pictures.rs`): a pixel differs
//! when a channel moves by more than 8 of 255, and a picture fails when more
//! than 0.1% of its pixels do.
//!
//! Scenes: `default` (today's defaults, nothing on offer, 1120 x 760),
//! `update` (an update on offer with its notes), `error` (a refused save and
//! the error line), `compact` (960 x 660, the Compact window's tighter
//! cards) and `narrow` (860 x 660: one column, scrolled by the page).
//!
//! Refresh with `SCRIBE_GENERAL_GOLDENS=1 cargo test --test general_pictures`,
//! then look at the pictures before committing them. A failure writes the
//! picture and a difference image to `target/general-golden-diffs`.
//!
//! With `SCRIBE_GENERAL_PICTURES=<folder>` it also writes there each picture
//! and, for every scene, the page's boxes (`<scene>-geometry-<percent>.json`,
//! logical px) at 100, 125 and 150 percent, at the window sizes the Windows
//! look uses (`scripts/general.ps1 -Look`), for the comparisons with today's
//! page: in the bundled Inter (beside today's in headless Chromium,
//! `gallery/web/general-boxes.mjs`), or with `SCRIBE_GENERAL_FONT=system` in
//! the shell's own font (Segoe UI on Windows, beside today's real window).

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use chrono::FixedOffset;
use scribe_native::nav::Page;
use scribe_native::pages::general::{engine::Switch, fixtures::FixtureGeneral, show};
use scribe_native::state::ShellState;
use scribe_native::ui::{FrameSlots, Theme, ThemeName};
use scribe_native::update_fonts::UpdateFonts;
use scribe_native::update_view::{UpdateModel, fixtures as update_fixtures, panel_state};
use scribe_native::window::MainWindow;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

const CHANNEL_TOLERANCE: u8 = 8;
const PIXEL_SHARE: f64 = 0.001;

/// The scenes and the window size each is drawn at.
const SCENES: [(&str, (u32, u32)); 5] = [
    ("default", (1120, 760)),
    ("update", (1120, 760)),
    ("error", (1120, 760)),
    ("compact", (960, 660)),
    ("narrow", (860, 660)),
];

/// The scales of the Windows look and the window size each draws the first
/// three scenes at (`compact` and `narrow` keep their own sizes), as
/// `native-proofs.yml` runs `scripts/general.ps1 -Look`.
const LOOK_SCALES: [(f32, (u32, u32)); 3] =
    [(1.0, (1120, 760)), (1.25, (1120, 760)), (1.5, (960, 660))];

/// The window size of `scene` in the look at a scale whose own size is
/// `size`.
fn look_size(scene: &str, size: (u32, u32)) -> (u32, u32) {
    match scene {
        "compact" => (960, 660),
        "narrow" => (860, 660),
        _ => size,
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

/// The Updates card's state for a scene, in UTC so "last checked" is the
/// same on every machine.
fn updates(scene: &str) -> UpdateModel {
    let mut model = UpdateModel::new();
    model.set_utc_offset(FixedOffset::east_opt(0).unwrap());
    model.set_snapshot(if scene == "update" {
        update_fixtures::engine_state("available").expect("available")
    } else {
        update_fixtures::snapshot()
    });
    model
}

type Windows = Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>;

/// The main window open on General in `scene`, at `size` (logical px) and
/// `scale`, in Inter unless `system_font`.
struct Scene {
    main: MainWindow,
    window: Rc<MinimalSoftwareWindow>,
}

fn open_scene(
    windows: &Windows,
    advance: &dyn Fn(Duration),
    scene: &str,
    theme: ThemeName,
    scale: f32,
    size: (u32, u32),
    system_font: bool,
) -> Scene {
    let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
    let engine = Arc::new(FixtureGeneral::new(None));
    main.use_general(engine.clone());
    main.open_without_focus().unwrap();
    let window = windows.borrow_mut().pop().expect("the window's adapter");
    let ui = main.window().unwrap();
    let t = ui.global::<Theme>();
    t.set_name(theme);
    if !system_font {
        t.set_font_family("Inter".into());
        t.set_ascent(1984.0 / 2048.0);
        t.set_descent(494.0 / 2048.0);
        t.set_static_weights(false);
        t.set_mono_family("DejaVu Sans Mono".into());
        t.set_mono_ascent(1901.0 / 2048.0);
        t.set_mono_descent(483.0 / 2048.0);
    }
    window.dispatch_event(WindowEvent::ScaleFactorChanged {
        scale_factor: scale,
    });
    window.set_size(PhysicalSize::new(
        (size.0 as f32 * scale).round() as u32,
        (size.1 as f32 * scale).round() as u32,
    ));
    main.navigate(Page::General);
    let page = main.general().expect("the page opened");
    ui.global::<FrameSlots>()
        .set_panel_state(panel_state(&updates(scene).panel()));
    let settle = || {
        page.wait_idle();
        show::show(&ui, &page.model());
        advance(Duration::from_secs(1));
    };
    settle();
    if scene == "error" {
        engine.fail_next("Could not change launch at startup.");
        page.flip(Switch::LaunchAtStartup, true);
        settle();
    }
    // After the window took its size (which sets the scale itself): the
    // borders as whole device pixels, as the shell draws them.
    if scale != 1.0 {
        t.set_device_scale(scale);
        advance(Duration::from_secs(1));
    }
    Scene { main, window }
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

    let mut pictures = Vec::new();
    for (theme_name, theme) in [
        ("midnight", ThemeName::Midnight),
        ("daylight", ThemeName::Daylight),
    ] {
        for (scene, size) in SCENES {
            let Scene { main, window } =
                open_scene(&windows, &advance, scene, theme, 1.0, size, false);
            render(&window, size);
            advance(Duration::from_secs(1));
            pictures.push((format!("{scene}-{theme_name}"), render(&window, size)));
            main.close();
            advance(Duration::from_millis(50));
        }
    }
    // Every scene's boxes at each scale of the Windows look.
    if let Some(folder) = std::env::var_os("SCRIBE_GENERAL_PICTURES") {
        // The update engine's states, for today's side of the comparison
        // (`scribe-update-proof --states` writes the same, on Windows only).
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            Path::new(&folder).join("update-states.json"),
            serde_json::to_string_pretty(&update_fixtures::engine_states_json()).unwrap(),
        )
        .unwrap();
        let system_font = std::env::var("SCRIBE_GENERAL_FONT").is_ok_and(|f| f == "system");
        for (scale, size) in LOOK_SCALES {
            for (scene, _) in SCENES {
                let Scene { main, .. } = open_scene(
                    &windows,
                    &advance,
                    scene,
                    ThemeName::Midnight,
                    scale,
                    look_size(scene, size),
                    system_font,
                );
                write_geometry(
                    &main.window().unwrap(),
                    &Path::new(&folder).join(format!(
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
/// them, for the comparisons with today's (`gallery/web/general-scenes.mjs`
/// names today's side of each).
fn write_geometry(ui: &scribe_native::ui::ScribeWindow, path: &Path) {
    use i_slint_backend_testing::ElementHandle;
    let mut found = serde_json::Map::new();
    let mut put = |key: String, e: &ElementHandle| {
        let (p, s) = (e.absolute_position(), e.size());
        found.insert(key, serde_json::json!([p.x, p.y, s.width, s.height]));
    };
    let mut labels = vec![
        "App",
        "Updates",
        "Check for updates",
        "View releases",
        "Refresh",
        "Automatically check for updates",
        "Install updates automatically",
        "Release notes",
    ];
    labels.extend(Switch::ALL.iter().map(|s| s.label()));
    for label in labels {
        for e in ElementHandle::find_by_accessible_label(ui, label) {
            let role = e
                .accessible_role()
                .map(|r| format!("{r:?}"))
                .unwrap_or_default();
            put(format!("{label} ({role})"), &e);
        }
    }
    // The install button, named after the version on offer.
    for e in ElementHandle::find_by_element_type_name(ui, "Button") {
        if let Some(label) = e.accessible_label()
            && (label.starts_with("Install v") || label.starts_with("Download v"))
        {
            put("install (Button)".into(), &e);
        }
    }
    // The error line, when it says something.
    for e in ElementHandle::find_by_element_type_name(ui, "InlineNotice") {
        if e.accessible_label().is_some_and(|l| !l.is_empty()) {
            put("error line".into(), &e);
        }
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_string_pretty(&found).unwrap()).unwrap();
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/general-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("target/general-golden-diffs")
        })
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    if let Some(folder) = std::env::var_os("SCRIBE_GENERAL_PICTURES") {
        actual.write(&Path::new(&folder).join(format!("{name}.png")));
    }
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_GENERAL_GOLDENS").is_ok_and(|u| u == "1") {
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
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_GENERAL_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
