//! The golden pictures of the About page (Stage 4): the whole main window on
//! About in each state worth a picture, in Midnight and Pewter, drawn
//! headless by Slint's software renderer in the bundled Inter, on the
//! fixture engine with its invented changelog (`fixtures::CHANGELOG`, which
//! no release changes), against `native/tests/about-goldens/<scene>-<theme>.png`.
//! The same pattern and tolerance as History's (`tests/history_pictures.rs`):
//! a pixel differs when a channel moves by more than 8 of 255, and a picture
//! fails when more than 0.1% of its pixels do.
//!
//! Scenes: the four tabs (`details`, `releases`, `features`, `setup`) at
//! 1120 x 760, `copied` and `error` (Copy diagnostics' two answers), and
//! `compact-releases` and `compact-details` (960 x 660, the Compact
//! window's tighter cards).
//!
//! With `SCRIBE_ABOUT_PICTURES=<folder>` it also writes each picture there
//! and the page's boxes for the comparison with today's (`scripts/about.ps1
//! -Look`, `gallery/web/about-boxes.mjs`): `<tab>-geometry-<percent>.json`
//! for each tab at 100, 125 and 150 percent, at the window sizes the look
//! uses, on the frozen changelog (`fixtures::FROZEN_CHANGELOG`, which
//! today's app is built with for the comparison) and the version today's
//! capture shows;
//! laid out in the shell's own font with `SCRIBE_ABOUT_FONT=system`
//! (Segoe UI on Windows), else in the bundled Inter. Release notes' first
//! three releases are measured whole (`release_boxes`), also past the
//! list's bottom, where the list builds no rows until it is scrolled.
//!
//! Refresh with `SCRIBE_ABOUT_GOLDENS=1 cargo test --test about_pictures`,
//! then look at the pictures before committing them. A failure writes the
//! picture and a difference image to `target/about-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use scribe_native::nav::Page;
use scribe_native::pages::about::{fixtures::FixtureAbout, model::Tab, show};
use scribe_native::state::ShellState;
use scribe_native::ui::{Theme, ThemeName};
use scribe_native::update_fonts::UpdateFonts;
use scribe_native::window::MainWindow;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

const CHANNEL_TOLERANCE: u8 = 8;
const PIXEL_SHARE: f64 = 0.001;

/// The scenes, the tab each shows and the window size it is drawn at.
const SCENES: [(&str, Tab, (u32, u32)); 8] = [
    ("details", Tab::Details, (1120, 760)),
    ("releases", Tab::Releases, (1120, 760)),
    ("features", Tab::Features, (1120, 760)),
    ("setup", Tab::Setup, (1120, 760)),
    ("copied", Tab::Details, (1120, 760)),
    ("error", Tab::Details, (1120, 760)),
    ("compact-details", Tab::Details, (960, 660)),
    ("compact-releases", Tab::Releases, (960, 660)),
];

