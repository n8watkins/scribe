//! The golden pictures of the Words page (Stage 4): the whole main window on
//! Words in each scene the proofs picture beside today's (`scripts/words.ps1
//! -Look`; `pages::words::fixtures::SCENES`), in Midnight and Pewter, drawn
//! headless by Slint's software renderer in the bundled Inter, on the
//! fixture engine, against `native/tests/words-goldens/<scene>-<theme>.png`.
//!
//! As History's: a pixel differs when a channel moves by more than 8 of 255,
//! and a picture fails when more than 0.1% of its pixels do.
//!
//! With `SCRIBE_WORDS_PICTURES=<folder>` it also writes where the page's
//! parts are (logical px, by the names `gallery/web/words-scenes.mjs` gives
//! today's): each scene's at its own size (`<scene>-geometry.json`), and the
//! default scene's at 100, 125 and 150 percent at the Windows look's window
//! sizes (`default-geometry-<pct>.json`), in the shell's own font when
//! `SCRIBE_WORDS_FONT=system`.
//!
//! Refresh with `SCRIBE_WORDS_GOLDENS=1 cargo test --test words_pictures`,
//! then look at the pictures before committing them. A failure writes the
//! picture and a difference image to `target/words-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_native::nav::Page;
use scribe_native::pages::words::{
    fixtures::{self, FixtureWords},
    show,
};
use scribe_native::state::ShellState;
use scribe_native::ui::{ScribeWindow, Theme, ThemeName, WordsData};
use scribe_native::update_fonts::UpdateFonts;
use scribe_native::window::MainWindow;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

/// The scenes whose boxes the Windows look compares with today's.
const MEASURED: [&str; 3] = ["default", "busy", "paste"];
const CHANNEL_TOLERANCE: u8 = 8;
const PIXEL_SHARE: f64 = 0.001;

type Windows = Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>;

