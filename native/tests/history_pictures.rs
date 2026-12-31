//! The golden pictures of the History page (Stage 4): the whole main
//! window on History in each state worth a picture, in Midnight and Pewter,
//! drawn headless by Slint's software renderer in the bundled Inter, on the
//! fixture engine, with dates in UTC, against
//! `native/tests/history-goldens/<scene>-<theme>.png`.
//!
//! `filled-midnight-125` and `-150` are the layout on a scaled screen: the
//! `filled` scene at 125 percent (1120 x 760 logical px) and 150 percent
//! (960 x 660, the most a small laptop leaves); `long*` have the longest
//! numbers in little room. The box that fixes a word
//! (`fix*`) is pictured in both themes at 100, 125 and 150 percent.
//!
//! As the update screens' golden pictures: a pixel differs when a channel
//! moves by more than 8 of 255, and a picture fails when more than 0.1% of
//! its pixels do.
//!
//! Refresh with `SCRIBE_HISTORY_GOLDENS=1 cargo test --test history_pictures`,
//! then look at the pictures before committing them. A failure writes the
//! picture and a difference image to `target/history-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use chrono::FixedOffset;
use scribe_core::settings::{AppSettings, AudioRetention, DeleteFromTimelineToo};
use scribe_native::nav::Page;
use scribe_native::pages::history::{
    engine::Space,
    fixtures::{FixtureHistory, FixturePlayer},
    model::{Tab, Zone},
    show,
    space::SpaceRead,
};
use scribe_native::state::ShellState;
use scribe_native::ui::{HistoryData, Theme, ThemeName};
use scribe_native::update_fonts::UpdateFonts;
use scribe_native::window::MainWindow;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

const SIZE: (u32, u32) = (1120, 760);
const CHANNEL_TOLERANCE: u8 = 8;
const PIXEL_SHARE: f64 = 0.001;

/// The states pictured: the window opened on History, then what the scene
/// does to it.
pub const SCENES: [&str; 18] = [
    "empty",
    "filled",
    "search",
    "search-none",
    "open",
    "notes",
    "combine",
    // A question before a delete: an entry with a recording, several, and
    // the whole tab.
    "delete",
    "delete-several",
    "clear",
    // The same with all-day listening set up: the box about the Timeline's
    // copy for one and for several, the copy that goes by itself, an entry
    // without a recording, and the audio only.
    "delete-timeline",
    "delete-timeline-several",
    "delete-timeline-always",
    "delete-timeline-plain",
    "delete-timeline-audio",
    // The question before a dictation is made a note, with all it can say.
    "kind",
    // The space button's menu, and one with the space not read yet.
    "space",
    "space-loading",
];

/// The states with the most to fit in, with the longest numbers: on a small
/// screen at 150 percent (960 x 660) every entry ticked, the menu, the
/// longest question and the Notes tab; and in the smallest window (820 x
/// 540), where Delete and Combine have a line of their own.
pub const LONG_SCENES: [(&str, f32, u32, u32); 5] = [
    ("long", 1.5, 960, 660),
    ("long-space", 1.5, 960, 660),
    ("long-clear", 1.5, 960, 660),
    ("long-notes", 1.5, 960, 660),
    ("long-smallest", 1.0, 820, 540),
];

