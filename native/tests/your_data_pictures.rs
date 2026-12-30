//! The golden pictures of the Your data page (Stage 4): the whole main
//! window on Your data in each state worth a picture, in Midnight and
//! Daylight, drawn headless by Slint's software renderer in the bundled
//! Inter, on the fixture engine, against
//! `native/tests/your_data-goldens/<scene>-<theme>.png`. The same pattern and
//! tolerance as History's: a pixel differs when a channel moves by more than
//! 8 of 255, and a picture fails when more than 0.1% of its pixels do.
//!
//! Scenes: `default` (the defaults, 1120 x 760), `loading` (the sizes are
//! not read yet), `old-install` (from before audio had its own time: it
//! follows its text's 30 days), `history-off` (Keep history off: the note
//! in the box of the times), `error` (a folder that could not be opened:
//! the card's error line), `audio` (All audio's danger dialog),
//! `shorter-audio` (a shorter time for audio alone asks), `exported` (the
//! export's
//! result line), `restore` (the restore dialog, nothing already here),
//! `restore-replace` (the same with two transcripts already here: the
//! replace choice), `restore-older` (with dictations older than they are
//! kept: how many, and the choice to keep them), `clear` (All history's
//! danger dialog), `compact` (960 x 660) and `narrow` (860 x 660: one
//! column, scrolled by the page).
//!
//! `default-midnight-125` and `-150` are the layout on a scaled screen: the
//! `default` scene at 125 percent (1120 x 760 logical px) and 150 percent
//! (960 x 660, the most a small laptop leaves). `long-midnight-150` and
//! `long-narrow-midnight-150` are the longest sizes at 150 percent, the
//! second in the narrowest window with two columns (881 x 660).
//!
//! Refresh with `SCRIBE_YOUR_DATA_GOLDENS=1 cargo test --test your_data_pictures`,
//! then look at the pictures before committing them. A failure writes the
//! picture and a difference image to `target/your_data-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use scribe_native::nav::Page;
use scribe_native::pages::your_data::{
    YourDataController,
    engine::Folder,
    fixtures::{FixtureYourData, long_sizes, old_install},
    show,
};
use scribe_native::state::ShellState;
use scribe_native::ui::{ScribeWindow, Theme, ThemeName, YourDataData};
use scribe_native::update_fonts::UpdateFonts;
use scribe_native::window::MainWindow;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

const CHANNEL_TOLERANCE: u8 = 8;
const PIXEL_SHARE: f64 = 0.001;

/// The scenes and the window size each is drawn at.
const SCENES: [(&str, (u32, u32)); 15] = [
    ("default", (1120, 760)),
    ("loading", (1120, 760)),
    ("old-install", (1120, 760)),
    ("history-off", (1120, 760)),
    ("error", (1120, 760)),
    ("audio", (1120, 760)),
    ("shorter-audio", (1120, 760)),
    ("exported", (1120, 760)),
    ("restore", (1120, 760)),
    ("restore-replace", (1120, 760)),
    ("restore-older", (1120, 760)),
    ("clear", (1120, 760)),
    ("delete-stats", (1120, 760)),
    ("compact", (960, 660)),
    ("narrow", (860, 660)),
];

/// What Scribe says when the data folder cannot be opened.
const OPEN_FAILED: &str = "Could not open folder C:\\Users\\you\\AppData\\Roaming\\com.natkins.scribe. Access is denied. (os error 5)";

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

fn inter(ui: &ScribeWindow) {
    let t = ui.global::<Theme>();
    t.set_font_family("Inter".into());
    t.set_ascent(1984.0 / 2048.0);
    t.set_descent(494.0 / 2048.0);
    t.set_static_weights(false);
    t.set_mono_family("DejaVu Sans Mono".into());
    t.set_mono_ascent(1901.0 / 2048.0);
    t.set_mono_descent(483.0 / 2048.0);
}

