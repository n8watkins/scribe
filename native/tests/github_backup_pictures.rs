//! The golden pictures of the GitHub backup page (Stage 4): the whole main
//! window on GitHub backup, in Midnight and Daylight, drawn headless by
//! Slint's software renderer in the bundled Inter, on the fixture engine
//! (invented account, code and repository; no token anywhere), against
//! `native/tests/github_backup-goldens/<scene>-<theme>.png`. The same
//! pattern and tolerance as General's (`tests/general_pictures.rs`): a pixel
//! differs when a channel moves by more than 8 of 255, and a picture fails
//! when more than 0.1% of its pixels do. Times are shown in UTC.
//!
//! Scenes at 1120 x 760: `connected` (the three cards), `disconnected`,
//! `unconfigured`, `signing-in` (the code to enter), `synced` (after "Sync
//! now"), `failed` (the last backup failed, and "Sync now" too) and
//! `nothing-selected`; then `compact` (960 x 660, the Compact window's
//! tighter cards) and `narrow` (860 x 660: one column, scrolled by the
//! page).
//!
//! Refresh with `SCRIBE_GITHUB_BACKUP_GOLDENS=1 cargo test --test
//! github_backup_pictures`, then look at the pictures before committing
//! them. A failure writes the picture and a difference image to
//! `target/github_backup-golden-diffs`.

