//! The golden pictures of the update screens (Stage 5): every state of the
//! Updates card, the full-window update screen and the "What's new" line, in
//! every theme, drawn headless by Slint's software renderer in the bundled
//! Inter (the same font the kit's gallery draws), from the engine state the
//! fixtures feed (`src/update_view/fixtures.rs`), against
//! `native/tests/update-goldens/<scene>/<theme>.png`.
//!
//! As the kit's gallery does, a pixel counts as different when a channel
//! moves by more than 8 of 255, and a picture fails when more than 0.1% of
//! its pixels do: a recolored part or a 1 px shift fails, anti-aliasing that
//! differs between machines does not.
//!
//! The Updates card with the richest release notes is also drawn on a scaled
//! screen, at 125 and 150 percent (`panel-notes-rich/midnight-125.png` and
//! `-150.png`): the notes wrap word by word, which moves with the scale.
//!
//! Refresh with `SCRIBE_UPDATE_GOLDENS=1 cargo test --test update_pictures`
//! (or `=<scene>`), then look at the pictures before committing them. A
//! failure writes the picture and a difference image to
//! `target/update-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use scribe_native::update_fonts::UpdateFonts;
use scribe_native::update_ui::{CustomColors, Theme, ThemeName, UpdateProofWindow};
use scribe_native::update_view::fixtures::{self, Kind, Scene};
use scribe_native::update_view::show;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

/// The width of the Updates card in General at the default window size, in
/// logical pixels, and the window it draws in.
pub const PANEL_WIDTH: f32 = 445.0;
const OVERLAY_SIZE: (u32, u32) = (1120, 760);
/// How far into its loops the overlay is drawn: the logo's pulse and the
/// bar's sweep are pinned to one instant.
const OVERLAY_CLOCK: Duration = Duration::from_millis(625);
/// The card drawn on a scaled screen, and the scales.
const SCALED_SCENE: &str = "panel-notes-rich";
const SCALES: [f32; 2] = [1.25, 1.5];

const CHANNEL_TOLERANCE: u8 = 8;
const PIXEL_SHARE: f64 = 0.001;

#[derive(Clone, Copy)]
struct Look(&'static str, ThemeName);

const LOOKS: [Look; 7] = [
    Look("midnight", ThemeName::Midnight),
    Look("ocean", ThemeName::Ocean),
    Look("slate", ThemeName::Slate),
    Look("emerald", ThemeName::Emerald),
    Look("violet", ThemeName::Violet),
    Look("daylight", ThemeName::Daylight),
    Look("custom", ThemeName::Custom),
];

/// The custom theme's five colors in the pictures, as the kit's gallery has
/// them (`native/gallery/src/lib.rs`, `CUSTOM`).
fn custom_colors() -> CustomColors {
    let hex = |text: &str| {
        let v = u32::from_str_radix(text.trim_start_matches('#'), 16).unwrap_or(0);
        slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8)
    };
    CustomColors {
        background: hex("#1a1410"),
        surface: hex("#2a2018"),
        accent: hex("#f59e0b"),
        text: hex("#fef3c7"),
        text_muted: hex("#d6b98c"),
    }
}

// ---- the headless platform ------------------------------------------------------------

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

thread_local! {
    static WINDOWS: RefCell<Option<Windows>> = const { RefCell::new(None) };
    static CLOCK: Rc<StdCell<Duration>> = Rc::default();
}

fn headless() -> Windows {
    WINDOWS.with(|cell| {
        if let Some(windows) = cell.borrow().as_ref() {
            return windows.clone();
        }
        let windows: Windows = Rc::new(RefCell::new(Vec::new()));
        slint::platform::set_platform(Box::new(Headless {
            windows: windows.clone(),
            clock: CLOCK.with(Rc::clone),
        }))
        .expect("the headless platform is set once");
        // Registers the bundled fonts with Slint.
        let fonts = UpdateFonts::new().expect("the fonts window is made");
        windows.borrow_mut().clear();
        std::mem::forget(fonts);
        *cell.borrow_mut() = Some(windows.clone());
        windows
    })
}

fn advance(by: Duration) {
    CLOCK.with(|c| c.set(c.get() + by));
    slint::platform::update_timers_and_animations();
}

/// A picture, RGB, row after row.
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
        if info.color_type != png::ColorType::Rgb {
            return Err(format!("{} is not RGB", path.display()));
        }
        buffer.truncate(info.buffer_size());
        Ok(Picture {
            width: info.width,
            height: info.height,
            rgb: buffer,
        })
    }
}

fn render(window: &MinimalSoftwareWindow, width: u32, height: u32) -> Vec<u8> {
    let mut pixels = vec![Rgb8Pixel::new(0, 0, 0); (width * height) as usize];
    window.request_redraw();
    window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width as usize);
    });
    pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect()
}

