//! A project's custom words: the user's own words first, then the project's
//! heaviest terms, as many as fit the prompt budget, as the text for that
//! project's `vocabulary_prompt`.
//!
//! The budget is the one the Words page holds the user to
//! ([`HINT_CHAR_LIMIT`] characters, counted as the page counts them), and
//! also at most [`WORD_LIST_TOKEN_BUDGET`] estimated tokens, so live
//! transcription keeps room for its running context
//! ([`crate::prompt_budget`]). Terms that are everyday words are left out
//! (whisper.cpp writes them right already) unless the user wrote them.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::glossary::{user_terms, Glossary};
use super::normalize;
use crate::prompt_budget::{estimate_tokens, hint_length, HINT_CHAR_LIMIT};

/// Estimated tokens a built word list may use: what [`HINT_CHAR_LIMIT`]
/// characters come to in a list of names (about 2.9 characters a token),
/// which leaves live transcription its context within whisper.cpp's 223.
pub const WORD_LIST_TOKEN_BUDGET: usize = 155;

/// A built word list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WordList {
    /// The terms joined with ", ", ready for `vocabulary_prompt`.
    pub text: String,
    /// The terms in it, in order.
    pub included: Vec<String>,
    /// The terms that did not fit, in the order they were tried.
    pub left_out: Vec<String>,
}

/// Builds the word list for `project` (by
/// [`super::ProjectGlossary::name`]; `None` takes every project's terms):
/// the terms of `vocabulary_prompt` in the user's order, then the
/// glossary's terms of that project, heaviest first, each once, while the
/// list stays within the budget. A term that does not fit is skipped and a
/// later, shorter one may still go in.
pub fn build_word_list(
    glossary: &Glossary,
    project: Option<&str>,
    vocabulary_prompt: &str,
) -> WordList {
    let users = user_terms(vocabulary_prompt);
    let project_terms = glossary
        .terms
        .iter()
        .filter(|term| match project {
            Some(project) => term.projects.contains(project) || term.is_users_own(),
            None => true,
        })
        .filter(|term| !term.common || term.is_users_own())
        .map(|term| term.term.clone());

    let mut seen = HashSet::new();
    let mut list = WordList {
        text: String::new(),
        included: Vec::new(),
        left_out: Vec::new(),
    };
    for term in users.into_iter().chain(project_terms) {
        let key = normalize(&term);
        if key.is_empty() || !seen.insert(key) {
            continue;
        }
        let candidate = if list.text.is_empty() {
            term.clone()
        } else {
            format!("{}, {}", list.text, term)
        };
        if hint_length(&candidate) <= HINT_CHAR_LIMIT
            && estimate_tokens(&candidate) <= WORD_LIST_TOKEN_BUDGET
        {
            list.text = candidate;
            list.included.push(term);
        } else {
            list.left_out.push(term);
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::learned_words::glossary::{GlossaryTerm, TermSource};
    use crate::learned_words::is_common_term;

    fn term(text: &str, project: &str, weight: u32) -> GlossaryTerm {
        GlossaryTerm {
            term: text.to_string(),
            key: normalize(text),
            count: 1,
            weight,
            sources: BTreeSet::from([TermSource::DocTerm]),
            projects: BTreeSet::from([project.to_string()]),
            common: is_common_term(text),
        }
    }

    fn glossary() -> Glossary {
        let mut terms = vec![
            term("pass-env", "pass-env", 90),
            term("Hushkey", "pass-env", 50),
            term("vault", "pass-env", 40),
            term("Traybay", "traybay", 80),
            term("Slint", "traybay", 30),
        ];
        terms.sort_by_key(|term| std::cmp::Reverse(term.weight));
        Glossary { terms }
    }

    #[test]
    fn users_words_first_then_the_projects_heaviest() {
        let list = build_word_list(&glossary(), Some("pass-env"), "Scribe, n8builds");
        assert_eq!(list.text, "Scribe, n8builds, pass-env, Hushkey");
        assert!(list.left_out.is_empty());

        let other = build_word_list(&glossary(), Some("traybay"), "");
        assert_eq!(other.text, "Traybay, Slint");

        let all = build_word_list(&glossary(), None, "My notes mention Traybay.");
        assert_eq!(all.included, ["Traybay", "pass-env", "Hushkey", "Slint"]);
    }

    #[test]
    fn everyday_words_only_when_the_user_wrote_them() {
        let list = build_word_list(&glossary(), Some("pass-env"), "vault");
        assert_eq!(list.text, "vault, pass-env, Hushkey");
    }

    #[test]
    fn stays_within_the_budget() {
        // "Scribe" (6) and forty ", termwdNNN" (11 each) come to 446
        // characters, so the 41st does not fit and ", Zq" (4) still does.
        let mut terms: Vec<GlossaryTerm> = (0..200)
            .map(|i| term(&format!("termwd{i:03}"), "big", 1000 - i))
            .collect();
        terms.push(term("Zq", "big", 1));
        let glossary = Glossary { terms };
        let list = build_word_list(&glossary, Some("big"), "Scribe");
        assert_eq!(hint_length(&list.text), HINT_CHAR_LIMIT);
        assert!(estimate_tokens(&list.text) <= WORD_LIST_TOKEN_BUDGET);
        assert_eq!(list.included[0], "Scribe");
        assert_eq!(list.included.len(), 42);
        assert_eq!(list.left_out.len(), 160);
        assert_eq!(list.included.last().map(String::as_str), Some("Zq"));

        // Names that cost many tokens for their length ("Q000.Zy" is four)
        // run out of tokens long before characters.
        let names: Vec<GlossaryTerm> = (0..100)
            .map(|i| term(&format!("Q{i:03}.Zy"), "names", 1000 - i))
            .collect();
        let list = build_word_list(&Glossary { terms: names }, Some("names"), "");
        assert!(estimate_tokens(&list.text) <= WORD_LIST_TOKEN_BUDGET);
        assert!(estimate_tokens(&list.text) > WORD_LIST_TOKEN_BUDGET - 5);
        assert!(hint_length(&list.text) < HINT_CHAR_LIMIT - 100);
    }

    #[test]
    fn each_term_once() {
        let list = build_word_list(&glossary(), Some("pass-env"), "PASS-ENV, pass env");
        assert_eq!(list.text, "PASS-ENV, Hushkey");
    }
}
