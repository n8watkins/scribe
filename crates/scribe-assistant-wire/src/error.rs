//! What an assistant is told when a call fails. The texts are the design's
//! (`docs/ASSISTANT-ACCESS.md`, "Error texts"): each says what to do next.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    NotRunning,
    NoKey,
    NotConnected,
    AccessOff,
    NotFound,
    BadInput,
    BadCursor,
    TooMany,
    Busy,
    WrongOwner,
    Version,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolError {
    pub code: ErrorCode,
    pub message: String,
}

/// What the user turned off for an assistant ([`ToolError::access_off`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Dictations,
    Notes,
    /// Both, so every tool is refused.
    Scribe,
}

impl ToolError {
    fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn not_running() -> Self {
        Self::new(
            ErrorCode::NotRunning,
            "Scribe isn't running, or no assistant is set up in it. Ask the user to open Scribe and look under Assistants.",
        )
    }

    pub fn no_key() -> Self {
        Self::new(
            ErrorCode::NoKey,
            "This assistant has no Scribe key. Ask the user to set it up in Scribe, under Assistants.",
        )
    }

    pub fn not_connected() -> Self {
        Self::new(
            ErrorCode::NotConnected,
            "Scribe doesn't recognize this assistant. Ask the user to set it up again in Scribe, under Assistants.",
        )
    }

    pub fn access_off(access: Access) -> Self {
        let access = match access {
            Access::Dictations => "dictations",
            Access::Notes => "notes",
            Access::Scribe => "Scribe",
        };
        Self::new(
            ErrorCode::AccessOff,
            format!("The user has turned off access to {access} for this assistant."),
        )
    }

    /// The same text for an id that is unknown, deleted or too old.
    pub fn not_found<S: AsRef<str>>(ids: &[S]) -> Self {
        let ids: Vec<&str> = ids.iter().map(AsRef::as_ref).collect();
        Self::new(
            ErrorCode::NotFound,
            format!(
                "No transcript that you can read has this id: {}.",
                ids.join(", ")
            ),
        )
    }

    /// `wrong` says what is wrong, with the limit, and has no period.
    pub fn bad_input(field: &str, wrong: &str) -> Self {
        Self::new(ErrorCode::BadInput, format!("{field}: {wrong}."))
    }

    pub fn bad_cursor() -> Self {
        Self::new(
            ErrorCode::BadCursor,
            "That page is no longer available. Search again.",
        )
    }

    pub fn too_many() -> Self {
        Self::new(
            ErrorCode::TooMany,
            "Too many requests. Wait a minute, then try again.",
        )
    }

    pub fn busy() -> Self {
        Self::new(
            ErrorCode::Busy,
            "Scribe is busy. Try again in a few seconds.",
        )
    }

    pub fn wrong_owner() -> Self {
        Self::new(
            ErrorCode::WrongOwner,
            "Another Windows account is answering in Scribe's place, so nothing was sent. Ask the user to restart Scribe.",
        )
    }

    pub fn version() -> Self {
        Self::new(
            ErrorCode::Version,
            "Scribe was updated. Ask the user to restart this assistant.",
        )
    }

    pub fn failed() -> Self {
        Self::new(
            ErrorCode::Failed,
            "Scribe couldn't do that. The reason is in Scribe's log.",
        )
    }

    #[cfg(test)]
    pub(crate) fn one_of_each() -> Vec<Self> {
        vec![
            Self::not_running(),
            Self::no_key(),
            Self::not_connected(),
            Self::access_off(Access::Dictations),
            Self::access_off(Access::Notes),
            Self::access_off(Access::Scribe),
            Self::not_found(&["5f0c", "b81d"]),
            Self::bad_input("limit", "must be from 1 to 50"),
            Self::bad_cursor(),
            Self::too_many(),
            Self::busy(),
            Self::wrong_owner(),
            Self::version(),
            Self::failed(),
        ]
    }
}

impl std::fmt::Display for ToolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ToolError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_codes_are_the_designs() {
        let mut codes: Vec<String> = ToolError::one_of_each()
            .iter()
            .map(|error| serde_json::to_string(&error.code).unwrap())
            .collect();
        codes.dedup();
        assert_eq!(
            codes,
            [
                "\"not_running\"",
                "\"no_key\"",
                "\"not_connected\"",
                "\"access_off\"",
                "\"not_found\"",
                "\"bad_input\"",
                "\"bad_cursor\"",
                "\"too_many\"",
                "\"busy\"",
                "\"wrong_owner\"",
                "\"version\"",
                "\"failed\"",
            ]
        );
    }

    #[test]
    fn the_texts_with_a_blank_are_filled_in() {
        for (error, text) in [
            (
                ToolError::access_off(Access::Dictations),
                "The user has turned off access to dictations for this assistant.",
            ),
            (
                ToolError::access_off(Access::Scribe),
                "The user has turned off access to Scribe for this assistant.",
            ),
            (
                ToolError::not_found(&["5f0c", "b81d"]),
                "No transcript that you can read has this id: 5f0c, b81d.",
            ),
            (
                ToolError::bad_input("limit", "must be from 1 to 50"),
                "limit: must be from 1 to 50.",
            ),
        ] {
            assert_eq!(error.to_string(), text);
        }
    }
}
