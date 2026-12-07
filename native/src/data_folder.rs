//! Until the switch, the native shell runs only in a data folder of its own,
//! passed explicitly, never in an installed Scribe's folders: there it would
//! open the user's real database, clips and models beside the shipping app,
//! and both would write the same status and discovery files (Traybay's D33
//! and D47). This is decided before anything is written, the log included.
//!
//! Everything the shell and the engine write goes under the one folder
//! ([`Folders`]), the home folder included, so the dictation-state discovery
//! file (`~/.scribe/control.json`) of an installed Scribe is never touched.
#![forbid(unsafe_code)]

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use scribe_core::{host::Flavor, paths::Paths};

/// The exit code of a copy that refused to start (Traybay's, for the same
/// refusal).
pub const EXIT_REFUSED: i32 = 3;

/// Why the native shell does not start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// No data folder was passed.
    NotGiven,
    /// The folder passed is, is inside, or holds a folder of an installed
    /// Scribe.
    Protected { given: PathBuf, protected: PathBuf },
    /// The installed Scribe's folders could not be worked out, so no folder
    /// can be told apart from them.
    RealFoldersUnknown(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::NotGiven => write!(
                f,
                "the native shell runs only in a data folder of its own until it replaces Scribe: pass --data-dir <an empty folder> or set {} (nothing was started or written)",
                crate::args::DATA_DIR_ENV
            ),
            Refusal::Protected { given, protected } => write!(
                f,
                "the data folder {} overlaps an installed Scribe's folder ({}); the native shell needs a folder of its own (nothing was started or written)",
                given.display(),
                protected.display()
            ),
            Refusal::RealFoldersUnknown(reason) => write!(
                f,
                "the installed Scribe's folders could not be worked out ({reason}), so no data folder can be told apart from them (nothing was started or written)"
            ),
        }
    }
}

impl std::error::Error for Refusal {}

/// Where one copy of the native shell keeps everything, all under `root`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folders {
    root: PathBuf,
}

impl Folders {
    /// The folders under `root`. Only [`choose`] and tests should build one:
    /// it does not check `root`.
    pub fn under(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The folder that was passed, as an absolute path.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The engine's folders: data, cache and logs side by side under the
    /// root, a home folder of its own there too, and the speech engine
    /// binaries looked for beside this program, as in an installed copy.
    pub fn paths(&self) -> Paths {
        let resource_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf));
        Paths::from_parts(
            self.root.join("data"),
            self.root.join("cache"),
            self.root.join("logs"),
            resource_dir,
            Some(self.root.join("home")),
        )
    }
}

/// The data folder to run in, from `--data-dir` (or the environment), or why
/// the shell must not start. `protected` is [`installed_folders`]'s answer.
pub fn choose(
    given: Option<&OsStr>,
    protected: Result<Vec<PathBuf>, String>,
) -> Result<Folders, Refusal> {
    choose_with(given, protected, cfg!(any(windows, target_os = "macos")))
}

/// [`choose`] with the file system's case rule given, so the Windows rule is
/// tested on every system.
fn choose_with(
    given: Option<&OsStr>,
    protected: Result<Vec<PathBuf>, String>,
    ignore_case: bool,
) -> Result<Folders, Refusal> {
    let given = given
        .filter(|value| !value.is_empty())
        .ok_or(Refusal::NotGiven)?;
    let protected = protected.map_err(Refusal::RealFoldersUnknown)?;
    let root = resolved(Path::new(given));
    let root_key = key(&root, ignore_case);
    for folder in protected {
        let folder_key = key(&resolved(&folder), ignore_case);
        if root_key.starts_with(&folder_key) || folder_key.starts_with(&root_key) {
            return Err(Refusal::Protected {
                given: root,
                protected: folder,
            });
        }
    }
    Ok(Folders::under(root))
}

