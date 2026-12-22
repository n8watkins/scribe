//! The golden pictures of the Your data page (Stage 4): the whole main
//! window on Your data in each state the proofs picture beside today's
//! (`scripts/your_data.ps1 -Look`, `gallery/web/your_data-compare.mjs`), in
//! Midnight and Daylight, drawn headless by Slint's software renderer in the
//! bundled Inter, on the fixture engine, against
//! `native/tests/your_data-goldens/<scene>-<theme>.png`. The same pattern and
//! tolerance as History's: a pixel differs when a channel moves by more than
//! 8 of 255, and a picture fails when more than 0.1% of its pixels do.
//!
//! Scenes: `default` (today's defaults, 1120 x 760), `history-off` (Keep
//! history off: the notes under two settings), `error` (a folder that
//! could not be opened: the card's error line), `exported` (the export's
//! result line), `restore` (the restore dialog, nothing already here),
//! `restore-replace` (the same with two transcripts already here: the
//! replace choice), `restore-older` (with dictations older than they are
//! kept: how many, and the choice to keep them; the native page's own, so
//! never beside today's), `clear` (All history's danger dialog), `compact`
//! (960 x 660) and `narrow` (860 x 660: one column, scrolled by the page).
//!
//! With `SCRIBE_YOUR_DATA_PICTURES=<folder>` it also writes each scene's
//! boxes there (`<scene>-geometry.json`, Midnight), in the shape today's
//! geometry has (`gallery/web/your_data-scenes.mjs`), and the default
//! page's boxes at 100, 125 and 150 percent (`default-geometry-<pct>.json`)
//! at the window sizes the Windows look compares, in the shell's own font
//! when `SCRIBE_YOUR_DATA_FONT=system`.
//!
//! Refresh with `SCRIBE_YOUR_DATA_GOLDENS=1 cargo test --test your_data_pictures`,
//! then look at the pictures before committing them. A failure writes the
//! picture and a difference image to `target/your_data-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_native::nav::Page;
use scribe_native::pages::your_data::{
    YourDataController,
    engine::Folder,
    fixtures::{DATA_DIR, FixtureYourData},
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
const SCENES: [(&str, (u32, u32)); 10] = [
    ("default", (1120, 760)),
    ("history-off", (1120, 760)),
    ("error", (1120, 760)),
    ("exported", (1120, 760)),
    ("restore", (1120, 760)),
    ("restore-replace", (1120, 760)),
    ("restore-older", (1120, 760)),
    ("clear", (1120, 760)),
    ("compact", (960, 660)),
    ("narrow", (860, 660)),
];

/// What today's fixture says when the data folder cannot be opened
/// (`gallery/web/your_data-scenes.mjs`, `OPEN_FAILED`).
fn open_failed() -> String {
    format!("Could not open folder {DATA_DIR}. Access is denied. (os error 5)")
}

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
            engine.fail_next(&open_failed());
            page.open(Folder::Data);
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
    let folder = std::env::var_os("SCRIBE_YOUR_DATA_PICTURES").map(PathBuf::from);

    let mut pictures = Vec::new();
    for (theme_name, theme) in [
        ("midnight", ThemeName::Midnight),
        ("daylight", ThemeName::Daylight),
    ] {
        for (scene, size) in SCENES {
            let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
            let engine = Arc::new(FixtureYourData::new(None));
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
                page.wait_idle();
                show::show(&ui, &page.model());
                advance(Duration::from_secs(1));
            };
            settle();
            stage(&ui, &page, &engine, scene);
            settle();
            render(&window, size);
            advance(Duration::from_secs(1));
            pictures.push((format!("{scene}-{theme_name}"), render(&window, size)));
            if theme_name == "midnight"
                && let Some(folder) = &folder
            {
                write_geometry(&ui, &folder.join(format!("{scene}-geometry.json")));
            }
            main.close();
            advance(Duration::from_millis(50));
        }
    }
    // The default page's boxes at 100, 125 and 150 percent, at the window
    // sizes the Windows look compares (`scripts/your_data.ps1 -Look`).
    if let Some(folder) = &folder {
        for (scale, w, h) in [
            (1.0f32, 1120u32, 760u32),
            (1.25, 1120, 760),
            (1.5, 960, 660),
        ] {
            let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
            main.use_your_data(Arc::new(FixtureYourData::new(None)));
            main.open_without_focus().unwrap();
            let window = windows.borrow_mut().pop().expect("the window's adapter");
            let ui = main.window().unwrap();
            let t = ui.global::<Theme>();
            // `SCRIBE_YOUR_DATA_FONT=system`: the shell's own font (Segoe UI
            // on Windows), for the boxes beside today's real app; otherwise
            // the bundled Inter, beside today's in headless Chromium.
            if std::env::var("SCRIBE_YOUR_DATA_FONT").map_or(true, |f| f != "system") {
                inter(&ui);
            }
            window.dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
            window.set_size(PhysicalSize::new(
                (w as f32 * scale).round() as u32,
                (h as f32 * scale).round() as u32,
            ));
            main.navigate(Page::YourData);
            let page = main.your_data().expect("the page opened");
            page.wait_idle();
            show::show(&ui, &page.model());
            advance(Duration::from_secs(1));
            // After the window took its size (which sets the scale itself).
            t.set_device_scale(scale);
            advance(Duration::from_secs(1));
            write_geometry(
                &ui,
                &folder.join(format!("default-geometry-{}.json", (scale * 100.0) as u32)),
            );
            main.close();
            advance(Duration::from_millis(50));
        }
    }
    pictures
}

