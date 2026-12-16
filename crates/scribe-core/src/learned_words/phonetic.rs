//! A small phonetic key: two spellings that sound alike get the same key, or
//! keys a letter or two apart ("nate builds" and n8builds both key to
//! `NTBLTS`, "natebills" to `NTBLS`).
//!
//! It is a simplification of Lawrence Philips' original Metaphone (1990),
//! for English sounds, written out here so the engine needs no new crate.
//! The rules, applied to the lower-case letters (digits are spelled out
//! first, see [`super::spell_digits`]; everything else is dropped):
//!
//! - A silent first letter goes: `kn`, `gn`, `pn`, `wr` and `ae` lose it;
//!   a first `x` sounds `S` and a first `wh` sounds `W`.
//! - Vowels (`a e i o u`) give `A` at the start and nothing elsewhere.
//! - `b` is `B`, except after `m` at the end ("climb").
//! - `c` is `S` before `e i y`, `X` (the "sh" sound) in `ch`, else `K`.
//! - `d` is `J` in `dge dgi dgy`, else `T`.
//! - `g` is silent in `gh` after the first letter ("eight", "night") and in
//!   a final `gn`; it is `J` before `e i y`, else `K`.
//! - `h` sounds `H` only between a letter that is not `c g p s t` and a
//!   vowel.
//! - `ph` is `F`; `sh` and `tch` are `X`; `sch` is `SK`; `th` is `0` (theta).
//! - `q` is `K`, `v` is `F`, `x` is `KS`, `z` is `S`.
//! - `w` and `y` sound only before a vowel.
//! - Every other consonant is itself, upper case.
//! - Repeated codes in a row collapse to one ("ll", "ck").
//!
//! [`similarity`] compares two keys as 1 minus their edit distance over the
//! longer one.

/// The phonetic key of `text` (any case, any characters).
pub fn key(text: &str) -> String {
    let spelled = super::spell_digits(&text.to_lowercase());
    let letters: Vec<char> = spelled.chars().filter(|c| c.is_ascii_lowercase()).collect();
    let mut codes: Vec<char> = Vec::with_capacity(letters.len());
    if letters.is_empty() {
        return String::new();
    }

    let is_vowel = |c: Option<&char>| matches!(c, Some('a' | 'e' | 'i' | 'o' | 'u'));
    let mut i = 0;
    // Silent first letters.
    match (letters.first(), letters.get(1)) {
        (Some('k' | 'g' | 'p'), Some('n')) | (Some('w'), Some('r')) | (Some('a'), Some('e')) => {
            i = 1
        }
        (Some('x'), _) => {
            codes.push('S');
            i = 1;
        }
        (Some('w'), Some('h')) => {
            codes.push('W');
            i = 2;
        }
        _ => {}
    }

    while i < letters.len() {
        let c = letters[i];
        let prev = i.checked_sub(1).and_then(|p| letters.get(p)).copied();
        let next = letters.get(i + 1).copied();
        let next2 = letters.get(i + 2).copied();
        let mut skip = 0;
        match c {
            'a' | 'e' | 'i' | 'o' | 'u' => {
                if i == 0 {
                    codes.push('A');
                }
            }
            'b' => {
                if !(prev == Some('m') && next.is_none()) {
                    codes.push('B');
                }
            }
            'c' => match next {
                Some('e' | 'i' | 'y') => codes.push('S'),
                Some('h') => {
                    codes.push('X');
                    skip = 1;
                }
                _ => codes.push('K'),
            },
            'd' => {
                if next == Some('g') && matches!(next2, Some('e' | 'i' | 'y')) {
                    codes.push('J');
                    skip = 1;
                } else {
                    codes.push('T');
                }
            }
            'g' => {
                if next == Some('h') {
                    if i == 0 {
                        codes.push('K');
                    }
                    skip = 1;
                } else if next == Some('n') && next2.is_none() {
                    // A final "gn" ("sign"): the g is silent.
                } else if matches!(next, Some('e' | 'i' | 'y')) {
                    codes.push('J');
                } else {
                    codes.push('K');
                }
            }
            'h' => {
                let after_sound = !matches!(prev, Some('c' | 'g' | 'p' | 's' | 't'));
                if after_sound && is_vowel(next.as_ref()) {
                    codes.push('H');
                }
            }
            'p' => {
                if next == Some('h') {
                    codes.push('F');
                    skip = 1;
                } else {
                    codes.push('P');
                }
            }
            's' => {
                if next == Some('h') {
                    codes.push('X');
                    skip = 1;
                } else if next == Some('c') && next2 == Some('h') {
                    codes.push('S');
                    codes.push('K');
                    skip = 2;
                } else {
                    codes.push('S');
                }
            }
            't' => {
                if next == Some('h') {
                    codes.push('0');
                    skip = 1;
                } else if next == Some('c') && next2 == Some('h') {
                    // "tch": the "ch" that follows gives the X.
                } else {
                    codes.push('T');
                }
            }
            'q' => codes.push('K'),
            'v' => codes.push('F'),
            'x' => {
                codes.push('K');
                codes.push('S');
            }
            'z' => codes.push('S'),
            'w' | 'y' => {
                if is_vowel(next.as_ref()) {
                    codes.push(c.to_ascii_uppercase());
                }
            }
            other => codes.push(other.to_ascii_uppercase()),
        }
        i += 1 + skip;
    }

    codes.dedup();
    codes.into_iter().collect()
}

