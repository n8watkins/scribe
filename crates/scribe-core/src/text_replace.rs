//! Deterministic "say X -> get Y" text replacements applied to the final
//! transcript after Whisper. Unlike the vocabulary prompt (a soft recognition
//! bias passed to whisper.cpp via `--prompt`), this layer is a literal
//! find-and-replace the user controls exactly.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// One user-defined replacement: whenever `from` is spoken (matched
/// case-insensitively on word boundaries), the transcript text is rewritten to
/// `to` verbatim.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextReplacement {
    pub from: String,
    pub to: String,
}

/// Applies every replacement to `text` and returns the rewritten string.
///
/// Semantics:
/// - **Case-insensitive**: `from` matches regardless of letter case.
/// - **Word-boundary-aware**: a match counts only when the character before the
///   match start is the string start or a non-alphanumeric, and the character
///   after the match end is the string end or non-alphanumeric. So
///   `from = "no"` rewrites the standalone word `no` but never the `no` inside
///   `nope`.
/// - **Longest-`from`-first**: replacements are applied in order of descending
///   `from` length, so a longer phrase wins over a shorter one it contains
///   (e.g. `"my email"` is replaced before `"email"`).
/// - Entries whose `from` is empty or whitespace-only are skipped.
/// - Each replacement is applied to the *result* of the previous one, and all
///   matching occurrences are replaced.
///
/// Implemented manually (no regex / no extra crate). The scan runs over the
/// ORIGINAL text and compares case-insensitively per character, so it never
/// mixes byte offsets between a lowercased copy and the original (which would be
/// unsound: `char::to_lowercase` is not length-preserving, e.g. `İ`).
pub fn apply(text: &str, replacements: &[TextReplacement]) -> String {
    apply_counting(text, replacements, |_, _| {})
}

/// [`apply`], telling `changed` of each replacement that changed something, and
/// how many times. One that found its own result ("Scribe" for "scribe", said
/// at the start of a sentence) changed nothing.
pub fn apply_counting(
    text: &str,
    replacements: &[TextReplacement],
    mut changed: impl FnMut(&TextReplacement, usize),
) -> String {
    // Longest `from` first; skip empty/whitespace-only entries. Sorting a
    // clone of the references keeps the caller's Vec order untouched.
    let mut ordered: Vec<&TextReplacement> = replacements
        .iter()
        .filter(|r| !r.from.trim().is_empty())
        .collect();
    ordered.sort_by_key(|replacement| std::cmp::Reverse(replacement.from.chars().count()));

    let mut text = IndexedText::new(text.chars().collect());
    for replacement in ordered {
        let times = text.replace(&replacement.from, &replacement.to);
        if times > 0 {
            changed(replacement, times);
        }
    }
    text.chars.into_iter().collect()
}

/// A text, with the places a replacement could start at by the word there. A
/// list of thousands is mostly words the text does not have: those cost one
/// lookup each, not a scan of the text.
struct IndexedText {
    chars: Vec<char>,
    /// Every char index with no letter or digit before it, in order, by
    /// [`first_word`] there.
    starts: HashMap<String, Vec<usize>>,
}

impl IndexedText {
    fn new(chars: Vec<char>) -> Self {
        let mut starts: HashMap<String, Vec<usize>> = HashMap::new();
        for start in 0..chars.len() {
            if start == 0 || !chars[start - 1].is_alphanumeric() {
                let word = first_word(&chars[start..]);
                starts.entry(word).or_default().push(start);
            }
        }
        Self { chars, starts }
    }

