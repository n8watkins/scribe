//! The kit's icons stay in step: every SVG in `ui/kit/icons` is one that
//! `web/icons.mjs` writes from lucide-react (so a refresh of the icons cannot
//! lose it) and one that `Icon` (`ui/kit/base.slint`) can draw, and every
//! file `Icon` names is there. A file `@image-url` names that does not exist
//! fails the build; one nothing names is dead weight, and one the generator
//! does not know drifts from today's app.

use std::collections::BTreeSet;
use std::path::Path;

fn kit() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../ui/kit"))
}

/// The quoted names between `const NAMES = [` and `];` in `icons.mjs`.
fn generated() -> BTreeSet<String> {
    let script =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("web/icons.mjs"))
            .expect("icons.mjs");
    let start = script.find("const NAMES = [").expect("the NAMES list");
    let list = &script[start..];
    let list = &list[..list.find("];").expect("the end of NAMES")];
    list.lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(|line| line.split('"').skip(1).step_by(2))
        .map(str::to_string)
        .collect()
}

/// The files `Icon` draws: each `@image-url("icons/<name>.svg")`.
fn drawn() -> BTreeSet<String> {
    let base = std::fs::read_to_string(kit().join("base.slint")).expect("base.slint");
    base.split("@image-url(\"icons/")
        .skip(1)
        .filter_map(|rest| rest.split_once(".svg\")").map(|(name, _)| name.to_string()))
        .collect()
}

fn on_disk() -> BTreeSet<String> {
    std::fs::read_dir(kit().join("icons"))
        .expect("the icons folder")
        .flatten()
        .filter_map(|entry| {
            entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_suffix(".svg"))
                .map(str::to_string)
        })
        .collect()
}

#[test]
fn every_icon_is_generated_drawn_and_present() {
    let (generated, drawn, files) = (generated(), drawn(), on_disk());
    assert!(
        files.contains("git-branch") && files.contains("cloud-off"),
        "the GitHub backup page's icons"
    );
    assert_eq!(files, generated, "icons.mjs writes exactly the kit's icons");
    assert_eq!(files, drawn, "Icon draws exactly the kit's icons");
}
