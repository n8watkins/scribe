//! The golden pictures of the Timeline page: the whole main window on the
//! Timeline, in Midnight and Pewter, drawn headless by Slint's software
//! renderer in the bundled Inter, on the fixture engine (invented talk,
//! nothing real is read), against
//! `native/tests/timeline-goldens/<scene>-<theme>.png`. The same pattern and
//! tolerance as General's (`tests/general_pictures.rs`): a pixel differs when
//! a channel moves by more than 8 of 255, and a picture fails when more than
//! 0.1% of its pixels do. The drawing they were checked against is the
//! owner's approved one.
//!
//! Scenes, 1120 x 760 unless said: `day` (every conversation closed), `open`
//! (one open, two phrases ticked), `off`, `quiet`; the header `paused`,
//! `away`, `problem`, `behind`, `turned-off`, `cannot-start` (and
//! `last-cannot-start`, its dialog), and with their questions `call`,
//! `guest` and `still-here` (over talk nobody confirmed); `long` (every kind of phrase and gap, a text of several lines, a
//! long title), `search`, `search-none`, `refused` (the error line),
//! `deleted` (the notice with Undo); the menus `pause-menu`, `row-menu` and
//! `ticked-menu`; the dialogs `edit`, `title`, `last`, `last-heard` and
//! `last-refused`; `compact` and `last-compact` (960 x 660, the Compact
//! window's tighter cards) and `narrow` (820 x 540, the smallest window).
//!
//! A recorded call: `recorded` (40 seconds in) and `recorded-later` (twelve
//! minutes), its warnings `recorded-silent`, `recorded-still-on`,
//! `recorded-my-side` and `recorded-second` (another app calls); over, where a
//! side is missing (`recorded-over`), its end (`recorded-end`), its menu and
//! its delete. The question before it: `asks-to-record`, `asks-failed` (the
//! answer could not be taken), `asks-alone` (all-day listening is off).
//! `-small` is 820 x 540.
//!
//! `-125` and `-150` are `open` and `last` on a scaled screen: at 125 percent
//! (1120 x 760 logical px) and 150 percent (960 x 660, the most a small
//! laptop leaves).
//!
//! Refresh with `SCRIBE_TIMELINE_GOLDENS=1 cargo test --test
//! timeline_pictures`, then look at the pictures before committing them. A
//! failure writes the picture (a new one too) and a difference image to
//! `target/timeline-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementRoot};
use scribe_native::nav::Page;
use scribe_native::pages::history::fixtures::FixturePlayer;
use scribe_native::pages::history::model::Zone;
use scribe_native::pages::timeline::{
    TimelineController,
    fixtures::{FixtureTimeline, Scene, now_named},
    model::hours_west,
    show,
};
use scribe_native::state::ShellState;
use scribe_native::ui::{CustomColors, ScribeWindow, Theme, ThemeName, TimelineData};
use scribe_native::update_fonts::UpdateFonts;
use scribe_native::window::MainWindow;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

const CHANNEL_TOLERANCE: u8 = 8;
const PIXEL_SHARE: f64 = 0.001;

const WINDOW: (u32, u32) = (1120, 760);
const COMPACT: (u32, u32) = (960, 660);

/// Each picture: its name, what is on the Timeline and the window's size.
const SCENES: [(&str, Scene, (u32, u32)); 45] = [
    ("day", Scene::Day, WINDOW),
    ("open", Scene::Day, WINDOW),
    ("off", Scene::Off, WINDOW),
    ("quiet", Scene::Quiet, WINDOW),
    ("paused", Scene::Day, WINDOW),
    ("away", Scene::Day, WINDOW),
    ("problem", Scene::Day, WINDOW),
    ("behind", Scene::Day, WINDOW),
    ("turned-off", Scene::Day, WINDOW),
    ("cannot-start", Scene::Quiet, WINDOW),
    ("call", Scene::Day, WINDOW),
    ("guest", Scene::Day, WINDOW),
    ("still-here", Scene::Day, WINDOW),
    ("long", Scene::Long, WINDOW),
    ("search", Scene::Day, WINDOW),
    ("search-none", Scene::Day, WINDOW),
    ("refused", Scene::Day, WINDOW),
    ("deleted", Scene::Day, WINDOW),
    ("pause-menu", Scene::Day, WINDOW),
    ("row-menu", Scene::Day, WINDOW),
    ("ticked-menu", Scene::Day, WINDOW),
    ("edit", Scene::Day, WINDOW),
    ("title", Scene::Day, WINDOW),
    ("last", Scene::Day, WINDOW),
    ("last-heard", Scene::Day, WINDOW),
    ("last-refused", Scene::Day, WINDOW),
    ("last-nothing", Scene::Quiet, WINDOW),
    ("last-cannot-start", Scene::Quiet, WINDOW),
    ("compact", Scene::Day, COMPACT),
    ("last-compact", Scene::Day, COMPACT),
    ("recorded", Scene::Call, WINDOW),
    ("recorded-later", Scene::CallLater, WINDOW),
    ("recorded-silent", Scene::CallLater, WINDOW),
    ("recorded-still-on", Scene::CallLater, WINDOW),
    ("recorded-my-side", Scene::CallLater, WINDOW),
    ("recorded-second", Scene::CallLater, WINDOW),
    ("recorded-over", Scene::CallOver, WINDOW),
    ("recorded-end", Scene::CallOver, WINDOW),
    ("recorded-menu", Scene::CallOver, WINDOW),
    ("recorded-deleted", Scene::CallOver, WINDOW),
    ("recorded-small", Scene::CallOver, NARROW),
    ("asks-to-record", Scene::Day, WINDOW),
    ("asks-failed", Scene::Day, WINDOW),
    ("asks-alone", Scene::Day, WINDOW),
    ("asks-browser-small", Scene::Day, NARROW),
];