use std::cell::{Cell as StdCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use chrono::FixedOffset;
use scribe_native::nav::Page;
use scribe_native::pages::github_backup::{
    fixtures::{self, Account, FixtureGitHubBackup},
    show,
};
use scribe_native::state::ShellState;
use scribe_native::ui::{FrameSlots, Theme, ThemeName};
use scribe_native::update_fonts::UpdateFonts;
use scribe_native::update_view::{UpdateModel, fixtures as update_fixtures, panel_state};
use scribe_native::window::MainWindow;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

const CHANNEL_TOLERANCE: u8 = 8;
const PIXEL_SHARE: f64 = 0.001;

/// The scenes and the window size each is drawn at.
const SCENES: [(&str, (u32, u32)); 9] = [
    ("connected", (1120, 760)),
    ("disconnected", (1120, 760)),
    ("unconfigured", (1120, 760)),
    ("signing-in", (1120, 760)),
    ("synced", (1120, 760)),
    ("failed", (1120, 760)),
    ("nothing-selected", (1120, 760)),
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

/// The frame's update state: nothing on offer, as on every page's picture.
fn updates() -> UpdateModel {
    let mut model = UpdateModel::new();
    model.set_utc_offset(FixedOffset::east_opt(0).unwrap());
    model.set_snapshot(update_fixtures::snapshot());
    model
}

/// The fixture as a scene starts: its account, settings and last attempt.
fn engine_for(scene: &str) -> Arc<FixtureGitHubBackup> {
    let engine = Arc::new(FixtureGitHubBackup::new(None));
    match scene {
        "disconnected" | "signing-in" => engine.set_account(Account::Disconnected),
        "unconfigured" => engine.set_account(Account::Unconfigured),
        "failed" => engine.set_activity(Some(fixtures::failed_backup())),
        "nothing-selected" => {
            let mut settings = engine.stored();
            settings.notes = false;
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
            let (main, window, page) =
                open_scene(&windows, &advance, scene, theme, 1.0, size, false);
            render(&window, size);
            advance(Duration::from_secs(1));
            pictures.push((format!("{scene}-{theme_name}"), render(&window, size)));
            // The sign-in's thread lets go.
            page.cancel_sign_in();
            page.wait_idle();
            main.close();
            advance(Duration::from_millis(50));
        }
    }
    // The boxes of every scene today's page is pictured in, at each scale of
    // the Windows look, at the window size the look uses there.
    if let Some(folder) = std::env::var_os("SCRIBE_GITHUB_BACKUP_PICTURES") {
        let system_font = std::env::var("SCRIBE_GITHUB_BACKUP_FONT").is_ok_and(|f| f == "system");
        for (scale, size) in LOOK_SCALES {
            for scene in LOOK_SCENES {
                let (main, _window, page) = open_scene(
                    &windows,
                    &advance,
                    scene,
                    ThemeName::Midnight,
                    scale,
                    size,
                    system_font,
                );
                write_geometry(
                    &main.window().unwrap(),
                    &Path::new(&folder).join(format!(
                        "{scene}-geometry-{}.json",
                        (scale * 100.0).round() as u32
                    )),
                );
                page.cancel_sign_in();
                page.wait_idle();
                main.close();
                advance(Duration::from_millis(50));
            }
        }
    }
    pictures
}

/// The scenes today's page is pictured in
/// (`gallery/web/github_backup-scenes.mjs`).
const LOOK_SCENES: [&str; 7] = [
    "connected",
    "disconnected",
    "unconfigured",
    "signing-in",
    "synced",
    "failed",
    "nothing-selected",
];

/// The scales of the Windows look and the window size at each, as
/// `native-proofs.yml` runs `scripts/github_backup.ps1 -Look` (and
/// `scripts/today-baseline.ps1` pictures today's page).
const LOOK_SCALES: [(f32, (u32, u32)); 3] =
    [(1.0, (1120, 760)), (1.25, (1120, 760)), (1.5, (960, 660))];

type Windows = Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>;

/// The window on GitHub backup in `scene` at `scale` and the logical `size`,
/// the page settled: in the bundled Inter, or in the shell's own font with
/// `system_font` (Segoe UI on Windows, beside today's real window).
fn open_scene(
    windows: &Windows,
    advance: &dyn Fn(Duration),
    scene: &str,
    theme: ThemeName,
    scale: f32,
    size: (u32, u32),
    system_font: bool,
) -> (
    MainWindow,
    Rc<MinimalSoftwareWindow>,
    scribe_native::pages::github_backup::GitHubBackupController,
) {
    let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
    let engine = engine_for(scene);
    main.use_github_backup(engine.clone());
    main.set_github_backup_zone(FixedOffset::east_opt(0).unwrap());
    main.open_without_focus().unwrap();
    let window = windows.borrow_mut().pop().expect("the window's adapter");
    let ui = main.window().unwrap();
    let t = ui.global::<Theme>();
    t.set_name(theme);
    if !system_font {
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
    window.set_size(PhysicalSize::new(
        (size.0 as f32 * scale).round() as u32,
        (size.1 as f32 * scale).round() as u32,
    ));
    main.navigate(Page::GitHubBackup);
    let page = main.github_backup().expect("the page opened");
    ui.global::<FrameSlots>()
        .set_panel_state(panel_state(&updates().panel()));
    let settle = || {
        page.wait_idle();
        show::show(&ui, &page.model());
        advance(Duration::from_secs(1));
    };
    settle();
    match scene {
        "signing-in" => page.connect(),
        "synced" => page.sync_now(),
        "failed" => {
            engine.fail_next("GitHub returned 403 for n8watkins/scribe-notes.");
            page.sync_now();
        }
        _ => {}
    }
    settle();
    // After the window took its size (which sets the scale itself): the
    // borders as whole device pixels, as the shell draws them.
    if scale != 1.0 {
        t.set_device_scale(scale);
        advance(Duration::from_secs(1));
    }
    (main, window, page)
}

/// Where the page's parts are (logical px from the window's corner), under
/// the names `gallery/web/github_backup-scenes.mjs` (`BOXES`) gives today's
/// side of each: the look compares them by name and counts them from that
/// table.
fn write_geometry(ui: &scribe_native::ui::ScribeWindow, path: &Path) {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    use scribe_native::ui::GitHubBackupData;

    let boxed = |e: &ElementHandle| {
        let (p, s) = (e.absolute_position(), e.size());
        [p.x, p.y, s.width, s.height]
    };
    // Every element of a type that has a size, top to bottom and left to
    // right.
    let all = |kind: &str| {
        let mut found: Vec<[f32; 4]> = ElementHandle::find_by_element_type_name(ui, kind)
            .map(|e| boxed(&e))
            .filter(|b| b[2] > 0.0 && b[3] > 0.0)
            .collect();
        found.sort_by(|a, b| a[1].total_cmp(&b[1]).then(a[0].total_cmp(&b[0])));
        found
    };
    let named = |label: &str, role: AccessibleRole| {
        ElementHandle::find_by_accessible_label(ui, label)
            .find(|e| e.accessible_role() == Some(role))
            .map(|e| boxed(&e))
    };
    let inside = |b: &[f32; 4], outer: &[f32; 4]| {
        b[0] >= outer[0] - 0.01
            && b[1] >= outer[1] - 0.01
            && b[0] + b[2] <= outer[0] + outer[2] + 0.01
            && b[1] + b[3] <= outer[1] + outer[3] + 0.01
    };
    let within = |kind: &str, outer: &[f32; 4]| -> Vec<[f32; 4]> {
        all(kind).into_iter().filter(|b| inside(b, outer)).collect()
    };
    let data = ui.global::<GitHubBackupData>();
    let connected = data.get_connected() && !data.get_unconfigured();
    let mut found = serde_json::Map::new();
    let mut put = |key: &str, b: Option<[f32; 4]>| {
        if let Some(b) = b {
            found.insert(key.into(), serde_json::json!(b));
        }
    };

    let connection = all("ConnectionCard").into_iter().next();
    put("connection", connection);
    let what = connected
        .then(|| all("WhatCard").into_iter().next())
        .flatten();
    put("what", what);
    let status = connected
        .then(|| all("StatusCard").into_iter().next())
        .flatten();
    put("status", status);
    let head = all("DestinationHead").into_iter().next();
    put("head", head);
    if let Some(head) = head {
        // The chip is the 34 px square before the name; the state is the
        // badge (and, connected, the dot before it) at the head's right.
        put(
            "chip",
            within("Rectangle", &head)
                .into_iter()
                .find(|b| (b[2] - 34.0).abs() < 0.01 && (b[3] - 34.0).abs() < 0.01),
        );
        put("state", within("Badge", &head).into_iter().next());
        if connected {
            put("dot", within("StatusDot", &head).into_iter().next());
        }
    }
    if let Some(connection) = connection {
        if !data.get_signing_in() && !data.get_connected() {
            put("hint", within("Hint", &connection).into_iter().next());
            if !data.get_unconfigured() {
                put("connect", named("Connect GitHub", AccessibleRole::Button));
            }
        }
        if data.get_signing_in() {
            let flow = all("DeviceFlow").into_iter().next();
            put("flow", flow);
            if let Some(flow) = flow {
                put("code", within("Badge", &flow).into_iter().next());
            }
            put("cancel", named("Cancel", AccessibleRole::Button));
        }
        if connected && !data.get_signing_in() {
            put(
                "account",
                within("SettingRow", &connection).into_iter().next(),
            );
            put("disconnect", named("Disconnect", AccessibleRole::Button));
        }
    }
    if let Some(what) = what {
        put(
            "repository",
            within("SettingBlock", &what).into_iter().next(),
        );
        // The field's own box (the kit's `TextField`), not the text inside.
        put("repo field", within("TextField", &what).into_iter().next());
        let rows = within("SettingRow", &what);
        put("notes row", rows.first().copied());
        put("transcripts row", rows.get(1).copied());
        put(
            "notes switch",
            named("Back up notes", AccessibleRole::Switch),
        );
        put(
            "transcripts switch",
            named("Back up all transcripts", AccessibleRole::Switch),
        );
        put(
            "sync",
            named("Sync now", AccessibleRole::Button)
                .or_else(|| named("Syncing\u{2026}", AccessibleRole::Button)),
        );
        if !data.get_backup_selected() {
            put("what hint", within("Hint", &what).last().copied());
        }
    }
    if connected {
        for (i, b) in all("HealthItem").into_iter().enumerate() {
            put(&format!("health {i}"), Some(b));
        }
        if data.get_activity_error() != "" {
            put("persisted error", all("PersistedError").into_iter().next());
        }
        if let Some(status) = status {
            put("status hint", within("Hint", &status).last().copied());
        }
    }
    let line = if data.get_notice() != "" {
        data.get_notice()
    } else {
        data.get_error()
    };
    if !line.is_empty() {
        // The result or error line under the cards (`StatusLine`), not the
        // "Backup status" card's own message, which can say the same words.
        put(
            "line 0",
            ElementHandle::find_by_element_type_name(ui, "StatusLine")
                .find(|e| e.accessible_label().as_deref() == Some(line.as_str()))
                .map(|e| boxed(&e)),
        );
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_string_pretty(&found).unwrap()).unwrap();
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/github_backup-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("target/github_backup-golden-diffs")
        })
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_GITHUB_BACKUP_GOLDENS").is_ok_and(|u| u == "1") {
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
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_GITHUB_BACKUP_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}
