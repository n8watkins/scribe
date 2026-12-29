//! The words of an entry, to click one in History and fix it.
//!
//! Words are counted over the whole entry, from 0. The closed row runs the
//! white space together and the open one draws a paragraph per line, but
//! neither adds or drops a word, so word n on the screen is word n of the
//! entry, whatever its place in bytes there.
#![forbid(unsafe_code)]

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation as _;

use super::engine::Place;

/// Where each word is, in bytes: letters and digits with what joins them
/// ("don't", "well-known", "3.5", "name@example.com"), without the
/// punctuation around it. An emoji is no word.
pub fn words(text: &str) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = Vec::new();
    for (at, piece) in text.split_word_bound_indices() {
        if !piece.contains(char::is_alphanumeric) {
            continue;
        }
        let word = at..at + piece.len();
        match found.last_mut() {
            Some(last) if joins(&text[last.end..word.start]) => last.end = word.end,
            _ => found.push(word),
        }
    }
    found
}

/// Whether what stands between two pieces makes them one word. Unicode
/// joins them at an apostrophe or a dot, not at these.
fn joins(between: &str) -> bool {
    matches!(between, "-" | "\u{2010}" | "\u{2011}" | "@")
}

/// Words `from` to `to` (both included) as a place in the text. Only words
/// of the line `from` is on: a rule has no line break in it. None when there
/// is no such word.
pub fn place(text: &str, from: usize, to: usize) -> Option<Place> {
    let words = words(text);
    let first = words.get(from)?;
    let last = words.get(same_line(text, &words, from, to.max(from)))?;
    Some(Place {
        start: first.start,
        text: text[first.start..last.end].to_string(),
    })
}

/// The word nearest to `to` that is on the same line as `from`.
pub fn reach(text: &str, from: usize, to: usize) -> usize {
    same_line(text, &words(text), from, to)
}

fn same_line(text: &str, words: &[Range<usize>], from: usize, to: usize) -> usize {
    let Some(start) = words.get(from) else {
        return from;
    };
    let breaks = |between: &str| between.contains('\n');
    if to >= from {
        (from..=to.min(words.len() - 1))
            .take_while(|&i| !breaks(&text[start.start..words[i].start]))
            .last()
            .unwrap_or(from)
    } else {
        (to..=from)
            .find(|&i| !breaks(&text[words[i].start..start.start]))
            .unwrap_or(from)
    }
}

/// The first and last word that `length` bytes from `start` touch.
pub fn words_in(text: &str, start: usize, length: usize) -> Option<(usize, usize)> {
    let end = start + length;
    let words = words(text);
    let touched = |word: &Range<usize>| word.start < end && word.end > start;
    let first = words.iter().position(touched)?;
    let last = words.iter().rposition(touched)?;
    Some((first, last))
}

/// How many words come before each of these lines.
pub fn before_each(lines: &[String]) -> Vec<usize> {
    let mut count = 0;
    lines
        .iter()
        .map(|line| {
            let before = count;
            count += words(line).len();
            before
        })
        .collect()
}