/// The smallest window there is.
const NARROW: (u32, u32) = (820, 540);

/// The scaled screens drawn: the scale and the window's size (logical px).
const SCALED: [(f32, (u32, u32)); 2] = [(1.25, WINDOW), (1.5, COMPACT)];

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

/// Every picture, and what cannot be read in some theme.
fn draw_all() -> (Vec<(String, Picture)>, Vec<String>) {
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
        for (name, scene, size) in SCENES {
            let (main, window) = open_scene(&windows, &advance, name, scene, theme, 1.0, size);
            render(&window, size);
            advance(Duration::from_secs(1));
            pictures.push((format!("{name}-{theme_name}"), render(&window, size)));
            main.close();
            advance(Duration::from_millis(50));
        }
        let (main, window) =
            open_scene(&windows, &advance, "narrow", Scene::Day, theme, 1.0, NARROW);
        render(&window, NARROW);
        advance(Duration::from_secs(1));
        pictures.push((format!("narrow-{theme_name}"), render(&window, NARROW)));
        main.close();
        advance(Duration::from_millis(50));
        // The layout on a scaled screen.
        for name in ["open", "last"] {
            for (scale, (w, h)) in SCALED {
                let (main, window) =
                    open_scene(&windows, &advance, name, Scene::Day, theme, scale, (w, h));
                let size = (
                    (w as f32 * scale).round() as u32,
                    (h as f32 * scale).round() as u32,
                );
                render(&window, size);
                advance(Duration::from_secs(1));
                pictures.push((
                    format!("{name}-{theme_name}-{}", (scale * 100.0).round() as u32),
                    render(&window, size),
                ));
                main.close();
                advance(Duration::from_millis(50));
            }
        }
    }
    let unreadable = check_contrast(&windows, &advance);
    (pictures, unreadable)
}