/// The tabs whose boxes are compared with today's, by the scene names of
/// `gallery/web/about-scenes.mjs`.
const LOOK: [(&str, Tab); 4] = [
    ("details", Tab::Details),
    ("releases", Tab::Releases),
    ("features", Tab::Features),
    ("setup", Tab::Setup),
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

type Windows = Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>;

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

fn inter(t: &Theme) {
    t.set_font_family("Inter".into());
    t.set_ascent(1984.0 / 2048.0);
    t.set_descent(494.0 / 2048.0);
    t.set_static_weights(false);
    t.set_mono_family("DejaVu Sans Mono".into());
    t.set_mono_ascent(1901.0 / 2048.0);
    t.set_mono_descent(483.0 / 2048.0);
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
    let folder = std::env::var_os("SCRIBE_ABOUT_PICTURES").map(PathBuf::from);

    let mut pictures = Vec::new();
    for (theme_name, theme) in [
        ("midnight", ThemeName::Midnight),
        ("daylight", ThemeName::Daylight),
    ] {
        for (scene, tab, size) in SCENES {
            let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
            let engine = Arc::new(FixtureAbout::invented());
            main.use_about(engine.clone());
            main.open_without_focus().unwrap();
            let window = windows.borrow_mut().pop().expect("the window's adapter");
            let ui = main.window().unwrap();
            let t = ui.global::<Theme>();
            t.set_name(theme);
            inter(&t);
            window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.0 });
            window.set_size(PhysicalSize::new(size.0, size.1));
            main.navigate(Page::About);
            let page = main.about().expect("the page opened");
            page.set_tab(tab);
            let settle = || {
                page.wait_idle();
                show::show(&ui, &page.model());
                advance(Duration::from_secs(1));
            };
            settle();
            match scene {
                "copied" => page.copy_diagnostics(),
                "error" => {
                    engine.fail_next("Could not write the clipboard.");
                    page.copy_diagnostics();
                }
                _ => {}
            }
            settle();
            render(&window, size);
            advance(Duration::from_secs(1));
            let picture = render(&window, size);
            if theme_name == "midnight"
                && let Some(folder) = &folder
            {
                picture.write(&folder.join(format!("{scene}-{theme_name}.png")));
            }
            pictures.push((format!("{scene}-{theme_name}"), picture));
            main.close();
            advance(Duration::from_millis(50));
        }
    }

    // Each tab's boxes at 100, 125 and 150 percent, at the window sizes the
    // Windows look compares, on what today's capture shows.
    if let Some(folder) = &folder {
        for (scene, tab) in LOOK {
            for (scale, w, h) in [
                (1.0f32, 1120u32, 760u32),
                (1.25, 1120, 760),
                (1.5, 960, 660),
            ] {
                let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
                main.use_about(Arc::new(FixtureAbout::new(None)));
                main.open_without_focus().unwrap();
                let window = windows.borrow_mut().pop().expect("the window's adapter");
                let ui = main.window().unwrap();
                let t = ui.global::<Theme>();
                if std::env::var("SCRIBE_ABOUT_FONT").map_or(true, |f| f != "system") {
                    inter(&t);
                }
                window.dispatch_event(WindowEvent::ScaleFactorChanged {
                    scale_factor: scale,
                });
                window.set_size(PhysicalSize::new(
                    (w as f32 * scale).round() as u32,
                    (h as f32 * scale).round() as u32,
                ));
                main.navigate(Page::About);
                let page = main.about().expect("the page opened");
                page.set_tab(tab);
                page.wait_idle();
                show::show(&ui, &page.model());
                advance(Duration::from_secs(1));
                // After the window took its size (which sets the scale).
                t.set_device_scale(scale);
                advance(Duration::from_secs(1));
                let mut found = geometry(&ui);
                if tab == Tab::Releases {
                    let physical = (
                        (w as f32 * scale).round() as u32,
                        (h as f32 * scale).round() as u32,
                    );
                    let settle = || {
                        advance(Duration::from_secs(1));
                        render(&window, physical);
                    };
                    settle();
                    for (i, b) in release_boxes(&ui, settle, RELEASES_COMPARED)
                        .into_iter()
                        .enumerate()
                    {
                        found.insert(format!("Release {i}"), serde_json::json!(b));
                    }
                }
                let path = folder.join(format!("{scene}-geometry-{}.json", (scale * 100.0) as u32));
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, serde_json::to_string_pretty(&found).unwrap()).unwrap();
                main.close();
                advance(Duration::from_millis(50));
            }
        }
    }
    pictures
}

/// How many releases' boxes are compared with today's (its first three,
/// `gallery/web/about-scenes.mjs`).
const RELEASES_COMPARED: usize = 3;

