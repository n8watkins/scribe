//! The setup texts ("Copy setup"): what the user pastes so that an
//! assistant starts `scribe-mcp.exe` with its key (`docs/ASSISTANT-ACCESS.md`,
//! section 7). Each holds the key, so none is logged, shown or kept.
#![forbid(unsafe_code)]

/// The program's file name, beside `Scribe.exe`.
pub const PROGRAM: &str = "scribe-mcp.exe";

// The names `scribe-mcp` reads (`scribe_assistant_wire`, a crate only the
// engine and the program use).
const KEY_VARIABLE: &str = "SCRIBE_ASSISTANT_KEY";
const COPY_VARIABLE: &str = "SCRIBE_ASSISTANT_COPY";
/// The copy the program looks for when no variable names one.
const INSTALLED_COPY: &str = "com.natkins.scribe";

/// The choices under "Which assistant?".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    ClaudeCode,
    ClaudeCodeWsl,
    Codex,
    ClaudeDesktop,
    Other,
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::ClaudeCode,
        Kind::ClaudeCodeWsl,
        Kind::Codex,
        Kind::ClaudeDesktop,
        Kind::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Kind::ClaudeCode => "Claude Code",
            Kind::ClaudeCodeWsl => "Claude Code in WSL",
            Kind::Codex => "Codex",
            Kind::ClaudeDesktop => "Claude Desktop",
            Kind::Other => "Other",
        }
    }

    /// The name the add dialog fills in.
    pub fn default_name(self) -> &'static str {
        match self {
            Kind::Other => "",
            kind => kind.label(),
        }
    }

    /// The likely kind of an assistant added before: Scribe keeps its name
    /// only.
    pub fn guess(name: &str) -> Self {
        let name = name.to_lowercase();
        if name.contains("wsl") {
            Kind::ClaudeCodeWsl
        } else if name.contains("codex") {
            Kind::Codex
        } else if name.contains("desktop") {
            Kind::ClaudeDesktop
        } else if name.contains("claude") {
            Kind::ClaudeCode
        } else {
            Kind::Other
        }
    }

    /// What to do with the text once it is copied.
    pub fn copied(self) -> &'static str {
        match self {
            Kind::ClaudeCode | Kind::Codex => {
                "Copied. Paste it into a terminal, then start a new chat."
            }
            Kind::ClaudeCodeWsl => "Copied. Paste it into a WSL terminal, then start a new chat.",
            Kind::ClaudeDesktop => {
                "Copied. Paste it into Claude Desktop's settings file (Settings, Developer, Edit Config), then restart Claude Desktop."
            }
            Kind::Other => {
                "Copied. Paste it into the assistant's MCP settings file, then restart the assistant."
            }
        }
    }

    /// The kind in a proof's journal.
    pub fn key(self) -> &'static str {
        match self {
            Kind::ClaudeCode => "claude-code",
            Kind::ClaudeCodeWsl => "claude-code-wsl",
            Kind::Codex => "codex",
            Kind::ClaudeDesktop => "claude-desktop",
            Kind::Other => "other",
        }
    }
}

/// The setup text for `kind`: `program` is the full Windows path of
/// `scribe-mcp.exe`, `copy` the name of this copy of Scribe. `None` when
/// WSL has no path to the program (it is not on a drive with a letter).
pub fn text(kind: Kind, program: &str, copy: &str, key: &str) -> Option<String> {
    let program = &plain(program);
    let copy = (copy != INSTALLED_COPY).then_some(copy);
    let env = |variable: &str, value: &str| format!("--env {variable}={value} ");
    let mut variables = env(KEY_VARIABLE, key);
    if let Some(copy) = copy {
        variables += &env(COPY_VARIABLE, copy);
    }
    Some(match kind {
        Kind::ClaudeCode => claude(&variables, &powershell(program)),
        Kind::ClaudeCodeWsl => {
            // WSL passes a Windows program only the variables named here.
            let mut passed = format!("{KEY_VARIABLE}/w");
            if copy.is_some() {
                passed += &format!(":{COPY_VARIABLE}/w");
            }
            variables += &env("WSLENV", &passed);
            claude(&variables, &bash(&wsl_path(program)?))
        }
        Kind::Codex => format!("codex mcp add scribe {variables}-- {}", powershell(program)),
        Kind::ClaudeDesktop | Kind::Other => json(program, copy, key),
    })
}