/// Every folder an installed Scribe or Scribe Dev uses on this computer: its
/// data, cache and log folders (`Paths::resolve`, as the Tauri app resolves
/// them), its install folder, and the dictation-state folder in the user's
/// home. An error when the system cannot name them.
pub fn installed_folders() -> Result<Vec<PathBuf>, String> {
    let mut folders = Vec::new();
    for flavor in [Flavor::Stable, Flavor::Dev] {
        let paths = Paths::resolve(flavor.identifier(), flavor.product_name())
            .map_err(|error| error.to_string())?;
        folders.push(paths.data_dir().to_path_buf());
        folders.push(paths.cache_dir().to_path_buf());
        // `<local data>/<identifier>/logs` on Windows and Linux: the folder
        // above it is the app's too.
        folders.push(match paths.log_dir().parent() {
            Some(parent) if parent.ends_with(flavor.identifier()) => parent.to_path_buf(),
            _ => paths.log_dir().to_path_buf(),
        });
        // The NSIS install folder, `%LOCALAPPDATA%\Scribe` (and `Scribe Dev`).
        if let Some(local) = dirs::data_local_dir() {
            folders.push(local.join(flavor.product_name()));
        }
    }
    let home = dirs::home_dir().ok_or("no home folder")?;
    folders.push(home.join(".scribe"));
    Ok(folders)
}

/// `path` as an absolute path, through links as far as it exists: the
/// deepest existing folder is resolved and the rest is kept as written.
fn resolved(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut existing = absolute.as_path();
    let mut rest = Vec::new();
    loop {
        if let Ok(real) = existing.canonicalize() {
            return rest.iter().rev().fold(real, |path, name| path.join(name));
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                existing = parent;
            }
            _ => return absolute,
        }
    }
}

