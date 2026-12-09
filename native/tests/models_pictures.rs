//! The golden pictures of the Models and language page (Stage 4): the whole
//! main window on the page, in Midnight and Daylight, drawn headless by
//! Slint's software renderer in the bundled Inter, on the fixture engine,
//! against `native/tests/models-goldens/<scene>-<theme>.png`. The same
//! pattern and tolerance as General's (`tests/general_pictures.rs`): a
//! pixel differs when a channel moves by more than 8 of 255, and a picture
//! fails when more than 0.1% of its pixels do.
//!
//! Scenes: `default` (the mock's three models, Small English Q5_1 in use,
//! the catalog closed, 1120 x 760), `catalog` (the catalog open),
//! `downloading` (Tiny English at 40%, with Cancel), `delete` (the delete
//! dialog in today's words), `suggestion` (Base English in use: "Try Small
//! English"), `parakeet` (Parakeet in use: the language detected), `error`
//! (a refused save and the error line), `compact` (960 x 660, the catalog
//! open) and `narrow` (860 x 660: Language and GPU one under the other).
//!
//! Refresh with `SCRIBE_MODELS_GOLDENS=1 cargo test --test models_pictures`,
//! then look at the pictures before committing them. A failure writes the
//! picture and a difference image to `target/models-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use scribe_core::events::CoreEvent;
use scribe_core::model_manager::ModelDownloadProgress;
use scribe_core::models::{ModelStatus, PARAKEET_V3_ID};
use scribe_native::nav::Page;
use scribe_native::pages::models::{engine::Change, fixtures::FixtureModels, show};
use scribe_native::state::ShellState;
use scribe_native::ui::{ModelsData, Theme, ThemeName};
use scribe_native::update_fonts::UpdateFonts;
use scribe_native::window::MainWindow;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

const CHANNEL_TOLERANCE: u8 = 8;
const PIXEL_SHARE: f64 = 0.001;

