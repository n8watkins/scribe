//! Finds the places in a transcript where the speech engine probably heard
//! a glossary term but wrote something else: "pass end" for pass-env, "tray
//! bay" for Traybay, "natebills" for n8builds.
//!
//! Every span of one to [`FindOptions::max_words`] words (words joined only
//! by spaces or hyphens, never across other punctuation) is compared with
//! every glossary term in their [`normalize`]d forms:
//!
//! - **Split or joined** ([`MatchReason::SplitJoin`]): the span is the term
//!   with its parts split, joined or separated differently ("tray bay",
//!   "pass env", "whisper cpp"). Score 1.
//! - **Number words** ([`MatchReason::DigitWords`]): the same once spoken
//!   numbers are digits or digits are words ("n eight builds" for n8builds).
//! - Otherwise a fuzzy match, scored `0.8 * sound + 0.2 * spelling`, where
//!   sound is the [`phonetic::similarity`] of the two
//!   [`phonetic::key`]s ([`MatchReason::SoundsAlike`]) and spelling is 1
//!   minus the relative edit distance ([`MatchReason::CloseSpelling`]). It
//!   needs a sound of at least 0.75 (and a spelling of at least 0.4), or a
//!   spelling of at least 0.85, and both must start with the same sound.
//!   Sound weighs most because a speech engine's mistakes sound right and
//!   spell wrong.
//!
//! Guards, so ordinary speech is left alone:
//!
//! - A span already written as the term (in any case) is skipped, and so is
//!   a span that is itself a glossary term.
//! - A term that is an everyday English word ([`GlossaryTerm::common`]), and
//!   a fuzzy match whose heard words are all everyday words ("pass end"),
//!   are suggested only with project context: the term is the user's own,
//!   or it comes from [`FindOptions::active_project`]. Context adds 0.05 to
//!   the score.
//! - Terms shorter than [`FindOptions::min_term_chars`] match only split or
//!   joined.
//! - Overlapping candidates: the higher score wins (then the shorter span,
//!   then the earlier one).

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::glossary::{Glossary, GlossaryTerm};
use super::phonetic::{self, normalized_similarity};
use super::{is_common_word, normalize, spell_digits, word_digit};

/// Settings for [`find_near_misses`].
#[derive(Debug, Clone, PartialEq)]
pub struct FindOptions {
    /// The project being worked on, by [`super::ProjectGlossary::name`]:
    /// its terms count as in context.
    pub active_project: Option<String>,
    /// The lowest score a candidate is returned with.
    pub min_score: f32,
    /// The most words a span has.
    pub max_words: usize,
    /// The fewest letters and digits a term needs to be matched fuzzily.
    pub min_term_chars: usize,
}

impl Default for FindOptions {
    fn default() -> Self {
        Self {
            active_project: None,
            min_score: 0.75,
            max_words: 4,
            min_term_chars: 4,
        }
    }
}

/// Why a span was taken for a term.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MatchReason {
    /// The same letters, split, joined or separated differently.
    SplitJoin,
    /// The same once number words and digits are matched up.
    DigitWords,
    /// The phonetic keys are alike.
    SoundsAlike,
    /// The spellings are a small edit apart.
    CloseSpelling,
    /// The term is the user's own or from the active project.
    ProjectContext,
}

/// A span of a transcript that probably means a glossary term.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NearMiss {
    /// Byte offsets of the span in the transcript.
    pub start: usize,
    pub end: usize,
    /// The span as written in the transcript.
    pub heard: String,
    /// The term as the glossary writes it.
    pub term: String,
    /// The term's [`GlossaryTerm::key`].
    pub term_key: String,
    /// 0 to 1, higher is surer.
    pub score: f32,
    pub sound_similarity: f32,
    pub spelling_similarity: f32,
    pub reasons: Vec<MatchReason>,
    pub in_project_context: bool,
}

/// One word of the transcript, by byte offsets.
#[derive(Debug, Clone, Copy)]
struct Word {
    start: usize,
    end: usize,
}