/// A path as the parts two paths are compared by: `.` dropped, `..` applied,
/// and without case where the file system has none.
fn key(path: &Path, ignore_case: bool) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if parts.len() > 1 {
                    parts.pop();
                }
            }
            other => {
                let text = other.as_os_str().to_string_lossy();
                // `C:\` and `\\?\C:\` name one drive.
                let text = text.trim_start_matches(r"\\?\");
                parts.push(if ignore_case {
                    text.to_lowercase()
                } else {
                    text.to_string()
                });
            }
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn real() -> Vec<PathBuf> {
        vec![
            PathBuf::from("/real/roaming/com.natkins.scribe"),
            PathBuf::from("/real/local/com.natkins.scribe"),
            PathBuf::from("/real/local/Scribe Dev"),
            PathBuf::from("/real/home/.scribe"),
        ]
    }

    fn choose_in(given: &str, ignore_case: bool) -> Result<Folders, Refusal> {
        choose_with(Some(OsStr::new(given)), Ok(real()), ignore_case)
    }

    #[test]
    fn no_data_folder_is_refused() {
        assert_eq!(choose(None, Ok(real())), Err(Refusal::NotGiven));
        assert_eq!(
            choose(Some(OsStr::new("")), Ok(real())),
            Err(Refusal::NotGiven)
        );
        let text = Refusal::NotGiven.to_string();
        assert!(text.contains("--data-dir"), "{text}");
        assert!(text.contains(crate::args::DATA_DIR_ENV), "{text}");
    }

    #[test]
    fn an_installed_scribes_folder_is_refused() {
        for given in [
            "/real/roaming/com.natkins.scribe",
            "/real/roaming/com.natkins.scribe/",
            "/real/local/com.natkins.scribe",
            "/real/local/Scribe Dev",
            "/real/home/.scribe",
        ] {
            assert!(
                matches!(choose_in(given, false), Err(Refusal::Protected { .. })),
                "{given}"
            );
        }
    }

    #[test]
    fn a_folder_inside_an_installed_scribes_folder_is_refused() {
        for given in [
            "/real/roaming/com.natkins.scribe/models",
            "/real/local/com.natkins.scribe/logs",
            "/real/local/Scribe Dev/trial/deeper",
        ] {
            assert!(
                matches!(choose_in(given, false), Err(Refusal::Protected { .. })),
                "{given}"
            );
        }
    }

    #[test]
    fn a_folder_that_holds_an_installed_scribes_folder_is_refused() {
        for given in ["/real/roaming", "/real/home", "/real", "/"] {
            assert!(
                matches!(choose_in(given, false), Err(Refusal::Protected { .. })),
                "{given}"
            );
        }
    }

    #[test]
    fn another_spelling_of_the_same_folder_is_refused() {
        for given in [
            "/real/roaming/other/../com.natkins.scribe",
            "/real/./roaming/com.natkins.scribe/.",
        ] {
            assert!(
                matches!(choose_in(given, false), Err(Refusal::Protected { .. })),
                "{given}"
            );
        }
    }

    #[test]
    fn case_does_not_hide_the_folder_where_the_file_system_has_none() {
        let given = "/REAL/Roaming/COM.NATKINS.SCRIBE";
        assert!(matches!(
            choose_in(given, true),
            Err(Refusal::Protected { .. })
        ));
        // Where case matters it is another folder.
        assert!(choose_in(given, false).is_ok());
    }

    #[test]
    fn an_existing_folder_is_refused_through_a_link_free_spelling() {
        let dir = tempfile::tempdir().unwrap();
        let protected = dir.path().join("installed");
        std::fs::create_dir_all(protected.join("sub")).unwrap();
        let roundabout = protected.join("sub").join("..");
        let got = choose_with(
            Some(roundabout.as_os_str()),
            Ok(vec![protected.clone()]),
            false,
        );
        assert!(matches!(got, Err(Refusal::Protected { .. })), "{got:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_into_an_installed_scribes_folder_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let protected = dir.path().join("installed");
        std::fs::create_dir_all(&protected).unwrap();
        let link = dir.path().join("looks-harmless");
        std::os::unix::fs::symlink(&protected, &link).unwrap();
        let got = choose_with(Some(link.as_os_str()), Ok(vec![protected]), false);
        assert!(matches!(got, Err(Refusal::Protected { .. })), "{got:?}");
        // A folder that does not exist yet, under the link, as well.
        let under = link.join("new");
        let got = choose_with(
            Some(under.as_os_str()),
            Ok(vec![dir.path().join("installed")]),
            false,
        );
        assert!(matches!(got, Err(Refusal::Protected { .. })), "{got:?}");
    }

    #[test]
    fn unknown_installed_folders_refuse_every_folder() {
        let got = choose(Some(OsStr::new("/tmp/own")), Err("no home folder".into()));
        assert_eq!(
            got,
            Err(Refusal::RealFoldersUnknown("no home folder".into()))
        );
    }

    #[test]
    fn a_folder_of_its_own_is_used_as_an_absolute_path() {
        let folders = choose_in("own-folder", false).unwrap();
        assert!(folders.root().is_absolute(), "{:?}", folders.root());
        assert!(folders.root().ends_with("own-folder"));
        // A sibling whose name only starts like a protected one is its own.
        assert!(choose_in("/real/roaming/com.natkins.scribe-trial", false).is_ok());
    }

    #[test]
    fn everything_lives_under_the_one_folder() {
        let folders = Folders::under("/tmp/own");
        let paths = folders.paths();
        for folder in [
            paths.data_dir(),
            paths.cache_dir(),
            paths.log_dir(),
            paths.home_dir().unwrap(),
        ] {
            assert!(folder.starts_with("/tmp/own"), "{folder:?}");
        }
    }

    /// The real list, on this computer: both flavors' folders and the
    /// dictation-state folder, and each of them is refused.
    #[test]
    fn this_computers_installed_folders_are_refused() {
        let folders = installed_folders().expect("this computer has a home folder");
        for identifier in ["com.natkins.scribe", "com.natkins.scribe.dev"] {
            assert!(
                folders.iter().any(|folder| folder.ends_with(identifier)),
                "{identifier}: {folders:?}"
            );
        }
        assert!(folders.iter().any(|folder| folder.ends_with("Scribe Dev")));
        assert!(folders.iter().any(|folder| folder.ends_with(".scribe")));
        for folder in &folders {
            let got = choose(Some(folder.as_os_str()), Ok(folders.clone()));
            assert!(matches!(got, Err(Refusal::Protected { .. })), "{folder:?}");
            let inside = folder.join("inside");
            let got = choose(Some(inside.as_os_str()), Ok(folders.clone()));
            assert!(matches!(got, Err(Refusal::Protected { .. })), "{inside:?}");
        }
        // A temporary folder is none of them.
        let dir = tempfile::tempdir().unwrap();
        assert!(choose(Some(dir.path().as_os_str()), Ok(folders)).is_ok());
    }
}
