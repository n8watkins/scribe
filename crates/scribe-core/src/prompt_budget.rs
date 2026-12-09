//! Fits the context hint (and live transcription's running context) into
//! the prompt tokens whisper.cpp actually reads.
//!
//! whisper.cpp keeps only the LAST `n_text_ctx / 2 - 1` = 223 prompt tokens
//! (src/whisper.cpp in v1.9.1, `max_prompt_ctx` and `n_take1`), so a long hint
//! silently loses its first terms, the ones people put first because they
//! matter most. Scribe trims instead, keeping the front of the hint, and in
//! live transcription gives the running context only the room that is left,
//! so the hint is never pushed out.
//!
//! Token counts are a safe estimate tuned against whisper.cpp's tokenizer;
//! keep it in step with `estimateTokens` in src/lib/promptBudget.ts.

use unicode_segmentation::UnicodeSegmentation;

/// Prompt tokens whisper.cpp reads.
pub const PROMPT_TOKEN_LIMIT: usize = 223;
/// The custom words limit people see, in characters. Measured with
/// whisper.cpp's tokenizer, hints run 2.9 (a sentence full of names) to 3.7
/// (a plain list) characters per token, so 450 characters is at most about
/// 155 tokens, which leaves room for live transcription's context. The web
/// UI repeats it (`HINT_CHAR_LIMIT` in app/src/lib/promptBudget.ts); the
/// native shell reads it from here.
pub const HINT_CHAR_LIMIT: usize = 450;
/// Characters of the running transcript live transcription offers as
/// context when there is room.
pub const CONTEXT_MAX_CHARS: usize = 200;

/// A safe (high) estimate of the Whisper tokens in `text`.
pub fn estimate_tokens(text: &str) -> usize {
    let mut tokens = 0;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_alphabetic() {
            let mut word = String::from(c);
            while let Some(&next) = chars.peek() {
                if next.is_ascii_alphabetic() {
                    word.push(next);
                    chars.next();
                } else {
                    break;
                }
            }
            let lower = word.chars().all(|ch| ch.is_ascii_lowercase());
            tokens += if lower && word.len() <= 8 {
                1
            } else {
                word.len().div_ceil(3).max(1)
            };
        } else if c.is_ascii_digit() {
            let mut len: usize = 1;
            while chars.peek().is_some_and(|next| next.is_ascii_digit()) {
                chars.next();
                len += 1;
            }
            tokens += len.div_ceil(3);
        } else if !c.is_whitespace() {
            tokens += 1;
        }
    }
    tokens
}

/// The front of `hint` that fits in `budget` tokens, cut after a whole term
/// (at a comma, a line break or a space), so whisper.cpp never has to drop
/// the start of it.
pub fn fit_front(hint: &str, budget: usize) -> &str {
    let hint = hint.trim();
    if estimate_tokens(hint) <= budget {
        return hint;
    }
    let mut best = 0;
    for (index, c) in hint.char_indices() {
        if matches!(c, ',' | '\n' | ';' | ' ') {
            if estimate_tokens(&hint[..index]) > budget {
                break;
            }
            best = index;
        }
    }
    hint[..best].trim_end_matches([',', ';', ' ', '\n'])
}

/// The prompt for one live transcription segment: the hint (trimmed to fit)
/// first, then as much of the end of the running transcript as the remaining
/// room allows, at most [`CONTEXT_MAX_CHARS`]. The context stays next to the
/// new audio, where it helps continuity most, and it can never push the
/// hint out because it only gets the tokens the hint left.
pub fn prompt_with_context(hint: &str, accumulated: &str) -> String {
    let hint = fit_front(hint, PROMPT_TOKEN_LIMIT);
    let room = PROMPT_TOKEN_LIMIT
        .saturating_sub(estimate_tokens(hint))
        // The space between them.
        .saturating_sub(1);
    let context = context_tail(accumulated.trim(), room);
    match (hint.is_empty(), context.is_empty()) {
        (true, true) => String::new(),
        (false, true) => hint.to_string(),
        (true, false) => context.to_string(),
        (false, false) => format!("{} {}", hint, context),
    }
}

// The Words page's helpers for the hint, as the web UI writes them
// (app/src/lib/promptBudget.ts). Lengths are counted as JavaScript counts a
// string (UTF-16 units), so both shells show the same numbers.

