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
//! Compact window's tighter card).
//!
//! With `SCRIBE_TRANSCRIBE_PICTURES=<folder>` it also writes each scene's
//! boxes there (`<scene>-geometry.json`, Midnight, logical px), named as
//! `gallery/web/transcribe-scenes.mjs` names today's, for
//! `gallery/web/transcribe-compare.mjs --native <folder>`; and today's
//! scenes' boxes at 100, 125 and 150 percent at the window sizes the
//! Windows look compares (`scripts/transcribe.ps1 -Look`), in the shell's
//! own font with `SCRIBE_TRANSCRIBE_FONT=system`
//! (`<scene>-geometry-<percent>.json`).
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
const SCENES: [(&str, (u32, u32)); 6] = [
    ("default", (1120, 760)),
    ("busy", (1120, 760)),
    ("done", (1120, 760)),
    ("saved", (1120, 760)),
    ("error", (1120, 760)),
    ("compact", (960, 660)),
];

/// The scales and window sizes (logical px) of the Windows look
/// (`.github/workflows/native-proofs.yml`, "The page beside today's").
/// What a drawn scene is given to: the window, its interface and the size
/// it was drawn at in physical px.
type Then<'a> =
    dyn FnMut(&MinimalSoftwareWindow, &scribe_native::ui::ScribeWindow, (u32, u32)) + 'a;

const LOOK_SIZES: [(f32, (u32, u32)); 3] =
    [(1.0, (1120, 760)), (1.25, (1120, 760)), (1.5, (960, 660))];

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

    let folder = std::env::var_os("SCRIBE_TRANSCRIBE_PICTURES").map(PathBuf::from);
    // `SCRIBE_TRANSCRIBE_FONT=system`: the shell's own font (Segoe UI on
    // Windows) for the boxes at each scale; the pictures are always Inter.
    let system_font = std::env::var("SCRIBE_TRANSCRIBE_FONT").is_ok_and(|f| f == "system");

    // One scene drawn: the window opened at `size` logical px and `scale`,
    // the page brought to `scene` on a fresh fixture, and `then` given the
    // window, its interface and the drawn size before it closes.
    let scene_at = |theme: ThemeName,
                    scene: &str,
                    size: (u32, u32),
                    scale: f32,
                    inter_font: bool,
                    then: &mut Then| {
        let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
        let engine = Arc::new(FixtureTranscribe::new(None));
        main.use_transcribe(engine.clone());
        main.open_without_focus().unwrap();
        let window = windows.borrow_mut().pop().expect("the window's adapter");
        let ui = main.window().unwrap();
        let t = ui.global::<Theme>();
        t.set_name(theme);
        if inter_font {
            t.set_font_family("Inter".into());
            t.set_ascent(1984.0 / 2048.0);
            t.set_descent(494.0 / 2048.0);
            t.set_static_weights(false);
            t.set_mono_family("DejaVu Sans Mono".into());
            t.set_mono_ascent(1901.0 / 2048.0);
            t.set_mono_descent(483.0 / 2048.0);
        }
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
        if scene != "default" {
            page.edit(PATH);
            if scene == "busy" {
                engine.hold();
            }
            if scene == "error" {
                engine.fail_next("ffmpeg_required", FFMPEG);
            }
            page.start();
            settle(scene != "busy");
        }
        if scene == "saved" {
            page.copy();
            settle(true);
            page.save();
            settle(true);
        }
        render(&window, drawn);
        advance(Duration::from_secs(1));
        then(&window, &ui, drawn);
        engine.release();
        assert!(page.wait_idle(WAIT));
        main.close();
        advance(Duration::from_millis(50));
    };

    let mut pictures = Vec::new();
    for (theme_name, theme) in [
        ("midnight", ThemeName::Midnight),
        ("daylight", ThemeName::Daylight),
    ] {
        for (scene, size) in SCENES {
            scene_at(theme, scene, size, 1.0, true, &mut |window, ui, drawn| {
                pictures.push((format!("{scene}-{theme_name}"), render(window, drawn)));
                if let Some(folder) = &folder
                    && theme_name == "midnight"
                {
                    write_geometry(ui, scene, &folder.join(format!("{scene}-geometry.json")));
                }
            });
        }
    }

    // The boxes of today's scenes (all but `compact`, which is `done` in the
    // Compact window) at 100, 125 and 150 percent, at the window sizes the
    // Windows look compares (`scripts/transcribe.ps1 -Look`), in Midnight:
    // `<scene>-geometry-<percent>.json`.
    if let Some(folder) = &folder {
        for (scene, _) in SCENES.iter().filter(|(scene, _)| *scene != "compact") {
            for (scale, size) in LOOK_SIZES {
                scene_at(
                    ThemeName::Midnight,
                    scene,
                    size,
                    scale,
                    !system_font,
                    &mut |_, ui, _| {
                        write_geometry(
                            ui,
                            scene,
                            &folder.join(format!(
                                "{scene}-geometry-{}.json",
                                (scale * 100.0).round() as u32
                            )),
                        );
                    },
                );
            }
        }
    }
    pictures
}

/// Where the page's parts are (logical px), by today's names
/// (`geometry` in `gallery/web/transcribe-scenes.mjs`).
fn write_geometry(ui: &scribe_native::ui::ScribeWindow, scene: &str, path: &Path) {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    let at = |e: &ElementHandle| {
        let (p, s) = (e.absolute_position(), e.size());
        serde_json::json!([p.x, p.y, s.width, s.height])
    };
    let mut found = serde_json::Map::new();
    let mut put = |key: &str, e: Option<ElementHandle>| {
        if let Some(e) = e {
            found.insert(key.into(), at(&e));
        }
    };
    // Only what is inside the page (the frame has kit pieces too).
    let page = ElementHandle::find_by_element_type_name(ui, "TranscribePage")
        .next()
        .expect("the page");
    let typed = |kind: &str| page.query_descendants().match_type_name(kind).find_all();
    let button = |labels: &[&str]| {
        labels.iter().find_map(|l| {
            ElementHandle::find_by_accessible_label(ui, l)
                .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
        })
    };
    put("card", typed("Card").into_iter().next());
    put("heading", typed("SectionHeading").into_iter().next());
    put(
        "done",
        ElementHandle::find_by_accessible_label(ui, "Done in 3.2 s").next(),
    );
    let wraps = typed("SpokenLabel");
    put("description", wraps.first().cloned());
    match scene {
        "busy" => put("busy", wraps.get(1).cloned()),
        "saved" => put("saved", wraps.get(1).cloned()),
        _ => {}
    }
    put("field", typed("TextField").into_iter().next());
    put("transcribe", button(&["Transcribe", "Transcribing..."]));
    put("error", typed("InlineNotice").into_iter().next());
    put("result", typed("Editor").into_iter().next());
    put("copy", button(&["Copy", "Copied"]));
    put(
        "save",
        button(&["Save as .txt next to the file", "Saving..."]),
    );
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_string_pretty(&found).unwrap()).unwrap();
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
