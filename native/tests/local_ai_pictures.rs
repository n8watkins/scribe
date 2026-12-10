//! The golden pictures of the Local AI page (Stage 4): the whole main
//! window on Local AI, in Midnight and Pewter, drawn headless by Slint's
//! software renderer in the bundled Inter, on the fixture engine (no server
//! is reached), against `native/tests/local_ai-goldens/<scene>-<theme>.png`.
//! The same pattern and tolerance as General's (`tests/general_pictures.rs`):
//! a pixel differs when a channel moves by more than 8 of 255, and a picture
//! fails when more than 0.1% of its pixels do.
//!
//! Scenes (`pages::local_ai::fixtures::scene`), 1120 x 760 unless said:
//! `on` (today's capture: Local AI on, a model set), `off` (the amber notes,
//! no Transform selection card), `connected`, `empty` and `down` (Test
//! connection answered by a server with models, with none loaded, and by
//! none), `error` (a refused address and the error line), `compact`
//! (`connected` at 960 x 660, the Compact window's tighter cards) and
//! `narrow` (`connected` at 860 x 660: one column, scrolled by the page).
//!
//! Refresh with `SCRIBE_LOCAL_AI_GOLDENS=1 cargo test --test local_ai_pictures`,
//! then look at the pictures before committing them. A failure writes the
//! picture and a difference image to `target/local-ai-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_native::nav::Page;
use scribe_native::pages::local_ai::{
    fixtures::{self, FixtureLocalAi},
    model::Field,
    show,
};
use scribe_native::state::ShellState;
use scribe_native::ui::{ScribeWindow, Theme, ThemeName};
use scribe_native::update_fonts::UpdateFonts;
use scribe_native::window::MainWindow;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

const CHANNEL_TOLERANCE: u8 = 8;
const PIXEL_SHARE: f64 = 0.001;

