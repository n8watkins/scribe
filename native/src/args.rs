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
    /// `--exit-after-ms <n>`: quit through the usual exit path after this
    /// long. For checks that start the shell with nobody at the keyboard.
    pub exit_after_ms: Option<u64>,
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
        } else if text == "--exit-after-ms" {
            parsed.exit_after_ms = args
                .next()
                .and_then(|value| value.to_string_lossy().parse().ok());
        } else if let Some(value) = text.strip_prefix("--exit-after-ms=") {
            parsed.exit_after_ms = value.parse().ok();
        } else {
            parsed.rest.push(text.into_owned());
        }
    }
    parsed
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn what_the_shell_does_not_know_is_left_for_the_engine() {
        let args = parse_line("scribe-native --data-dir /tmp/a toggle --hotkeys");
        assert_eq!(args.rest, ["scribe-native", "toggle"]);
        let args = parse_line("scribe-native --minimized");
        assert_eq!(args.rest, ["scribe-native", "--minimized"]);
    }
}