/// JavaScript's `String.prototype.trim`: white space, line breaks and the
/// byte order mark.
fn js_trim(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

/// JavaScript's `\w`.
fn word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The length of the hint as the custom words counter shows it: the
/// trimmed text, in characters (`draft.trim().length`).
pub fn hint_length(text: &str) -> usize {
    js_trim(text).encode_utf16().count()
}

/// The terms of a hint: split at commas, line breaks, semicolons and the
/// word "and", each trimmed of spaces, dots and colons (`hintTerms`).
pub fn hint_terms(text: &str) -> Vec<String> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < chars.len() {
        let (at, c) = chars[i];
        let skip = if matches!(c, ',' | '\n' | ';') {
            1
        } else if text[at..].starts_with("and")
            && (i == 0 || !word_char(chars[i - 1].1))
            && chars.get(i + 3).is_none_or(|(_, next)| !word_char(*next))
        {
            3
        } else {
            0
        };
        if skip > 0 {
            pieces.push(&text[start..at]);
            i += skip;
            start = chars.get(i).map_or(text.len(), |(next, _)| *next);
        } else {
            i += 1;
        }
    }
    pieces.push(&text[start..]);
    pieces
        .into_iter()
        .map(|term| term.trim_matches(|c: char| c.is_whitespace() || c == '.' || c == ':'))
        .filter(|term| !term.is_empty())
        .map(str::to_string)
        .collect()
}

/// A comma list as one sentence, which Whisper follows better: a list makes
/// it write in list style (`hintAsSentence`, "Write it as a sentence").
pub fn hint_as_sentence(text: &str) -> String {
    let terms = hint_terms(text);
    let listed = match terms.as_slice() {
        [] => return String::new(),
        [one] => one.clone(),
        [head @ .., last] => format!("{} and {last}", head.join(", ")),
    };
    format!("My notes mention {listed}.")
}

/// Whether "Write it as a sentence" is offered: the hint has a comma and
/// does not already end like a sentence.
pub fn offers_sentence(text: &str) -> bool {
    text.contains(',') && !js_trim(text).ends_with(['.', '!', '?'])
}

/// The front of `text` that fits in `limit` characters, cut after a whole
/// term, for "Keep what fits" (`trimHintToChars`).
pub fn trim_hint_to_chars(text: &str, limit: usize) -> String {
    let trimmed = js_trim(text);
    let units: Vec<u16> = trimmed.encode_utf16().collect();
    if units.len() <= limit {
        return trimmed.to_string();
    }
    let head = &units[..(limit + 1).min(units.len())];
    let last = |unit: char| head.iter().rposition(|u| *u == unit as u16);
    let cut = last(',').max(last(' ')).filter(|cut| *cut > 0);
    let kept = String::from_utf16_lossy(match cut {
        Some(cut) => &head[..cut],
        None => &head[..limit],
    });
    kept.trim_end_matches(|c: char| c.is_whitespace() || c == ',' || c == ';')
        .to_string()
}

/// The longest end of `text`, at most [`CONTEXT_MAX_CHARS`] characters and
/// `budget` tokens, starting at a word where the text has spaces.
fn context_tail(text: &str, budget: usize) -> &str {
    if budget == 0 {
        return "";
    }
    // Walk back one whole character (grapheme cluster) at a time, so an
    // emoji sequence, a flag or a letter with its accent is never cut in
    // half, and stop before the cluster that would pass the limit.
    let mut start = text.len();
    let mut chars = 0;
    for (index, cluster) in text.grapheme_indices(true).rev() {
        chars += cluster.chars().count();
        if chars > CONTEXT_MAX_CHARS {
            break;
        }
        start = index;
    }
    let mut tail = &text[start..];
    if start > 0 {
        // Don't start mid-word.
        if let Some(rest) = after_first_space(tail) {
            if !rest.is_empty() {
                tail = rest;
            }
        }
    }
    while estimate_tokens(tail) > budget {
        tail = match after_first_space(tail) {
            Some(rest) => rest,
            // No spaces (Chinese, Japanese): drop a whole character at a time.
            None => match tail.grapheme_indices(true).nth(1) {
                Some((index, _)) => &tail[index..],
                None => "",
            },
        };
    }
    tail
}

