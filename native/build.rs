use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=ui");
    // Debug and test builds keep each element's name and type, which the
    // window test reads (`tests/window.rs`); release builds do not.
    let debug = std::env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_some();
    let config = || slint_build::CompilerConfiguration::new().with_debug_info(debug);
    // The update screens (Stage 5) are in `shell.slint`'s unit: the frame
    // places them, so they share its types (`update_ui` in src/lib.rs names
    // them). The golden pictures' bundled fonts are a unit of their own,
    // included by hand (`update_fonts`): Slint's build step names only the
    // last unit it compiled to `include_modules!`, so it goes first. The
    // tests turn its feature on for themselves (Cargo.toml,
    // dev-dependencies); the shipped shell carries no font.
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

    // The names in the exe's version information, read from the Tauri
    // configs today's exe is built from, so the two cannot drift. Both
    // flavors' are exported for `tests/exe_names.rs`, which checks them
    // against the names the shell runs under.
    let names = ExeNames::read(&manifest_dir.join("../app/src-tauri"));
    println!(
        "cargo:rustc-env=SCRIBE_NATIVE_EXE_PRODUCT_STABLE={}",
        names.stable
    );
    println!(
        "cargo:rustc-env=SCRIBE_NATIVE_EXE_PRODUCT_DEV={}",
        names.dev
    );
    println!(
        "cargo:rustc-env=SCRIBE_NATIVE_EXE_PUBLISHER={}",
        names.publisher
    );

    // The Windows exe's own resources and C runtime, as tauri-build gives
    // the Tauri app's `Scribe.exe`, so the installer, the updater and
    // Windows see the same product. The shell's exe only: the tests and the
    // proof programs (`src/bin`) are left as they were.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_exe(&manifest_dir, &version, &flavor, &names);
    }
}

/// The product names and the publisher today's exe carries: tauri.conf.json's
/// `productName` (stable) and `bundle.publisher`, and
/// tauri.dev-flavor.conf.json's `productName` (Dev).
struct ExeNames {
    stable: String,
    dev: String,
    publisher: String,
}

impl ExeNames {
    fn read(tauri_dir: &Path) -> Self {
        let conf = read_json(&tauri_dir.join("tauri.conf.json"));
        let dev_conf = read_json(&tauri_dir.join("tauri.dev-flavor.conf.json"));
        Self {
            stable: json_string(&conf, &["productName"], "tauri.conf.json"),
            dev: json_string(&dev_conf, &["productName"], "tauri.dev-flavor.conf.json"),
            publisher: json_string(&conf, &["bundle", "publisher"], "tauri.conf.json"),
        }
    }
}