/// Each picture: its name, the fixture's scene and the window's size.
const SCENES: [(&str, &str, (u32, u32)); 8] = [
    ("on", "on", (1120, 760)),
    ("off", "off", (1120, 760)),
    ("connected", "connected", (1120, 760)),
    ("empty", "empty", (1120, 760)),
    ("down", "down", (1120, 760)),
    ("error", "error", (1120, 760)),
    ("compact", "connected", (960, 660)),
    ("narrow", "connected", (860, 660)),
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
        for (name, scene_name, size) in SCENES {
            let (main, window) =
                open_scene(&windows, &advance, scene_name, theme, 1.0, size, false);
            let ui = main.window().unwrap();
            render(&window, size);
            advance(Duration::from_secs(1));
            pictures.push((format!("{name}-{theme_name}"), render(&window, size)));
            if (name, theme) == ("on", ThemeName::Midnight) {
                let page = main.local_ai().expect("the page is open");
                let settle = || {
                    page.wait_idle();
                    show::show(&ui, &page.model());
                    advance(Duration::from_secs(1));
                };
                check_more_links(&ui, &settle);
            }
            main.close();
            advance(Duration::from_millis(50));
        }
    }
    // The boxes of every scene today's page is pictured in, at each scale of
    // the Windows look, at the window size the look uses there.
    if let Some(folder) = std::env::var_os("SCRIBE_LOCAL_AI_PICTURES") {
        let system_font = std::env::var("SCRIBE_LOCAL_AI_FONT").is_ok_and(|f| f == "system");
        std::fs::create_dir_all(&folder).unwrap();
        for (scale, size) in LOOK_SCALES {
            for scene in LOOK_SCENES {
                let (main, _window) = open_scene(
                    &windows,
                    &advance,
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

/// The main window open on Local AI in the fixture scene `scene_name`, at
/// `size` (logical px) and `scale`, in Inter unless `system_font`, with Test
/// connection pressed and a save refused when the scene asks.
#[allow(clippy::too_many_arguments)]
fn open_scene(
    windows: &Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>,
    advance: &dyn Fn(Duration),
    scene_name: &str,
    theme: ThemeName,
    scale: f32,
    size: (u32, u32),
    system_font: bool,
) -> (MainWindow, Rc<MinimalSoftwareWindow>) {
    let scene = fixtures::scene(scene_name).expect("a scene");
    let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
    let engine = Arc::new(FixtureLocalAi::new(None));
    engine.set_scene(&scene);
    main.use_local_ai(engine.clone());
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
    main.navigate(Page::LocalAi);
    let page = main.local_ai().expect("the page opened");
    let settle = || {
        page.wait_idle();
        show::show(&ui, &page.model());
        advance(Duration::from_secs(1));
    };
    settle();
    if scene.tested {
        page.test();
        settle();
    }
    if let Some(message) = scene.fail {
        engine.fail_next(message);
        page.edit(Field::Endpoint, "localhost:1234");
        page.leave(Field::Endpoint);
        settle();
    }
    // After the window took its size (which sets the scale itself): the
    // borders as whole device pixels, as the shell draws them.
    if scale != 1.0 {
        t.set_device_scale(scale);
        advance(Duration::from_secs(1));
    }
    (main, window)
}

/// The scenes today's page is pictured in (`gallery/web/local_ai-scenes.mjs`
/// `SCENES`).
const LOOK_SCENES: [&str; 4] = ["on", "off", "connected", "down"];

/// The scales of the Windows look and the window size at each, as
/// `native-proofs.yml` runs `scripts/local_ai.ps1 -Look` (and
/// `scripts/today-baseline.ps1` pictures today's page).
const LOOK_SCALES: [(f32, (u32, u32)); 3] =
    [(1.0, (1120, 760)), (1.25, (1120, 760)), (1.5, (960, 660))];

/// Where the page's parts are (logical px from the window's corner), under
/// the names `gallery/web/local_ai-scenes.mjs` (`BOXES`) gives today's side
/// of each: the look compares them by name and counts them from that table.
fn write_geometry(ui: &ScribeWindow, path: &Path) {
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
        b[0] >= outer[0] - 0.01
            && b[1] >= outer[1] - 0.01
            && b[0] + b[2] <= outer[0] + outer[2] + 0.01
            && b[1] + b[3] <= outer[1] + outer[3] + 0.01
    };
    let mut found = serde_json::Map::new();
    let mut put = |key: String, b: [f32; 4]| {
        found.insert(key, serde_json::json!(b));
    };
    let cards: Vec<[f32; 4]> = ["ServerCard", "PowersCard", "TransformCard"]
        .iter()
        .filter_map(|kind| all(kind).into_iter().next())
        .collect();
    for (i, b) in cards.iter().enumerate() {
        put(format!("card {i}"), *b);
    }
    let mut rows = all("SettingRow");
    rows.extend(all("SettingBlock"));
    rows.sort_by(|a, b| a[1].total_cmp(&b[1]));
    for (i, b) in rows.into_iter().enumerate() {
        put(format!("row {i}"), b);
    }
    if let Some(b) = all("Toggle").into_iter().next() {
        put("switch".into(), b);
    }
    // The fields' own boxes, border and all (their accessible element is the
    // text inside): the two lines, then the two boxes, top to bottom.
    let in_card = |b: &[f32; 4], i: usize| cards.get(i).is_some_and(|c| inside(b, c));
    let lines: Vec<[f32; 4]> = all("TextField")
        .into_iter()
        .filter(|b| in_card(b, 0))
        .collect();
    for (key, b) in ["address", "model"].into_iter().zip(lines) {
        put(key.into(), b);
    }
    let boxes = all("Editor");
    if let Some(b) = boxes.iter().find(|b| in_card(b, 0)) {
        put("prompt".into(), *b);
    }
    if let Some(b) = boxes.iter().find(|b| in_card(b, 2)) {
        put("instruction".into(), *b);
    }
    if let Some(status) = all("ConnectionCard").into_iter().next() {
        put("status".into(), status);
        if let Some(b) = named("Test connection", AccessibleRole::Button) {
            put("test".into(), b);
        }
        let pills = all("Badge").into_iter().filter(|b| inside(b, &status));
        for (i, b) in pills.enumerate() {
            put(format!("pill {i}"), b);
        }
        for (i, b) in all("CodeLine").into_iter().enumerate() {
            put(format!("code {i}"), b);
        }
    }
    let features = all("FeatureRow");
    for (i, b) in features.iter().enumerate() {
        put(format!("feature {i}"), *b);
    }
    let badges = all("Badge")
        .into_iter()
        .filter(|b| features.iter().any(|f| inside(b, f)));
    for (i, b) in badges.enumerate() {
        put(format!("feature badge {i}"), b);
    }
    if let Some(card) = cards.get(2) {
        if let Some(b) = all("Kbd").into_iter().find(|b| inside(b, card)) {
            put("kbd".into(), b);
        }
        if let Some(b) = all("Said").into_iter().find(|b| inside(b, card)) {
            put("intro".into(), b);
        }
        if let Some(b) = named("Transform selection", AccessibleRole::Button) {
            put("transform button".into(), b);
        }
    }
    let text = serde_json::to_string_pretty(&serde_json::Value::Object(found)).unwrap();
    std::fs::write(path, text).unwrap();
}

/// The two More links carry their own names ("More about <setting>"), not
/// the bare "More", and open from a screen reader, the setting's words then
/// read in full and the link gone. Checked here, after the `on` picture is
/// taken, as this platform measures text and so lays `FlowText`'s link out,
/// which the window test's testing platform does not.
fn check_more_links(ui: &ScribeWindow, settle: &dyn Fn()) {
    let with_role = |label: &str, role: AccessibleRole| {
        ElementHandle::find_by_accessible_label(ui, label)
            .find(|e| e.accessible_role() == Some(role))
    };
    assert!(
        with_role("More", AccessibleRole::Button).is_none(),
        "no link is named by its bare text"
    );
    for (link, setting, words) in [
        (
            "More about Use local AI",
            "Use local AI",
            "Turns on note analysis and transform selection. Text goes only to the server below.",
        ),
        (
            "More about Server address",
            "Server address",
            "LM Studio, Ollama or any OpenAI-compatible server. LM Studio uses http://127.0.0.1:1234/v1.",
        ),
    ] {
        with_role(link, AccessibleRole::Button)
            .unwrap_or_else(|| panic!("a link named {link:?}"))
            .invoke_accessible_default_action();
        settle();
        assert_eq!(
            with_role(setting, AccessibleRole::Groupbox)
                .unwrap_or_else(|| panic!("the {setting:?} setting"))
                .accessible_description()
                .as_deref(),
            Some(words),
            "{link} opens the words"
        );
        assert!(
            with_role(link, AccessibleRole::Button).is_none(),
            "{link} gives way once open"
        );
    }
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/local_ai-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("target/local-ai-golden-diffs")
        })
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_LOCAL_AI_GOLDENS").is_ok_and(|u| u == "1") {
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
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_LOCAL_AI_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