/// Brings the open page to `scene`, as a person does, on the fixture.
fn stage(ui: &ScribeWindow, page: &YourDataController, engine: &FixtureYourData, scene: &str) {
    let data = ui.global::<YourDataData>();
    match scene {
        "history-off" => {
            data.set_keep_history(false);
            data.invoke_keep_history_changed(false);
        }
        "error" => {
            engine.fail_next(OPEN_FAILED);
            page.open(Folder::Text);
        }
        "audio" => data.invoke_delete_audio(),
        "shorter-audio" => {
            engine.set_past(0, 212);
            data.set_keep_dictation_audio(0);
            data.invoke_keep_dictation_audio_changed(0);
            page.wait_idle();
            // The window asks from the event loop, which does not run here.
            data.invoke_ask_shorter();
        }
        "exported" => page.export(),
        "restore" | "restore-replace" => {
            engine.set_no_conflicts(scene == "restore");
            page.choose_backup();
        }
        "restore-older" => {
            engine.set_older(9);
            page.choose_backup();
        }
        "clear" => data.invoke_clear_history(),
        "delete-stats" => data.invoke_delete_usage_stats(),
        _ => {}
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
            let engine = Arc::new(FixtureYourData::new(None));
            engine.hold_sizes(scene == "loading");
            if scene == "old-install" {
                engine.set_settings(old_install());
            }
            main.use_your_data(engine.clone());
            main.open_without_focus().unwrap();
            let window = windows.borrow_mut().pop().expect("the window's adapter");
            let ui = main.window().unwrap();
            ui.global::<Theme>().set_name(theme);
            inter(&ui);
            window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.0 });
            window.set_size(PhysicalSize::new(size.0, size.1));
            main.navigate(Page::YourData);
            let page = main.your_data().expect("the page opened");
            let settle = || {
                if scene == "loading" {
                    page.wait_jobs();
                } else {
                    page.wait_idle();
                }
                show::show(&ui, &page.model());
                advance(Duration::from_secs(1));
            };
            settle();
            stage(&ui, &page, &engine, scene);
            settle();
            render(&window, size);
            advance(Duration::from_secs(1));
            pictures.push((format!("{scene}-{theme_name}"), render(&window, size)));
            engine.hold_sizes(false);
            main.close();
            advance(Duration::from_millis(50));
        }
    }
    // The layout on a scaled screen.
    for (scene, scale, w, h) in [
        ("default", 1.25f32, 1120u32, 760u32),
        ("default", 1.5, 960, 660),
        ("long", 1.5, 960, 660),
        ("long-narrow", 1.5, 881, 660),
    ] {
        let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
        let engine = Arc::new(FixtureYourData::new(None));
        if scene != "default" {
            engine.set_sizes(Ok(long_sizes()));
        }
        main.use_your_data(engine);
        main.open_without_focus().unwrap();
        let window = windows.borrow_mut().pop().expect("the window's adapter");
        let ui = main.window().unwrap();
        let t = ui.global::<Theme>();
        t.set_name(ThemeName::Midnight);
        inter(&ui);
        window.dispatch_event(WindowEvent::ScaleFactorChanged {
            scale_factor: scale,
        });
        let size = (
            (w as f32 * scale).round() as u32,
            (h as f32 * scale).round() as u32,
        );
        window.set_size(PhysicalSize::new(size.0, size.1));
        main.navigate(Page::YourData);
        let page = main.your_data().expect("the page opened");
        page.wait_idle();
        show::show(&ui, &page.model());
        advance(Duration::from_secs(1));
        // After the window took its size (which sets the scale itself).
        t.set_device_scale(scale);
        advance(Duration::from_secs(1));
        render(&window, size);
        advance(Duration::from_secs(1));
        pictures.push((
            format!("{scene}-midnight-{}", (scale * 100.0).round() as u32),
            render(&window, size),
        ));
        main.close();
        advance(Duration::from_millis(50));
    }
    pictures
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/your_data-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("target/your_data-golden-diffs")
        })
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_YOUR_DATA_GOLDENS").is_ok_and(|u| u == "1") {
        actual.write(&path);
        return None;
    }
    let golden = match Picture::read(&path) {
        Ok(golden) => golden,
        Err(e) => {
            // A new scene: its picture, to look at and keep.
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
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_YOUR_DATA_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