    /// Replaces all case-insensitive, word-boundary-delimited occurrences of
    /// `needle` with `replacement`, verbatim. `needle` is assumed non-empty
    /// (callers filter empties out).
    ///
    /// The places that begin with the needle's first word are tried from left
    /// to right, comparing char by char (lowercasing both sides per char); the
    /// char just after a match must be the string's end or non-alphanumeric
    /// (Unicode-aware), as the one before it is. A match that overlaps the one
    /// before it is left. Everything is counted in the original chars, so no
    /// byte offset is ever taken from a lowercased copy (which would be
    /// unsound: `to_lowercase` can change a char's byte width).
    ///
    /// Returns how many of them the text did not have that way already.
    fn replace(&mut self, needle: &str, replacement: &str) -> usize {
        let needle: Vec<char> = needle.chars().collect();
        let Some(starts) = self.starts.get(&first_word(&needle)) else {
            return 0;
        };
        let mut changed = 0;
        let chars = &self.chars;
        let mut out = Vec::new();
        let mut copied = 0; // the chars before it are in `out`
        for &start in starts {
            if start < copied {
                continue;
            }
            let Some(end) = match_needle_at(chars, start, &needle) else {
                continue;
            };
            if chars.get(end).is_none_or(|after| !after.is_alphanumeric()) {
                out.extend_from_slice(&chars[copied..start]);
                out.extend(replacement.chars());
                let same = chars[start..end].iter().copied().eq(replacement.chars());
                changed += usize::from(!same);
                copied = end;
            }
        }
        if copied > 0 {
            out.extend_from_slice(&chars[copied..]);
            *self = Self::new(out);
        }
        changed
    }
}

/// The letters and digits `chars` begins with, or its first char when that is
/// neither, in lower case. Where a needle matches as a whole word, the text
/// has the same: chars that are equal but for their case are both letters or
/// digits, or neither.
fn first_word(chars: &[char]) -> String {
    let word = chars.iter().take_while(|c| c.is_alphanumeric()).count();
    let first = &chars[..word.max(1).min(chars.len())];
    first.iter().flat_map(|c| c.to_lowercase()).collect()
}

/// If `needle_chars` matches the chars of `chars` starting at char index
/// `start` (compared case-insensitively, per char), returns the char index one
/// past the match; otherwise `None`. Per-char lowercasing on both sides keeps
/// the comparison case-insensitive without allocating a lowercased haystack.
fn match_needle_at(chars: &[char], start: usize, needle_chars: &[char]) -> Option<usize> {
    if start + needle_chars.len() > chars.len() {
        return None;
    }
    for (offset, &needle_ch) in needle_chars.iter().enumerate() {
        if !chars_eq_ci(chars[start + offset], needle_ch) {
            return None;
        }
    }
    Some(start + needle_chars.len())
}

