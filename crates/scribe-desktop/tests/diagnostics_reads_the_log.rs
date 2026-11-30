//! The installed logger, end to end: `logging::init` as the shell calls it,
//! then the diagnostics report's reader (`scribe_core::diagnostics::
//! read_newest_log`, behind "Copy diagnostics") on the folder it wrote.
//!
//! Its own test binary, because a process has one logger.

use std::{
    fs,
    time::{Duration, SystemTime},
};

use scribe_desktop::logging::{self, LogConfig, LogError};

#[test]
fn diagnostics_reads_the_newest_file_the_logger_writes() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("com.natkins.scribe.dev").join("logs");
    let config = LogConfig {
        stdout: false,
        // Small, so a few lines rotate.
        max_file_size: 400,
        ..LogConfig::new(&dir, "Scribe Dev")
    };
    let guard = logging::init(config.clone()).unwrap();
    assert_eq!(
        guard.file_path(),
        Some(dir.join("Scribe Dev.log").as_path())
    );
    // A second logger in the same process is refused, and leaves the first.
    assert!(matches!(
        logging::init(config),
        Err(LogError::AlreadyInstalled)
    ));

    for n in 0..20 {
        log::info!(target: "app_lib", "an older line {n}");
    }
    log::debug!(target: "tauri::manager", "below the level");
    let rotated: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.file_name().unwrap() != "Scribe Dev.log")
        .collect();
    assert!(
        !rotated.is_empty(),
        "the lines should have rotated the file"
    );
    // On a real install the moved files were last written minutes or days
    // ago; file systems with whole-second times would otherwise tie them
    // with the current file.
    let earlier = SystemTime::now() - Duration::from_secs(60);
    for path in &rotated {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(earlier)
            .unwrap();
    }

    log::warn!(target: "scribe_core::output", "the newest line");
    let text = scribe_core::diagnostics::read_newest_log(&dir).expect("a log to read");
    let last = text.lines().last().unwrap();
    assert!(
        last.ends_with("][WARN][scribe_core::output] the newest line"),
        "{text}"
    );
    assert!(!text.contains("below the level"), "{text}");
    // The report's warning filter finds the line.
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    assert_eq!(
        scribe_core::diagnostics::recent_problems(&lines, 5),
        vec![last.to_string()]
    );
    drop(guard);
}
