//! The kit's icons (`IconName` in `ui/kit/base.slint`): every name but
//! `none` draws a file of its own (an unknown one would fall back to
//! `circle-check` without a word), the file is there, white-stroked as
//! `web/icons.mjs` writes it, and `icons.mjs` lists it, so writing the icons
//! again from lucide-react keeps it.

use std::path::{Path, PathBuf};

fn kit() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/kit")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The names of `export enum IconName { ... }`.
fn names(base: &str) -> Vec<String> {
    let start = base
        .find("export enum IconName {")
        .expect("the IconName enum");
    let body = &base[start + "export enum IconName {".len()..];
    let body = &body[..body.find('}').expect("the enum's end")];
    body.split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .collect()
}

/// The file `Icon` draws for `name`, from its `source` expression.
fn file_of(base: &str, name: &str) -> Option<String> {
    let at = format!("root.name == IconName.{name} ? @image-url(\"icons/");
    let start = base.find(&at)? + at.len();
    let rest = &base[start..];
    Some(rest[..rest.find('"')?].to_string())
}

#[test]
fn every_icon_has_its_own_file_written_by_icons_mjs() {
    let base = read(&kit().join("base.slint"));
    let script = read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("web/icons.mjs"));
    let names = names(&base);
    for wanted in ["arrow-up-right", "circle-check", "mic", "languages", "cpu"] {
        assert!(names.iter().any(|n| n == wanted), "{wanted} is an IconName");
    }
    let mut files = Vec::new();
    for name in names.iter().filter(|n| *n != "none") {
        // The fallback is the last line, with no test of its own.
        let file = if name == "circle-check" {
            "circle-check.svg".to_string()
        } else {
            file_of(&base, name).unwrap_or_else(|| panic!("{name} has no line in Icon's source"))
        };
        assert!(
            !files.contains(&file),
            "{name} draws {file}, as another icon does"
        );
        let svg = read(&kit().join("icons").join(&file));
        assert!(
            svg.contains(r##"stroke="#ffffff""##) && svg.contains(r#"viewBox="0 0 24 24""#),
            "{file} is not written as icons.mjs writes it"
        );
        let stem = file.trim_end_matches(".svg");
        assert!(
            script.contains(&format!("\"{stem}\"")),
            "{stem} is not in icons.mjs's NAMES"
        );
        files.push(file);
    }
}
