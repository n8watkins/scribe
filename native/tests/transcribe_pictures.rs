//! The golden pictures of the Transcribe a file page (Stage 4): the whole
//! main window on the page, in Midnight and Daylight, drawn headless by
//! Slint's software renderer in the bundled Inter, on the fixture engine,
//! against `native/tests/transcribe-goldens/<scene>-<theme>.png`. The same
//! pattern and tolerance as General's (`tests/general_pictures.rs`): a pixel
//! differs when a channel moves by more than 8 of 255, and a picture fails
//! when more than 0.1% of its pixels do.
//!
//! Scenes, at 1120 x 760 unless named: `default` (as it opens), `busy` (a
//! path typed and its transcription running), `done` (the result with
//! "Done in"), `saved` (Copy and Save pressed: "Copied" and "Saved to"),
//! `error` (a file that needs ffmpeg), `compact` (`done` at 960 x 660, the
//! Compact window's tighter card), `drag` (a file dragged over the page),
//! `drag-busy` (the same while one is transcribed), `refused` (two files
//! dropped at once), `compact-drag` (a file of a type Scribe does not know
//! dragged over `done` at 960 x 660) and `compact-refused` (the same file
//! dropped). These are this app's own, with no page to copy, so all but
//! `drag-busy` are drawn in all six themes.
//!
//! `done-midnight-125` and `-150` are the layout on a scaled screen: the
//! `done` scene at 125 percent (1120 x 760 logical px) and 150 percent (960
//! x 660, the most a small laptop leaves).
//!
//! Refresh with `SCRIBE_TRANSCRIBE_GOLDENS=1 cargo test --test
//! transcribe_pictures`, then look at the pictures before committing them.
//! A failure writes the picture and a difference image to
//! `target/transcribe-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use scribe_native::nav::Page;
use scribe_native::pages::transcribe::{
    FileDrag,
    fixtures::{FixtureTranscribe, PATH},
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
const WAIT: Duration = Duration::from_secs(10);

/// The scenes and the window size each is drawn at.
const SCENES: [(&str, (u32, u32)); 11] = [
    ("default", (1120, 760)),
    ("busy", (1120, 760)),
    ("done", (1120, 760)),
    ("saved", (1120, 760)),
    ("error", (1120, 760)),
    ("compact", (960, 660)),
    ("drag", (1120, 760)),
    ("drag-busy", (1120, 760)),
    ("refused", (1120, 760)),
    ("compact-drag", (960, 660)),
    ("compact-refused", (960, 660)),
];

/// The scenes drawn in the other themes too.
const EVERY_THEME: [&str; 4] = ["drag", "refused", "compact-drag", "compact-refused"];

/// The scaled screens drawn: the scale and the window's size (logical px).
const SCALED: [(f32, (u32, u32)); 2] = [(1.25, (1120, 760)), (1.5, (960, 660))];

/// The message `error` shows: the engine's own, for a format that needs
/// ffmpeg when ffmpeg is not installed.
const FFMPEG: &str = "This file format needs ffmpeg to decode. Install ffmpeg and add it to PATH, or provide a WAV, MP3, FLAC, or OGG file.";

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

    // One scene drawn: the window opened at `size` logical px and `scale`,
    // and the page brought to `scene` on a fresh fixture.
    let draw = |theme: ThemeName, scene: &str, size: (u32, u32), scale: f32| {
        let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
        let engine = Arc::new(FixtureTranscribe::new(None));
        main.use_transcribe(engine.clone());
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
        let drawn = (
            (size.0 as f32 * scale).round() as u32,
            (size.1 as f32 * scale).round() as u32,
        );
        window.dispatch_event(WindowEvent::ScaleFactorChanged {
            scale_factor: scale,
        });
        window.set_size(PhysicalSize::new(drawn.0, drawn.1));
        // After the window took its size (which sets the scale).
        t.set_device_scale(scale);
        main.navigate(Page::TranscribeFile);
        let page = main.transcribe().expect("the page opened");
        let settle = |idle: bool| {
            if idle {
                assert!(page.wait_idle(WAIT), "the fixture answers");
            }
            show::show(&ui, &page.model());
            advance(Duration::from_secs(1));
        };
        settle(true);
        let busy = scene == "busy" || scene == "drag-busy";
        if scene == "refused" {
            page.edit(PATH);
            for file in ["first.mp3", "second.mp3"] {
                page.drag(FileDrag::Over(file.into()));
            }
            page.drag(FileDrag::Dropped("first.mp3".into()));
            settle(true);
        } else if scene != "default" && scene != "drag" {
            page.edit(PATH);
            if busy {
                engine.hold();
            }
            if scene == "error" {
                engine.fail_next("ffmpeg_required", FFMPEG);
            }
            page.start();
            settle(!busy);
        }
        if scene.contains("drag") {
            let file = if scene == "compact-drag" {
                "report.docx"
            } else {
                PATH
            };
            page.drag(FileDrag::Over(file.into()));
            settle(!busy);
        }
        if scene == "compact-refused" {
            page.drag(FileDrag::Over("report.docx".into()));
            page.drag(FileDrag::Dropped("report.docx".into()));
            settle(true);
        }
        if scene == "saved" {
            page.copy();
            settle(true);
            page.save();
            settle(true);
        }
        render(&window, drawn);
        advance(Duration::from_secs(1));
        let picture = render(&window, drawn);
        engine.release();
        assert!(page.wait_idle(WAIT));
        main.close();
        advance(Duration::from_millis(50));
        picture
    };

    let mut pictures = Vec::new();
    for (theme_name, theme) in [
        ("midnight", ThemeName::Midnight),
        ("daylight", ThemeName::Daylight),
    ] {
        for (scene, size) in SCENES {
            pictures.push((
                format!("{scene}-{theme_name}"),
                draw(theme, scene, size, 1.0),
            ));
        }
    }

    for (theme_name, theme) in [
        ("ocean", ThemeName::Ocean),
        ("slate", ThemeName::Slate),
        ("emerald", ThemeName::Emerald),
        ("violet", ThemeName::Violet),
    ] {
        for (scene, size) in SCENES {
            if EVERY_THEME.contains(&scene) {
                pictures.push((
                    format!("{scene}-{theme_name}"),
                    draw(theme, scene, size, 1.0),
                ));
            }
        }
    }

    // The layout on a scaled screen.
    for (scale, size) in SCALED {
        pictures.push((
            format!("done-midnight-{}", (scale * 100.0).round() as u32),
            draw(ThemeName::Midnight, "done", size, scale),
        ));
    }
    pictures
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/transcribe-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("target/transcribe-golden-diffs")
        })
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_TRANSCRIBE_GOLDENS").is_ok_and(|u| u == "1") {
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
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_TRANSCRIBE_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
