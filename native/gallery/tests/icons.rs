//! The kit's icons (`native/ui/kit/base.slint`): every name of `IconName`
//! is drawn from a file of its own, and every file it names is in
//! `native/ui/kit/icons`, written by `native/gallery/web/icons.mjs`. A name
//! with no line in `Icon` would draw the fallback (`circle-check`) without
//! a word; a file missing from the folder fails the build only on the
//! machine that compiles the window.

use std::path::{Path, PathBuf};

fn kit() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/kit")
}

fn base() -> String {
    std::fs::read_to_string(kit().join("base.slint")).unwrap()
}

/// The names of `IconName`, in order.
fn names(base: &str) -> Vec<String> {
    let start = base.find("export enum IconName {").unwrap();
    let body = &base[start..];
    let body = &body[body.find('{').unwrap() + 1..body.find('}').unwrap()];
    body.split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The files `Icon` draws, by the name each is drawn for; the last one is
/// the fallback.
fn files(base: &str) -> Vec<(Option<String>, String)> {
    base.lines()
        .filter_map(|line| {
            let file = line.split("@image-url(\"icons/").nth(1)?;
            let file = file.split('"').next()?.to_owned();
            let name = line
                .split("root.name == IconName.")
                .nth(1)
                .and_then(|rest| rest.split_whitespace().next())
                .map(str::to_owned);
            Some((name, file))
        })
        .collect()
}

#[test]
fn every_icon_name_has_its_own_file() {
    let base = base();
    let files = files(&base);
    let drawn: Vec<&str> = files
        .iter()
        .filter_map(|(name, _)| name.as_deref())
        .collect();
    for name in names(&base) {
        // `none` draws nothing, and `circle-check` is the fallback.
        if name == "none" || name == "circle-check" {
            continue;
        }
        assert!(
            drawn.contains(&name.as_str()),
            "IconName.{name} has no line in Icon, so it would draw circle-check"
        );
    }
    assert_eq!(
        files
            .last()
            .map(|(name, file)| (name.is_none(), file.as_str())),
        Some((true, "circle-check.svg")),
        "the fallback is circle-check"
    );
}

#[test]
fn every_file_icon_names_is_in_the_folder() {
    for (name, file) in files(&base()) {
        let path = kit().join("icons").join(&file);
        assert!(
            path.is_file(),
            "{file} (IconName.{}) is not in native/ui/kit/icons; run native/gallery/web/icons.mjs",
            name.as_deref().unwrap_or("fallback")
        );
    }
}

#[test]
fn the_models_page_icons_are_lucides() {
    // Models and language (Stage 4): the catalog's "Browse models", the
    // Language card and the GPU card's detected line.
    let base = base();
    let files = files(&base);
    for (name, file) in [
        ("hard-drive", "hard-drive.svg"),
        ("languages", "languages.svg"),
        ("cpu", "cpu.svg"),
    ] {
        assert!(
            files
                .iter()
                .any(|(n, f)| n.as_deref() == Some(name) && f == file),
            "IconName.{name} draws {file}"
        );
        let svg = std::fs::read_to_string(kit().join("icons").join(file)).unwrap();
        assert!(
            svg.contains("stroke=\"#ffffff\""),
            "{file} is white, for the kit to recolor"
        );
    }
}
