use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    pub code: String,
    pub message: String,
}

impl CommandError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn database(error: impl std::fmt::Display) -> Self {
        Self::new(
            "app_database_error",
            format!("App database error. {}", error),
        )
    }

    pub fn invalid_settings(error: impl std::fmt::Display) -> Self {
        Self::new("invalid_settings", error.to_string())
    }

    /// What was wrong with some JSON, for a message or the log. Never the
    /// parser's own words: they repeat the value that did not fit, which can
    /// be dictated text, a prompt or a token.
    pub fn json_problem(error: &serde_json::Error) -> String {
        use serde_json::error::Category;
        let what = match error.classify() {
            Category::Io => "it could not be read",
            Category::Syntax => "it is not valid JSON",
            Category::Data => "a value is not what was expected",
            Category::Eof => "it ends too early",
        };
        match error.line() {
            0 => what.to_string(),
            line => format!("{what} (line {line}, column {})", error.column()),
        }
    }

    /// The OS error ("HotKey already registered: HotKey { mods: ... }") is
    /// for the log only; users see which shortcut failed and what to do.
    pub fn hotkey_registration_failed(shortcut: &str) -> Self {
        Self::new(
            "hotkey_registration_failed",
            format!(
                "Could not register {}. Another app may already be using this shortcut. Choose a different hotkey.",
                shortcut
            ),
        )
    }

    /// The same for the note key, which can't be changed: it names the other
    /// way to take a note.
    pub fn note_key_registration_failed(shortcut: &str) -> Self {
        Self::new(
            "hotkey_registration_failed",
            format!(
                "Could not register {}. Another app may already be using this shortcut. Tap Alt while you dictate to save that as a note.",
                shortcut
            ),
        )
    }

    pub fn invalid_hotkey(shortcut: &str, error: impl std::fmt::Display) -> Self {
        Self::new(
            "invalid_hotkey",
            format!("{} is not a valid hotkey. {}", shortcut, error),
        )
    }
}

impl From<rusqlite::Error> for CommandError {
    fn from(value: rusqlite::Error) -> Self {
        Self::database(value)
    }
}

impl From<serde_json::Error> for CommandError {
    fn from(value: serde_json::Error) -> Self {
        Self::new("serialization_error", Self::json_problem(&value))
    }
}

impl std::fmt::Display for CommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for CommandError {}
