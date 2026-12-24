//! Keeps every line the unit tests' process logs, so a test can prove that a
//! made-up name or text reaches none of them. All threads and all tests
//! share it: look for words no other test uses.

use std::sync::{Mutex, Once, PoisonError};

static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());
static INSTALLED: Once = Once::new();

struct Keep;

impl log::Log for Keep {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        if record.target().starts_with("scribe_core") {
            LINES
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(format!("[{}] {}", record.level(), record.args()));
        }
    }

    fn flush(&self) {}
}

/// Starts keeping lines. Call it before what is to be watched.
pub(crate) fn start() {
    INSTALLED.call_once(|| {
        log::set_logger(&Keep).expect("the unit tests have no other logger");
        log::set_max_level(log::LevelFilter::Debug);
    });
}

/// The lines kept so far that contain `words`.
pub(crate) fn lines_with(words: &str) -> Vec<String> {
    LINES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter(|line| line.contains(words))
        .cloned()
        .collect()
}