/// `path` without the `\\?\` Windows can write before one: no terminal
/// needs it.
fn plain(path: &str) -> String {
    match path.strip_prefix(r"\\?\UNC\") {
        Some(network) => format!(r"\\{network}"),
        None => path.strip_prefix(r"\\?\").unwrap_or(path).to_string(),
    }
}

fn claude(variables: &str, program: &str) -> String {
    format!("claude mcp add --scope user {variables}--transport stdio scribe -- {program}")
}

/// `path` quoted for PowerShell. Double quotes work in the Command Prompt
/// too; inside them PowerShell reads `$`, a backtick and the curly quotes,
/// so a path with one of those gets single quotes.
fn powershell(path: &str) -> String {
    if !path.contains(['$', '`', '“', '”', '„']) {
        return format!("\"{path}\"");
    }
    // PowerShell takes every one of these for a single quote; two are one.
    let mut quoted = String::from("'");
    for c in path.chars() {
        if matches!(c, '\'' | '‘' | '’' | '‚' | '‛') {
            quoted.push(c);
        }
        quoted.push(c);
    }
    quoted + "'"
}

/// `path` quoted for a WSL shell.
fn bash(path: &str) -> String {
    if !path.contains(['$', '`', '"', '\\', '!']) {
        return format!("\"{path}\"");
    }
    format!("'{}'", path.replace('\'', r"'\''"))
}

/// `C:\Scribe\x.exe` as WSL sees it, `/mnt/c/Scribe/x.exe`.
fn wsl_path(path: &str) -> Option<String> {
    let (drive, rest) = path.split_once(":\\")?;
    let letter = drive.chars().next()?;
    if drive.len() != 1 || !letter.is_ascii_alphabetic() {
        return None;
    }
    Some(format!(
        "/mnt/{}/{}",
        letter.to_ascii_lowercase(),
        rest.replace('\\', "/")
    ))
}

fn json(program: &str, copy: Option<&str>, key: &str) -> String {
    let quoted = |text: &str| serde_json::Value::from(text).to_string();
    let mut env = format!("\"{KEY_VARIABLE}\": {}", quoted(key));
    if let Some(copy) = copy {
        env += &format!(",\n        \"{COPY_VARIABLE}\": {}", quoted(copy));
    }
    format!(
        "{{\n  \"mcpServers\": {{\n    \"scribe\": {{\n      \"command\": {},\n      \"env\": {{\n        {env}\n      }}\n    }}\n  }}\n}}",
        quoted(program)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const INSTALLED: &str = r"C:\Users\you\AppData\Local\Scribe\scribe-mcp.exe";
    const SPACES: &str = r"C:\Program Files\Scribe Dev\scribe-mcp.exe";
    const TEST_COPY: &str = "com.natkins.scribe.dev.native.n0123456789abcdef";

    fn of(kind: Kind, program: &str, copy: &str) -> String {
        text(kind, program, copy, "scribe_KEY").expect("a setup text")
    }

    #[test]
    fn claude_code_gets_one_command() {
        assert_eq!(
            of(Kind::ClaudeCode, INSTALLED, INSTALLED_COPY),
            r#"claude mcp add --scope user --env SCRIBE_ASSISTANT_KEY=scribe_KEY --transport stdio scribe -- "C:\Users\you\AppData\Local\Scribe\scribe-mcp.exe""#
        );
    }

    #[test]
    fn a_test_copy_says_which_copy_it_is() {
        assert_eq!(
            of(Kind::ClaudeCode, SPACES, TEST_COPY),
            r#"claude mcp add --scope user --env SCRIBE_ASSISTANT_KEY=scribe_KEY --env SCRIBE_ASSISTANT_COPY=com.natkins.scribe.dev.native.n0123456789abcdef --transport stdio scribe -- "C:\Program Files\Scribe Dev\scribe-mcp.exe""#
        );
        assert_eq!(
            of(Kind::Codex, SPACES, TEST_COPY),
            r#"codex mcp add scribe --env SCRIBE_ASSISTANT_KEY=scribe_KEY --env SCRIBE_ASSISTANT_COPY=com.natkins.scribe.dev.native.n0123456789abcdef -- "C:\Program Files\Scribe Dev\scribe-mcp.exe""#
        );
    }

    /// Without its name in WSLENV, a variable never reaches the program.
    #[test]
    fn wsl_gets_its_own_path_and_passes_every_variable_on() {
        assert_eq!(
            of(Kind::ClaudeCodeWsl, INSTALLED, INSTALLED_COPY),
            r#"claude mcp add --scope user --env SCRIBE_ASSISTANT_KEY=scribe_KEY --env WSLENV=SCRIBE_ASSISTANT_KEY/w --transport stdio scribe -- "/mnt/c/Users/you/AppData/Local/Scribe/scribe-mcp.exe""#
        );
        assert_eq!(
            of(Kind::ClaudeCodeWsl, SPACES, TEST_COPY),
            r#"claude mcp add --scope user --env SCRIBE_ASSISTANT_KEY=scribe_KEY --env SCRIBE_ASSISTANT_COPY=com.natkins.scribe.dev.native.n0123456789abcdef --env WSLENV=SCRIBE_ASSISTANT_KEY/w:SCRIBE_ASSISTANT_COPY/w --transport stdio scribe -- "/mnt/c/Program Files/Scribe Dev/scribe-mcp.exe""#
        );
    }

    #[test]
    fn wsl_has_no_path_to_a_network_folder() {
        for program in [r"\\server\apps\scribe-mcp.exe", r"\\?\UNC\server\x.exe"] {
            assert_eq!(
                text(Kind::ClaudeCodeWsl, program, INSTALLED_COPY, "k"),
                None
            );
            assert!(text(Kind::ClaudeCode, program, INSTALLED_COPY, "k").is_some());
        }
    }

    #[test]
    fn codex_gets_one_command() {
        assert_eq!(
            of(Kind::Codex, INSTALLED, INSTALLED_COPY),
            r#"codex mcp add scribe --env SCRIBE_ASSISTANT_KEY=scribe_KEY -- "C:\Users\you\AppData\Local\Scribe\scribe-mcp.exe""#
        );
    }

    #[test]
    fn a_settings_file_gets_json() {
        for kind in [Kind::ClaudeDesktop, Kind::Other] {
            for (copy, variables) in [(INSTALLED_COPY, 1), (TEST_COPY, 2)] {
                let json: serde_json::Value =
                    serde_json::from_str(&of(kind, SPACES, copy)).expect("JSON");
                let server = &json["mcpServers"]["scribe"];
                assert_eq!(server["command"], SPACES);
                let env = server["env"].as_object().unwrap();
                assert_eq!(env.len(), variables);
                assert_eq!(env["SCRIBE_ASSISTANT_KEY"], "scribe_KEY");
                if copy == TEST_COPY {
                    assert_eq!(env["SCRIBE_ASSISTANT_COPY"], TEST_COPY);
                }
            }
        }
        assert_eq!(
            of(Kind::Other, r"C:\S\scribe-mcp.exe", INSTALLED_COPY),
            "{\n  \"mcpServers\": {\n    \"scribe\": {\n      \"command\": \"C:\\\\S\\\\scribe-mcp.exe\",\n      \"env\": {\n        \"SCRIBE_ASSISTANT_KEY\": \"scribe_KEY\"\n      }\n    }\n  }\n}"
        );
    }

    /// A folder's name can hold what a shell would act on.
    #[test]
    fn a_path_with_a_shell_s_own_characters_stays_as_it_is() {
        for (path, expected) in [
            (r"C:\it's\x.exe", r#""C:\it's\x.exe""#),
            (r"C:\a & b\x.exe", r#""C:\a & b\x.exe""#),
            (r"C:\$home\x.exe", r"'C:\$home\x.exe'"),
            (r"C:\$it's\x.exe", r"'C:\$it''s\x.exe'"),
            (r"C:\a`b\x.exe", r"'C:\a`b\x.exe'"),
            ("C:\\“a’b”\\x.exe", "'C:\\“a’’b”\\x.exe'"),
        ] {
            assert_eq!(powershell(path), expected);
        }
        for (path, expected) in [
            ("/mnt/c/it's/x.exe", r#""/mnt/c/it's/x.exe""#),
            ("/mnt/c/$home/x.exe", "'/mnt/c/$home/x.exe'"),
            ("/mnt/c/$it's/x.exe", r"'/mnt/c/$it'\''s/x.exe'"),
            ("/mnt/c/wow!/x.exe", "'/mnt/c/wow!/x.exe'"),
        ] {
            assert_eq!(bash(path), expected);
        }
    }

    #[test]
    fn a_path_as_windows_writes_it_to_itself_is_a_plain_one() {
        let verbatim = format!(r"\\?\{INSTALLED}");
        for kind in Kind::ALL {
            assert_eq!(
                of(kind, &verbatim, INSTALLED_COPY),
                of(kind, INSTALLED, INSTALLED_COPY)
            );
        }
        assert_eq!(plain(r"\\?\UNC\server\apps\x.exe"), r"\\server\apps\x.exe");
    }

    #[test]
    fn a_name_tells_the_likely_kind() {
        for kind in Kind::ALL {
            assert_eq!(Kind::guess(kind.default_name()), kind);
        }
        assert_eq!(Kind::guess("claude on the laptop"), Kind::ClaudeCode);
        assert_eq!(Kind::guess("Cursor"), Kind::Other);
    }
}