/// The words of `text`: runs of letters and digits, with apostrophes inside
/// ("don't"). `joinable[i]` tells whether word `i` and word `i + 1` are
/// separated only by spaces and hyphens, so a span may hold both.
fn words(text: &str) -> (Vec<Word>, Vec<bool>) {
    let mut words = Vec::new();
    let mut start: Option<usize> = None;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for (i, &(at, c)) in chars.iter().enumerate() {
        let inner_apostrophe = matches!(c, '\'' | '\u{2019}')
            && start.is_some()
            && chars
                .get(i + 1)
                .is_some_and(|(_, next)| next.is_alphanumeric());
        if c.is_alphanumeric() || inner_apostrophe {
            start.get_or_insert(at);
        } else if let Some(begin) = start.take() {
            words.push(Word {
                start: begin,
                end: at,
            });
        }
    }
    if let Some(begin) = start {
        words.push(Word {
            start: begin,
            end: text.len(),
        });
    }
    let joinable = words
        .windows(2)
        .map(|pair| {
            text[pair[0].end..pair[1].start]
                .chars()
                .all(|c| c.is_whitespace() || c == '-')
        })
        .collect();
    (words, joinable)
}

/// A term with the forms it is compared in, worked out once.
struct PreparedTerm<'a> {
    term: &'a GlossaryTerm,
    /// The key, and the key with digits spelled when it has any.
    forms: Vec<String>,
    sound: String,
    lower: String,
}

/// A span with the forms it is compared in.
struct Span {
    start: usize,
    end: usize,
    /// Normalized, and with number words as digits when it has any.
    forms: Vec<String>,
    /// Whether the digit form differs from the plain one.
    has_number_words: bool,
    sound: String,
    lower: String,
    all_common: bool,
}

fn first_sound(key: &str) -> Option<char> {
    key.chars().next()
}

/// The candidates in `transcript`, in transcript order, none overlapping.
pub fn find_near_misses(
    transcript: &str,
    glossary: &Glossary,
    options: &FindOptions,
) -> Vec<NearMiss> {
    let terms: Vec<PreparedTerm> = glossary
        .terms
        .iter()
        .filter(|term| !term.key.is_empty())
        .map(|term| {
            let mut forms = vec![term.key.clone()];
            let spelled = spell_digits(&term.key);
            if spelled != term.key {
                forms.push(spelled);
            }
            PreparedTerm {
                term,
                forms,
                sound: phonetic::key(&term.term),
                lower: term.term.to_lowercase(),
            }
        })
        .collect();
    let known: HashSet<&str> = glossary
        .terms
        .iter()
        .map(|term| term.key.as_str())
        .collect();

    let (words, joinable) = words(transcript);
    let mut candidates = Vec::new();
    for first in 0..words.len() {
        for last in first..words.len().min(first + options.max_words.max(1)) {
            if last > first && !joinable[last - 1] {
                break;
            }
            let span_words = &words[first..=last];
            let span = prepare_span(transcript, span_words);
            if span.forms[0].is_empty() {
                continue;
            }
            // A term heard right plus its neighbors is not a near miss.
            if span_words.len() > 1
                && span_words.iter().any(|word| {
                    known.contains(normalize(&transcript[word.start..word.end]).as_str())
                })
            {
                continue;
            }
            // A span that is a term may only be respelled as that term.
            let is_term = known.contains(span.forms[0].as_str());
            for term in &terms {
                if is_term && term.term.key != span.forms[0] {
                    continue;
                }
                if let Some(candidate) = compare(&span, term, transcript, options) {
                    candidates.push(candidate);
                }
            }
        }
    }

    // The best first; a span overlapping one already taken is dropped.
    candidates.sort_by(|a: &NearMiss, b: &NearMiss| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| (a.end - a.start).cmp(&(b.end - b.start)))
            .then_with(|| a.start.cmp(&b.start))
            .then_with(|| a.term_key.cmp(&b.term_key))
    });
    let mut taken: Vec<NearMiss> = Vec::new();
    for candidate in candidates {
        if taken
            .iter()
            .all(|kept| candidate.end <= kept.start || candidate.start >= kept.end)
        {
            taken.push(candidate);
        }
    }
    taken.sort_by_key(|candidate| candidate.start);
    taken
}

fn prepare_span(transcript: &str, span_words: &[Word]) -> Span {
    let start = span_words[0].start;
    let end = span_words[span_words.len() - 1].end;
    let text = &transcript[start..end];
    let plain = normalize(text);
    let mut with_digits = String::new();
    let mut has_number_words = false;
    for word in span_words {
        let lower = transcript[word.start..word.end].to_lowercase();
        match word_digit(&lower) {
            Some(digit) => {
                with_digits.push(digit);
                has_number_words = true;
            }
            None => with_digits.push_str(&normalize(&lower)),
        }
    }
    let mut forms = vec![plain];
    if has_number_words {
        forms.push(with_digits);
    }
    Span {
        start,
        end,
        sound: phonetic::key(text),
        lower: text.to_lowercase(),
        all_common: span_words
            .iter()
            .all(|word| is_common_word(&transcript[word.start..word.end])),
        forms,
        has_number_words,
    }
}

