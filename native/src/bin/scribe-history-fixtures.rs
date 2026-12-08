//! Writes the History page's fixture transcripts (`pages::history::fixtures`,
//! invented text only) in today's wire form, for today's frontend in the
//! pictures beside the native page (`native/gallery/web/frame-capture.mjs
//! --history`). Opens no window.
//!
//! ```text
//! scribe-history-fixtures <file>
//! ```

fn main() {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: scribe-history-fixtures <file>");
        std::process::exit(2);
    };
    let json = scribe_native::pages::history::fixtures::scenes_json();
    let text = serde_json::to_string_pretty(&json).expect("the fixtures are JSON");
    if let Err(error) = std::fs::write(&path, text) {
        eprintln!("scribe-history-fixtures: {path}: {error}");
        std::process::exit(1);
    }
}
