use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=ui");
    // Debug and test builds keep each element's name and type, which the
    // window test reads (`tests/window.rs`); release builds do not.
    let debug = std::env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_some();
    let config = || slint_build::CompilerConfiguration::new().with_debug_info(debug);
    // The update screens (Stage 5) are a compile unit of their own, included
    // by hand (`update_ui` in src/lib.rs): `shell.slint` belongs to the
    // window frame's lane, and Slint's build step names only the last unit it
    // compiled to `include_modules!`, so this one goes first.
    slint_build::compile_with_config("ui/update/screens.slint", config())
        .expect("ui/update/screens.slint compiles");
    // The golden pictures' bundled fonts: the tests turn this feature on
    // for themselves (Cargo.toml, dev-dependencies); the shipped shell
    // carries no font.
    if std::env::var_os("CARGO_FEATURE_UPDATE_PICTURES").is_some() {
        slint_build::compile_with_config("ui/update/fonts.slint", config())
            .expect("ui/update/fonts.slint compiles");
    }
    slint_build::compile_with_config("ui/shell.slint", config()).expect("ui/shell.slint compiles");

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());

    // The version the shell reports (`Host::app_version`). A Dev build gives
    // its own (`SCRIBE_NATIVE_VERSION=0.16.4-57`), as release.yml does for the
    // Tauri app; otherwise it is the engine crate's, which release-kit keeps
    // equal to the app's.
    println!("cargo:rerun-if-env-changed=SCRIBE_NATIVE_VERSION");
    let version = match std::env::var("SCRIBE_NATIVE_VERSION") {
        Ok(version) if !version.trim().is_empty() => version.trim().to_string(),
        _ => package_version(&manifest_dir.join("../crates/scribe-core/Cargo.toml")),
    };
    println!("cargo:rustc-env=SCRIBE_NATIVE_VERSION={version}");

    // Stable or Dev (`Host::flavor`). Dev unless the build says otherwise:
    // the native build goes out on Scribe Dev first.
    println!("cargo:rerun-if-env-changed=SCRIBE_NATIVE_FLAVOR");
    let flavor = match std::env::var("SCRIBE_NATIVE_FLAVOR") {
        Ok(flavor) if !flavor.trim().is_empty() => flavor.trim().to_string(),
        _ => "dev".to_string(),
    };
    assert!(
        flavor == "dev" || flavor == "stable",
        "SCRIBE_NATIVE_FLAVOR must be `dev` or `stable`, not `{flavor}`"
    );
    println!("cargo:rustc-env=SCRIBE_NATIVE_FLAVOR={flavor}");
}

/// `[package] version` of a Cargo.toml, read as text (a build script cannot
/// link the crate it builds with).
fn package_version(path: &Path) -> String {
    println!("cargo:rerun-if-changed={}", path.display());
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("{} is readable: {error}", path.display()));
    let mut in_package = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
        } else if in_package
            && let Some(value) = line.strip_prefix("version")
            && let Some(value) = value.trim_start().strip_prefix('=')
        {
            return value.trim().trim_matches('"').to_string();
        }
    }
    panic!("no [package] version in {}", path.display());
}