/// Case-insensitive single-char comparison. Lowercasing a `char` can expand to
/// multiple chars (e.g. `İ`), so compare the full lowercase iterators rather
/// than assuming a 1:1 mapping.
fn chars_eq_ci(a: char, b: char) -> bool {
    if a == b {
        return true;
    }
    a.to_lowercase().eq(b.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rep(from: &str, to: &str) -> TextReplacement {
        TextReplacement {
            from: from.to_string(),
            to: to.to_string(),
        }
    }

    #[test]
    fn replaces_standalone_word() {
        assert_eq!(apply("I don't no", &[rep("no", "know")]), "I don't know");
    }

    #[test]
    fn does_not_replace_inside_word() {
        // "no" inside "nope" must be left alone.
        assert_eq!(apply("nope", &[rep("no", "know")]), "nope");
    }

    #[test]
    fn is_case_insensitive() {
        assert_eq!(apply("NO", &[rep("no", "know")]), "know");
    }

    #[test]
    fn longest_from_wins() {
        // The longer "my email" must be used over the shorter "email".
        assert_eq!(
            apply(
                "send my email",
                &[rep("my email", "a@b.com"), rep("email", "mail")]
            ),
            "send a@b.com"
        );
    }

    #[test]
    fn what_changed_is_counted() {
        let rules = [rep("scribe", "Scribe"), rep("no", "know"), rep("x", "y")];
        let mut counted = Vec::new();
        let text = apply_counting("Scribe, scribe: no no SCRIBE", &rules, |rule, times| {
            counted.push((rule.from.clone(), times));
        });
        assert_eq!(text, "Scribe, Scribe: know know Scribe");
        // The first was that way already.
        assert_eq!(counted, [("scribe".to_string(), 2), ("no".to_string(), 2)]);
    }

    #[test]
    fn empty_from_is_ignored() {
        assert_eq!(apply("hello", &[rep("", "X"), rep("  ", "Y")]), "hello");
    }

    #[test]
    fn empty_list_returns_input_unchanged() {
        assert_eq!(apply("unchanged text", &[]), "unchanged text");
    }

    #[test]
    fn replaces_all_occurrences() {
        assert_eq!(apply("no no no", &[rep("no", "know")]), "know know know");
    }

    #[test]
    fn replacement_is_verbatim_and_keeps_punctuation() {
        // Punctuation is a boundary; the "to" is inserted verbatim.
        assert_eq!(
            apply("clawed, clawed.", &[rep("clawed", "Claude")]),
            "Claude, Claude."
        );
    }

    #[test]
    fn chains_replacements_on_previous_result() {
        // First "a" -> "b" everywhere, then "b" -> "c": the second sees the
        // output of the first, so a standalone "a" becomes "c".
        assert_eq!(apply("a", &[rep("a", "b"), rep("b", "c")]), "c");
    }

    #[test]
    fn unicode_uppercase_before_match_does_not_panic() {
        // `İ` (U+0130) lowercases to TWO chars, so the old "find offsets in a
        // lowercased copy, slice the original" approach produced invalid byte
        // offsets and panicked / garbled the output. The char-aware scan must
        // handle it: the leading `İ` is a word boundary, so "no" is replaced.
        assert_eq!(apply("İ no", &[rep("no", "know")]), "İ know");
    }

    #[test]
    fn multibyte_from_is_matched_on_word_boundaries() {
        // A multibyte `from` ("café") is matched case-insensitively as a whole
        // word and left alone inside a larger word ("cafés" is not "café").
        assert_eq!(apply("CAFÉ time", &[rep("café", "coffee")]), "coffee time");
        assert_eq!(apply("cafés", &[rep("café", "coffee")]), "cafés");
    }

    #[test]
    fn multibyte_to_is_inserted_verbatim() {
        // A multibyte replacement is appended byte-for-byte.
        assert_eq!(apply("euro sign", &[rep("euro", "€")]), "€ sign");
    }

    #[test]
    fn unicode_text_around_match_is_preserved() {
        // Non-replaced multibyte text on both sides keeps its exact casing/bytes.
        assert_eq!(
            apply("naïve no façade", &[rep("no", "know")]),
            "naïve know façade"
        );
    }

    /// What `apply` did before it had an index: a scan of the whole text for
    /// each replacement. Kept as the measure of what the result must be.
    fn apply_one_by_one(text: &str, replacements: &[TextReplacement]) -> String {
        // Longest `from` first; skip empty/whitespace-only entries. Sorting a
        // clone of the references keeps the caller's Vec order untouched.
        let mut ordered: Vec<&TextReplacement> = replacements
            .iter()
            .filter(|r| !r.from.trim().is_empty())
            .collect();
        ordered.sort_by_key(|replacement| std::cmp::Reverse(replacement.from.chars().count()));

        let mut result = text.to_string();
        for replacement in ordered {
            result = replace_word_ci(&result, &replacement.from, &replacement.to);
        }
        result
    }

    fn replace_word_ci(haystack: &str, needle: &str, replacement: &str) -> String {
        if needle.is_empty() {
            return haystack.to_string();
        }

        let mut out = String::with_capacity(haystack.len());
        // The original chars, in order. Indexing by char position lets us look at
        // the preceding char for the left-boundary check without ever slicing the
        // string by a byte offset derived from a lowercased copy.
        let chars: Vec<char> = haystack.chars().collect();
        let needle_chars: Vec<char> = needle.chars().collect();

        let mut i = 0usize; // current char index into `chars`
        while i < chars.len() {
            if let Some(match_end_char_idx) = match_needle_at(&chars, i, &needle_chars) {
                // Left boundary: the char immediately before the match start.
                let before_ok = match i.checked_sub(1) {
                    None => true,
                    Some(prev) => !chars[prev].is_alphanumeric(),
                };
                // Right boundary: the char immediately after the match end.
                let after_ok = match chars.get(match_end_char_idx) {
                    None => true,
                    Some(ch) => !ch.is_alphanumeric(),
                };

                if before_ok && after_ok {
                    out.push_str(replacement);
                    i = match_end_char_idx; // jump past the matched run
                    continue;
                }
            }

            // No whole-word match here: copy the single current char and advance.
            out.push(chars[i]);
            i += 1;
        }

        out
    }

    /// A small generator (xorshift), so a failure can be run again.
    struct Random(u64);

    impl Random {
        fn below(&mut self, end: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % end as u64) as usize
        }

        /// Up to `longest` of `parts`, one after the other.
        fn text(&mut self, parts: &[&str], longest: usize) -> String {
            let length = self.below(longest + 1);
            (0..length)
                .map(|_| parts[self.below(parts.len())])
                .collect()
        }
    }

    /// Few letters, so entries overlap, contain one another and turn into one
    /// another; with letters whose lowercase is longer (`\u{130}`), is shared
    /// (`\u{212a}` and `k`, both sigmas do not share theirs), or missing, marks
    /// that join, and signs that end a word or do not.
    const PARTS: [&str; 30] = [
        "a",
        "a",
        "b",
        "A",
        "B",
        "ab",
        "ba",
        " ",
        " ",
        " ",
        "  ",
        "-",
        "'",
        ".",
        "_",
        "1",
        "\n",
        "\u{130}",
        "i",
        "\u{307}",
        "\u{df}",
        "\u{1e9e}",
        "\u{3a3}",
        "\u{3c3}",
        "\u{3c2}",
        "k",
        "\u{212a}",
        "\u{e9}",
        "\u{5b57}",
        "\u{1f600}",
    ];

    #[test]
    fn the_result_is_the_same_as_one_scan_per_replacement() {
        let mut random = Random(0x9e37_79b9_7f4a_7c15);
        let mut changed = 0;
        for round in 0..60_000 {
            // Half of the rounds with few parts, for more matches.
            let parts = &PARTS[..if round % 2 == 0 { 14 } else { PARTS.len() }];
            let list: Vec<TextReplacement> = (0..random.below(14))
                .map(|_| rep(&random.text(parts, 4), &random.text(parts, 4)))
                .collect();
            let text = random.text(parts, 40);
            let expected = apply_one_by_one(&text, &list);
            assert_eq!(apply(&text, &list), expected, "{text:?} with {list:?}");
            changed += usize::from(expected != text);
        }
        assert!(changed > 15_000, "only {changed} rounds replaced anything");
    }

    /// What [`first_word`] relies on.
    #[test]
    fn chars_that_differ_only_in_case_are_the_same_kind() {
        let mut kinds: HashMap<String, bool> = HashMap::new();
        for c in '\0'..=char::MAX {
            let kind = c.is_alphanumeric();
            let lower = c.to_lowercase().collect();
            assert_eq!(*kinds.entry(lower).or_insert(kind), kind, "{c:?}");
        }
    }

    /// 2,000 words, and `entries` replacements of which every fiftieth is for a
    /// word, or two words, of the text.
    fn long_dictation(entries: usize) -> (String, Vec<TextReplacement>) {
        let mut random = Random(7);
        let words: Vec<String> = (0..2_000)
            .map(|_| format!("word{}", random.below(1_500)))
            .collect();
        let list = (0..entries)
            .map(|entry| match entry % 100 {
                0 => rep(&words[entry % 2_000], "Changed"),
                50 => rep(&words[entry % 1_999..entry % 1_999 + 2].join(" "), "Both"),
                _ => rep(&format!("word{entry} never said"), "Nothing"),
            })
            .collect();
        (words.join(" "), list)
    }

    #[test]
    fn a_long_list_does_not_slow_down_a_long_dictation() {
        use std::time::Instant;
        let (text, list) = long_dictation(1_000);
        let began = Instant::now();
        let expected = apply_one_by_one(&text, &list);
        let before = began.elapsed();
        let began = Instant::now();
        let result = apply(&text, &list);
        let now = began.elapsed();
        println!("1,000 entries, 2,000 words: {before:?} before, {now:?} now");
        assert_eq!(result, expected);
        assert_ne!(result, text);
        assert!(now * 5 < before, "{now:?} is not much less than {before:?}");
    }
}