/// Where the page's parts are (logical px), in the shape of today's
/// geometry (`your_data-scenes.mjs`, `geometry`).
fn write_geometry(ui: &ScribeWindow, path: &Path) {
    use serde_json::{Value, json};
    let b = |e: &ElementHandle| {
        let (p, s) = (e.absolute_position(), e.size());
        json!([p.x, p.y, s.width, s.height])
    };
    let sorted = |kind: &str| {
        let mut all: Vec<ElementHandle> =
            ElementHandle::find_by_element_type_name(ui, kind).collect();
        all.sort_by(|a, b| {
            let (pa, pb) = (a.absolute_position(), b.absolute_position());
            (pa.y, pa.x).partial_cmp(&(pb.y, pb.x)).unwrap()
        });
        all
    };
    let boxes = |kind: &str| Value::Array(sorted(kind).iter().map(b).collect());
    let first = |kind: &str| sorted(kind).first().map(b).unwrap_or(Value::Null);
    let labelled = |label: &str, role: Option<AccessibleRole>| {
        ElementHandle::find_by_accessible_label(ui, label)
            .find(|e| role.is_none_or(|r| e.accessible_role() == Some(r)))
            .map(|e| b(&e))
            .unwrap_or(Value::Null)
    };
    let data = ui.global::<YourDataData>();
    let device = sorted("DeviceCard");
    let inside_device = |e: &ElementHandle| {
        device.first().is_some_and(|d| {
            let (dp, ds, p) = (d.absolute_position(), d.size(), e.absolute_position());
            p.x >= dp.x && p.y >= dp.y && p.x <= dp.x + ds.width && p.y <= dp.y + ds.height
        })
    };
    let folder_buttons: Vec<Value> = sorted("IconButton")
        .iter()
        .filter(|e| inside_device(e))
        .map(b)
        .collect();
    let cards: Vec<Value> = ["HistoryCard", "DeviceCard", "ExportCard", "RestoreCard"]
        .iter()
        .map(|k| first(k))
        .collect();
    let mut export_rows = vec![first("ExportRow"), first("ChooseRow")];
    export_rows.retain(|v| !v.is_null());
    let line = data.get_notice() != "" || data.get_sync_error() != "";
    let restore = data.get_restore_open();
    let clear = labelled("Clear transcript history?", Some(AccessibleRole::Groupbox));
    let dialog = if restore {
        labelled("Restore Scribe backup?", Some(AccessibleRole::Groupbox))
    } else {
        clear.clone()
    };
    let dialog_parts = if dialog.is_null() {
        Value::Null
    } else {
        let confirm = if restore {
            labelled(
                if data.get_replace() {
                    "Restore and replace"
                } else {
                    "Restore"
                },
                Some(AccessibleRole::Button),
            )
        } else {
            labelled("Clear history", None)
        };
        json!({
            "preview": if restore { first("Counts") } else { Value::Null },
            "cells": if restore { boxes("Count") } else { json!([]) },
            "replace": if restore && data.get_restore_conflicts() > 0 { first("ReplaceOption") } else { Value::Null },
            "actions": [labelled("Cancel", Some(AccessibleRole::Button)), confirm],
        })
    };
    let found = json!({
        "cards": cards,
        "settingRows": boxes("SettingRow"),
        "switches": boxes("Toggle"),
        "selects": boxes("DropDown"),
        "folderRows": boxes("FolderRow"),
        "folderButtons": folder_buttons,
        "deleteRow": first("DeleteRow"),
        "lastTranscript": labelled(if data.get_clearing_last() { "Clearing..." } else { "Last transcript" }, Some(AccessibleRole::Button)),
        "allHistory": labelled("All history", Some(AccessibleRole::Button)),
        "dataError": if data.get_data_error() != "" { first("DataError") } else { Value::Null },
        "hints": boxes("Hint"),
        "exportRows": export_rows,
        "exportButton": labelled("Export…", Some(AccessibleRole::Button)),
        "chooseButton": labelled("Choose backup…", Some(AccessibleRole::Button)),
        "status": if line { first("StatusLine") } else { Value::Null },
        "dialog": dialog,
        "dialogParts": dialog_parts,
    });
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_string_pretty(&found).unwrap()).unwrap();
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
        if let Some(folder) = std::env::var_os("SCRIBE_YOUR_DATA_PICTURES") {
            picture.write(&Path::new(&folder).join(format!("{name}.png")));
        }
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