struct Headless {
    windows: Windows,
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

fn inter(t: &Theme<'_>) {
    t.set_font_family("Inter".into());
    t.set_ascent(1984.0 / 2048.0);
    t.set_descent(494.0 / 2048.0);
    t.set_static_weights(false);
    t.set_mono_family("DejaVu Sans Mono".into());
    t.set_mono_ascent(1901.0 / 2048.0);
    t.set_mono_descent(483.0 / 2048.0);
}

/// Opens Words on the fixture engine in `scene` and lets it settle.
fn open(
    windows: &Windows,
    advance: &dyn Fn(Duration),
    scene: &fixtures::Scene,
    theme: ThemeName,
    system_font: bool,
    scale: f32,
) -> (MainWindow, Rc<MinimalSoftwareWindow>) {
    let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
    let engine = Arc::new(FixtureWords::new(None));
    engine.set_scene(scene);
    main.use_words(engine);
    main.open_without_focus().unwrap();
    let window = windows.borrow_mut().pop().expect("the window's adapter");
    let ui = main.window().unwrap();
    let t = ui.global::<Theme>();
    t.set_name(theme);
    if !system_font {
        inter(&t);
    }
    window.dispatch_event(WindowEvent::ScaleFactorChanged {
        scale_factor: scale,
    });
    window.set_size(PhysicalSize::new(
        (scene.size.0 as f32 * scale).round() as u32,
        (scene.size.1 as f32 * scale).round() as u32,
    ));
    main.navigate(Page::Words);
    let page = main.words().expect("the page opened");
    page.wait_idle();
    page.stage(scene);
    page.wait_idle();
    show::show(&ui, &page.model().view());
    advance(Duration::from_secs(1));
    // After the window took its size (which sets the scale itself).
    t.set_device_scale(scale);
    advance(Duration::from_secs(1));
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
    let folder = std::env::var_os("SCRIBE_WORDS_PICTURES").map(PathBuf::from);

    let mut pictures = Vec::new();
    for (theme_name, theme) in [
        ("midnight", ThemeName::Midnight),
        ("daylight", ThemeName::Daylight),
    ] {
        for name in fixtures::SCENES {
            let scene = fixtures::scene(name).expect("a scene");
            let (main, window) = open(&windows, &advance, &scene, theme, false, 1.0);
            render(&window, scene.size);
            advance(Duration::from_secs(1));
            pictures.push((format!("{name}-{theme_name}"), render(&window, scene.size)));
            if theme_name == "midnight"
                && let Some(folder) = &folder
            {
                write_geometry(
                    &main.window().unwrap(),
                    &folder.join(format!("{name}-geometry.json")),
                );
            }
            main.close();
            advance(Duration::from_millis(50));
        }
    }
    // The boxes of the scenes the Windows look measures (`default`, `busy`
    // with the over-limit warning and Advanced open, `paste` with its
    // preview) at its scales and window sizes.
    if let Some(folder) = &folder {
        let system = std::env::var("SCRIBE_WORDS_FONT").is_ok_and(|f| f == "system");
        for (scale, w, h) in [
            (1.0f32, 1120u32, 760u32),
            (1.25, 1120, 760),
            (1.5, 960, 660),
        ] {
            for name in MEASURED {
                let scene = fixtures::Scene {
                    size: (w, h),
                    ..fixtures::scene(name).unwrap()
                };
                let (main, _window) = open(
                    &windows,
                    &advance,
                    &scene,
                    ThemeName::Midnight,
                    system,
                    scale,
                );
                write_geometry(
                    &main.window().unwrap(),
                    &folder.join(format!("{name}-geometry-{}.json", (scale * 100.0) as u32)),
                );
                main.close();
                advance(Duration::from_millis(50));
            }
        }
    }
    pictures
}

/// Where the page's parts are (logical px), by the names today's geometry
/// uses (`words-scenes.mjs`, `geometry`).
fn write_geometry(ui: &ScribeWindow, path: &Path) {
    let mut found = serde_json::Map::new();
    let boxed = |e: &ElementHandle| {
        let (p, s) = (e.absolute_position(), e.size());
        serde_json::json!([p.x, p.y, s.width, s.height])
    };
    let typed = |kind: &str| ElementHandle::find_by_element_type_name(ui, kind).collect::<Vec<_>>();
    let labelled = |label: &str, role: AccessibleRole| {
        ElementHandle::find_by_accessible_label(ui, label)
            .find(|e| e.accessible_role() == Some(role))
    };
    let mut put = |key: &str, e: Option<&ElementHandle>| {
        if let Some(e) = e {
            found.insert(key.to_string(), boxed(e));
        }
    };
    put("customCard", typed("CustomWordsCard").first());
    put("fillerCard", typed("FillerCard").first());
    put("replacementsCard", typed("ReplacementsCard").first());
    let muted = typed("Muted");
    let custom_hint = typed("UnusedNote");
    put(
        "customHint",
        custom_hint
            .first()
            .or(muted.first().filter(|_| custom_hint.is_empty())),
    );
    put(
        "replacementsHint",
        muted.get(if custom_hint.is_empty() { 1 } else { 0 }),
    );
    let editors = typed("Editor");
    put("customWords", editors.first());
    put("fillerWords", editors.get(1));
    put("pasteBox", editors.get(2));
    let counter = ui.global::<WordsData>().get_counter();
    put("counter", labelled(&counter, AccessibleRole::Text).as_ref());
    for w in typed("Warning") {
        let label = w.accessible_label().unwrap_or_default();
        put(
            if label.contains("skipped") {
                "skipped"
            } else {
                "customWarning"
            },
            Some(&w),
        );
    }
    put(
        "sentence",
        labelled("Write it as a sentence", AccessibleRole::Button).as_ref(),
    );
    put(
        "keepFits",
        labelled("Keep what fits", AccessibleRole::Button).as_ref(),
    );
    put(
        "changeModel",
        labelled("Change model", AccessibleRole::Button).as_ref(),
    );
    let rows = typed("SettingRow");
    put("removeRow", rows.first());
    put("pauseRow", rows.get(1));
    put(
        "removeToggle",
        labelled("Remove filler words", AccessibleRole::Switch).as_ref(),
    );
    put("fillerRow", typed("SettingBlock").first());
    put("advanced", typed("Disclosure").first());
    // The pause's field is there only while Advanced is open.
    let fields = typed("TextField");
    let skip = usize::from(fields.len() == 3);
    if skip == 1 {
        put("pauseInput", fields.first());
    }
    put("heard", fields.get(skip));
    put("written", fields.get(skip + 1));
    put(
        "advancedSummary",
        labelled("Advanced", AccessibleRole::Button).as_ref(),
    );
    put("summary", typed("Summary").first());
    put(
        "openFile",
        labelled("Open file", AccessibleRole::Button).as_ref(),
    );
    put(
        "copyAll",
        labelled("Copy all", AccessibleRole::Button)
            .or_else(|| labelled("Copied", AccessibleRole::Button))
            .as_ref(),
    );
    put(
        "format",
        labelled("Format", AccessibleRole::Button).as_ref(),
    );
    put("add", labelled("Add", AccessibleRole::Button).as_ref());
    // Find's box (the sidebar's search is a field of the same kind).
    put(
        "search",
        typed("SearchField")
            .iter()
            .find(|e| e.absolute_position().x > 190.0),
    );
    put("list", typed("ReplacementList").first());
    put(
        "pasteList",
        labelled("Paste a list", AccessibleRole::Button).as_ref(),
    );
    put(
        "importFile",
        labelled("Import file", AccessibleRole::Button).as_ref(),
    );
    put("preview", typed("Preview").first());
    put("dialog", typed("Dialog").first());
    let items: Vec<serde_json::Value> =
        typed("ReplacementItem").iter().take(5).map(boxed).collect();
    found.insert("rows".into(), items.into());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_string_pretty(&found).unwrap()).unwrap();
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/words-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target/words-golden-diffs"))
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_WORDS_GOLDENS").is_ok_and(|u| u == "1") {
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
fn every_scene_matches_its_golden_pictures() {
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
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_WORDS_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
