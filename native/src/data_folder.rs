//! Where this copy keeps its data, decided before anything is written, the
//! log included ([`for_copy`]).
//!
//! The installed copy (`this_copy`, the exe an installer put in place, run
//! plainly) runs in the installed Scribe's own folders for its flavor,
//! exactly as the Tauri app resolves them (`Paths::resolve`): it is Scribe.
//!
//! Every other copy (a development build, a copied or portable exe, a proof,
//! a run with a data folder of its own) runs only in a data folder of its
//! own, passed explicitly, never in an installed Scribe's folders: there it
//! would open the user's real database, clips and models beside the
//! installed app, and both would write the same status and discovery files
//! (Traybay's D33 and D47). Everything such a copy writes goes under the one
//! folder ([`Folders`]), the home folder included, so the dictation-state
//! discovery file (`~/.scribe/control.json`) of an installed Scribe is never
//! touched.
#![forbid(unsafe_code)]

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use scribe_core::{host::Flavor, paths::Paths};

use crate::this_copy::ThisCopy;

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
    /// The folder is written in a form whose real place cannot be compared
    /// with an installed Scribe's folders (Windows: a network share, a
    /// device path, a file stream).
    Unsupported { given: PathBuf, why: &'static str },
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // The first line is for anyone: what happened and what to do.
            // The developer's hint comes after it.
            Refusal::NotGiven => write!(
                f,
                "this copy of Scribe is not the one an installer put in place, so it did not open your Scribe data (nothing was started or written). To use Scribe, install it again from {}\n\nFor developers: to run this copy in a data folder of its own, pass --data-dir <an empty folder> or set {}",
                scribe_core::updates::RELEASES_PAGE_URL,
                crate::args::DATA_DIR_ENV
            ),
            Refusal::Protected { given, protected } => write!(
                f,
                "the data folder {} overlaps an installed Scribe's folder ({}); the native shell needs a folder of its own (nothing was started or written)",
                given.display(),
                protected.display()
            ),
            Refusal::Unsupported { given, why } => write!(
                f,
                "the data folder {} cannot be used: {why}; pass a plain folder on a local drive (nothing was started or written)",
                given.display()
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
    /// The installed Scribe's own folders, in place of `root`'s (the
    /// installed copy, [`for_copy`]).
    installed: Option<Paths>,
}

impl Folders {
    /// The folders under `root`. Only [`choose`] and tests should build one:
    /// it does not check `root`.
    pub fn under(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            installed: None,
        }
    }

    /// The folder that was passed, as an absolute path; in the installed
    /// Scribe's folders, its data folder.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The engine's folders: data, cache and logs side by side under the
    /// root, a home folder of its own there too, and the speech engine
    /// binaries looked for beside this program, as in an installed copy.
    /// In the installed Scribe's folders, exactly the Tauri app's.
    pub fn paths(&self) -> Paths {
        if let Some(paths) = &self.installed {
            return paths.clone();
        }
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

/// The folders this copy runs in, or why it must not start: the installed
/// copy runs in the installed Scribe's own folders for `flavor`
/// ([`installed`]); any other copy in the data folder `given` by
/// `--data-dir` (or the environment), checked by [`choose`] against
/// `protected` ([`installed_folders`], read only for such a copy).
///
/// The installed copy is never given a folder (`ThisCopy::decide` makes any
/// run with one a test copy), so `given` is not read for it.
pub fn for_copy(
    copy: ThisCopy,
    flavor: Flavor,
    given: Option<&OsStr>,
    protected: impl FnOnce() -> Result<Vec<PathBuf>, String>,
) -> Result<Folders, Refusal> {
    match copy {
        ThisCopy::Installed => installed(flavor),
        ThisCopy::Test => choose(given, protected()),
    }
}

/// A test copy's data folder, from `--data-dir` (or the environment), or
/// why the shell must not start. `protected` is [`installed_folders`]'s
/// answer.
pub fn choose(
    given: Option<&OsStr>,
    protected: Result<Vec<PathBuf>, String>,
) -> Result<Folders, Refusal> {
    choose_with(given, protected, cfg!(any(windows, target_os = "macos")))
}

/// The installed copy's folders: the installed Scribe's own for `flavor`,
/// exactly as the Tauri app resolves them (`Paths::resolve`), so the native
/// exe an update put in place runs on the user's real data, as Traybay's
/// D47 did for the exe an installer recorded.
fn installed(flavor: Flavor) -> Result<Folders, Refusal> {
    let paths = Paths::resolve(flavor.identifier(), flavor.product_name())
        .map_err(|error| Refusal::RealFoldersUnknown(error.to_string()))?;
    Ok(Folders {
        root: paths.data_dir().to_path_buf(),
        installed: Some(paths),
    })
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
    // The folder as written, absolute and tidy: what the engine is given.
    let root = lexical(&std::path::absolute(Path::new(given)).unwrap_or_else(|_| given.into()));
    // Refused by its text alone, before the file system (or a network
    // share) is asked anything about it.
    if cfg!(windows)
        && let Some(why) = unsupported_windows_path(&root.to_string_lossy())
    {
        return Err(Refusal::Unsupported { given: root, why });
    }
    // The folder through links: what is compared. A link or a mapped drive
    // can still lead to a share, which Windows then answers as `\\?\UNC\`.
    let real = resolved(&root);
    if cfg!(windows)
        && let Some(why) = unsupported_windows_path(&real.to_string_lossy())
    {
        return Err(Refusal::Unsupported { given: root, why });
    }
    let root_key = key(&real, ignore_case);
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

/// Why a Windows path cannot be a data folder, if it cannot: anything but a
/// plain path on a drive letter. A network share (`\\server\share`, also as
/// `\\?\UNC\`), a device path (`\\.\`), a volume or object path (`\\?\Volume{..}`,
/// `\\?\GLOBALROOT`) can each name an installed Scribe's folder in a spelling
/// the comparison in [`choose`] does not see through, and a `:` after the
/// drive letter names a file stream, not a folder. `\\?\C:\..`, which Windows
/// itself answers for a resolved path, is a drive letter path.
///
/// Reads the text, so it is tested on every system.
fn unsupported_windows_path(text: &str) -> Option<&'static str> {
    let text = text.replace('/', "\\");
    let on_drive = |rest: &str| {
        let bytes = rest.as_bytes();
        bytes.len() >= 2
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes.len() == 2 || bytes[2] == b'\\')
    };
    let rest = if let Some(rest) = text.strip_prefix(r"\\?\") {
        if !on_drive(rest) {
            return Some("it is a \\\\?\\ path that is not on a drive letter");
        }
        rest
    } else if text.starts_with(r"\\.\") {
        return Some("it is a device path");
    } else if text.starts_with(r"\\") {
        return Some("it is on a network share");
    } else {
        text.as_str()
    };
    let after_drive = if on_drive(rest) { &rest[2..] } else { rest };
    if after_drive.contains(':') {
        return Some("it has a `:` after the drive letter (a file stream)");
    }
    None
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
    // The app's folders from before the rebrand (LocalDictate), which an
    // installed Scribe still reads at startup to carry old data over.
    if let Some(roaming) = dirs::data_dir() {
        folders.push(roaming.join("com.natkins.localdictate"));
        folders.push(roaming.join("com.natkins.localdictate.dev"));
    }
    let home = dirs::home_dir().ok_or("no home folder")?;
    folders.push(home.join(".scribe"));
    Ok(folders)
}

/// `path` as an absolute path, through links as far as it exists. A path
/// that exists is resolved by the system. Otherwise `.` and `..` are applied
/// to the text first (a `..` after a folder that does not exist cannot be
/// walked), then the deepest existing folder is resolved and the rest is
/// kept as written.
fn resolved(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    if let Ok(real) = absolute.canonicalize() {
        return real;
    }
    let tidy = lexical(&absolute);
    let mut existing = tidy.as_path();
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
            _ => return tidy,
        }
    }
}

