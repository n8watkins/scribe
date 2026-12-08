//! `scribe-native-gallery --out <folder> [--scale <n>] [--theme <name>]
//! [--backdrops <file.json>] [--fonts <file.json>]`: writes every cell as
//! `<folder>/<control>/<state>-<theme>.png` and every sheet as
//! `<folder>/sheets/<control>-<theme>.png`. `--backdrops` maps
//! `<control>/<state>-<theme>` to an `[r, g, b]` backdrop (the comparison
//! page passes the color behind each control on today's page).
//!
//! `--fonts` draws the cells in the machine's own fonts instead of the
//! bundled ones: the file is what the capture of today's window wrote
//! (`web/capture.mjs`, `fonts.json`), with the families WebView2 drew and
//! the ascent and descent it measured for them. Of each list, the first
//! family that Slint draws as wide as WebView2 measured it is used (the
//! same width for the same words is the same font), and what was chosen
//! and how each family probed is written to `<folder>/kit-fonts.json`. No
//! match is an error: the pictures would silently be in another font.
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use scribe_native_gallery::{
    Font, Fonts, Look, Picture, SPECIMENS, probe_font, render_cell, use_fonts,
};

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

/// One font of `fonts.json`: the families to try, in order, and the ascent
/// and descent today's window measured, in font units of `units`.
fn font_from(
    value: &serde_json::Value,
    key: &str,
    report: &mut serde_json::Map<String, serde_json::Value>,
) -> Result<Font, String> {
    let entry = value
        .get(key)
        .ok_or_else(|| format!("fonts file: no `{key}`"))?;
    let number = |name: &str| {
        entry
            .get(name)
            .and_then(serde_json::Value::as_f64)
            .ok_or_else(|| format!("fonts file: `{key}.{name}` is not a number"))
    };
    let (ascent, descent, units) = (number("ascent")?, number("descent")?, number("units")?);
    let families: Vec<String> = entry
        .get("families")
        .and_then(serde_json::Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|f| f.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let mut tried = Vec::new();
    let mut chosen = None;
    for family in &families {
        let probe = probe_font(family)?;
        // How wide today's window drew the probe text in this family
        // (`probe` in the fonts file). The same width here means the same
        // font, also when it is the font Slint falls back to (Segoe UI on
        // Windows), which a family that does not exist is drawn in too.
        let today_at = |weight: &str| {
            entry
                .get("probe")
                .and_then(|p| p.get(family))
                .and_then(|w| w.get(weight))
                .and_then(serde_json::Value::as_f64)
        };
        let today = today_at("400");
        let same_width = today.is_some_and(|w| (w - f64::from(probe.widths[0])).abs() <= 1.5);
        // Today's window draws 760 exactly as wide as 700: the family has
        // fixed weights, and the nearest one is drawn (`Theme.static-weights`).
        let fixed_weights = match (today_at("700"), today_at("760")) {
            (Some(bold), Some(between)) => (bold - between).abs() < 0.25,
            _ => false,
        };
        tried.push(serde_json::json!({
            "family": family,
            "differsFromFallback": probe.differs_from_fallback,
            "todayWidthAt400": today,
            "todayWidthAt700": today_at("700"),
            "todayWidthAt760": today_at("760"),
            "todayWidthAt800": today_at("800"),
            "sameWidthAsToday": same_width,
            "fixedWeights": fixed_weights,
            "widthAt400": probe.widths[0],
            "widthAt700": probe.widths[1],
            "widthAt800": probe.widths[2],
        }));
        if chosen.is_none() && (same_width || (today.is_none() && probe.differs_from_fallback)) {
            chosen = Some((family.clone(), fixed_weights));
        }
    }
    let static_weights = chosen.as_ref().is_some_and(|(_, fixed)| *fixed);
    let chosen = chosen.map(|(family, _)| family);
    report.insert(
        key.to_owned(),
        serde_json::json!({
            "chosen": chosen,
            "staticWeights": static_weights,
            "ascent": ascent / units,
            "descent": descent / units,
            "tried": tried,
        }),
    );
    let family = chosen.ok_or_else(|| {
        format!(
            "Slint drew none of the {key} families {families:?} as today's window does on this machine (the probe text has another width, or the family is drawn as one that does not exist)"
        )
    })?;
    Ok(Font {
        family,
        ascent: (ascent / units) as f32,
        descent: (descent / units) as f32,
        static_weights,
    })
}

fn load_fonts(file: &str, out: &Path) -> Result<Fonts, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    // A file written on Windows may start with a byte order mark.
    let value: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("{file}: {e}"))?;
    let mut report = serde_json::Map::new();
    let ui = font_from(&value, "ui", &mut report);
    let mono = font_from(&value, "mono", &mut report);
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let report_file = out.join("kit-fonts.json");
    std::fs::write(
        &report_file,
        serde_json::to_string_pretty(&serde_json::Value::Object(report)).unwrap_or_default(),
    )
    .map_err(|e| format!("{}: {e}", report_file.display()))?;
    Ok(Fonts {
        ui: ui?,
        mono: mono?,
    })
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let out = PathBuf::from(value("--out").ok_or("usage: scribe-native-gallery --out <folder> [--scale <n>] [--theme <name>] [--backdrops <file>] [--fonts <file>]")?);
    let scale = value("--scale").map_or(Ok(1.0), |s| {
        s.parse::<f32>().map_err(|e| format!("--scale: {e}"))
    })?;
    let looks: Vec<Look> = match value("--theme") {
        Some(name) => vec![Look::from_name(&name).ok_or_else(|| format!("no theme named {name}"))?],
        None => Look::ALL.to_vec(),
    };
    let backdrops: HashMap<String, [u8; 3]> = match value("--backdrops") {
        Some(file) => {
            let text = std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?;
            serde_json::from_str(text.trim_start_matches('\u{feff}'))
                .map_err(|e| format!("{file}: {e}"))?
        }
        None => HashMap::new(),
    };
    if let Some(file) = value("--fonts") {
        let fonts = load_fonts(&file, &out)?;
        println!(
            "Drawing in {} (ascent {:.4}, descent {:.4}) and {} (ascent {:.4}, descent {:.4})",
            fonts.ui.family,
            fonts.ui.ascent,
            fonts.ui.descent,
            fonts.mono.family,
            fonts.mono.ascent,
            fonts.mono.descent
        );
        use_fonts(fonts);
    }
    let mut count = 0;
    for look in looks {
        for spec in SPECIMENS {
            let mut cells = Vec::new();
            for state in spec.states {
                let key = format!("{}/{state}-{}", spec.control, look.name());
                let cell = render_cell(
                    spec.control,
                    state,
                    look,
                    scale,
                    backdrops.get(&key).copied(),
                )?;
                cell.write_png(&out.join(format!("{key}.png")))?;
                cells.push(cell);
                count += 1;
            }
            let sheet = Picture::row(&cells, (8.0 * scale) as u32, [128, 128, 128]);
            sheet.write_png(&out.join("sheets").join(format!(
                "{}-{}.png",
                spec.control,
                look.name()
            )))?;
        }
    }
    println!("Wrote {count} cells to {}", out.display());
    Ok(())
}
