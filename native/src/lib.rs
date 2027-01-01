//! Scribe's native shell: the real engine (`crates/scribe-core`) and the
//! desktop pieces (`crates/scribe-desktop`) under a Slint window, with no
//! Tauri and no web view. Windows only; it compiles elsewhere so its tests
//! run there. Nothing here ships yet (`native/README.md`).
//!
//! The crate denies unsafe code and each of its own modules forbids it,
//! except `win` (the Windows calls) and Slint's generated `ui`.

pub mod args;
pub mod clock;
pub mod data_folder;
pub mod demo_text;
pub mod engine;
pub mod floating;
pub mod friendly_error;
pub mod glyph_warm;
pub mod heap;
pub mod host;
pub mod jobs;
pub mod made_up;
pub mod mark_window;
pub mod nav;
pub mod on_screen;
pub mod pages;
pub mod pill;
pub mod pill_window;
pub mod place;
pub mod placement;
pub mod proof;
pub mod question_window;
pub mod settings_search;
pub mod shutdown;
pub mod start_failure;
pub mod state;
pub mod this_copy;
pub mod toasts;
#[cfg(windows)]
pub mod tray;
pub mod tray_menu;
pub mod tray_picture;
pub mod wave;
#[cfg(windows)]
pub mod win;
pub mod window;

/// Slint's generated code for `ui/shell.slint` (the main window, the
/// Stage 1c proof screen, the pill, the listening mark, its question and
/// the update screens), in a module of its own.
pub mod ui {
    slint::include_modules!();
}

/// The update screens' part of [`ui`] (Stage 5): what they are handed, and
/// the window that shows them on their own. The main window places the same
/// components (`ui/frame/slots.slint`).
pub mod update_ui {
    pub use crate::ui::{
        BannerState, CustomColors, NoteKind, NoteLine, NoteLinks, NoteRun, NoteRunKind, NoteWord,
        OverlayPhase, OverlayState, PanelState, Theme, ThemeName, UpdateAction, UpdateProofWindow,
    };
}

/// The bundled fonts of the update screens' golden pictures.
#[cfg(feature = "update-pictures")]
pub mod update_fonts {
    include!(concat!(env!("OUT_DIR"), "/fonts.rs"));
}

pub mod update_view;

/// The single-copy name for a data folder: one per folder, so two test
/// copies never meet, and never an installed Scribe's (`<identifier>-sim`
/// and the like are built from the bare identifier).
pub fn instance_identifier(flavor: scribe_core::host::Flavor, root: &std::path::Path) -> String {
    let key = root.to_string_lossy().to_lowercase();
    // FNV-1a, 64 bit: stable across runs and builds, which a hasher from
    // the standard library does not promise.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in key.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{}.native.n{hash:016x}", flavor.identifier())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use scribe_core::host::Flavor;

    use super::*;

    #[test]
    fn each_data_folder_has_its_own_single_copy_name() {
        let a = instance_identifier(Flavor::Dev, Path::new("/tmp/scribe-a"));
        let b = instance_identifier(Flavor::Dev, Path::new("/tmp/scribe-b"));
        assert_ne!(a, b);
        assert_eq!(
            a,
            instance_identifier(Flavor::Dev, Path::new("/tmp/scribe-a"))
        );
        // Windows paths have no case.
        assert_eq!(
            a,
            instance_identifier(Flavor::Dev, Path::new("/TMP/Scribe-A"))
        );
        assert_ne!(
            a,
            instance_identifier(Flavor::Stable, Path::new("/tmp/scribe-a"))
        );
    }

    #[test]
    fn the_name_is_never_an_installed_scribes() {
        for flavor in [Flavor::Stable, Flavor::Dev] {
            let name = instance_identifier(flavor, Path::new("/tmp/scribe-a"));
            assert_ne!(name, flavor.identifier());
            assert!(name.starts_with(&format!("{}.native.n", flavor.identifier())));
            // A D-Bus name on Linux: no element may start with a digit.
            assert!(
                name.split('.')
                    .all(|part| !part.starts_with(|c: char| c.is_ascii_digit())),
                "{name}"
            );
        }
        // Stable's name must not look like Dev's flavor to the engine.
        let stable = instance_identifier(Flavor::Stable, Path::new("/tmp/scribe-a"));
        assert!(!stable.ends_with(".dev"));
    }
}