/// WCAG 2's relative luminance of an sRGB color.
fn luminance(rgb: &[u8]) -> f64 {
    let linear = |c: u8| {
        let s = f64::from(c) / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(rgb[0]) + 0.7152 * linear(rgb[1]) + 0.0722 * linear(rgb[2])
}

/// The contrast of the words drawn in `element`'s box: the color most of the
/// box has (what is behind them) against the color furthest from it (the
/// middle of a letter's stem). Read from the drawn pixels, so nothing a
/// widget draws with escapes it.
fn contrast_in(picture: &Picture, element: &ElementHandle) -> f64 {
    let (at, size) = (element.absolute_position(), element.size());
    // Inside the border and its round corners, on a box that has one.
    let inset = if size.height > 24.0 { 4.0 } else { 0.0 };
    let mut counts = std::collections::HashMap::<[u8; 3], usize>::new();
    for y in (at.y + inset) as u32..(at.y + size.height - inset) as u32 {
        for x in (at.x + inset) as u32..(at.x + size.width - inset) as u32 {
            let i = ((y * picture.width + x) * 3) as usize;
            let rgb = [picture.rgb[i], picture.rgb[i + 1], picture.rgb[i + 2]];
            *counts.entry(rgb).or_default() += 1;
        }
    }
    let behind = counts.iter().max_by_key(|(_, n)| **n).expect("pixels").0;
    let behind = luminance(behind);
    counts
        .keys()
        .map(|rgb| {
            let ink = luminance(rgb);
            (ink.max(behind) + 0.05) / (ink.min(behind) + 0.05)
        })
        .fold(1.0, f64::max)
}

/// The words the page draws itself (the status, a gap, a pasted entry's box,
/// the question, a found line, the dialog's sentences) can be read in every
/// theme, light custom themes included: WCAG AA's 4.5 to 1, or about as well
/// as the theme's own muted words where a mid gray allows no more.
fn check_contrast(
    windows: &Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>,
    advance: &dyn Fn(Duration),
) -> Vec<String> {
    let custom = |background, surface, accent, text, muted| {
        let color = |c: u32| slint::Color::from_argb_encoded(0xff00_0000 | c);
        Some(CustomColors {
            background: color(background),
            surface: color(surface),
            accent: color(accent),
            text: color(text),
            text_muted: color(muted),
        })
    };
    let mut failures = Vec::new();
    for (name, theme, colors) in [
        ("Midnight", ThemeName::Midnight, None),
        ("Ocean", ThemeName::Ocean, None),
        ("Slate", ThemeName::Slate, None),
        ("Emerald", ThemeName::Emerald, None),
        ("Violet", ThemeName::Violet, None),
        ("Pewter", ThemeName::Daylight, None),
        (
            "a white custom theme",
            ThemeName::Custom,
            custom(0xf0f0f0, 0xffffff, 0x2563eb, 0x111111, 0x555555),
        ),
        (
            "a cream custom theme",
            ThemeName::Custom,
            custom(0xf5ecd9, 0xfffaf0, 0xb45309, 0x3b2f1e, 0x6b5a41),
        ),
        (
            "a dark custom theme",
            ThemeName::Custom,
            custom(0x1a1410, 0x2a2018, 0xf59e0b, 0xfef3c7, 0xd6b98c),
        ),
    ] {
        // Muted colors blended into a custom theme's surface come out a
        // little under its own muted words.
        let own = colors.as_ref().map_or(f64::INFINITY, |c| {
            let light = |c: slint::Color| luminance(&[c.red(), c.green(), c.blue()]);
            let (a, b) = (light(c.text_muted), light(c.background));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        });
        for (scene, day, texts) in [
            (
                "open",
                Scene::Day,
                &[
                    "Listening since",
                    "2 phrases",
                    "Dictation, 2:11",
                    "Not listening: Scribe",
                ][..],
            ),
            (
                "guest",
                Scene::Day,
                &[
                    "Needs your answer",
                    "Is everyone all right",
                    "\"This computer",
                ][..],
            ),
            ("search", Scene::Day, &["Dec 28, 2:"][..]),
            (
                "off",
                Scene::Off,
                &["Listening is off", "Nothing here yet."][..],
            ),
            (
                "last-heard",
                Scene::Day,
                &["2:56 to 3:06 PM", "I'll tell you"][..],
            ),
        ] {
            let (main, window) = open_scene(windows, advance, scene, day, theme, 1.0, WINDOW);
            let ui = main.window().unwrap();
            if let Some(colors) = colors.clone() {
                ui.global::<Theme>().set_custom(colors);
            }
            render(&window, WINDOW);
            advance(Duration::from_secs(1));
            let picture = render(&window, WINDOW);
            for words in texts {
                let element = ui
                    .root_element()
                    .query_descendants()
                    .find_all()
                    .into_iter()
                    .find(|e| {
                        e.accessible_role() != Some(AccessibleRole::Groupbox)
                            && e.accessible_label().is_some_and(|l| l.starts_with(words))
                    })
                    .unwrap_or_else(|| panic!("{words:?} in {name}"));
                let contrast = contrast_in(&picture, &element);
                println!("{name}: {words:?} {contrast:.1}");
                if contrast < (own * 0.9).min(4.5) {
                    failures.push(format!("{name}: {words:?} is at {contrast:.1} to 1"));
                }
            }
            main.close();
            advance(Duration::from_millis(50));
        }
    }
    failures
}

/// The main window open on the Timeline with `scene`, at `size` (logical px)
/// and `scale`, in Inter, and brought to what the picture `name` shows.
fn open_scene(
    windows: &Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>,
    advance: &dyn Fn(Duration),
    name: &str,
    scene: Scene,
    theme: ThemeName,
    scale: f32,
    size: (u32, u32),
) -> (MainWindow, Rc<MinimalSoftwareWindow>) {
    let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
    main.set_timeline_zone(Zone::Fixed(hours_west(8)));
    let engine = Arc::new(FixtureTimeline::showing(scene));
    let state = match name {
        "paused" => Some("paused"),
        "away" => Some("locked"),
        "problem" => Some("no-microphone"),
        "behind" => Some("behind"),
        "turned-off" => Some("off"),
        "cannot-start" | "last-cannot-start" => Some("no-detector"),
        "call" => Some("call"),
        "guest" => Some("guest"),
        "still-here" => Some("still-here"),
        "recorded-silent" => Some("recording-silent"),
        "recorded-still-on" => Some("recording-still-on"),
        "recorded-my-side" => Some("recording-my-side"),
        "recorded-second" => Some("recording-second"),
        "asks-to-record" | "asks-failed" => Some("call-records"),
        "asks-alone" => Some("call-alone"),
        "asks-browser-small" => Some("call-browser"),
        _ => None,
    };
    if let Some(state) = state {
        engine.set_now(now_named(state).expect("a state"));
    }
    engine.set_asks_when_away(name == "pause-menu");
    main.use_timeline(engine.clone(), Arc::new(FixturePlayer::new(None, true)));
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
    window.dispatch_event(WindowEvent::ScaleFactorChanged {
        scale_factor: scale,
    });
    window.set_size(PhysicalSize::new(
        (size.0 as f32 * scale).round() as u32,
        (size.1 as f32 * scale).round() as u32,
    ));
    main.navigate(Page::Timeline);
    let page = main.timeline().expect("the page opened");
    let settle = || {
        page.wait_idle();
        // Both come through the event loop, which this platform has none of.
        show::show_page(&ui, &page);
        main.show_timeline_notices();
        advance(Duration::from_secs(1));
    };
    settle();
    // A menu opens under its button, which has its place by a first drawing.
    render(
        &window,
        (
            (size.0 as f32 * scale).round() as u32,
            (size.1 as f32 * scale).round() as u32,
        ),
    );
    bring_to(name, &engine, &page, &ui, &settle);
    // After the window took its size (which sets the scale itself): the
    // borders as whole device pixels, as the shell draws them.
    if scale != 1.0 {
        t.set_device_scale(scale);
        advance(Duration::from_secs(1));
    }
    (main, window)
}

/// A button used as a screen reader would.
fn press(ui: &ScribeWindow, label: &str) {
    ElementHandle::find_by_accessible_label(ui, label)
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .unwrap_or_else(|| panic!("the {label} button"))
        .invoke_accessible_default_action();
}

/// What was done on the page before the picture `name`.
fn bring_to(
    name: &str,
    engine: &FixtureTimeline,
    page: &TimelineController,
    ui: &ScribeWindow,
    settle: &dyn Fn(),
) {
    match name {
        "open" | "compact" | "narrow" => {
            page.toggle_open("c4");
            page.tick("p4000");
            page.tick("p4001");
        }
        // Not its first phrase, where there is nothing to split.
        "ticked-menu" => {
            page.toggle_open("c4");
            page.tick("p4001");
            page.tick("p4002");
        }
        "still-here" => {
            engine.nobody_confirmed();
            page.refresh();
            page.toggle_open("c4");
        }
        "long" => page.toggle_open("c2"),
        // The side that is missing for two minutes, and how it ended.
        "recorded-over" | "recorded-small" | "recorded-end" => {
            page.toggle_open("c6");
            page.toggle_open("m6");
            page.toggle_open("m6");
            settle();
            let row = match name {
                "recorded-end" => "e6",
                _ => "p6098",
            };
            ui.global::<TimelineData>().set_reveal(row.into());
        }
        "asks-failed" => {
            engine.fail_next("No.");
            page.answer(0);
        }
        "search" => page.search("the"),
        "search-none" => page.search("xylophone"),
        "refused" => {
            engine.fail_next("The database is locked.");
            page.pause();
        }
        "deleted" => {
            page.toggle_open("c4");
            page.tick("p4000");
            page.tick("p4001");
            page.delete_ticked();
        }
        "edit" => {
            page.edit("p4002");
            page.type_text("Hang on, someone is at the door.");
            page.save_edit();
            page.wait_idle();
            page.edit("p4002");
        }
        "last-nothing" => {
            engine.set_now(now_named("paused-until").expect("a state"));
            page.refresh();
            page.ask_last_minutes_now();
        }
        "last" | "last-heard" | "last-refused" | "last-compact" | "last-cannot-start" => {
            page.ask_last_minutes_now();
            page.show_what_was_heard(name == "last-heard");
        }
        _ => {}
    }
    settle();
    match name {
        "pause-menu" => press(ui, "More ways to pause"),
        "ticked-menu" => press(ui, "More for the selected phrases"),
        "recorded-menu" => press(ui, "More for Call in Discord"),
        "recorded-deleted" => {
            press(ui, "More for Call in Discord");
            settle();
            press(ui, "Delete");
        }
        "row-menu" | "title" => press(ui, "More for \"The soup needs something sour\""),
        "last-refused" => {
            engine.fail_next("The database is locked.");
            page.delete_last_minutes();
        }
        _ => return,
    }
    settle();
    if name == "title" {
        press(ui, "Rename");
        settle();
    }
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/timeline-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("target/timeline-golden-diffs")
        })
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_TIMELINE_GOLDENS").is_ok_and(|u| u == "1") {
        actual.write(&path);
        return None;
    }
    let golden = match Picture::read(&path) {
        Ok(golden) => golden,
        Err(e) => {
            // A new picture, to be looked at and kept.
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
    let (pictures, mut failures) = draw_all();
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
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_TIMELINE_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
