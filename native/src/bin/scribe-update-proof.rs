//! The update screens in real windows (Stage 5, `docs/NATIVE-PHASE3.md`):
//! each state of the fixtures (`update_view::fixtures`), no engine and no
//! network, shown in a window of the real backend (winit, the software
//! renderer, Segoe UI), photographed with Slint's own snapshot, and closed.
//! For CI's hosted Windows runner (`native-proofs.yml`): it opens windows,
//! so never run it on a PC someone is using.
//!
//! ```text
//! scribe-update-proof --out <folder> [--scene <name>] [--theme <name>]
//! ```
//!
//! It writes `<folder>/<scene>.png`. The windows are created without the
//! focus (`window::select_backend`).
//!
//! `scribe-update-proof --states <file>` opens no window: it writes the
//! engine states the main window's proofs show (`fixtures::engine_state`)
//! as JSON, for today's frontend beside them.

#[cfg(not(windows))]
fn main() {
    eprintln!("scribe-update-proof draws in real windows on Windows only");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    if let Err(error) = run() {
        eprintln!("scribe-update-proof: {error}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
fn run() -> Result<(), String> {
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::time::Duration;

    use scribe_native::update_ui::{Theme, ThemeName, UpdateProofWindow};
    use scribe_native::update_view::fixtures::{self, Kind, Scene};
    use scribe_native::update_view::show;
    use scribe_native::window;
    use slint::ComponentHandle;

    let mut args = std::env::args().skip(1);
    let (mut out, mut only, mut theme) = (None, None, "midnight".to_string());
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out = args.next().map(PathBuf::from),
            "--scene" => only = args.next(),
            "--theme" => theme = args.next().ok_or("--theme needs a name")?,
            // The engine states the main window's proofs show, for today's
            // frontend (`frame-capture.mjs`); no window is opened.
            "--states" => {
                let file = args
                    .next()
                    .map(PathBuf::from)
                    .ok_or("--states needs a file")?;
                let json = serde_json::to_string_pretty(&fixtures::engine_states_json())
                    .map_err(|e| e.to_string())?;
                return std::fs::write(&file, json).map_err(|e| format!("{}: {e}", file.display()));
            }
            other => return Err(format!("unknown option {other}")),
        }
    }
    let out = out.ok_or("--out <folder> is required")?;
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let name = match theme.as_str() {
        "midnight" => ThemeName::Midnight,
        "ocean" => ThemeName::Ocean,
        "slate" => ThemeName::Slate,
        "emerald" => ThemeName::Emerald,
        "violet" => ThemeName::Violet,
        "daylight" => ThemeName::Daylight,
        other => return Err(format!("no theme {other}")),
    };

    window::select_backend().map_err(|e| e.to_string())?;
    let scenes: Vec<Scene> = fixtures::scenes()
        .into_iter()
        .filter(|s| only.as_deref().is_none_or(|o| o == s.name))
        .collect();
    if scenes.is_empty() {
        return Err("no such scene".into());
    }
    let queue = Rc::new(RefCell::new(scenes.into_iter()));
    let failure: Rc<RefCell<Option<String>>> = Rc::default();

    fn next(
        queue: Rc<RefCell<std::vec::IntoIter<Scene>>>,
        out: PathBuf,
        name: ThemeName,
        failure: Rc<RefCell<Option<String>>>,
    ) {
        let Some(scene) = queue.borrow_mut().next() else {
            let _ = slint::quit_event_loop();
            return;
        };
        let ui = match UpdateProofWindow::new() {
            Ok(ui) => ui,
            Err(error) => {
                *failure.borrow_mut() = Some(error.to_string());
                let _ = slint::quit_event_loop();
                return;
            }
        };
        ui.global::<Theme>().set_name(name);
        show(&ui, &scene.model);
        ui.set_show_panel(scene.kind == Kind::Panel);
        ui.set_show_banner(scene.kind == Kind::Banner);
        ui.set_show_overlay(scene.kind == Kind::Overlay);
        let size = match scene.kind {
            Kind::Overlay => slint::LogicalSize::new(1120.0, 760.0),
            Kind::Panel => slint::LogicalSize::new(465.0, 600.0),
            Kind::Banner => slint::LogicalSize::new(360.0, 46.0),
        };
        ui.window().set_size(size);
        if let Err(error) = ui.show() {
            *failure.borrow_mut() = Some(error.to_string());
            let _ = slint::quit_event_loop();
            return;
        }
        // Long enough for the first frames and the switches' transitions.
        slint::Timer::single_shot(Duration::from_millis(900), move || {
            match ui.window().take_snapshot() {
                Ok(shot) => {
                    let path = out.join(format!("{}.png", scene.name));
                    if let Err(error) = write_png(&path, &shot) {
                        *failure.borrow_mut() = Some(error);
                    }
                }
                Err(error) => *failure.borrow_mut() = Some(error.to_string()),
            }
            let _ = ui.hide();
            if failure.borrow().is_some() {
                let _ = slint::quit_event_loop();
            } else {
                next(queue, out, name, failure);
            }
        });
    }

    fn write_png(
        path: &std::path::Path,
        shot: &slint::SharedPixelBuffer<slint::Rgba8Pixel>,
    ) -> Result<(), String> {
        let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut encoder =
            png::Encoder::new(std::io::BufWriter::new(file), shot.width(), shot.height());
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .and_then(|mut w| w.write_image_data(shot.as_bytes()))
            .map_err(|e| e.to_string())
    }

    next(queue, out, name, failure.clone());
    slint::run_event_loop_until_quit().map_err(|e| e.to_string())?;
    let failed = failure.borrow_mut().take();
    failed.map_or(Ok(()), Err)
}
