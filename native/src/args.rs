//! The shell's own command line. Everything it does not know is left for the
//! engine's remote commands (`scribe-native --data-dir <folder> toggle`).
#![forbid(unsafe_code)]

use std::ffi::OsString;

/// The environment variable that names the data folder when `--data-dir`
/// does not.
pub const DATA_DIR_ENV: &str = "SCRIBE_NATIVE_DATA_DIR";

/// What the shell was started with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Args {
    /// `--data-dir <folder>` or `--data-dir=<folder>`: the folder this copy
    /// keeps everything in (`data_folder`).
    pub data_dir: Option<OsString>,
    /// `--hotkeys`: register the global hotkeys. Off unless asked for, so a
    /// test copy never takes or answers the keys of an installed Scribe.
    pub hotkeys: bool,
    /// `--updates`: the updater acts on this computer, as the Tauri app's
    /// does: the launch check (which installs a newer version when
    /// "Install updates automatically" is on) and the check every six
    /// hours, safe mode after two failed starts in a row, the Updates
    /// card's Install, and starting an update's setup at exit; also the
    /// pre-rebrand migration, whose clean-up deletes the old folder. Off
    /// unless asked for (turned on at the switch), so a test copy never runs
    /// a real signed setup over the installed Scribe or deletes a folder. The start counter itself always runs: it is a file
    /// in this copy's cache folder.
    pub updates: bool,
    /// `--exit-after-ms <n>`: quit through the usual exit path after this
    /// long. For checks that start the shell with nobody at the keyboard.
    pub exit_after_ms: Option<u64>,
    /// `--no-dialog`, or `--exit-after-ms` in any form (even with a value
    /// that cannot be read): nobody is at the keyboard, so the shell must
    /// never wait on a message box.
    pub unattended: bool,
    /// `--proof-screen`: the Stage 1c proof screen (`proof`) is this copy's
    /// window instead of the status window, and closing it destroys it
    /// without ending the shell. For the Windows proofs CI runs
    /// (`scripts/proofs.ps1`).
    pub proof_screen: bool,
    /// `--frame-proof`: the main window also takes requests from a file in
    /// the data folder (`window::REQUEST_FILE`: a theme, a dialog, a size),
    /// for the Stage 3 proofs CI runs (`scripts/frame.ps1`). Nothing else
    /// changes.
    pub frame_proof: bool,
    /// `--unfinished-pages`: a test copy's sidebar also has the pages still
    /// being built (`nav::unfinished`). The installed copy ignores it
    /// (`ThisCopy::unfinished_pages`), so no user meets one.
    pub unfinished_pages: bool,
    /// The program name and every argument the shell does not know, in
    /// order: what the engine's remote commands and the sign-in flag are
    /// read from.
    pub rest: Vec<String>,
}

/// Reads the command line, the program name first (as `std::env::args_os`
/// gives it). An option that lacks its value is ignored.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Args {
    let mut parsed = Args::default();
    let mut args = args.into_iter();
    if let Some(program) = args.next() {
        parsed.rest.push(program.to_string_lossy().into_owned());
    }
    while let Some(arg) = args.next() {
        let text = arg.to_string_lossy();
        if text == "--data-dir" {
            parsed.data_dir = args.next();
        } else if let Some(value) = text.strip_prefix("--data-dir=") {
            parsed.data_dir = Some(OsString::from(value));
        } else if text == "--hotkeys" {
            parsed.hotkeys = true;
        } else if text == "--updates" {
            parsed.updates = true;
        } else if text == "--proof-screen" {
            parsed.proof_screen = true;
        } else if text == "--frame-proof" {
            parsed.frame_proof = true;
        } else if text == "--unfinished-pages" {
            parsed.unfinished_pages = true;
        } else if text == "--no-dialog" {
            parsed.unattended = true;
        } else if text == "--exit-after-ms" {
            parsed.unattended = true;
            parsed.exit_after_ms = args
                .next()
                .and_then(|value| value.to_string_lossy().parse().ok());
        } else if let Some(value) = text.strip_prefix("--exit-after-ms=") {
            parsed.unattended = true;
            parsed.exit_after_ms = value.parse().ok();
        } else {
            parsed.rest.push(text.into_owned());
        }
    }
    parsed
}