fn compare(
    span: &Span,
    term: &PreparedTerm,
    transcript: &str,
    options: &FindOptions,
) -> Option<NearMiss> {
    // Already written as the term.
    if span.lower == term.lower {
        return None;
    }
    let in_context = term.term.is_users_own()
        || options
            .active_project
            .as_ref()
            .is_some_and(|project| term.term.projects.contains(project));

    let mut reasons = Vec::new();
    let exact = span.forms.iter().enumerate().find_map(|(span_form, form)| {
        term.forms
            .iter()
            .enumerate()
            .find(|(_, term_form)| *term_form == form)
            .map(|(term_form, _)| span_form > 0 || term_form > 0)
    });

    let (score, sound, spelling) = if let Some(through_digits) = exact {
        reasons.push(MatchReason::SplitJoin);
        if through_digits {
            reasons.push(MatchReason::DigitWords);
        }
        (1.0f32, 1.0f32, 1.0f32)
    } else {
        if term.term.key.chars().count() < options.min_term_chars {
            return None;
        }
        let span_len = span.forms[0].chars().count() as f32;
        let term_len = term.term.key.chars().count() as f32;
        let ratio = span_len / term_len;
        if !(0.5..=2.0).contains(&ratio) {
            return None;
        }
        if first_sound(&span.sound).is_none()
            || first_sound(&span.sound) != first_sound(&term.sound)
        {
            return None;
        }
        let spelling = span
            .forms
            .iter()
            .flat_map(|form| {
                term.forms
                    .iter()
                    .map(move |term_form| normalized_similarity(form, term_form))
            })
            .fold(0.0f32, f32::max);
        let sound = if span.sound.len() >= 3 && term.sound.len() >= 3 {
            phonetic::similarity(&span.sound, &term.sound)
        } else {
            0.0
        };
        let sounds_alike = sound >= 0.75 && spelling >= 0.4;
        let spelled_alike = spelling >= 0.85;
        if !sounds_alike && !spelled_alike {
            return None;
        }
        if sounds_alike {
            reasons.push(MatchReason::SoundsAlike);
        }
        if spelling >= 0.6 {
            reasons.push(MatchReason::CloseSpelling);
        }
        if span.has_number_words {
            reasons.push(MatchReason::DigitWords);
        }
        (0.8 * sound + 0.2 * spelling, sound, spelling)
    };

    // Everyday words need context: an everyday term always, everyday heard
    // words unless the letters match exactly.
    let needs_context = term.term.common || (exact.is_none() && span.all_common);
    if needs_context && !in_context {
        return None;
    }
    let score = if in_context {
        reasons.push(MatchReason::ProjectContext);
        (score + 0.05).min(1.0)
    } else {
        score
    };
    if score < options.min_score {
        return None;
    }

    Some(NearMiss {
        start: span.start,
        end: span.end,
        heard: transcript[span.start..span.end].to_string(),
        term: term.term.term.clone(),
        term_key: term.term.key.clone(),
        score,
        sound_similarity: sound,
        spelling_similarity: spelling,
        reasons,
        in_project_context: in_context,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::learned_words::glossary::TermSource;
    use crate::learned_words::is_common_term;

    fn term(text: &str, project: Option<&str>, source: TermSource) -> GlossaryTerm {
        GlossaryTerm {
            term: text.to_string(),
            key: normalize(text),
            count: 1,
            weight: source.weight(),
            sources: BTreeSet::from([source]),
            projects: project.map(str::to_string).into_iter().collect(),
            common: is_common_term(text),
        }
    }

    fn glossary() -> Glossary {
        Glossary {
            terms: vec![
                term("pass-env", Some("pass-env"), TermSource::ProjectName),
                term("Traybay", Some("traybay"), TermSource::ProjectName),
                term("n8builds", Some("site"), TermSource::ProjectName),
                term("Comms Hub", Some("comms-hub"), TermSource::DocTerm),
                term("whisper.cpp", Some("scribe"), TermSource::DocTerm),
                term("Slint", Some("scribe"), TermSource::DocTerm),
                // An everyday word that is also a project.
                term("Pulse", Some("pulse"), TermSource::ProjectName),
                term("Hazel", None, TermSource::UserWordList),
            ],
        }
    }

    fn find(text: &str, project: Option<&str>) -> Vec<(String, String)> {
        let options = FindOptions {
            active_project: project.map(str::to_string),
            ..FindOptions::default()
        };
        find_near_misses(text, &glossary(), &options)
            .into_iter()
            .map(|miss| (miss.heard, miss.term))
            .collect()
    }

    fn pair(heard: &str, term: &str) -> (String, String) {
        (heard.to_string(), term.to_string())
    }

    #[test]
    fn split_and_joined_terms() {
        assert_eq!(
            find("Open tray bay and check the whisper cpp build.", None),
            vec![
                pair("tray bay", "Traybay"),
                pair("whisper cpp", "whisper.cpp")
            ]
        );
        assert_eq!(
            find("Run pass env first", None),
            vec![pair("pass env", "pass-env")]
        );
        assert_eq!(find("Use passenv", None), vec![pair("passenv", "pass-env")]);
        assert_eq!(
            find("Tray-Bay is up", None),
            vec![pair("Tray-Bay", "Traybay")]
        );
    }

    #[test]
    fn digit_words_and_sound_alikes() {
        assert_eq!(
            find("Post it on natebills today", None),
            vec![pair("natebills", "n8builds")]
        );
        assert_eq!(
            find("Post it on nate builds today", None),
            vec![pair("nate builds", "n8builds")]
        );
        let misses = find_near_misses(
            "the n eight builds site",
            &glossary(),
            &FindOptions::default(),
        );
        assert_eq!(misses.len(), 1);
        assert_eq!(misses[0].heard, "n eight builds");
        assert_eq!(misses[0].score, 1.0);
        assert!(misses[0].reasons.contains(&MatchReason::DigitWords));
        assert!(misses[0].reasons.contains(&MatchReason::SplitJoin));

        assert_eq!(
            find("open combs hub", None),
            vec![pair("combs hub", "Comms Hub")]
        );
    }

    #[test]
    fn everyday_words_need_project_context() {
        // "pass end": both everyday words, only a sound-alike.
        assert!(find("I ran pass end to load the keys", None).is_empty());
        assert!(find("I ran pass end to load the keys", Some("traybay")).is_empty());
        let misses = find_near_misses(
            "I ran pass end to load the keys",
            &glossary(),
            &FindOptions {
                active_project: Some("pass-env".into()),
                ..FindOptions::default()
            },
        );
        assert_eq!(misses.len(), 1);
        assert_eq!(misses[0].heard, "pass end");
        assert_eq!(misses[0].term, "pass-env");
        assert!(misses[0].in_project_context);
        assert!(misses[0].reasons.contains(&MatchReason::ProjectContext));
        assert!(misses[0].reasons.contains(&MatchReason::SoundsAlike));

        // An everyday term: "pulls" is close to Pulse, but only in its project.
        assert!(find("he pulls the lever", None).is_empty());
        assert_eq!(
            find("open pulls now", Some("pulse")),
            vec![pair("pulls", "Pulse")]
        );
    }

    #[test]
    fn the_users_own_words_are_always_in_context() {
        assert_eq!(
            find("ask hazle about it", None),
            vec![pair("hazle", "Hazel")]
        );
    }

    #[test]
    fn spans_already_right_are_skipped() {
        assert!(find("Traybay and pass-env and n8builds and Slint", None).is_empty());
        assert!(find("traybay, PASS-ENV", None).is_empty());
        // A span that is another term is never rewritten into a sound-alike.
        assert!(find("Slint", Some("scribe")).is_empty());
        assert!(find("", None).is_empty());
        assert!(find("... !!", None).is_empty());
    }

    #[test]
    fn spans_do_not_cross_punctuation() {
        assert!(find("put it on the tray. Bay windows are nice", None).is_empty());
        assert!(find("the tray, bay", None).is_empty());
    }

    #[test]
    fn offsets_point_at_the_span() {
        let text = "Café: open tray bay — now";
        let misses = find_near_misses(text, &glossary(), &FindOptions::default());
        assert_eq!(misses.len(), 1);
        assert_eq!(&text[misses[0].start..misses[0].end], "tray bay");
        assert_eq!(misses[0].term_key, "traybay");
    }

    #[test]
    fn ordinary_speech_suggests_nothing() {
        let text = "I think we should meet tomorrow morning to talk about the plan, \
                    then pass the notes to the team and end the day early.";
        assert!(find(text, None).is_empty());
    }

    #[test]
    fn words_split_at_punctuation_and_keep_apostrophes() {
        let text = "don't stop-now, ok";
        let (words, joinable) = words(text);
        let found: Vec<&str> = words
            .iter()
            .map(|word| &text[word.start..word.end])
            .collect();
        assert_eq!(found, ["don't", "stop", "now", "ok"]);
        assert_eq!(joinable, [true, true, false]);
    }
}