fn draw(scene: &Scene, look: Look, scale: f32) -> Picture {
    let physical = |logical: f32| (logical * scale).round() as u32;
    let windows = headless();
    let ui = UpdateProofWindow::new().unwrap();
    let window = windows
        .borrow_mut()
        .pop()
        .expect("the window has an adapter");
    let theme = ui.global::<Theme>();
    theme.set_name(look.1);
    theme.set_custom(custom_colors());
    // Inter's ascent and descent (`hhea`): 1984 and 494 of 2048; DejaVu
    // Sans Mono's: 1901 and 483.
    theme.set_font_family("Inter".into());
    theme.set_ascent(1984.0 / 2048.0);
    theme.set_descent(494.0 / 2048.0);
    theme.set_static_weights(false);
    theme.set_mono_family("DejaVu Sans Mono".into());
    theme.set_mono_ascent(1901.0 / 2048.0);
    theme.set_mono_descent(483.0 / 2048.0);
    theme.set_under(theme.get_p().bg_elevated);
    ui.set_show_panel(scene.kind == Kind::Panel);
    show(&ui, &scene.model);
    // `show` decides what is on; the scene decides what is drawn.
    ui.set_show_panel(scene.kind == Kind::Panel);
    ui.set_show_banner(scene.kind == Kind::Banner);
    ui.set_show_overlay(scene.kind == Kind::Overlay);
    window.dispatch_event(WindowEvent::ScaleFactorChanged {
        scale_factor: scale,
    });
    let width = match scene.kind {
        Kind::Panel => physical(PANEL_WIDTH + 20.0),
        Kind::Overlay => physical(OVERLAY_SIZE.0 as f32),
        Kind::Banner => 16,
    };
    window.set_size(PhysicalSize::new(width, 16));
    ui.show().unwrap();
    // Borders of whole device pixels, as the shell draws them.
    theme.set_device_scale(scale);
    render(&window, width, 16);
    let (width, height) = match scene.kind {
        Kind::Overlay => (width, physical(OVERLAY_SIZE.1 as f32)),
        Kind::Banner => (
            (ui.get_content_width() * scale).ceil() as u32,
            physical(46.0),
        ),
        Kind::Panel => (width, (ui.get_content_height() * scale).ceil() as u32),
    };
    window.set_size(PhysicalSize::new(width, height));
    render(&window, width, height);
    advance(if scene.kind == Kind::Overlay {
        OVERLAY_CLOCK
    } else {
        Duration::from_secs(2)
    });
    let rgb = render(&window, width, height);
    ui.hide().unwrap();
    Picture { width, height, rgb }
}

// ---- the check -------------------------------------------------------------------------

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/update-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target/update-golden-diffs"))
}

/// How many pixels differ beyond the tolerance, and a picture of them (red
/// where they differ, the golden picture faded elsewhere).
fn compare(golden: &Picture, actual: &Picture) -> (usize, Picture) {
    let mut different = 0;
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
    (
        different,
        Picture {
            width: golden.width,
            height: golden.height,
            rgb,
        },
    )
}

/// The golden picture's file at a scale: `<theme>`, or `<theme>-<percent>`
/// on a scaled screen.
fn file_name(look: Look, scale: f32) -> String {
    if scale == 1.0 {
        look.0.to_string()
    } else {
        format!("{}-{}", look.0, (scale * 100.0).round() as u32)
    }
}

fn check(scene: &Scene, file: &str, actual: &Picture) -> Option<String> {
    let name = format!("{}-{file}", scene.name);
    let path = goldens().join(scene.name).join(format!("{file}.png"));
    let update = std::env::var("SCRIBE_UPDATE_GOLDENS").ok();
    if update
        .as_deref()
        .is_some_and(|u| u == "1" || u == scene.name)
    {
        actual.write(&path);
        return None;
    }
    let golden = match Picture::read(&path) {
        Ok(golden) => golden,
        Err(e) => return Some(format!("{name}: {e}")),
    };
    if (golden.width, golden.height) != (actual.width, actual.height) {
        actual.write(&diffs().join(format!("{name}-actual.png")));
        return Some(format!(
            "{name}: {}x{} now, {}x{} in the golden picture",
            actual.width, actual.height, golden.width, golden.height
        ));
    }
    let (different, diff) = compare(&golden, actual);
    let share = different as f64 / f64::from(golden.width * golden.height);
    if share > PIXEL_SHARE {
        actual.write(&diffs().join(format!("{name}-actual.png")));
        diff.write(&diffs().join(format!("{name}-diff.png")));
        return Some(format!(
            "{name}: {different} pixels differ ({:.3}%, at most {:.1}% may)",
            share * 100.0,
            PIXEL_SHARE * 100.0
        ));
    }
    None
}

/// Every state in every theme. One test: Slint's platform is per thread, and
/// this thread draws them in turn.
#[test]
fn every_state_matches_its_golden_pictures() {
    let mut failures = Vec::new();
    for scene in fixtures::scenes() {
        for look in LOOKS {
            let picture = draw(&scene, look, 1.0);
            failures.extend(check(&scene, &file_name(look, 1.0), &picture));
        }
    }
    let scene = fixtures::scene_named(SCALED_SCENE).expect("the scene exists");
    for scale in SCALES {
        let picture = draw(&scene, LOOKS[0], scale);
        failures.extend(check(&scene, &file_name(LOOKS[0], scale), &picture));
    }
    assert!(
        failures.is_empty(),
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_UPDATE_GOLDENS=1 (or =<scene>)",
        failures.join("\n"),
        diffs().display()
    );
}

/// Every folder and file under `goldens/` is a scene and a theme that exist.
#[test]
fn no_golden_picture_is_left_over() {
    let scenes = fixtures::scenes();
    let Ok(dirs) = std::fs::read_dir(goldens()) else {
        return;
    };
    let mut stray = Vec::new();
    for dir in dirs.flatten() {
        let name = dir.file_name().to_string_lossy().to_string();
        if !scenes.iter().any(|s| s.name == name) {
            stray.push(name);
            continue;
        }
        for file in std::fs::read_dir(dir.path()).unwrap().flatten() {
            let file_name = file.file_name().to_string_lossy().to_string();
            let known = LOOKS.iter().any(|l| format!("{}.png", l.0) == file_name)
                || (name == SCALED_SCENE
                    && SCALES
                        .iter()
                        .any(|s| format!("{}.png", self::file_name(LOOKS[0], *s)) == file_name));
            if !known {
                stray.push(format!("{name}/{file_name}"));
            }
        }
    }
    assert!(stray.is_empty(), "left over: {stray:?}");
}
