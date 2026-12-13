//! Compiles the shell's own Slint (`native/ui/shell.slint`, through
//! `ui/demo.slint`, which adds only the bundled fonts) for the browser, as
//! the shell's `build.rs` compiles it, and hands the demo Scribe's version.

use std::path::{Path, PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let version = package_version(&manifest_dir.join("../../crates/scribe-core/Cargo.toml"));
    println!("cargo:rustc-env=SCRIBE_NATIVE_VERSION={version}");

    // Only the wasm build draws anything; on any other target the crate is
    // empty (Cargo.toml).
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        println!("cargo:rerun-if-changed=ui");
        println!("cargo:rerun-if-changed=../ui");
        slint_build::compile_with_config(
            "ui/demo.slint",
            slint_build::CompilerConfiguration::new(),
        )
        .expect("the shell's Slint compiles");
    }
}

/// `[package] version` of a Cargo.toml, read as text (the shell's
/// `build.rs` reads it the same way).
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
