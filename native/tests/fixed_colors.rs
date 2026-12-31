//! No screen draws on a dark color of its own: a fixed dark fill looks right
//! in the dark themes and hides the words in a light one (the compact button
//! and Local AI's connection box did). The themes' colors are in
//! `ui/kit/theme.slint`; a screen takes them from `Theme`.
//!
//! Reads the `.slint` files: every color written out (`#rrggbb`, `rgb()`,
//! `rgba()`) that is dark and solid enough to put a face behind words fails,
//! unless it is listed in `MEANT` with the reason.

use std::path::{Path, PathBuf};

/// The darkest a written-out color may be (relative luminance, 0 to 1), and
/// the least opacity from which a dark one counts.
const DARK: f64 = 0.06;
const SOLID: f64 = 0.2;

/// Files whose surface is dark in every theme, or no part of the app's
/// window: the theme's own table, the pill and the listening mark over other
/// apps, and the proofs' test cards.
const DARK_FILES: [&str; 4] = [
    "kit/theme.slint",
    "listening-mark.slint",
    "pill.slint",
    "proofs.slint",
];

/// The dark colors that are meant, by file and a part of their line.
const MEANT: [(&str, &str); 5] = [
    // The scrim behind History's combine dialog: it dims the page.
    ("pages/history.slint", "background: rgba(2, 6, 14, 0.62)"),
    // The color picker's own swatches, and what a screen reader calls them.
    ("kit/color.slint", "#94a3b8, #475569, #1e293b"),
    ("kit/color.slint", "\"#94a3b8\", \"#475569\", \"#1e293b\""),
    // Drawn dark in a light theme only.
    (
        "kit/date.slint",
        "colorize: Theme.p.light ? #000000 : #ffffff",
    ),
    (
        "kit/fields.slint",
        "stroke: Theme.p.light ? rgba(0, 0, 0, 0.45)",
    ),
];

fn slint_files(folder: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            slint_files(&path, files);
        } else if path.extension().is_some_and(|e| e == "slint") {
            files.push(path);
        }
    }
}

/// The colors written out in `line`: red, green, blue and opacity.
fn colors(line: &str) -> Vec<([u8; 3], f64)> {
    let mut found = Vec::new();
    for (at, _) in line.match_indices('#') {
        let hex: String = line[at + 1..]
            .chars()
            .take_while(|c| c.is_ascii_hexdigit())
            .collect();
        let digits: Vec<u8> = hex.chars().map(|c| c.to_digit(16).unwrap() as u8).collect();
        let channels: Vec<u8> = match digits.len() {
            3 | 4 => digits.iter().map(|d| d * 17).collect(),
            6 | 8 => digits.chunks(2).map(|d| d[0] * 16 + d[1]).collect(),
            _ => continue,
        };
        let opacity = channels.get(3).map_or(1.0, |a| f64::from(*a) / 255.0);
        found.push(([channels[0], channels[1], channels[2]], opacity));
    }
    for start in ["rgb(", "rgba("] {
        for (at, _) in line.match_indices(start) {
            let inside = &line[at + start.len()..];
            let parts: Vec<&str> = inside
                .split(')')
                .next()
                .unwrap()
                .split(',')
                .map(str::trim)
                .collect();
            let channels: Vec<u8> = parts
                .iter()
                .take(3)
                .filter_map(|p| p.parse().ok())
                .collect();
            if channels.len() == 3 {
                // An opacity that is worked out counts as solid.
                let opacity = parts.get(3).map_or(1.0, |a| a.parse().unwrap_or(1.0));
                found.push(([channels[0], channels[1], channels[2]], opacity));
            }
        }
    }
    found
}

fn luminance(rgb: [u8; 3]) -> f64 {
    let [r, g, b] = rgb.map(|c| {
        let s = f64::from(c) / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Whether `line` writes out a dark color. A shadow is dark in every theme.
fn dark(line: &str) -> bool {
    let code = line.split("//").next().unwrap();
    if code.trim_start().starts_with("drop-shadow-color:") {
        return false;
    }
    colors(code)
        .into_iter()
        .any(|(rgb, opacity)| luminance(rgb) < DARK && opacity >= SOLID)
}

#[test]
fn no_screen_has_a_dark_fill_of_its_own() {
    let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    let mut files = Vec::new();
    slint_files(&ui, &mut files);
    assert!(files.len() > 20, "the .slint files of the app");
    let mut found = Vec::new();
    let mut used = [false; MEANT.len()];
    for file in files {
        let name = file
            .strip_prefix(&ui)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if DARK_FILES.contains(&name.as_str()) {
            continue;
        }
        for (i, line) in std::fs::read_to_string(&file).unwrap().lines().enumerate() {
            if !dark(line) {
                continue;
            }
            match MEANT
                .iter()
                .position(|(meant, part)| *meant == name && line.contains(part))
            {
                Some(at) => used[at] = true,
                None => found.push(format!("{name}:{}: {}", i + 1, line.trim())),
            }
        }
    }
    assert!(
        found.is_empty(),
        "a fixed dark color; take one from Theme, or list it in MEANT with why:\n{}",
        found.join("\n")
    );
    for (entry, used) in MEANT.iter().zip(used) {
        assert!(used, "{entry:?} is not in the file any more");
    }
}

#[test]
fn the_fills_that_hid_the_words_would_be_found() {
    assert!(dark("background: rgba(15, 23, 42, 0.35);"));
    assert!(dark(
        ": root.kind == ButtonKind.compact ? rgba(15, 23, 42, 0.78)"
    ));
    assert!(dark("background: #111827;"));
    assert!(!dark("drop-shadow-color: rgba(0, 0, 0, 0.35);"));
    assert!(!dark("background: Theme.inset(0.35);"));
    assert!(!dark("background: rgba(148, 163, 184, 0.16);"));
    assert!(!dark("// `background: rgba(15, 23, 42, 0.35)`"));
}
