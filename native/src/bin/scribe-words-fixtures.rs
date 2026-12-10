//! Writes the Words page's fixture scenes (`pages::words::fixtures`: the
//! settings and replacements.txt each scene shows, invented only) in today's
//! wire form, for today's frontend in the pictures beside the native page
//! (`native/gallery/web/frame-capture.mjs --words`, `words-compare.mjs`).
//! Opens no window.
//!
//! ```text
//! scribe-words-fixtures <file>
//! ```

fn main() {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: scribe-words-fixtures <file>");
        std::process::exit(2);
    };
    let json = scribe_native::pages::words::fixtures::scenes_json();
    let text = serde_json::to_string_pretty(&json).expect("the fixtures are JSON");
    if let Err(error) = std::fs::write(&path, text) {
        eprintln!("scribe-words-fixtures: {path}: {error}");
        std::process::exit(1);
    }
}