/// How alike two keys are, from 0 (nothing alike) to 1 (the same key): 1
/// minus their edit distance over the longer key. Two empty keys are 0, not
/// alike, so a span with no letters never matches.
pub fn similarity(a: &str, b: &str) -> f32 {
    normalized_similarity(a, b)
}

/// 1 minus the Levenshtein distance of `a` and `b` (in characters) over the
/// longer of the two; 0 when both are empty.
pub(crate) fn normalized_similarity(a: &str, b: &str) -> f32 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let longer = a.len().max(b.len());
    if longer == 0 {
        return 0.0;
    }
    1.0 - levenshtein(&a, &b) as f32 / longer as f32
}

/// The Levenshtein edit distance (insertions, deletions and substitutions,
/// each costing 1).
pub(crate) fn levenshtein(a: &[char], b: &[char]) -> usize {
    if a.is_empty() {
        return b.len();
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if ca == cb {
                diagonal
            } else {
                1 + diagonal.min(above).min(row[j])
            };
            diagonal = above;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spellings_that_sound_alike_share_a_key() {
        assert_eq!(key("nate builds"), "NTBLTS");
        assert_eq!(key("n8builds"), "NTBLTS");
        assert_eq!(key("tray bay"), key("Traybay"));
        assert_eq!(key("Philip"), key("Filip"));
        assert_eq!(key("knight"), key("night"));
        assert_eq!(key("Slint"), key("slant"));
        assert_eq!(key("cent"), key("sent"));
    }

    #[test]
    fn key_rules() {
        assert_eq!(key("natebills"), "NTBLS");
        assert_eq!(key("pass-env"), "PSNF");
        assert_eq!(key("pass end"), "PSNT");
        assert_eq!(key("thing"), "0NK");
        assert_eq!(key("church"), "XRX");
        assert_eq!(key("school"), "SKL");
        assert_eq!(key("xylophone"), "SLFN");
        assert_eq!(key("whisper"), "WSPR");
        assert_eq!(key("edge"), "AJ");
        assert_eq!(key("climb"), "KLM");
        assert_eq!(key("sign"), "SN");
        assert_eq!(key("ghost"), "KST");
        assert_eq!(key("ahead"), "AHT");
        assert_eq!(key("watch"), "WX");
        assert_eq!(key(""), "");
        assert_eq!(key("--"), "");
    }

    #[test]
    fn similarity_is_one_minus_relative_edit_distance() {
        assert_eq!(similarity("NTBLTS", "NTBLTS"), 1.0);
        assert!((similarity("NTBLS", "NTBLTS") - (1.0 - 1.0 / 6.0)).abs() < 1e-6);
        assert_eq!(similarity("", ""), 0.0);
        assert_eq!(similarity("ABC", ""), 0.0);
        assert_eq!(levenshtein(&['k', 'i', 't'], &['s', 'i', 't', 's']), 2);
    }
}
