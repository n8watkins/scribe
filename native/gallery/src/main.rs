//! `scribe-native-gallery --out <folder> [--scale <n>] [--theme <name>]
//! [--backdrops <file.json>]`: writes every cell as
//! `<folder>/<control>/<state>-<theme>.png` and every sheet as
//! `<folder>/sheets/<control>-<theme>.png`. `--backdrops` maps
//! `<control>/<state>-<theme>` to an `[r, g, b]` backdrop (the comparison
//! page passes the color behind each control on today's page).
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::path::PathBuf;

use scribe_native_gallery::{Look, Picture, SPECIMENS, render_cell};

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let out = PathBuf::from(value("--out").ok_or("usage: scribe-native-gallery --out <folder> [--scale <n>] [--theme <name>] [--backdrops <file>]")?);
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
            serde_json::from_str(&text).map_err(|e| format!("{file}: {e}"))?
        }
        None => HashMap::new(),
    };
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