/// The environment variable that, when set to anything but empty, keeps the
/// shell from ever showing a message box (as `--no-dialog` does). The
/// shell's own tests set it.
pub const NO_DIALOG_ENV: &str = "SCRIBE_NATIVE_NO_DIALOG";

impl Args {
    /// `--self-test-transcribe <audio.wav> <result.json>`, the release's
    /// install test (`smoke-install` in `.github/workflows/release.yml`), as
    /// the Tauri app takes it: the copy starts as it does for a user (the
    /// installed copy takes the global hotkeys and adds the tray icon, as
    /// the Tauri app's self-test does; only the window stays hidden),
    /// downloads the selected model if it is missing, transcribes the file
    /// through the normal path, writes the outcome as JSON and exits with 0
    /// on a transcript and 1 otherwise (`scribe_core::self_test`). Read from
    /// [`Args::rest`], where it stays, as the Tauri app reads it from the
    /// whole command line; an incomplete flag is no self-test.
    pub fn self_test(&self) -> Option<scribe_core::self_test::SelfTestRequest> {
        scribe_core::self_test::parse_args(self.rest.iter().cloned())
    }

    /// Whether a refusal may be shown in a message box: only when somebody
    /// started the shell by hand. Never with `--no-dialog` or
    /// `--exit-after-ms`, never when [`NO_DIALOG_ENV`] is set, and never on
    /// a CI runner (`CI`, which GitHub Actions sets): a dialog nobody can
    /// close would hang the run.
    pub fn may_show_dialog(&self, env: impl Fn(&str) -> Option<OsString>) -> bool {
        let set = |name: &str| env(name).is_some_and(|value| !value.is_empty());
        !self.unattended && !set(NO_DIALOG_ENV) && !set("CI")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dialog_is_only_for_somebody_at_the_keyboard() {
        let nothing = |_: &str| None;
        assert!(parse_line("scribe-native").may_show_dialog(nothing));
        assert!(parse_line("scribe-native --data-dir /tmp/a --hotkeys").may_show_dialog(nothing));
        for line in [
            "scribe-native --no-dialog",
            "scribe-native --exit-after-ms 3000",
            "scribe-native --exit-after-ms=3000",
            // A value that cannot be read still says nobody is there.
            "scribe-native --exit-after-ms soon",
            "scribe-native --exit-after-ms",
        ] {
            assert!(!parse_line(line).may_show_dialog(nothing), "{line}");
        }
        for name in [NO_DIALOG_ENV, "CI"] {
            let env = |asked: &str| (asked == name).then(|| OsString::from("true"));
            assert!(!parse_line("scribe-native").may_show_dialog(env), "{name}");
            // Set but empty is not set.
            let empty = |asked: &str| (asked == name).then(OsString::new);
            assert!(parse_line("scribe-native").may_show_dialog(empty), "{name}");
        }
        // The flag is the shell's own, not a remote command.
        assert_eq!(
            parse_line("scribe-native --no-dialog").rest,
            ["scribe-native"]
        );
    }

    fn parse_line(line: &str) -> Args {
        parse(line.split_whitespace().map(OsString::from))
    }

    #[test]
    fn the_data_folder_is_read_in_both_forms() {
        assert_eq!(
            parse_line("scribe-native --data-dir /tmp/a").data_dir,
            Some(OsString::from("/tmp/a"))
        );
        assert_eq!(
            parse_line("scribe-native --data-dir=/tmp/b").data_dir,
            Some(OsString::from("/tmp/b"))
        );
        assert_eq!(parse_line("scribe-native").data_dir, None);
        assert_eq!(parse_line("scribe-native --data-dir").data_dir, None);
    }

    #[test]
    fn hotkeys_are_off_unless_asked_for() {
        assert!(!parse_line("scribe-native --data-dir /tmp/a").hotkeys);
        assert!(parse_line("scribe-native --hotkeys --data-dir /tmp/a").hotkeys);
    }

    #[test]
    fn updates_are_off_unless_asked_for() {
        assert!(!parse_line("scribe-native --data-dir /tmp/a --hotkeys").updates);
        let args = parse_line("scribe-native --updates --data-dir /tmp/a toggle");
        assert!(args.updates && !args.hotkeys);
        // The flag is the shell's own, not a remote command.
        assert_eq!(args.rest, ["scribe-native", "toggle"]);
    }

    #[test]
    fn the_proof_screen_is_only_on_request() {
        assert!(!parse_line("scribe-native --data-dir /tmp/a").proof_screen);
        let args = parse_line("scribe-native --proof-screen --data-dir /tmp/a show");
        assert!(args.proof_screen);
        // The flag is the shell's own, not a remote command.
        assert_eq!(args.rest, ["scribe-native", "show"]);
        assert!(!args.frame_proof);
        let args = parse_line("scribe-native --frame-proof --data-dir /tmp/a");
        assert!(args.frame_proof && !args.proof_screen);
        assert_eq!(args.rest, ["scribe-native"]);
    }

    #[test]
    fn unfinished_pages_are_only_on_request() {
        assert!(!parse_line("scribe-native --data-dir /tmp/a --frame-proof").unfinished_pages);
        let args = parse_line("scribe-native --unfinished-pages --data-dir /tmp/a toggle");
        assert!(args.unfinished_pages && !args.frame_proof);
        // The flag is the shell's own, not a remote command.
        assert_eq!(args.rest, ["scribe-native", "toggle"]);
    }

    #[test]
    fn the_exit_timer_is_read_in_both_forms() {
        assert_eq!(
            parse_line("scribe-native --exit-after-ms 1500").exit_after_ms,
            Some(1500)
        );
        assert_eq!(
            parse_line("scribe-native --exit-after-ms=20").exit_after_ms,
            Some(20)
        );
        assert_eq!(
            parse_line("scribe-native --exit-after-ms soon").exit_after_ms,
            None
        );
    }

    #[test]
    fn the_self_test_takes_the_tauri_apps_flag_and_its_two_paths() {
        use std::path::PathBuf;
        // As release.yml's smoke test starts the installed exe.
        let args = parse(
            [
                "C:\\Program Files\\Scribe\\Scribe.exe",
                "--self-test-transcribe",
                "C:\\a b\\jfk.wav",
                "C:\\temp\\scribe-self-test.json",
            ]
            .map(OsString::from),
        );
        let request = args.self_test().expect("a self-test");
        assert_eq!(request.audio, PathBuf::from("C:\\a b\\jfk.wav"));
        assert_eq!(
            request.result,
            PathBuf::from("C:\\temp\\scribe-self-test.json")
        );
        // Not a test copy's flag: the installed exe run this way is still
        // the installed copy, on the real data, as the Tauri app is.
        assert_eq!(args.data_dir, None);
        assert!(!args.proof_screen && !args.frame_proof);
        // Nor a remote command for a running copy.
        assert_eq!(
            scribe_core::remote_command::RemoteCommand::parse(&args.rest),
            None
        );
        // The shell's own flags around it are still the shell's.
        let args =
            parse_line("scribe-native --data-dir /tmp/a --self-test-transcribe a.wav r.json");
        assert_eq!(args.data_dir, Some(OsString::from("/tmp/a")));
        assert_eq!(args.self_test().unwrap().audio, PathBuf::from("a.wav"));
    }

    #[test]
    fn a_plain_or_incomplete_launch_is_no_self_test() {
        for line in [
            "scribe-native",
            "scribe-native --minimized",
            "scribe-native --self-test-transcribe",
            "scribe-native --self-test-transcribe a.wav",
            "scribe-native --self-test-transcribe --minimized r.json",
            "scribe-native toggle",
        ] {
            assert_eq!(parse_line(line).self_test(), None, "{line}");
        }
    }

    #[test]
    fn what_the_shell_does_not_know_is_left_for_the_engine() {
        let args = parse_line("scribe-native --data-dir /tmp/a toggle --hotkeys");
        assert_eq!(args.rest, ["scribe-native", "toggle"]);
        let args = parse_line("scribe-native --minimized");
        assert_eq!(args.rest, ["scribe-native", "--minimized"]);
    }
}