/// `path` with `.` dropped and `..` applied to the text, never above the
/// root.
fn lexical(path: &Path) -> PathBuf {
    let mut tidy = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(tidy.components().next_back(), Some(Component::Normal(_))) {
                    tidy.pop();
                }
            }
            other => tidy.push(other.as_os_str()),
        }
    }
    tidy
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

    /// A test path that starts at the root, on a drive letter on Windows:
    /// there `/real` alone would mean "on the current drive", which is a
    /// network share when the tests are built from one.
    fn rooted(path: &str) -> String {
        if cfg!(windows) && path.starts_with('/') {
            format!("C:{path}")
        } else {
            path.to_string()
        }
    }

    fn real() -> Vec<PathBuf> {
        [
            "/real/roaming/com.natkins.scribe",
            "/real/local/com.natkins.scribe",
            "/real/local/Scribe Dev",
            "/real/home/.scribe",
        ]
        .iter()
        .map(|path| PathBuf::from(rooted(path)))
        .collect()
    }

    fn choose_in(given: &str, ignore_case: bool) -> Result<Folders, Refusal> {
        choose_with(Some(OsStr::new(&rooted(given))), Ok(real()), ignore_case)
    }

    #[test]
    fn no_data_folder_is_refused() {
        assert_eq!(choose(None, Ok(real())), Err(Refusal::NotGiven));
        assert_eq!(
            choose(Some(OsStr::new("")), Ok(real())),
            Err(Refusal::NotGiven)
        );
        let text = Refusal::NotGiven.to_string();
        // Plain words first: what happened and where to get Scribe again,
        // no flags; the developer's hint after it.
        let (first, rest) = text.split_once('\n').expect("two parts");
        assert!(
            first.contains(scribe_core::updates::RELEASES_PAGE_URL),
            "{first}"
        );
        assert!(first.contains("install it again"), "{first}");
        assert!(
            !first.contains("--") && !first.contains("SCRIBE_"),
            "{first}"
        );
        assert!(rest.contains("--data-dir"), "{rest}");
        assert!(rest.contains(crate::args::DATA_DIR_ENV), "{rest}");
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

    /// `..` after a folder that does not exist cannot be walked by the
    /// system, so it is applied to the text first; the link after it is then
    /// still resolved.
    #[cfg(unix)]
    #[test]
    fn a_link_after_a_dot_dot_through_a_missing_folder_is_resolved() {
        let dir = tempfile::tempdir().unwrap();
        let protected = dir.path().join("installed");
        std::fs::create_dir_all(&protected).unwrap();
        let link = dir.path().join("looks-harmless");
        std::os::unix::fs::symlink(&protected, &link).unwrap();
        for given in [
            dir.path().join("missing/../looks-harmless"),
            dir.path().join("missing/../looks-harmless/new"),
            dir.path().join("missing/deeper/../../looks-harmless/./new"),
        ] {
            let got = choose_with(Some(given.as_os_str()), Ok(vec![protected.clone()]), false);
            assert!(
                matches!(got, Err(Refusal::Protected { .. })),
                "{given:?}: {got:?}"
            );
        }
        // The same spelling next to the link is a folder of its own, and the
        // engine is given it tidied.
        let own = dir.path().join("missing/../own");
        let folders = choose_with(Some(own.as_os_str()), Ok(vec![protected]), false).unwrap();
        assert!(folders.root().ends_with("own"));
        assert!(!folders.root().to_string_lossy().contains(".."));
    }

    #[test]
    fn dot_dot_never_climbs_above_the_root() {
        assert_eq!(lexical(Path::new("/a/../../b/./c/..")), Path::new("/b"));
        assert_eq!(lexical(Path::new("/..")), Path::new("/"));
    }

    #[test]
    fn only_a_plain_path_on_a_drive_letter_is_a_windows_data_folder() {
        for refused in [
            // Network shares, however they are written.
            r"\\server\share\scribe",
            r"//server/share/scribe",
            r"\\localhost\C$\Users\you\AppData\Roaming\com.natkins.scribe",
            r"\\wsl.localhost\Ubuntu\home\you\scribe",
            r"\\?\UNC\server\share\scribe",
            r"\\?\unc\localhost\C$\Users\you",
            // Device paths.
            r"\\.\C:\Users\you\scribe",
            r"\\.\PhysicalDrive0",
            r"\\.\pipe\scribe",
            // Verbatim paths that are not a disk.
            r"\\?\Volume{b75e2c83-0000-0000-0000-602f00000000}\scribe",
            r"\\?\GLOBALROOT\Device\HarddiskVolume3\Users\you",
            r"\\?\C:scribe",
            // A file stream.
            r"C:\Users\you\scribe:hidden",
            r"C:\Users\you\AppData\Roaming\com.natkins.scribe::$DATA",
            r"\\?\C:\Users\you\scribe:hidden\data",
            r"C:/Users/you/scribe:hidden",
        ] {
            assert!(
                unsupported_windows_path(refused).is_some(),
                "{refused} was allowed"
            );
        }
        for allowed in [
            r"C:\Users\you\scribe-trial",
            r"c:\scribe trial",
            r"D:\",
            r"C:/Users/you/scribe-trial",
            // What Windows answers for a resolved path.
            r"\\?\C:\Users\you\scribe-trial",
        ] {
            assert_eq!(unsupported_windows_path(allowed), None, "{allowed}");
        }
    }

    /// On Windows itself the rule is applied by `choose`.
    #[cfg(windows)]
    #[test]
    fn a_share_or_a_stream_is_refused_on_windows() {
        for given in [
            r"\\localhost\C$\scribe-trial",
            r"\\?\UNC\localhost\C$\scribe-trial",
            r"\\.\C:\scribe-trial",
            r"C:\scribe-trial:stream",
        ] {
            let got = choose(Some(OsStr::new(given)), Ok(real()));
            assert!(
                matches!(got, Err(Refusal::Unsupported { .. })),
                "{given}: {got:?}"
            );
        }
        let text = choose(Some(OsStr::new(r"\\server\share\x")), Ok(real()))
            .unwrap_err()
            .to_string();
        assert!(text.contains("network share"), "{text}");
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
        // A relative path is taken from the current folder (unless the tests
        // themselves run from a network share on Windows, which is refused).
        let here = std::env::current_dir().unwrap();
        if !cfg!(windows) || unsupported_windows_path(&here.to_string_lossy()).is_none() {
            let folders = choose_in("own-folder", false).unwrap();
            assert!(folders.root().is_absolute(), "{:?}", folders.root());
            assert!(folders.root().ends_with("own-folder"));
        }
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
        for old in ["com.natkins.localdictate", "com.natkins.localdictate.dev"] {
            assert!(
                folders.iter().any(|folder| folder.ends_with(old)),
                "{old}: {folders:?}"
            );
        }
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

    /// The installed copy runs in the installed Scribe's own folders for its
    /// flavor, exactly as the Tauri app resolves them, without reading the
    /// protected list (which names those very folders).
    #[test]
    fn the_installed_copy_runs_in_the_installed_scribes_folders() {
        for flavor in [Flavor::Stable, Flavor::Dev] {
            let installed = Paths::resolve(flavor.identifier(), flavor.product_name()).unwrap();
            let folders = for_copy(ThisCopy::Installed, flavor, None, || {
                panic!("the installed copy read the protected folders")
            })
            .unwrap();
            assert_eq!(folders.paths(), installed);
            assert_eq!(folders.root(), installed.data_dir());
        }
    }

    /// A test copy (a development build, a copied exe, a proof, any run with
    /// a data folder of its own) is exactly as before the switch: no folder
    /// refuses, an installed Scribe's folder refuses, a folder of its own is
    /// used, and everything stays under it.
    #[test]
    fn a_test_copy_keeps_a_data_folder_of_its_own() {
        let flavor = Flavor::Stable;
        for given in [None, Some(OsStr::new(""))] {
            assert_eq!(
                for_copy(ThisCopy::Test, flavor, given, || Ok(real())),
                Err(Refusal::NotGiven)
            );
        }
        let protected = rooted("/real/roaming/com.natkins.scribe");
        assert!(matches!(
            for_copy(ThisCopy::Test, flavor, Some(OsStr::new(&protected)), || {
                Ok(real())
            }),
            Err(Refusal::Protected { .. })
        ));
        let dir = tempfile::tempdir().unwrap();
        let folders = for_copy(ThisCopy::Test, flavor, Some(dir.path().as_os_str()), || {
            Ok(real())
        })
        .unwrap();
        let installed = Paths::resolve(flavor.identifier(), flavor.product_name()).unwrap();
        assert_ne!(folders.paths(), installed);
        assert!(folders.paths().data_dir().starts_with(folders.root()));
    }

    /// The whole rule, as `main` runs it: this test binary (no installer
    /// recorded its folder, on any system) is a test copy, so with no
    /// folder it refuses, even run plainly.
    #[test]
    fn this_test_binary_run_plainly_refuses() {
        let args = crate::args::Args::default();
        for flavor in [Flavor::Stable, Flavor::Dev] {
            let copy = ThisCopy::of_this_exe(flavor, &args);
            assert_eq!(
                for_copy(copy, flavor, None, || Ok(real())),
                Err(Refusal::NotGiven)
            );
        }
    }
}