/// What follows the first space in `text`. A space that carries a combining
/// mark is one character with it, so it is not a place to cut.
fn after_first_space(text: &str) -> Option<&str> {
    text.grapheme_indices(true)
        .find(|(_, cluster)| *cluster == " ")
        .map(|(index, _)| &text[index + 1..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimates_like_the_whisper_tokenizer_or_a_little_higher() {
        // Real counts from whisper.cpp v1.9.1 with base.en: 129 and 137.
        let focused = "Notes on n8builds, Appturnity and T-Hub, with Claude Code";
        assert!(estimate_tokens(focused) >= 15);
        assert_eq!(estimate_tokens("the repo"), 2);
        assert_eq!(estimate_tokens("Supabase"), 3);
        assert_eq!(estimate_tokens("whisper.cpp"), 3);
        assert_eq!(estimate_tokens(""), 0);
    }

    #[test]
    fn a_short_hint_is_kept_whole() {
        assert_eq!(fit_front("  Tauri, Claude  ", 223), "Tauri, Claude");
    }

    #[test]
    fn a_long_hint_keeps_its_front() {
        let terms: Vec<String> = (0..200).map(|i| format!("Term{i}")).collect();
        let hint = terms.join(", ");
        let fitted = fit_front(&hint, PROMPT_TOKEN_LIMIT);
        assert!(fitted.starts_with("Term0, Term1, Term2"));
        assert!(estimate_tokens(fitted) <= PROMPT_TOKEN_LIMIT);
        assert!(!fitted.ends_with(','));
        assert!(!fitted.contains("Term199"));
    }

    #[test]
    fn context_follows_the_hint_and_never_pushes_it_out() {
        let terms: Vec<String> = (0..40).map(|i| format!("Term{i}")).collect();
        let hint = terms.join(", ");
        let said = "and then we deployed it to the staging server ".repeat(10);
        let prompt = prompt_with_context(&hint, &said);
        assert!(prompt.starts_with("Term0, "));
        assert!(prompt.contains("Term39"));
        assert!(estimate_tokens(&prompt) <= PROMPT_TOKEN_LIMIT);
    }

    #[test]
    fn context_gets_up_to_200_characters_when_the_hint_is_short() {
        let said = "word ".repeat(100);
        let prompt = prompt_with_context("Tauri", &said);
        let context = prompt.strip_prefix("Tauri ").unwrap();
        assert!(context.len() <= CONTEXT_MAX_CHARS);
        assert!(context.len() > 150);
    }

    #[test]
    fn no_room_means_no_context() {
        let terms: Vec<String> = (0..200).map(|i| format!("Term{i}")).collect();
        let prompt = prompt_with_context(&terms.join(", "), "we said things");
        assert!(!prompt.contains("we said things"));
    }

    #[test]
    fn text_without_spaces_keeps_its_last_200_characters() {
        let prompt = prompt_with_context("", &"\u{e9}".repeat(300));
        assert_eq!(prompt.chars().count(), 200);
    }

    // The web UI's own cases (app/src/lib/promptBudget.test.ts), which the
    // native Words page must answer the same.
    const SUGGESTED: &str = "Nate's dev notes on n8builds, Appturnity, T-Hub, Scribe, Solara, Wren, PR Post, N8 Tray and pass-env, working with Claude, Claude Code, Codex, ChatGPT and Gemini: GitHub, GitHub Actions, worktree, monorepo, repo, PR, rebase, cherry-pick, CI, pnpm, Tauri, Supabase, Postgres, Drizzle, Cloudflare, wrangler, Vercel, Next.js, TypeScript, Tailwind, shadcn, whisper.cpp, Parakeet, WSL, localhost, subagent.";

    /// The cases both shells' tests read (`prompt_budget_cases.json`, also
    /// read by app/src/lib/promptBudget.test.ts).
    #[test]
    fn the_shared_cases_answer_as_the_web_ui_does() {
        let cases: serde_json::Value =
            serde_json::from_str(include_str!("prompt_budget_cases.json")).expect("the cases");
        assert_eq!(cases["limit"], HINT_CHAR_LIMIT);
        let text = |v: &serde_json::Value| v.as_str().expect("a string").to_string();
        for case in cases["terms"].as_array().expect("terms") {
            let want: Vec<String> = case["terms"].as_array().unwrap().iter().map(text).collect();
            assert_eq!(hint_terms(&text(&case["text"])), want, "{case}");
        }
        for case in cases["sentence"].as_array().expect("sentence") {
            assert_eq!(
                hint_as_sentence(&text(&case["text"])),
                text(&case["sentence"]),
                "{case}"
            );
        }
        for case in cases["trim"].as_array().expect("trim") {
            let limit = case["limit"].as_u64().unwrap() as usize;
            assert_eq!(
                trim_hint_to_chars(&text(&case["text"]), limit),
                text(&case["kept"]),
                "{case}"
            );
        }
    }

    const CLUSTERS: [(&str, &str); 4] = [
        ("family", "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}"),
        ("flag", "\u{1f1f3}\u{1f1f4}"),
        ("accent", "e\u{301}"),
        ("thumbs up", "\u{1f44d}\u{1f3fd}"),
    ];

    #[test]
    fn the_context_never_starts_in_the_middle_of_a_character() {
        for (name, cluster) in CLUSTERS {
            // Put the cut at every position inside the cluster.
            for filler in 190..=200 {
                let rest = "a".repeat(filler);
                let text = format!("{cluster}{rest}");
                let prompt = prompt_with_context("", &text);
                assert!(
                    prompt == rest || prompt == text,
                    "{name} cut in half with {filler} after it: {prompt:?}"
                );
                assert!(prompt.chars().count() <= CONTEXT_MAX_CHARS, "{name}");
            }
        }
    }

    #[test]
    fn a_full_hint_at_the_character_limit_leaves_room_for_context() {
        let full: String = SUGGESTED.repeat(2).chars().take(HINT_CHAR_LIMIT).collect();
        assert!(estimate_tokens(&full) + 50 <= PROMPT_TOKEN_LIMIT);
    }

    #[test]
    fn keep_what_fits_keeps_the_front_at_a_whole_term() {
        let terms: Vec<String> = (0..120).map(|i| format!("Term{i}")).collect();
        let trimmed = trim_hint_to_chars(&terms.join(", "), HINT_CHAR_LIMIT);
        assert!(trimmed.starts_with("Term0, Term1"));
        assert!(hint_length(&trimmed) <= HINT_CHAR_LIMIT);
        assert!(trimmed.ends_with(|c: char| c.is_ascii_digit()));
        assert_eq!(trim_hint_to_chars("short", HINT_CHAR_LIMIT), "short");
        assert_eq!(trim_hint_to_chars("  short  ", HINT_CHAR_LIMIT), "short");
        // No space or comma to cut at: the first `limit` characters.
        assert_eq!(trim_hint_to_chars("abcdefgh", 5), "abcde");
    }

    #[test]
    fn a_list_becomes_a_sentence() {
        assert_eq!(
            hint_as_sentence("Tauri, Claude, worktree"),
            "My notes mention Tauri, Claude and worktree."
        );
        assert_eq!(hint_as_sentence("  "), "");
        assert_eq!(
            hint_as_sentence("Tauri and Claude; Codex\nsandbox: Wren."),
            "My notes mention Tauri, Claude, Codex and sandbox: Wren."
        );
        // "and" inside a word is no separator.
        assert_eq!(
            hint_as_sentence("Android, Sandy"),
            "My notes mention Android and Sandy."
        );
    }

    #[test]
    fn the_sentence_button_shows_for_a_list_only() {
        assert!(offers_sentence("Tauri, Claude"));
        assert!(!offers_sentence("Tauri Claude"));
        assert!(!offers_sentence("My notes mention Tauri, Claude.  "));
        assert!(!offers_sentence("Tauri, Claude?"));
    }

    #[test]
    fn the_counter_counts_the_trimmed_text_as_javascript_does() {
        assert_eq!(hint_length("  Tauri \n"), 5);
        // One character outside the Basic Multilingual Plane is two units.
        assert_eq!(hint_length("\u{1F600}"), 2);
    }

    #[test]
    fn dropping_for_room_removes_whole_characters() {
        let thumbs = "\u{1f44d}\u{1f3fd}";
        for (name, cluster) in CLUSTERS {
            let text = format!("{cluster}{thumbs}");
            // One token more than the thumbs-up needs: a character-at-a-time
            // drop would keep the tail end of the cluster in front of it.
            let tail = context_tail(&text, estimate_tokens(thumbs) + 1);
            assert_eq!(tail, thumbs, "{name}");
        }
    }

    #[test]
    fn a_space_with_a_combining_mark_is_not_a_cut_point() {
        // 9 letters, a space carrying an accent, then 190 letters: the cut
        // falls in the letters, and the only space is not a place to cut.
        let text = format!("{} \u{301}{}", "x".repeat(9), "b".repeat(190));
        let prompt = prompt_with_context("", &text);
        assert!(!prompt.starts_with('\u{301}'), "{prompt:?}");
    }

    #[test]
    fn either_part_alone() {
        assert_eq!(prompt_with_context("", ""), "");
        assert_eq!(prompt_with_context("Tauri", ""), "Tauri");
        assert_eq!(prompt_with_context("", "hello there"), "hello there");
    }
}
