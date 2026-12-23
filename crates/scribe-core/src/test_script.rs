//! Stand-in programs for the unit tests.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// Writes the shell script `body` to `path`, ready to run. `sh` writes it,
/// not this process: a file open for writing cannot be run, and a child
/// another test starts meanwhile would hold this process's open files.
pub(crate) fn write(path: &Path, body: &str) {
    let mut writer = Command::new("sh")
        .args(["-c", "cat > \"$0\" && chmod 755 \"$0\""])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = writer.stdin.take().unwrap();
    write!(stdin, "#!/bin/sh\n{body}\n").unwrap();
    drop(stdin);
    assert!(writer.wait().unwrap().success());
}