/// The first `count` releases' boxes in the list (logical px, the list at
/// its top), each from its heading's row down to the next release's: a
/// release is its heading and its lines, each a row of the list, and the
/// list builds only the rows in view. A release that runs past the list's
/// bottom has no rows there, so the list is scrolled down 40 px at a time,
/// each step placed by a heading or a line in view before and after it
/// (its accessible name, one of a kind in both), until the heading after
/// the last release compared is found. The boxes are the rows as laid out,
/// at the list's width, not worked out from anything else; the list is
/// left scrolled.
fn release_boxes(
    ui: &scribe_native::ui::ScribeWindow,
    settle: impl Fn(),
    count: usize,
) -> Vec<[f32; 4]> {
    use i_slint_backend_testing::ElementHandle;
    use std::collections::HashMap;
    let list = ElementHandle::find_by_element_type_name(ui, "ReleaseList")
        .next()
        .expect("the release list");
    let (top, bottom) = (
        list.absolute_position().y,
        list.absolute_position().y + list.size().height,
    );
    let in_view = |e: &ElementHandle| {
        let y = e.absolute_position().y;
        y + e.size().height > top && y < bottom
    };
    // The names in view that only one heading or line has.
    let anchors = || {
        let mut seen: HashMap<String, (f32, usize)> = HashMap::new();
        for (kind, prefix) in [("ReleaseHead", "head"), ("NoteFlow", "line")] {
            for e in ElementHandle::find_by_element_type_name(ui, kind).filter(in_view) {
                if let Some(label) = e.accessible_label() {
                    let entry = seen
                        .entry(format!("{prefix} {label}"))
                        .or_insert((e.absolute_position().y, 0));
                    entry.1 += 1;
                }
            }
        }
        seen.into_iter()
            .filter(|(_, (_, n))| *n == 1)
            .map(|(k, (y, _))| (k, y))
            .collect::<HashMap<_, _>>()
    };
    // Each heading's row, in the list's coordinates at its top, newest first.
    let mut heads: Vec<(String, [f32; 4])> = Vec::new();
    let mut scrolled = 0f32;
    let mut before = anchors();
    for _ in 0..1000 {
        let rows: Vec<ElementHandle> =
            ElementHandle::find_by_element_type_name(ui, "ReleaseRow").collect();
        for head in ElementHandle::find_by_element_type_name(ui, "ReleaseHead") {
            let label = head.accessible_label().unwrap_or_default().to_string();
            if heads.iter().any(|(l, _)| *l == label) {
                continue;
            }
            let y = head.absolute_position().y;
            let row = rows
                .iter()
                .find(|r| {
                    let ry = r.absolute_position().y;
                    ry <= y && y < ry + r.size().height
                })
                .expect("a heading is in its row");
            let (p, s) = (row.absolute_position(), row.size());
            heads.push((label, [p.x, p.y + scrolled, s.width, s.height]));
        }
        heads.sort_by(|a, b| a.1[1].total_cmp(&b.1[1]));
        if heads.len() > count {
            break;
        }
        list.scroll(0.0, -40.0);
        settle();
        let after = anchors();
        let shift = before
            .iter()
            .find_map(|(k, y)| after.get(k).map(|now| y - now))
            .expect("a heading or a line in view before and after a 40 px step");
        assert!(
            shift > 0.0,
            "the list stopped scrolling before release {count}"
        );
        scrolled += shift;
        before = after;
    }
    assert!(
        heads.len() > count,
        "the heading after release {count} was not reached"
    );
    heads
        .windows(2)
        .take(count)
        .map(|pair| {
            let [x, y, w, _] = pair[0].1;
            [x, y, w, pair[1].1[1] - y]
        })
        .collect()
}

/// Where the page's parts are (logical px), for the comparison with today's
/// geometry (`gallery/web/about-scenes.mjs`, `geometry`). The releases'
/// boxes are added by [`release_boxes`].
fn geometry(ui: &scribe_native::ui::ScribeWindow) -> serde_json::Map<String, serde_json::Value> {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    let mut found = serde_json::Map::new();
    let mut put = |key: String, e: &ElementHandle| {
        let (p, s) = (e.absolute_position(), e.size());
        found.insert(key, serde_json::json!([p.x, p.y, s.width, s.height]));
    };
    for kind in [
        "Tabs",
        "DetailsCard",
        "ReleasesCard",
        "FeaturesCard",
        "SetupCard",
        "Lead",
        "Block",
        "ReleaseList",
        "FeatureCard",
        "Step",
        "SlintAttribution",
    ] {
        for (i, e) in ElementHandle::find_by_element_type_name(ui, kind).enumerate() {
            put(format!("{kind} {i}"), &e);
        }
    }
    for e in ElementHandle::find_by_element_type_name(ui, "Button")
        .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
    {
        if let Some(label) = e.accessible_label() {
            put(format!("{label} (Button)"), &e);
        }
    }
    for name in ["App details", "Release notes", "What Scribe does", "Setup"] {
        for e in ElementHandle::find_by_accessible_label(ui, name)
            .filter(|e| e.accessible_role() == Some(AccessibleRole::Tab))
        {
            put(format!("{name} (Tab)"), &e);
        }
    }
    found
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/about-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target/about-golden-diffs"))
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_ABOUT_GOLDENS").is_ok_and(|u| u == "1") {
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
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_ABOUT_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
