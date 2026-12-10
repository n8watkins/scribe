//! The names in the exe's version information (`build.rs`, read from
//! `app/src-tauri/tauri.conf.json` and `tauri.dev-flavor.conf.json`) are the
//! product names the shell runs under, for both flavors, and the publisher
//! the installer registers. `native/scripts/exe-resources.ps1` reads the
//! built exe; this checks the flavor a build did not pick too.

use scribe_core::host::Flavor;

#[test]
fn the_stable_exe_is_named_scribe() {
    assert_eq!(env!("SCRIBE_NATIVE_EXE_PRODUCT_STABLE"), "Scribe");
    assert_eq!(
        env!("SCRIBE_NATIVE_EXE_PRODUCT_STABLE"),
        Flavor::Stable.product_name()
    );
}

#[test]
fn the_dev_exe_is_named_scribe_dev() {
    assert_eq!(env!("SCRIBE_NATIVE_EXE_PRODUCT_DEV"), "Scribe Dev");
    assert_eq!(
        env!("SCRIBE_NATIVE_EXE_PRODUCT_DEV"),
        Flavor::Dev.product_name()
    );
}

#[test]
fn the_exe_publisher_is_n8builds_dev() {
    assert_eq!(env!("SCRIBE_NATIVE_EXE_PUBLISHER"), "n8builds.dev");
}
