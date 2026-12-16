//! Learned words: Scribe learns the names and jargon it gets wrong from the
//! user's own project files and transcripts, and turns what it learns into
//! better custom words (`vocabulary_prompt`) and replacements
//! (`text_replacements`).
//!
//! This is the engine only (phase 1). Nothing here is wired into dictation,
//! the settings or either shell yet; every piece is a plain function or a
//! [`Database`](crate::db::Database) method with no network and no model.
//!
//! The pieces, in the order they run:
//!
//! 1. [`glossary`]: reads the names in a list of project folders (folder and
//!    repository names, package names, the headings and code-like words of
//!    README.md, AGENTS.md and CLAUDE.md, and the most frequent identifier
//!    words in source files), within fixed limits, into a per-project
//!    [`ProjectGlossary`] with term weights. [`Glossary`] merges the projects
//!    with the user's own word list and replacements.
//! 2. [`near_miss`]: finds the spans of a transcript (one to four words) that
//!    probably mean a glossary term: the same sound ([`phonetic`] keys), a
//!    small spelling distance, or the term split or joined ("tray bay" for
//!    Traybay, "nate builds" for n8builds). Each candidate carries its score
//!    and the reasons.
//! 3. [`replay`](mod@replay): runs a proposed rule over past transcripts and reports
//!    what it would change, so a rule that changes far more than its evidence
//!    can be refused.
//! 4. [`rules`]: the learned rule (from, to, scope, whole word, case
//!    preserving) with its counts and states (suggested, active, dismissed,
//!    off). Two undos turn a rule off and a dismissed rule never comes back.
//!    [`store`] keeps them in the app's SQLite database.
//! 5. [`word_list`]: picks a project's top terms within the prompt budget
//!    whisper.cpp reads, as that project's `vocabulary_prompt` text.

pub mod glossary;
pub mod near_miss;
pub mod phonetic;
pub mod replay;
pub mod rules;
pub mod store;
pub mod word_list;

pub use glossary::{
    discover_projects, scan_project, Glossary, GlossaryTerm, ProjectGlossary, ScanLimits,
    TermSource,
};
pub use near_miss::{find_near_misses, FindOptions, MatchReason, NearMiss};
pub use replay::{replay, ReplayChange, ReplayPolicy, ReplayReport, ReplayVerdict};
pub use rules::{LearnedRule, NewRule, RuleEvent, RuleScope, RuleState};
pub use word_list::{build_word_list, WordList, WORD_LIST_TOKEN_BUDGET};

use std::collections::HashSet;
use std::sync::OnceLock;

/// The everyday English words a glossary term or a heard span is checked
/// against (one per line, lower case): a term that is also an ordinary word is
/// suggested only with project context, and these words never become
/// glossary terms on their own.
const COMMON_WORDS: &str = include_str!("common_words.txt");

/// Words that fill source code in every language (keywords, the standard
/// library's commonest names): never a project's own term.
const CODE_WORDS: &str = include_str!("code_words.txt");

fn word_set(list: &'static str) -> HashSet<&'static str> {
    list.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect()
}

/// Whether `word` (any case) is an everyday English word.
pub fn is_common_word(word: &str) -> bool {
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    let set = SET.get_or_init(|| word_set(COMMON_WORDS));
    set.contains(word.to_lowercase().as_str())
}

/// Whether `word` (any case) is a programming keyword or a name every
/// codebase uses.
pub fn is_code_word(word: &str) -> bool {
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    let set = SET.get_or_init(|| word_set(CODE_WORDS));
    set.contains(word.to_lowercase().as_str())
}

/// The letters and digits of `text`, lower case: the form terms and heard
/// spans are compared in ("Pass-Env" and "pass env" are both "passenv").
pub fn normalize(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The English word for a digit, as it is said.
pub(crate) fn digit_word(digit: char) -> Option<&'static str> {
    Some(match digit {
        '0' => "zero",
        '1' => "one",
        '2' => "two",
        '3' => "three",
        '4' => "four",
        '5' => "five",
        '6' => "six",
        '7' => "seven",
        '8' => "eight",
        '9' => "nine",
        _ => return None,
    })
}

/// The digit a spoken number word stands for ("eight" is 8). Also the
/// homophones speech engines write for them ("to", "too", "for", "ate").
pub(crate) fn word_digit(word: &str) -> Option<char> {
    Some(match word {
        "zero" | "oh" => '0',
        "one" | "won" => '1',
        "two" | "to" | "too" => '2',
        "three" => '3',
        "four" | "for" => '4',
        "five" => '5',
        "six" => '6',
        "seven" => '7',
        "eight" | "ate" => '8',
        "nine" => '9',
        _ => return None,
    })
}

/// `text` with every digit written as its word ("n8builds" is
/// "neightbuilds"), for comparing a term with a number in it to what was
/// heard.
pub fn spell_digits(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        match digit_word(c) {
            Some(word) => out.push_str(word),
            None => out.push(c),
        }
    }
    out
}

/// The parts of a term between its separators ("pass-env" is pass and env,
/// "whisper.cpp" is whisper and cpp), as written.
pub(crate) fn term_parts(term: &str) -> impl Iterator<Item = &str> {
    term.split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
}

/// Whether every part of `term` is an everyday English word (so "Scribe"
/// and "pass" are, "pass-env" and "Traybay" are not).
pub fn is_common_term(term: &str) -> bool {
    let mut parts = term_parts(term).peekable();
    parts.peek().is_some() && parts.all(is_common_word)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_keeps_letters_and_digits_only() {
        assert_eq!(normalize("Pass-Env"), "passenv");
        assert_eq!(normalize("tray bay"), "traybay");
        assert_eq!(normalize("whisper.cpp"), "whispercpp");
        assert_eq!(normalize("n8builds"), "n8builds");
    }

    #[test]
    fn digits_are_spelled_as_said() {
        assert_eq!(spell_digits("n8builds"), "neightbuilds");
        assert_eq!(spell_digits("web3"), "webthree");
        assert_eq!(word_digit("eight"), Some('8'));
        assert_eq!(word_digit("builds"), None);
    }

    #[test]
    fn common_words_and_terms() {
        assert!(is_common_word("pass"));
        assert!(is_common_word("Bay"));
        assert!(!is_common_word("traybay"));
        assert!(is_common_term("pass end"));
        assert!(!is_common_term("pass-env"));
        assert!(!is_common_term(""));
        assert!(is_code_word("impl"));
        assert!(!is_code_word("traybay"));
    }
}