fn read_json(path: &Path) -> serde_json::Value {
    println!("cargo:rerun-if-changed={}", path.display());
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("{} is readable: {error}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("{} is JSON: {error}", path.display()))
}

/// A string at `keys` that is plain text (it goes into a resource script
/// between quotes).
fn json_string(value: &serde_json::Value, keys: &[&str], file: &str) -> String {
    let text = keys
        .iter()
        .try_fold(value, |value, key| value.get(key))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_else(|| panic!("{file} has no string {}", keys.join(".")));
    assert!(
        !text.trim().is_empty()
            && !text.contains(['"', '\\'])
            && !text.chars().any(char::is_control),
        "{file}'s {} `{text}` is not a plain name",
        keys.join(".")
    );
    text.to_string()
}

/// The shell's binary, the one exe the resources and the C runtime rule
/// below go into.
const SHELL_BIN: &str = "scribe-native";

/// Embeds the version information, the icon and the application manifest
/// into the shell's exe, and links the Visual C++ runtime into it.
///
/// The version information has the fields tauri-build 2.7 writes into
/// today's `Scribe.exe` (`tauri_build::try_build`, from `tauri.conf.json`):
/// ProductName and FileDescription are the product name, CompanyName the
/// publisher, FileVersion and ProductVersion the version as written, and the
/// numeric versions major.minor.patch.build. No copyright: Scribe's config
/// sets none. InternalName (`scribe-native`), which today's exe lacks, tells
/// a test the native exe apart from the Tauri one of the same name.
///
/// The icon is today's (`app/src-tauri/icons/icon.ico`), under the resource
/// id Tauri gives it (`WINDOWS_APP_ICON_RESOURCE_ID`, 32512).
///
/// The manifest (`windows/scribe.exe.manifest`) has today's Common Controls
/// v6 dependency, and adds what Tauri's leaves to code: per-monitor DPI
/// awareness v2 (winit asks for it at run time too, which the manifest makes
/// a no-op), an explicit `asInvoker`, which is what an x64 exe with no
/// requested level runs as, and the segment heap, which gives freed memory
/// back to the system (the classic heap kept it committed).
fn windows_exe(manifest_dir: &Path, version: &str, flavor: &str, names: &ExeNames) {
    let icon = manifest_dir.join("../app/src-tauri/icons/icon.ico");
    let manifest = manifest_dir.join("windows/scribe.exe.manifest");
    println!("cargo:rerun-if-changed={}", icon.display());
    println!("cargo:rerun-if-changed={}", manifest.display());
    let icon = icon
        .canonicalize()
        .unwrap_or_else(|error| panic!("{} exists: {error}", icon.display()));
    let manifest = manifest
        .canonicalize()
        .unwrap_or_else(|error| panic!("{} exists: {error}", manifest.display()));

    let product = if flavor == "stable" {
        &names.stable
    } else {
        &names.dev
    };
    let [major, minor, patch, build] = numeric_version(version);
    let rc = format!(
        r#"#pragma code_page(65001)
1 VERSIONINFO
FILEVERSION {major},{minor},{patch},{build}
PRODUCTVERSION {major},{minor},{patch},{build}
FILEFLAGSMASK 0x3F
FILEFLAGS 0x0
FILEOS 0x40004
FILETYPE 0x1
FILESUBTYPE 0x0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "{company}"
      VALUE "FileDescription", "{product}"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "{SHELL_BIN}"
      VALUE "ProductName", "{product}"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 0x04B0
  END
END
32512 ICON "{icon}"
1 24 "{manifest}"
"#,
        company = names.publisher,
        icon = rc_path(&icon),
        manifest = rc_path(&manifest),
    );
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("scribe-native.rc");
    std::fs::write(&out, rc).expect("the resource script is written");
    embed_resource::compile_for(&out, [SHELL_BIN], embed_resource::NONE)
        .manifest_required()
        .expect("the Windows resources compile");

    // Today's exe links the Visual C++ runtime statically and the Universal
    // CRT dynamically (tauri-build's `static_vcruntime::metabuild`, Tauri's
    // default `staticVCRuntime`), so it starts on a PC without the Visual
    // C++ Redistributable; neither installer ships one. The same link
    // arguments as static_vcruntime 3.0.0, for the shell's exe only.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        for arg in [
            "/NODEFAULTLIB:libvcruntimed.lib",
            "/NODEFAULTLIB:vcruntime.lib",
            "/NODEFAULTLIB:vcruntimed.lib",
            "/NODEFAULTLIB:libcmtd.lib",
            "/NODEFAULTLIB:msvcrt.lib",
            "/NODEFAULTLIB:msvcrtd.lib",
            "/NODEFAULTLIB:libucrt.lib",
            "/NODEFAULTLIB:libucrtd.lib",
            "/DEFAULTLIB:libcmt.lib",
            "/DEFAULTLIB:libvcruntime.lib",
            "/DEFAULTLIB:ucrt.lib",
        ] {
            println!("cargo:rustc-link-arg-bin={SHELL_BIN}={arg}");
        }
    }
}

/// A version's four numbers as tauri-build writes them
/// (`to_winres_version`): major, minor, patch, and the build metadata when
/// it is a number; a pre-release (`0.18.0-rc.1`, `0.16.4-57`) adds nothing.
fn numeric_version(version: &str) -> [u16; 4] {
    let (core, build) = match version.split_once('+') {
        Some((core, build)) => (core, build.parse().unwrap_or(0)),
        None => (version, 0),
    };
    let core = core.split('-').next().unwrap_or(core);
    let mut parts = core.split('.').map(|part| {
        part.parse::<u16>()
            .unwrap_or_else(|_| panic!("`{version}` is not a version like 0.20.0"))
    });
    let mut next = || parts.next().unwrap_or(0);
    [next(), next(), next(), build]
}

/// A path as a resource script string: backslashes doubled, without the
/// `\\?\` prefix `canonicalize` gives on Windows (rc.exe does not take it).
fn rc_path(path: &Path) -> String {
    let text = path.display().to_string();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    text.replace('\\', r"\\")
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
