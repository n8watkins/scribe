//! The golden pictures of the Home page (Stage 4): the whole main window on
//! Home, in Midnight and Pewter, drawn headless by Slint's software renderer
//! in the bundled Inter, on the fixture engine with invented text, against
//! `native/tests/home-goldens/<scene>-<theme>.png`. The same pattern and
//! tolerance as General's (`tests/general_pictures.rs`): a pixel differs
//! when a channel moves by more than 8 of 255, and a picture fails when more
//! than 0.1% of its pixels do.
//!
//! Scenes: `default` (today's capture fixture, 1120 x 760), `no-model` (the
//! "Get a model" banner), `fallback` (the saved microphone gone: "Make this
//! my microphone"), `dictating` (the live card with a dictation's words),
//! `warnings` (the GPU and live transcription off with their fixes, custom
//! words too long, a skipped replacement, a hotkey that did not register),
//! `error` (the same with a refused save's error line), `empty` (no
//! transcript, no stats), `hotkeys-off` (a copy started without `--hotkeys`:
//! no row warned, the note in the muted color), `compact` (960 x 660, the
//! Compact window's tighter cards) and `narrow` (860 x 660: two cards a row,
//! one column below, scrolled by the page). All but `error`, `hotkeys-off`
//! (today's app always has hotkeys), `compact` and `narrow` are also
//! pictured from today's page (`gallery/web/home-scenes.mjs`).
//!
//! Refresh with `SCRIBE_HOME_GOLDENS=1 cargo test --test home_pictures`,
//! then look at the pictures before committing them. A failure writes the
//! picture and a difference image to `target/home-golden-diffs`.
//!
//! With `SCRIBE_HOME_PICTURES=<folder>` it also writes there, for every
//! scene today's page is pictured in, the page's boxes
//! (`<scene>-geometry-<percent>.json`, logical px) at 100, 125 and 150
//! percent at the window sizes of the Windows look (`scripts/home.ps1
//! -Look`), named as `gallery/web/home-scenes.mjs` names today's: in the
//! bundled Inter, or with `SCRIBE_HOME_FONT=system` in the shell's own font
//! (Segoe UI on Windows, beside today's real window).

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use chrono::FixedOffset;
use scribe_core::{
    app_state::{AppStateSnapshot, AppStatus},
    events::CoreEvent,
    incremental::PartialTranscriptEvent,
};
use scribe_native::pages::history::model::Zone;
use scribe_native::pages::home::{
    fixtures::{FixtureHome, LIVE_TEXT},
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

/// The scenes, the fixture scene each starts from, and the window size.
const SCENES: [(&str, &str, (u32, u32)); 10] = [
    ("default", "default", (1120, 760)),
    ("no-model", "no-model", (1120, 760)),
    ("fallback", "fallback", (1120, 760)),
    ("dictating", "dictating", (1120, 760)),
    ("warnings", "warnings", (1120, 760)),
    ("error", "warnings", (1120, 760)),
    ("empty", "empty", (1120, 760)),
    ("hotkeys-off", "hotkeys-off", (1120, 760)),
    ("compact", "default", (960, 660)),
    ("narrow", "default", (860, 660)),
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

type Windows = Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>;

/// The main window open on Home in `scene` (from the fixture scene
/// `fixture_scene`), at `size` (logical px) and `scale`, in Inter unless
/// `system_font`.
#[allow(clippy::too_many_arguments)]
fn open_scene(
    windows: &Windows,
    advance: &dyn Fn(Duration),
    scene: &str,
    fixture_scene: &str,
    theme: ThemeName,
    scale: f32,
    size: (u32, u32),
    system_font: bool,
) -> (MainWindow, Rc<MinimalSoftwareWindow>) {
    let state = Arc::new(ShellState::new());
    let main = MainWindow::new(false, state.clone(), None);
    let engine = Arc::new(FixtureHome::new(None));
    assert!(engine.set_scene(fixture_scene), "{fixture_scene}");
    main.use_home(engine.clone());
    main.set_home_zone(Zone::Fixed(FixedOffset::east_opt(0).unwrap()));
    if scene == "dictating" {
        // The engine records (the shell's state, which the top bar shows as
        // Stop and Discard when the window opens).
        state.apply(&CoreEvent::AppState(AppStateSnapshot {
            status: AppStatus::Recording,
            error: None,
            updated_at: chrono::DateTime::UNIX_EPOCH,
        }));
    }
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
    let page = main.home().expect("Home is the first page");
    let settle = || {
        page.wait_idle();
        show::show(&ui, &page.model());
        advance(Duration::from_secs(1));
    };
    settle();
    match scene {
        "dictating" => {
            // The dictation's words, through the shell's state as the
            // engine's events arrive.
            state.apply(&CoreEvent::PartialTranscript(PartialTranscriptEvent {
                session_id: "s1".into(),
                text: LIVE_TEXT.into(),
                segments: 1,
                finalized: false,
            }));
            settle();
        }
        "error" => {
            engine.fail_next("set", "The settings could not be saved.");
            page.fix_cell("live");
            settle();
        }
        _ => {}
    }
    // After the window took its size (which sets the scale itself): the
    // borders as whole device pixels, as the shell draws them.
    if scale != 1.0 {
        t.set_device_scale(scale);
        advance(Duration::from_secs(1));
    }
    (main, window)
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
        for (scene, fixture_scene, size) in SCENES {
            let (main, window) = open_scene(
                &windows,
                &advance,
                scene,
                fixture_scene,
                theme,
                1.0,
                size,
                false,
            );
            render(&window, size);
            advance(Duration::from_secs(1));
            pictures.push((format!("{scene}-{theme_name}"), render(&window, size)));
            main.close();
            advance(Duration::from_millis(50));
        }
    }
    // The boxes of every scene today's page is pictured in, at each scale of
    // the Windows look, at the window size the look uses there.
    if let Some(folder) = std::env::var_os("SCRIBE_HOME_PICTURES") {
        let system_font = std::env::var("SCRIBE_HOME_FONT").is_ok_and(|f| f == "system");
        for (scale, size) in LOOK_SCALES {
            for scene in LOOK_SCENES {
                let (main, _window) = open_scene(
                    &windows,
                    &advance,
                    scene,
                    scene,
                    ThemeName::Midnight,
                    scale,
                    size,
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

/// The scenes today's page is pictured in (`gallery/web/home-scenes.mjs`).
const LOOK_SCENES: [&str; 6] = [
    "default",
    "no-model",
    "fallback",
    "warnings",
    "dictating",
    "empty",
];

/// The scales of the Windows look and the window size at each, as
/// `native-proofs.yml` runs `scripts/home.ps1 -Look` (and
/// `scripts/today-baseline.ps1` pictures today's page).
const LOOK_SCALES: [(f32, (u32, u32)); 3] =
    [(1.0, (1120, 760)), (1.25, (1120, 760)), (1.5, (960, 660))];

/// Where the page's parts are (logical px from the window's corner), under
/// the names `gallery/web/home-scenes.mjs` (`BOXES`) gives today's side of
/// each: the look compares them by name and counts them from that table.
fn write_geometry(ui: &scribe_native::ui::ScribeWindow, path: &Path) {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    use scribe_native::ui::HomeData;
    use slint::Model;

    let boxed = |e: &ElementHandle| {
        let (p, s) = (e.absolute_position(), e.size());
        [p.x, p.y, s.width, s.height]
    };
    // Every element of a type, top to bottom and left to right.
    let all = |kind: &str| {
        let mut found: Vec<[f32; 4]> = ElementHandle::find_by_element_type_name(ui, kind)
            .map(|e| boxed(&e))
            .filter(|b| b[2] > 0.0 && b[3] > 0.0)
            .collect();
        found.sort_by(|a, b| a[1].total_cmp(&b[1]).then(a[0].total_cmp(&b[0])));
        found
    };
    let named = |label: &str, role: AccessibleRole| {
        ElementHandle::find_by_accessible_label(ui, label)
            .find(|e| e.accessible_role() == Some(role))
            .map(|e| boxed(&e))
    };
    let inside = |b: &[f32; 4], outer: &[f32; 4]| {
        b[0] >= outer[0]
            && b[1] >= outer[1]
            && b[0] + b[2] <= outer[0] + outer[2] + 0.01
            && b[1] + b[3] <= outer[1] + outer[3] + 0.01
    };
    let data = ui.global::<HomeData>();
    let mut found = serde_json::Map::new();
    let mut put = |key: String, b: [f32; 4]| {
        found.insert(key, serde_json::json!(b));
    };

    if data.get_banner()
        && let Some(b) = named(
            "Download a model to start dictating",
            AccessibleRole::Groupbox,
        )
    {
        put("banner".into(), b);
    }
    for (i, b) in all("StatusTile").into_iter().enumerate() {
        put(format!("card {i}"), b);
    }
    for (i, card) in data.get_cards().iter().enumerate() {
        if !card.quiet.is_empty()
            && let Some(b) = named(&card.quiet, AccessibleRole::Button)
        {
            put(format!("quiet {i}"), b);
        }
    }
    if let Some(b) = named("Dictation setup", AccessibleRole::Groupbox) {
        put("strip".into(), b);
    }
    let cells = all("SetupCell");
    for (i, b) in cells.iter().enumerate() {
        put(format!("cell {i}"), *b);
    }
    for (i, cell) in data.get_cells().iter().enumerate() {
        if !cell.fix.is_empty()
            && let Some(b) = named(
                &format!("{} {}", cell.fix, cell.label),
                AccessibleRole::Button,
            )
        {
            put(format!("fix {i}"), b);
        }
    }
    if let Some(b) = named("Your stats", AccessibleRole::Groupbox) {
        put("stats".into(), b);
    }
    for (i, b) in all("StatItem").into_iter().enumerate() {
        put(format!("stat {i}"), b);
    }
    let buffer = all("LastCard").into_iter().chain(all("LiveCard")).next();
    if let Some(buffer) = buffer {
        put("buffer".into(), buffer);
        if let Some(text) = all("TextBox").into_iter().next() {
            put("text".into(), text);
        }
        if data.get_has_last() && !data.get_live() {
            for (i, b) in all("Chip").into_iter().enumerate() {
                put(format!("chip {i}"), b);
            }
        }
        if !data.get_live() {
            let buttons: Vec<[f32; 4]> = all("IconButton")
                .into_iter()
                .filter(|b| inside(b, &buffer))
                .collect();
            for (i, b) in buttons.into_iter().enumerate() {
                put(format!("button {i}"), b);
            }
        }
    }
    if let Some(b) = all("HotkeysCard").into_iter().next() {
        put("hotkeys".into(), b);
    }
    for (i, hotkey) in data.get_hotkeys().iter().enumerate() {
        let mut label = format!("{}: {}", hotkey.label, hotkey.keys);
        if hotkey.failed {
            label = format!("{label}. {}", hotkey.tip);
        }
        if let Some(b) = named(&label, AccessibleRole::Text) {
            put(format!("hotkey {i}"), b);
        }
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_string_pretty(&found).unwrap()).unwrap();
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/home-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target/home-golden-diffs"))
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_HOME_GOLDENS").is_ok_and(|u| u == "1") {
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
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_HOME_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
