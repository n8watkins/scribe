//! The golden pictures: every control of the kit, every state, every theme,
//! drawn headless by the software renderer with the bundled fonts, against
//! `goldens/<control>/<theme>.png` (one sheet of the control's states side
//! by side, at 1x, over the theme's card base).
//!
//! They guard the kit's layout and colors (sizes, gaps, which state shows
//! what), not letter pixels of the shipped font: a pixel counts as
//! different when a channel moves by more than 8 of 255, and a sheet fails
//! when more than 0.1% of its pixels do (anti-aliasing that differs between
//! machines passes; a recolored part or a 1 px shift fails).
//!
//! Refresh with `SCRIBE_UPDATE_GOLDENS=1 cargo test` (or `=<control>` for
//! one), then look at the new pictures before committing them. A failure
//! writes the picture and a difference image to `target/golden-diffs`.

use std::path::{Path, PathBuf};

use scribe_native_gallery::{Look, Picture, SPECIMENS, render_sheet};

/// A channel that differs by more than this counts as a different pixel.
const CHANNEL_TOLERANCE: u8 = 8;
/// The share of different pixels a sheet may have.
const PIXEL_SHARE: f64 = 0.001;

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        // The workspace's target folder (native/target).
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/golden-diffs"))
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

/// Compares one sheet with its golden picture (or writes it there when
/// `SCRIBE_UPDATE_GOLDENS` is 1 or names the control). Returns the failure,
/// if any, and the measured share of different pixels.
fn check(control: &str, look: Look, actual: &Picture) -> (Option<String>, f64) {
    let path = goldens().join(control).join(format!("{}.png", look.name()));
    let update = std::env::var("SCRIBE_UPDATE_GOLDENS").ok();
    if update.as_deref().is_some_and(|u| u == "1" || u == control) {
        actual.write_png(&path).unwrap();
        return (None, 0.0);
    }
    let name = format!("{control}-{}", look.name());
    let golden = match Picture::read_png(&path) {
        Ok(golden) => golden,
        Err(e) => return (Some(format!("{name}: {e}")), 1.0),
    };
    let save = |suffix: &str, picture: &Picture| {
        picture
            .write_png(&diffs().join(format!("{name}{suffix}.png")))
            .unwrap();
    };
    if (golden.width, golden.height) != (actual.width, actual.height) {
        save("-actual", actual);
        return (
            Some(format!(
                "{name}: {}x{} now, {}x{} in the golden picture",
                actual.width, actual.height, golden.width, golden.height
            )),
            1.0,
        );
    }
    let (different, diff) = compare(&golden, actual);
    let share = different as f64 / f64::from(golden.width * golden.height);
    if share > PIXEL_SHARE {
        save("-actual", actual);
        save("-diff", &diff);
        return (
            Some(format!(
                "{name}: {different} pixels differ ({:.3}%, at most {:.1}% may)",
                share * 100.0,
                PIXEL_SHARE * 100.0
            )),
            share,
        );
    }
    (None, share)
}

/// Every control in every theme. One test: Slint's platform is per thread,
/// and this thread renders them in turn.
#[test]
fn every_control_matches_its_golden_pictures() {
    let mut failures = Vec::new();
    let mut worst: Vec<(String, f64)> = Vec::new();
    for spec in SPECIMENS {
        let mut control_worst = 0.0f64;
        for look in Look::ALL {
            let sheet = render_sheet(spec.control, look, 1.0).unwrap();
            let (failure, share) = check(spec.control, look, &sheet);
            failures.extend(failure);
            control_worst = control_worst.max(share);
        }
        worst.push((spec.control.to_string(), control_worst));
    }
    // The measured differences, for the record (`cargo test -- --nocapture`).
    for (control, share) in &worst {
        println!(
            "{control}: worst sheet {:.4}% of pixels differ",
            share * 100.0
        );
    }
    assert!(
        failures.is_empty(),
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_UPDATE_GOLDENS=1 (or =<control>)",
        failures.join("\n"),
        diffs().display()
    );
}

/// Every folder and file under `goldens/` belongs to a control and a theme:
/// a renamed or dropped control leaves no stale picture behind.
#[test]
fn the_golden_folder_holds_only_current_pictures() {
    for entry in std::fs::read_dir(goldens()).unwrap().filter_map(Result::ok) {
        let control = entry.file_name().to_string_lossy().to_string();
        assert!(
            SPECIMENS.iter().any(|s| s.control == control),
            "goldens/{control} is no control of the gallery"
        );
        for file in std::fs::read_dir(entry.path())
            .unwrap()
            .filter_map(Result::ok)
        {
            let file = file.file_name().to_string_lossy().to_string();
            assert!(
                Look::ALL
                    .iter()
                    .any(|l| file == format!("{}.png", l.name())),
                "goldens/{control}/{file} is no theme's picture"
            );
        }
    }
}

/// The comparison catches what it is for: a recolored part and a 1 px
/// shift both fail; the same picture passes.
#[test]
fn the_comparison_catches_a_color_and_a_shift() {
    let a = render_sheet("button-primary", Look::Midnight, 1.0).unwrap();
    let (same, _) = compare(&a, &a);
    assert_eq!(same, 0);
    let b = render_sheet("button-primary", Look::Ocean, 1.0).unwrap();
    let (recolored, _) = compare(&a, &b);
    assert!(recolored as f64 > f64::from(a.width * a.height) * PIXEL_SHARE);
    let mut shifted = a.rgb.clone();
    shifted.rotate_right(3);
    let shifted = Picture {
        width: a.width,
        height: a.height,
        rgb: shifted,
    };
    let (moved, _) = compare(&a, &shifted);
    assert!(moved as f64 > f64::from(a.width * a.height) * PIXEL_SHARE);
}