/// The scenes and the window size each is drawn at.
const SCENES: [(&str, (u32, u32)); 9] = [
    ("default", (1120, 760)),
    ("catalog", (1120, 760)),
    ("downloading", (1120, 760)),
    ("delete", (1120, 760)),
    ("suggestion", (1120, 760)),
    ("parakeet", (1120, 760)),
    ("error", (1120, 760)),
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

/// The fixture for a scene, before the page opens.
fn engine(scene: &str) -> Arc<FixtureModels> {
    let engine = Arc::new(FixtureModels::new(None));
    match scene {
        "suggestion" => {
            engine.set_scene("models", Some("base.en"));
            let mut settings = engine.stored();
            settings.selected_model_id = Some("base.en".into());
            engine.set_settings(settings);
        }
        "parakeet" => {
            engine.set_scene("parakeet", Some(PARAKEET_V3_ID));
            let mut settings = engine.stored();
            settings.selected_model_id = Some(PARAKEET_V3_ID.into());
            engine.set_settings(settings);
        }
        _ => {}
    }
    engine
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
            let engine = engine(scene);
            main.use_models(engine.clone());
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
            main.navigate(Page::ModelsLanguage);
            let page = main.models().expect("the page opened");
            let settle = || {
                page.wait_idle();
                // The GPU probe runs on a thread of its own.
                while page.model().gpu.probing {
                    std::thread::yield_now();
                }
                show::show(&ui, &page.model().view());
                advance(Duration::from_secs(1));
            };
            settle();
            match scene {
                "catalog" | "compact" => page.toggle_catalog(),
                "downloading" => {
                    page.toggle_catalog();
                    engine.hold("download tiny.en");
                    page.download("tiny.en");
                    while !engine.is_downloading("tiny.en") {
                        std::thread::yield_now();
                    }
                    page.on_event(&CoreEvent::ModelDownloadProgress(ModelDownloadProgress {
                        model_id: "tiny.en".into(),
                        bytes_downloaded: 40_000_000,
                        total_bytes: Some(100_000_000),
                        percent: Some(40.0),
                        status: ModelStatus::Downloading,
                    }));
                }
                "delete" => {
                    page.toggle_catalog();
                    settle();
                    ui.global::<ModelsData>().invoke_delete("base.en".into());
                }
                "error" => {
                    engine.fail_next("set", "Could not save the settings.");
                    page.set(Change::Translate(true));
                }
                _ => {}
            }
            settle();
            render(&window, size);
            advance(Duration::from_secs(1));
            pictures.push((format!("{scene}-{theme_name}"), render(&window, size)));
            if scene == "downloading" {
                engine.release("download tiny.en");
            }
            main.close();
            advance(Duration::from_millis(50));
        }
    }
    // The default and catalog scenes' boxes at 100, 125 and 150 percent, at
    // the window sizes the Windows look compares, for
    // `scripts/models.ps1 -Look`.
    if let Some(folder) = std::env::var_os("SCRIBE_MODELS_PICTURES").map(PathBuf::from) {
        for (scale, w, h) in [
            (1.0f32, 1120u32, 760u32),
            (1.25, 1120, 760),
            (1.5, 960, 660),
        ] {
            for scene in GEOMETRY_SCENES {
                let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
                main.use_models(engine(scene));
                main.open_without_focus().unwrap();
                let window = windows.borrow_mut().pop().expect("the window's adapter");
                let ui = main.window().unwrap();
                let t = ui.global::<Theme>();
                t.set_name(ThemeName::Midnight);
                // `SCRIBE_MODELS_FONT=system`: the shell's own font (Segoe
                // UI on Windows), for the boxes beside today's real app;
                // otherwise the bundled Inter.
                if std::env::var("SCRIBE_MODELS_FONT").map_or(true, |f| f != "system") {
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
                let size = (
                    (w as f32 * scale).round() as u32,
                    (h as f32 * scale).round() as u32,
                );
                window.set_size(PhysicalSize::new(size.0, size.1));
                main.navigate(Page::ModelsLanguage);
                let page = main.models().expect("the page opened");
                let settle = || {
                    page.wait_idle();
                    while page.model().gpu.probing {
                        std::thread::yield_now();
                    }
                    show::show(&ui, &page.model().view());
                    advance(Duration::from_secs(1));
                };
                settle();
                if scene == "catalog" {
                    page.toggle_catalog();
                }
                settle();
                render(&window, size);
                show::show(&ui, &page.model().view());
                // After the window took its size (which sets the scale).
                t.set_device_scale(scale);
                advance(Duration::from_secs(1));
                render(&window, size);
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

/// The scenes whose boxes the Windows look compares with today's.
const GEOMETRY_SCENES: [&str; 2] = ["default", "catalog"];

/// Where the page's parts are (logical px), by what a screen reader calls
/// them and the order they come in, for the comparison with today's
/// geometry: `<label> (<Role>) <n>`. Only what is in view is found (the
/// testing backend leaves clipped elements out, as Windows does).
fn write_geometry(ui: &scribe_native::ui::ScribeWindow, path: &Path) {
    use i_slint_backend_testing::ElementHandle;
    let mut found = serde_json::Map::new();
    let mut labels: Vec<String> = [
        "Models",
        "Browse models",
        "Language",
        "GPU acceleration",
        "Refresh",
        "Open models folder",
        "Active model",
        "Storage used",
        "Keep the speech model loaded",
        "Unload the model after",
        "Translate to English",
        "Use GPU acceleration",
        "Graphics card",
        "Show",
        "Active",
        "Downloads go to Scribe's models folder on this computer and work offline after that.",
        "Detected: AMD Radeon RX 7800 XT, AMD Radeon(TM) Graphics",
    ]
    .map(str::to_owned)
    .to_vec();
    // The catalog's rows, by the models' names.
    for e in ElementHandle::find_by_element_type_name(ui, "ModelRowItem") {
        if let Some(name) = e.accessible_label()
            && !labels.contains(&name.to_string())
        {
            labels.push(name.to_string());
        }
    }
    for label in &labels {
        for (n, e) in ElementHandle::find_by_accessible_label(ui, label).enumerate() {
            let role = e
                .accessible_role()
                .map(|r| format!("{r:?}"))
                .unwrap_or_default();
            let (p, s) = (e.absolute_position(), e.size());
            found.insert(
                format!("{label} ({role}) {n}"),
                serde_json::json!([p.x, p.y, s.width, s.height]),
            );
        }
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_string_pretty(&found).unwrap()).unwrap();
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/models-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target/models-golden-diffs"))
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_MODELS_GOLDENS").is_ok_and(|u| u == "1") {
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
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_MODELS_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