/// The box that fixes a word: what should this say, the question after it
/// without and with a warning, a word that one rule and one that two can have
/// written, and the rule turned off.
pub const FIX_SCENES: [&str; 6] = [
    "fix",
    "fix-question",
    "fix-warning",
    "fix-rule",
    "fix-rules",
    "fix-off",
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

/// Draws every scene in both themes.
fn draw_all() -> Vec<(String, Picture)> {
    let windows: Windows = Rc::new(RefCell::new(Vec::new()));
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
        for scene in SCENES {
            let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
            let count = if scene == "empty" { 0 } else { 12 };
            let engine = Arc::new(FixtureHistory::new(count, None));
            if scene == "kind" {
                // The entries are older than this on any day the test runs.
                let settings = AppSettings {
                    notes_retention_days: Some(7),
                    notes_audio_retention_days: AudioRetention::Days(7),
                    github_repo: "alice/dictations".into(),
                    github_sync_enabled: false,
                    github_sync_all_transcripts: true,
                    ..AppSettings::default()
                };
                engine.set_settings((&settings).into());
            }
            if scene.starts_with("delete-timeline") {
                let rule = match scene {
                    "delete-timeline-always" => DeleteFromTimelineToo::Always,
                    _ => DeleteFromTimelineToo::Ask,
                };
                let copies = [("fx00001", true), ("fx00002", true), ("fx00003", false)];
                engine.listen(rule, &copies);
            }
            main.use_history(engine, Arc::new(FixturePlayer::new(None, true)));
            main.set_history_zone(Zone::Fixed(FixedOffset::east_opt(0).unwrap()));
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
            window.set_size(PhysicalSize::new(SIZE.0, SIZE.1));
            main.navigate(Page::History);
            let page = main.history().expect("the page opened");
            let settle = || {
                page.wait_idle();
                show::show(&ui, &page.model().view());
                advance(Duration::from_secs(1));
            };
            settle();
            let data = ui.global::<HistoryData>();
            match scene {
                "search" => {
                    data.set_query("two".into());
                    page.set_query("two");
                }
                "search-none" => {
                    data.set_query("nothing like this".into());
                    page.set_query("nothing like this");
                }
                // The entry with line breaks, alone, open.
                "open" => {
                    data.set_query("Recipe".into());
                    page.set_query("Recipe");
                    // The search, after its debounce, before the row opens.
                    page.wait_idle();
                    page.toggle_expanded("fx00007");
                }
                // The Notes tab: a note with a recording has every button.
                "notes" => page.set_tab(Tab::Notes),
                "combine" => {
                    page.toggle_select("fx00001");
                    page.toggle_select("fx00002");
                    page.combine();
                }
                "delete" => data.invoke_delete("fx00001".into()),
                "delete-several" => {
                    for id in ["fx00001", "fx00003", "fx00004"] {
                        page.toggle_select(id);
                    }
                    data.invoke_delete_selected();
                    page.choose_removal(true);
                }
                // Asked once the Timeline has answered.
                "delete-timeline" | "delete-timeline-always" => {
                    data.invoke_delete("fx00001".into());
                    page.wait_idle();
                    page.choose_removal(true);
                }
                "delete-timeline-several" => {
                    for id in ["fx00001", "fx00003", "fx00004"] {
                        page.toggle_select(id);
                    }
                    data.invoke_delete_selected();
                    page.wait_idle();
                    page.choose_removal(true);
                    page.tick_timeline(true);
                }
                "delete-timeline-plain" => data.invoke_delete("fx00002".into()),
                "delete-timeline-audio" => data.invoke_delete("fx00001".into()),
                "clear" => data.invoke_clear_all(),
                "kind" => data.invoke_change_kind("fx00001".into()),
                "space" | "space-loading" => data.set_space_open(true),
                _ => {}
            }
            settle();
            if scene == "space-loading" {
                let mut model = page.model();
                model.space = SpaceRead::NotYet;
                show::show(&ui, &model.view());
                advance(Duration::from_secs(1));
            }
            assert_eq!(page.model().tab == Tab::Notes, scene == "notes");
            render(&window, SIZE);
            advance(Duration::from_secs(1));
            pictures.push((format!("{scene}-{theme_name}"), render(&window, SIZE)));
            main.close();
            advance(Duration::from_millis(50));
        }
    }
    // The layout on a scaled screen.
    for (scale, w, h) in [(1.25f32, 1120u32, 760u32), (1.5, 960, 660)] {
        let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
        main.use_history(
            Arc::new(FixtureHistory::new(12, None)),
            Arc::new(FixturePlayer::new(None, true)),
        );
        main.set_history_zone(Zone::Fixed(FixedOffset::east_opt(0).unwrap()));
        main.open_without_focus().unwrap();
        let window = windows.borrow_mut().pop().expect("the window's adapter");
        let ui = main.window().unwrap();
        let t = ui.global::<Theme>();
        t.set_name(ThemeName::Midnight);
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
        let size = (
            (w as f32 * scale).round() as u32,
            (h as f32 * scale).round() as u32,
        );
        window.set_size(PhysicalSize::new(size.0, size.1));
        main.navigate(Page::History);
        let page = main.history().expect("the page opened");
        page.wait_idle();
        show::show(&ui, &page.model().view());
        advance(Duration::from_secs(1));
        // After the window took its size (which sets the scale itself): the
        // borders as whole device pixels, as the shell draws them.
        t.set_device_scale(scale);
        advance(Duration::from_secs(1));
        render(&window, size);
        advance(Duration::from_secs(1));
        pictures.push((
            format!("filled-midnight-{}", (scale * 100.0).round() as u32),
            render(&window, size),
        ));
        main.close();
        advance(Duration::from_millis(50));
    }
    // The longest numbers, in little room.
    for (scene, scale, w, h) in LONG_SCENES {
        let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
        let engine = Arc::new(FixtureHistory::new(12_000, None));
        const GB: u64 = 1024 * 1024 * 1024;
        engine.set_space(Some(Space {
            dictation_audio: 8_888 * GB,
            note_audio: 8_888 * GB,
            loose_audio: GB,
            text: 888 * GB,
        }));
        let settings = AppSettings {
            history_retention_days: Some(365),
            notes_retention_days: Some(365),
            history_audio_retention_days: AudioRetention::Days(365),
            notes_audio_retention_days: AudioRetention::Days(365),
            ..AppSettings::default()
        };
        engine.set_settings((&settings).into());
        main.use_history(engine, Arc::new(FixturePlayer::new(None, true)));
        main.set_history_zone(Zone::Fixed(FixedOffset::east_opt(0).unwrap()));
        main.open_without_focus().unwrap();
        let window = windows.borrow_mut().pop().expect("the window's adapter");
        let ui = main.window().unwrap();
        let t = ui.global::<Theme>();
        t.set_name(ThemeName::Midnight);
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
        let size = (
            (w as f32 * scale).round() as u32,
            (h as f32 * scale).round() as u32,
        );
        window.set_size(PhysicalSize::new(size.0, size.1));
        main.navigate(Page::History);
        let page = main.history().expect("the page opened");
        let settle = || {
            page.wait_idle();
            show::show(&ui, &page.model().view());
            advance(Duration::from_secs(1));
        };
        settle();
        if scale != 1.0 {
            t.set_device_scale(scale);
        }
        let data = ui.global::<HistoryData>();
        match scene {
            "long-space" => data.set_space_open(true),
            "long-clear" => data.invoke_clear_all(),
            "long-notes" => page.set_tab(Tab::Notes),
            _ => {}
        }
        settle();
        if scene != "long-clear" && scene != "long-space" {
            page.toggle_select_all();
        }
        settle();
        render(&window, size);
        advance(Duration::from_secs(1));
        pictures.push((format!("{scene}-midnight"), render(&window, size)));
        main.close();
        advance(Duration::from_millis(50));
    }
    // The box that fixes a word, in both themes at the three scales.
    for (theme_name, theme) in [
        ("midnight", ThemeName::Midnight),
        ("daylight", ThemeName::Daylight),
    ] {
        for (scale, w, h) in [
            (1.0f32, SIZE.0, SIZE.1),
            (1.25, 1120u32, 760u32),
            (1.5, 960, 660),
        ] {
            for scene in FIX_SCENES {
                let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
                let engine = Arc::new(FixtureHistory::new(0, None));
                engine.set_words_scene();
                main.use_history(engine, Arc::new(FixturePlayer::new(None, true)));
                main.set_history_zone(Zone::Fixed(FixedOffset::east_opt(0).unwrap()));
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
                let size = (
                    (w as f32 * scale).round() as u32,
                    (h as f32 * scale).round() as u32,
                );
                window.set_size(PhysicalSize::new(size.0, size.1));
                main.navigate(Page::History);
                let page = main.history().expect("the page opened");
                // The words say where they are once they are drawn, and the
                // box opens there: some rounds of drawing.
                let settle = || {
                    page.wait_idle();
                    show::show(&ui, &page.model().view());
                    for _ in 0..4 {
                        advance(Duration::from_millis(400));
                        render(&window, size);
                    }
                };
                settle();
                if scale != 1.0 {
                    t.set_device_scale(scale);
                }
                settle();
                let choose = |id: &str, from: usize, to: usize| {
                    let text = page.model().transcript(id).unwrap().text.clone();
                    page.choose_words(id, &text, from, to);
                    settle();
                };
                match scene {
                    "fix" => choose("fx00002", 5, 6),
                    "fix-question" => {
                        choose("fx00001", 5, 5);
                        page.fix("Zoey");
                    }
                    "fix-warning" => {
                        choose("fx00002", 8, 8);
                        page.fix("Monday the 14th");
                    }
                    "fix-rule" => choose("fx00002", 2, 2),
                    "fix-rules" => choose("fx00001", 2, 2),
                    "fix-off" => {
                        choose("fx00002", 2, 2);
                        page.put_back(0);
                    }
                    _ => unreachable!(),
                }
                settle();
                assert!(
                    ui.global::<HistoryData>().get_fix_placed(),
                    "{scene}: the box knows where its words are"
                );
                // The text cursor blinks: the pictures have it off or on by
                // the clock, which is the same in every run.
                let scaled = if scale == 1.0 {
                    String::new()
                } else {
                    format!("-{}", (scale * 100.0).round() as u32)
                };
                pictures.push((
                    format!("{scene}-{theme_name}{scaled}"),
                    render(&window, size),
                ));
                main.close();
                advance(Duration::from_millis(50));
            }
        }
    }
    pictures
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/history-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("target/history-golden-diffs")
        })
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_HISTORY_GOLDENS").is_ok_and(|u| u == "1") {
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
    // No golden picture is left over from a scene that is gone.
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
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_HISTORY_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
