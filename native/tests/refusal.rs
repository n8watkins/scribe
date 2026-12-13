//! The built program refuses to start without a data folder of its own:
//! exit code 3, the reason on stderr, and nothing written, before any
//! window, log or engine exists. `src/data_folder.rs` tests the rule itself;
//! this runs the real exe.

use std::process::Command;

use scribe_native::{
    args::{DATA_DIR_ENV, NO_DIALOG_ENV},
    data_folder::EXIT_REFUSED,
};

fn shell() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_scribe-native"));
    command.env_remove(DATA_DIR_ENV);
    // A refusal is also shown in a message box on Windows; a test has
    // nobody to close it.
    command.env(NO_DIALOG_ENV, "1");
    command
}

#[test]
fn it_refuses_to_start_without_a_data_folder() {
    let output = shell().output().expect("the shell runs");
    assert_eq!(output.status.code(), Some(EXIT_REFUSED));
    let stderr = String::from_utf8_lossy(&output.stderr);
    // Plain words first, with where to install Scribe again; the developer's
    // flag after them.
    let (first, rest) = stderr.split_once('\n').expect("two parts");
    assert!(
        first.contains("install it again from https://github.com/n8watkins/scribe/releases/latest"),
        "{first}"
    );
    assert!(first.contains("nothing was started or written"), "{first}");
    assert!(!first.contains("--data-dir"), "{first}");
    assert!(rest.contains("--data-dir"), "{stderr}");
    assert!(output.stdout.is_empty(), "nothing was logged");
}

#[test]
fn an_empty_data_folder_argument_is_no_data_folder() {
    let output = shell().args(["--data-dir", ""]).output().unwrap();
    assert_eq!(output.status.code(), Some(EXIT_REFUSED));
    let output = shell().env(DATA_DIR_ENV, "").output().unwrap();
    assert_eq!(output.status.code(), Some(EXIT_REFUSED));
}

/// With the home folder pointed at a temporary one, the "installed Scribe"
/// is a folder this test owns: the exe refuses it, however it is passed, and
/// creates nothing in it. Unix only: Windows names its folders through the
/// shell, not the environment, and the real ones must never be passed to a
/// test (the rule itself is tested on every system in `data_folder.rs`).
#[cfg(unix)]
#[test]
fn it_refuses_an_installed_scribes_folder_and_writes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let home_path = home.path().canonicalize().unwrap();
    let in_fake_home = || {
        let mut command = shell();
        command
            .env("HOME", &home_path)
            .env_remove("XDG_DATA_HOME")
            .env_remove("XDG_CACHE_HOME")
            .env_remove("XDG_CONFIG_HOME");
        command
    };
    let installed = if cfg!(target_os = "macos") {
        home_path.join("Library/Application Support/com.natkins.scribe")
    } else {
        home_path.join(".local/share/com.natkins.scribe")
    };

    for given in [
        installed.clone(),
        installed.join("models"),
        home_path.join(".scribe"),
        home_path.clone(),
    ] {
        let output = in_fake_home()
            .arg("--data-dir")
            .arg(&given)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(EXIT_REFUSED),
            "{given:?}: {stderr}"
        );
        assert!(stderr.contains("overlaps an installed Scribe"), "{stderr}");
    }
    // Through the environment as well.
    let output = in_fake_home()
        .env(DATA_DIR_ENV, &installed)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(EXIT_REFUSED));

    let left: Vec<_> = std::fs::read_dir(&home_path).unwrap().collect();
    assert!(left.is_empty(), "the refusals wrote {left:?}");
}
