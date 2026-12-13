//! The installed copy as `main` builds it (`scribe_native::this_copy`), in
//! a temporary folder standing in for the installed Scribe's: whatever it
//! was started with, it takes the global hotkeys, so Home's "Started without
//! --hotkeys" line can never show there. Its own test binary: the hotkey
//! service is one per process.

use std::sync::Arc;

use scribe_core::host::{Flavor, Host};
use scribe_native::{
    args::{self, Args},
    data_folder::Folders,
    host::{NativeHost, NoWindow},
    pages::{
        history::model::Zone,
        home::model::{HOTKEY_ORDER, HomeModel},
        hotkeys::model::HOTKEYS_OFF,
    },
    state::ShellState,
    this_copy::ThisCopy,
};

fn args(line: &str) -> Args {
    args::parse(line.split_whitespace().map(std::ffi::OsString::from))
}

/// The installed copy can never come up in the hotkeys-off state: the host
/// `main` builds for it holds the hotkey service, whatever the command line
/// (no `--hotkeys` is needed, and none can turn it off), and Home, which
/// reads that state (`Host::hotkeys_enabled`, `pages::home::engine`), never
/// says the copy was started without them, even when no shortcut has
/// registered yet.
#[test]
fn the_installed_copy_always_takes_hotkeys_and_home_never_says_otherwise() {
    let dir = tempfile::tempdir().unwrap();
    // One host per process: the line the installed copy is started with at
    // sign-in, without `--hotkeys`.
    let started = args("Scribe.exe --minimized");
    assert!(!started.hotkeys);
    let copy = ThisCopy::decide(&started, || true);
    assert_eq!(copy, ThisCopy::Installed);
    let host = NativeHost::new(
        Folders::under(dir.path()).paths(),
        Flavor::Stable,
        Arc::new(ShellState::new()),
        Box::new(NoWindow),
        copy.hotkeys(&started),
    )
    .expect("the host starts with its hotkey service");
    assert!(host.hotkeys_enabled());
    assert!(Host::hotkeys_enabled(&host), "the engine sees hotkeys on");

    // Every other line the installed exe is started with decides the same.
    for line in [
        "Scribe.exe",
        "Scribe.exe toggle",
        "Scribe.exe --updates",
        "Scribe.exe --no-dialog",
    ] {
        let started = args(line);
        let copy = ThisCopy::decide(&started, || true);
        assert!(copy.hotkeys(&started), "{line}");
    }

    // Home as its engine reads this copy: hotkeys on, and (the worst case)
    // no shortcut registered yet.
    let mut home = HomeModel::new(Zone::Fixed(chrono::FixedOffset::east_opt(0).unwrap()));
    home.hotkeys.off = !Host::hotkeys_enabled(&host);
    home.hotkeys.failed = HOTKEY_ORDER.to_vec();
    assert!(!home.hotkeys.off);
    assert_ne!(home.hotkey_note(), HOTKEYS_OFF);
    assert!(!home.hotkey_note().contains("--hotkeys"));
}
