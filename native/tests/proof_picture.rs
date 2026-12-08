//! Writes a picture of the proof screen as the real backend draws it (winit,
//! software renderer), for looking at its layout without a Windows runner.
//! It needs a display, so it is ignored by default; on Linux run it on a
//! virtual one, never on a desktop someone is using:
//!
//! ```text
//! SLINT_SCALE_FACTOR=1.5 xvfb-run -a cargo test --manifest-path native/Cargo.toml \
//!     --test proof_picture -- --ignored
//! ```
//!
//! The picture goes to `native/target/proof-picture/proof-<scale>.png`.

use std::path::Path;
use std::time::Duration;

use scribe_native::{proof, ui::ProofWindow, window};
use slint::ComponentHandle;

#[test]
#[ignore = "needs a display; see the file's comment"]
fn write_a_picture_of_the_proof_screen() {
    window::select_backend().unwrap();
    let ui = ProofWindow::new().unwrap();
    proof::wire(&ui);
    ui.show().unwrap();
    let scale = std::env::var("SLINT_SCALE_FACTOR").unwrap_or_else(|_| "1".into());
    let out = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/proof-picture")
        .join(format!("proof-{scale}.png"));
    let window = ui.as_weak();
    // A few frames in, with a row opened so the editor has text.
    slint::Timer::single_shot(Duration::from_millis(600), move || {
        let ui = window.unwrap();
        ui.invoke_open_row(1);
        let window = ui.as_weak();
        slint::Timer::single_shot(Duration::from_millis(400), move || {
            let ui = window.unwrap();
            let shot = ui.window().take_snapshot().unwrap();
            std::fs::create_dir_all(out.parent().unwrap()).unwrap();
            let file = std::fs::File::create(&out).unwrap();
            let mut encoder =
                png::Encoder::new(std::io::BufWriter::new(file), shot.width(), shot.height());
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(shot.as_bytes()).unwrap();
            println!("Wrote {}", out.display());
            slint::quit_event_loop().unwrap();
        });
    });
    slint::run_event_loop_until_quit().unwrap();
}
