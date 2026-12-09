//! The update screens' rules: the notes, the wording, which button and which
//! phase, and the actions reaching the engine's commands (through a fake).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use scribe_core::error::CommandError;
use scribe_core::events::CoreEvent;
use scribe_core::updates::{UpdateActivity, UpdateCheckResult, UpdateSnapshot};

use super::fixtures::{self, BETA, CURRENT, NEWER, NOTES, SHORT_NOTES};
use super::*;

// ---- notes ------------------------------------------------------------------

#[test]
fn notes_are_headings_paragraphs_and_bullets() {
    let notes = parse_notes(
        "### Features\n\n- First **bold** and `code`.\n- Second\n  continued [here](https://github.com/x/y) now.\n\nA paragraph\nover two lines.\n\n**Fixed**\n* star bullet",
    );
    assert_eq!(
        notes,
        vec![
            Note::Heading("Features".into()),
            Note::Bullet("First **bold** and `code`.".into()),
            Note::Bullet("Second continued [here](https://github.com/x/y) now.".into()),
            Note::Paragraph("A paragraph over two lines.".into()),
            Note::Heading("Fixed".into()),
            Note::Bullet("star bullet".into()),
        ]
    );
}

#[test]
fn an_indented_dash_is_not_a_new_bullet() {
    // `parseNotes`: a bullet that starts with two spaces continues the item above.
    let notes = parse_notes("- one\n  - two");
    assert_eq!(notes, vec![Note::Bullet("one - two".into())]);
}

#[test]
fn text_outside_a_list_is_plain_and_html_is_never_markup() {
    assert_eq!(
        parse_notes("<b>x</b> & more"),
        vec![Note::Paragraph("<b>x</b> & more".into())]
    );
    assert_eq!(strip_inline("**a** `b` [c](https://x.y/z) d"), "a b c d");
    // A link that is not https stays as written.
    assert_eq!(strip_inline("[c](http://x.y)"), "[c](http://x.y)");
    assert_eq!(strip_inline("**unclosed"), "**unclosed");
}

fn text(s: &str) -> Inline {
    Inline {
        kind: InlineKind::Text,
        text: s.into(),
        url: String::new(),
    }
}
fn strong(s: &str) -> Inline {
    Inline {
        kind: InlineKind::Strong,
        text: s.into(),
        url: String::new(),
    }
}
fn code(s: &str) -> Inline {
    Inline {
        kind: InlineKind::Code,
        text: s.into(),
        url: String::new(),
    }
}
fn link(s: &str, url: &str) -> Inline {
    Inline {
        kind: InlineKind::Link,
        text: s.into(),
        url: url.into(),
    }
}

#[test]
fn inline_marks_are_bold_code_and_https_links() {
    assert_eq!(
        parse_inline(
            "Use **Get beta** with `Install`, see [the page](https://github.com/n8watkins/scribe/releases)."
        ),
        vec![
            text("Use "),
            strong("Get beta"),
            text(" with "),
            code("Install"),
            text(", see "),
            link("the page", "https://github.com/n8watkins/scribe/releases"),
            text("."),
        ]
    );
    // Marks next to each other, at both ends.
    assert_eq!(
        parse_inline("**a**`b`[c](https://d)"),
        vec![strong("a"), code("b"), link("c", "https://d")]
    );
    assert_eq!(parse_inline(""), vec![]);
}

/// Text that looks like markup but is not, exactly as `parseInline`'s
/// pattern leaves it (`app/src/lib/releaseNotes.ts`).
#[test]
fn malformed_marks_stay_as_written() {
    for written in [
        "**unclosed",
        "unopened**",
        "****",
        "a ** b",
        "2 * 3 * 4",
        "*single*",
        "`unclosed",
        "``",
        "[no address]",
        "[text](http://example.com)",
        "[text](https://)",
        "[text](https://a b)",
        "[text] (https://example.com)",
        "[](https://example.com)",
        "[text](https://example.com",
        "<b>html</b> & <script>x</script>",
        "_under_ ~strike~ # not a heading",
    ] {
        assert_eq!(parse_inline(written), vec![text(written)], "{written}");
        assert_eq!(
            strip_inline(written),
            written.split_whitespace().collect::<Vec<_>>().join(" ")
        );
    }
}

#[test]
fn marks_do_not_nest_and_the_first_from_the_left_wins() {
    // Inside bold, a code mark is text, as in today's.
    assert_eq!(parse_inline("**a `b` c**"), vec![strong("a `b` c")]);
    // Bold may not hold a star: the pattern finds the next pair instead,
    // here the space between two pairs (checked against `parseInline`).
    assert_eq!(
        parse_inline("**a*b** **c**"),
        vec![text("**a*b"), strong(" "), text("c**")]
    );
    // `***x**`: the bold starts at the second star.
    assert_eq!(parse_inline("***x**"), vec![text("*"), strong("x")]);
    // Code wins over the bold that starts inside it.
    assert_eq!(parse_inline("`**x**`"), vec![code("**x**")]);
    // A label may hold `[` (not `]`), and the address ends at `)`.
    assert_eq!(
        parse_inline("[a [b](https://x.y/z)"),
        vec![link("a [b", "https://x.y/z")]
    );
    assert_eq!(
        parse_inline("[a](https://x.y/(z))"),
        vec![link("a", "https://x.y/(z"), text(")")]
    );
    // Not https, then a real link after it.
    assert_eq!(
        parse_inline("[x](http://a) [y](https://b)"),
        vec![text("[x](http://a) "), link("y", "https://b")]
    );
    // Unicode around the marks.
    assert_eq!(
        parse_inline("Été **ünï** `çø`"),
        vec![text("Été "), strong("ünï"), text(" "), code("çø")]
    );
}

fn word_texts(line: &str) -> Vec<String> {
    words(&parse_inline(line), false)
        .iter()
        .map(|w| {
            w.runs
                .iter()
                .map(|r| format!("{}{}", r.text, if r.space { "_" } else { "" }))
                .collect::<Vec<_>>()
                .join("|")
        })
        .collect()
}

#[test]
fn lines_break_after_spaces_and_hyphens_but_not_inside_marks_glued_to_text() {
    assert_eq!(word_texts("one two"), vec!["one_", "two"]);
    // White space collapses, and none is kept at either end.
    assert_eq!(word_texts("  one \t two  "), vec!["one_", "two"]);
    // After a hyphen before a letter, not before a digit.
    assert_eq!(word_texts("built-in v-3"), vec!["built-", "in_", "v-3"]);
    // Punctuation stays with the mark before it.
    assert_eq!(word_texts("**bold**, `x`."), vec!["bold|,_", "x|."]);
    // A space inside bold or code is the mark's own.
    assert_eq!(word_texts("**a b** c"), vec!["a_", "b|_", "c"]);
    assert_eq!(word_texts("`a b`"), vec!["a_", "b"]);
}

#[test]
fn a_link_is_one_word_with_its_own_text() {
    let w = words(
        &parse_inline("see [the  release page](https://x.y) now"),
        false,
    );
    let link = w
        .iter()
        .flat_map(|w| &w.runs)
        .find(|r| r.kind == InlineKind::Link)
        .expect("a link run");
    assert_eq!(link.text, "the release page");
    assert_eq!(link.url, "https://x.y");
    assert!(!link.space);
    // Nothing else in the line is underlined, and its words are whole.
    let texts: Vec<String> = w.iter().map(Word::text).collect();
    assert_eq!(texts, vec!["see", "the release page", "now"]);
}

#[test]
fn a_code_piece_over_two_words_has_one_left_and_one_right_edge() {
    let w = words(&parse_inline("run `cargo test lib` now"), false);
    let code: Vec<&Run> = w
        .iter()
        .flat_map(|w| &w.runs)
        .filter(|r| r.kind == InlineKind::Code)
        .collect();
    assert_eq!(code.len(), 3);
    assert!(code[0].opens && !code[0].closes);
    assert!(!code[1].opens && !code[1].closes);
    assert!(!code[2].opens && code[2].closes);
    assert_eq!(
        code.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
        vec!["cargo", "test", "lib"]
    );
}

#[test]
fn a_heading_is_in_capitals() {
    let w = words(&parse_inline("Bug `fixes`"), true);
    assert_eq!(w[0].runs[0].text, "BUG");
    assert_eq!(w[1].runs[0].text, "FIXES");
}

#[test]
fn a_long_unbroken_word_is_one_word() {
    let hash = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
    assert_eq!(
        word_texts(&format!("sum {hash} ok")),
        vec!["sum_".to_string(), format!("{hash}_"), "ok".into()]
    );
}

/// A no-break space and its narrow and figure kin keep the words around
/// them together, as the browser does; only CSS's own white space (space,
/// tab, line breaks) collapses and breaks.
#[test]
fn a_no_break_space_is_not_a_break() {
    assert_eq!(
        word_texts("a 10\u{a0}MB file"),
        vec!["a_", "10\u{a0}MB_", "file"]
    );
    assert_eq!(word_texts("5\u{202f}%"), vec!["5\u{202f}%"]);
    assert_eq!(word_texts("1\u{2007}000"), vec!["1\u{2007}000"]);
    assert_eq!(word_texts("x\u{2060}y z"), vec!["x\u{2060}y_", "z"]);
    // Kept inside bold and code too, and in what a screen reader reads.
    assert_eq!(word_texts("**10\u{a0}MB** ok"), vec!["10\u{a0}MB|_", "ok"]);
    assert_eq!(word_texts("`10\u{a0}MB`"), vec!["10\u{a0}MB"]);
    assert_eq!(strip_inline(" 10\u{a0}MB \t file "), "10\u{a0}MB file");
    // A no-break space at either end of a line is a character, not white
    // space to trim.
    assert_eq!(word_texts("\u{a0}a"), vec!["\u{a0}a"]);
}

#[test]
fn words_of_non_ascii_text_keep_their_characters() {
    assert_eq!(
        word_texts("naïve café über"),
        vec!["naïve_", "café_", "über"]
    );
    // Capitals beyond ASCII in a heading, and a word that grows when
    // capitalized.
    let w = words(&parse_inline("größe ändern"), true);
    assert_eq!(
        w.iter().map(Word::text).collect::<Vec<_>>(),
        vec!["GRÖSSE", "ÄNDERN"]
    );
    // Emoji and combining marks stay in their word.
    assert_eq!(
        word_texts("ok 👍🏽 e\u{301}t\u{e9}"),
        vec!["ok_", "👍🏽_", "e\u{301}t\u{e9}"]
    );
    // CJK text may break between characters, as the browser breaks it.
    assert_eq!(word_texts("日本語"), vec!["日", "本", "語"]);
}

/// A word wider than a line is drawn one character at a time, each in its
/// run's style: a code piece keeps one left edge on its first character
/// and one right edge on its last, and the space after a run stays on its
/// last character.
#[test]
fn a_long_words_characters_keep_their_style_and_edges() {
    let hash = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    let w = words(&parse_inline(&format!("`{hash}`, ok")), false);
    let chars = w[0].characters();
    assert_eq!(chars.len(), 65, "64 code characters and the comma");
    assert!(chars[..64].iter().all(|r| r.kind == InlineKind::Code));
    assert!(chars[0].opens && !chars[0].closes);
    assert!(chars[1..63].iter().all(|r| !r.opens && !r.closes));
    assert!(!chars[63].opens && chars[63].closes);
    assert_eq!(chars[64].kind, InlineKind::Text);
    assert_eq!(chars[64].text, ",");
    // The space after the whole word hangs: no character carries it, so
    // the last one cannot be wrapped alone by it.
    assert!(chars.iter().all(|r| !r.space));
    // A space inside the word (between two of its runs) stays on the last
    // character before it.
    let w = words(&parse_inline("`a b`"), false);
    assert_eq!(w.len(), 2);
    let first = w[0].characters();
    assert!(first.last().is_some_and(|r| r.text == "a" && !r.space));
    assert_eq!(
        chars.iter().map(|r| r.text.as_str()).collect::<String>(),
        format!("{hash},")
    );
    // Bold keeps its kind; an accented letter and an emoji with its skin
    // tone are one character each (a line may break before an emoji, so
    // it is a word of its own here).
    let w = words(&parse_inline("**ab\u{301}c👍🏽**"), false);
    let chars: Vec<Run> = w.iter().flat_map(Word::characters).collect();
    assert_eq!(
        chars.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
        vec!["a", "b\u{301}", "c", "👍🏽"]
    );
    assert!(chars.iter().all(|r| r.kind == InlineKind::Strong));
}

/// A long word gets its characters only when it can be wider than a line
/// and is not past the cap: a 2,000-character token wraps as one plain
/// text instead of building thousands of elements.
#[test]
fn only_words_that_can_be_long_get_their_characters() {
    let chars_of = |text: &str| {
        let model = note_words(text, false, &mut 0);
        let word = slint::Model::row_data(&model, 0).expect("a word");
        slint::Model::row_count(&word.chars)
    };
    assert_eq!(chars_of("short"), 0);
    assert_eq!(chars_of(&"x".repeat(LONG_FROM - 1)), 0);
    assert_eq!(chars_of(&"x".repeat(LONG_FROM)), LONG_FROM);
    assert_eq!(chars_of(&format!("`{}`", "a".repeat(64))), 64);
    assert_eq!(chars_of(&"x".repeat(LONG_CAP)), LONG_CAP);
    assert_eq!(chars_of(&"x".repeat(LONG_CAP + 1)), 0);
    assert_eq!(chars_of(&"x".repeat(2000)), 0);
}

#[test]
fn a_link_in_a_heading_is_a_link_in_capitals() {
    let notes =
        parse_notes("## See the [release page](https://github.com/n8watkins/scribe/releases)");
    let Note::Heading(text) = &notes[0] else {
        panic!("a heading: {notes:?}");
    };
    let w = words(&parse_inline(text), true);
    let link = w
        .iter()
        .flat_map(|w| &w.runs)
        .find(|r| r.kind == InlineKind::Link)
        .expect("the heading's link");
    assert_eq!(link.text, "RELEASE PAGE");
    assert_eq!(link.url, "https://github.com/n8watkins/scribe/releases");
    assert_eq!(strip_inline(text).to_uppercase(), "SEE THE RELEASE PAGE");
}

/// Lines with no words: empty marks stay as written, marks around only
/// spaces make no words, and nothing panics.
#[test]
fn empty_and_marks_only_lines() {
    // `**` around a space is a bold piece of one space: no word at all.
    assert!(words(&parse_inline("** **"), false).is_empty());
    assert_eq!(strip_inline("** **"), "");
    // `****` is not a mark (it needs text inside), so it stays as written.
    assert_eq!(word_texts("****"), vec!["****"]);
    assert_eq!(word_texts("``"), vec!["``"]);
    assert!(words(&parse_inline("` `"), false).is_empty());
    assert!(words(&parse_inline(""), false).is_empty());
    assert!(words(&parse_inline("   "), false).is_empty());
    // A line of only marks between bullets still reads as a bullet.
    assert_eq!(
        parse_notes("- ** **\n- `x`"),
        vec![Note::Bullet("** **".into()), Note::Bullet("`x`".into())]
    );
    // A bold-only line is a heading; a bold space alone is not.
    assert_eq!(
        parse_notes("**Fixes**"),
        vec![Note::Heading("Fixes".into())]
    );
    assert_eq!(parse_notes("** **"), vec![Note::Heading("".into())]);
}

/// Every link in the fixtures' notes is one the real engine opens: the
/// proofs and pictures never show a link that would be refused.
#[test]
fn the_fixtures_links_pass_the_real_release_page_rule() {
    let mut links = 0;
    for notes in [
        fixtures::NOTES,
        fixtures::RICH_NOTES,
        fixtures::LONG_NOTES,
        fixtures::PARAGRAPH_NOTES,
        SHORT_NOTES,
    ] {
        for note in parse_notes(notes) {
            let (Note::Heading(text) | Note::Paragraph(text) | Note::Bullet(text)) = note;
            for piece in parse_inline(&text) {
                if piece.kind == InlineKind::Link {
                    links += 1;
                    assert_eq!(
                        scribe_desktop::open::release_link(&piece.url).as_deref(),
                        Ok(piece.url.as_str()),
                        "{}",
                        piece.url
                    );
                }
            }
        }
    }
    assert_eq!(links, 4, "the fixtures' links were all checked");
}

#[test]
fn versions_are_shortened_and_found_in_the_changelog() {
    assert_eq!(short_version("0.10.2"), "0.10");
    assert_eq!(short_version("0.9.1-42"), "0.9");
    assert_eq!(short_version("7"), "7");
    let log = "# Changelog\n\n## v0.2.0 - 2026-01-02\n\n- two\n\n## 0.1.0\n\n- one\n";
    assert_eq!(notes_for_version(log, "0.2.0").as_deref(), Some("- two"));
    assert_eq!(notes_for_version(log, "0.1.0").as_deref(), Some("- one"));
    assert_eq!(notes_for_version(log, "0.1"), None);
    assert_eq!(notes_for_version(log, "0.3.0"), None);
}

#[test]
fn this_build_carries_its_own_notes() {
    // The bundled changelog is read at build time, as the web view's is.
    let newest = CHANGELOG
        .lines()
        .find_map(|line| line.strip_prefix("## "))
        .and_then(|heading| heading.split_whitespace().next())
        .map(|v| v.trim_start_matches('v').to_string())
        .expect("the changelog has a release");
    assert!(bundled_notes(&newest).is_some(), "notes for {newest}");
}

#[test]
fn beta_versions_are_release_candidates() {
    assert!(is_beta_version("0.18.0-rc.1"));
    assert!(is_beta_version("v0.18.0-rc.0"));
    assert!(!is_beta_version("0.18.0"));
    assert!(!is_beta_version("0.18.0-rc.01"));
    assert!(!is_beta_version("0.18-rc.1"));
}

// ---- the Updates card -------------------------------------------------------------

fn panel_of(name: &str) -> PanelView {
    fixtures::scene_named(name).expect(name).model.panel()
}

#[test]
fn a_copy_that_has_not_checked_says_where_it_looks() {
    let panel = panel_of("panel-idle");
    assert_eq!(panel.status, "Scribe checks GitHub for new versions.");
    assert_eq!(panel.poll, "Checks automatically");
    assert_eq!(panel.action, Action::None);
    assert_eq!(panel.check_text, "Check for updates");
    assert!(!panel.checking);
    assert!(panel.notes.is_empty());
}

#[test]
fn the_last_check_is_told_in_the_users_zone() {
    let panel = panel_of("panel-available");
    assert_eq!(
        panel.poll,
        "Checks automatically \u{b7} last checked 12:03:41 PM"
    );
    let mut model = fixtures::scene_named("panel-available").unwrap().model;
    model.set_utc_offset(FixedOffset::east_opt(2 * 3600).unwrap());
    assert!(model.panel().poll.ends_with("2:03:41 PM"));
}

#[test]
fn a_check_in_progress_and_its_answers() {
    assert_eq!(panel_of("panel-checking").check_text, "Checking...");
    assert!(panel_of("panel-checking").checking);
    assert_eq!(
        panel_of("panel-up-to-date").status,
        "You're on the latest version."
    );
    assert_eq!(
        panel_of("panel-check-failed").status,
        "Could not reach GitHub. Check your connection and try again."
    );
    // Only one check at a time.
    let mut model = UpdateModel::new();
    assert!(model.begin_check());
    assert!(!model.begin_check());
}

#[test]
fn an_update_is_offered_with_its_notes_and_an_install_button() {
    let panel = panel_of("panel-available");
    assert_eq!(
        panel.status,
        format!("You're on an old version. v{NEWER} is available.")
    );
    assert_eq!(panel.action, Action::Install);
    assert_eq!(panel.action_text, format!("Install v{NEWER}"));
    assert!(!panel.action_busy);
    assert_eq!(panel.notes, parse_notes(NOTES));
    assert_eq!(
        panel_of("panel-available-short").notes,
        vec![Note::Paragraph(SHORT_NOTES.into())]
    );
    assert!(panel_of("panel-available-bare").notes.is_empty());
}

#[test]
fn an_install_in_progress_is_said_and_cannot_be_started_again() {
    let panel = panel_of("panel-downloading");
    assert_eq!(panel.status, "Downloading update... 42%");
    assert_eq!(panel.action_text, "Installing...");
    assert!(panel.action_busy);
    assert_eq!(
        panel_of("panel-waiting").status,
        "Ready. Installs when your dictation finishes."
    );
    assert_eq!(
        panel_of("panel-installing").status,
        "Installing... the app will restart."
    );
    assert!(panel_of("panel-installing").action_busy);
    let mut model = fixtures::scene_named("panel-downloading").unwrap().model;
    assert!(!model.begin_install());
}

#[test]
fn a_failed_install_says_why_and_can_be_tried_again() {
    let panel = panel_of("panel-failed");
    assert_eq!(
        panel.status,
        "The download was interrupted. Check your connection and try again."
    );
    assert_eq!(panel.action, Action::Install);
    assert_eq!(panel.action_text, format!("Install v{NEWER}"));
    assert!(!panel.action_busy);
    let mut model = fixtures::scene_named("panel-failed").unwrap().model;
    assert!(model.begin_install(), "Install is the retry");
}

#[test]
fn the_click_counts_as_installing_until_the_engine_moves_on() {
    let mut model = fixtures::scene_named("panel-available").unwrap().model;
    assert!(model.begin_install());
    assert!(model.panel().action_busy);
    assert_eq!(model.panel().action_text, "Installing...");
    // The engine's state changes: the click no longer holds the button.
    let mut next = model.snapshot().unwrap().clone();
    next.activity = UpdateActivity::Failed {
        version: None,
        message: "no".into(),
        automatic: false,
    };
    model.set_snapshot(next);
    assert!(!model.panel().action_busy);
    assert_eq!(model.panel().status, "no");
}

#[test]
fn a_refused_install_shows_the_refusal() {
    let mut model = fixtures::scene_named("panel-available").unwrap().model;
    assert!(model.begin_install());
    model.install_refused(&CommandError::new("update_install_failed", "Not now."));
    let panel = model.panel();
    assert_eq!(panel.status, "Not now.");
    assert!(!panel.action_busy);
}

#[test]
fn switches_show_what_is_stored_and_what_they_gate() {
    let off = panel_of("panel-checks-off");
    assert_eq!(
        off.poll,
        "Automatic checks are off \u{b7} last checked 12:03:41 PM"
    );
    assert!(!off.auto_check);
    assert!(!off.auto_install_enabled);
    assert_eq!(
        off.blocked,
        "Off because Automatically check for updates is off."
    );
    let on = panel_of("panel-idle");
    assert!(on.auto_check && on.auto_install && on.auto_install_enabled);
    assert_eq!(on.blocked, "");
    assert_eq!(
        on.hint,
        "Installs new versions on launch, with a Scribe screen and no Windows installer popups."
    );
    assert!(
        !on.beta_offered,
        "beta is hidden until the engine offers it"
    );
}

#[test]
fn the_beta_switch_is_the_engines_to_offer() {
    let off = panel_of("panel-beta-offered");
    assert!(off.beta_offered && !off.beta);
    assert!(off.beta_hint.starts_with("Try the next version early"));
    let on = panel_of("panel-beta-on");
    assert!(on.beta);
    assert!(on.beta_hint.starts_with("You get the next version early"));
    assert_eq!(on.action_text, format!("Install v{BETA}"));
}

#[test]
fn a_beta_version_goes_at_once_when_the_switch_is_turned_off() {
    let mut model = fixtures::scene_named("panel-beta-on").unwrap().model;
    model.set(UpdateSetting::Beta, false);
    let panel = model.panel();
    assert_eq!(panel.action, Action::None);
    assert_eq!(panel.status, "Scribe checks GitHub for new versions.");
}

#[test]
fn an_msi_copy_downloads_instead_of_installing() {
    let panel = panel_of("panel-msi");
    assert!(!panel.in_app);
    assert_eq!(panel.action, Action::Download);
    assert_eq!(panel.action_text, format!("Download v{NEWER}"));
    assert_eq!(
        panel.manual_hint,
        "This copy was installed with the MSI package, so Scribe doesn't install updates itself. Download the new MSI from the release and run it."
    );
}

// ---- the full-window screen -------------------------------------------------------

fn overlay_of(name: &str) -> Option<OverlayView> {
    fixtures::scene_named(name).expect(name).model.overlay()
}

#[test]
fn the_full_window_screen_is_for_installs_nobody_clicked() {
    assert!(overlay_of("panel-downloading").is_none());
    assert!(overlay_of("panel-failed").is_none());
    assert!(overlay_of("panel-available").is_none());
    for activity in [
        UpdateActivity::Idle,
        UpdateActivity::Downloading {
            version: None,
            percent: None,
            automatic: false,
        },
    ] {
        assert!(overlay_for(&activity, None).is_none());
    }
}

#[test]
fn preparing_says_so_and_has_no_size() {
    let overlay = overlay_of("overlay-preparing").unwrap();
    assert_eq!(overlay.phase, Phase::Preparing);
    assert_eq!(overlay.title, "Updating Scribe\u{2026}");
    assert_eq!(overlay.detail, "Getting the latest version ready\u{2026}");
    assert!(overlay.indeterminate);
    assert_eq!(
        overlay.hint,
        "Scribe will reopen automatically when it\u{2019}s done."
    );
    assert!(overlay.notes.is_empty() && overlay.notes_title.is_empty());
}

#[test]
fn downloading_shows_the_percent_and_the_notes() {
    let overlay = overlay_of("overlay-downloading").unwrap();
    assert_eq!(overlay.phase, Phase::Downloading);
    assert_eq!(overlay.title, "Updating Scribe\u{2026}");
    assert_eq!(
        overlay.detail,
        format!("Downloading update v{NEWER}\u{2026} 42%")
    );
    assert!(!overlay.indeterminate);
    assert!((overlay.progress - 0.42).abs() < 1e-6);
    assert_eq!(overlay.notes_title, format!("What's new in v{NEWER}"));
    assert_eq!(overlay.notes, parse_notes(NOTES));
    let unsized_ = overlay_of("overlay-downloading-unsized").unwrap();
    assert_eq!(
        unsized_.detail,
        format!("Downloading update v{NEWER}\u{2026}")
    );
    assert!(unsized_.indeterminate);
}

#[test]
fn restarting_pins_the_bar_full() {
    let overlay = overlay_of("overlay-restarting").unwrap();
    assert_eq!(overlay.phase, Phase::Restarting);
    assert_eq!(overlay.title, "Restarting Scribe\u{2026}");
    assert_eq!(
        overlay.detail,
        "Installing and restarting. This only takes a moment."
    );
    assert!(!overlay.indeterminate);
    assert_eq!(overlay.progress, 1.0);
}

#[test]
fn a_failure_says_why_and_points_to_general() {
    let overlay = overlay_of("overlay-failed").unwrap();
    assert_eq!(overlay.phase, Phase::Error);
    assert_eq!(overlay.title, "Update paused");
    assert_eq!(
        overlay.detail,
        "The download was interrupted. Check your connection and try again. You can still install it from General, under Updates."
    );
    assert!(!overlay.indeterminate);
    assert!(overlay.hint.is_empty() && overlay.notes.is_empty());
}

#[test]
fn continue_goes_back_to_the_app_until_the_state_changes() {
    let mut model = fixtures::scene_named("overlay-failed").unwrap().model;
    assert!(model.overlay().is_some());
    model.dismiss_overlay();
    assert!(model.overlay().is_none());
    // A different failure shows again.
    let mut next = model.snapshot().unwrap().clone();
    next.activity = UpdateActivity::Failed {
        version: Some(NEWER.into()),
        message: "Other.".into(),
        automatic: true,
    };
    model.set_snapshot(next);
    assert!(model.overlay().is_some());
}

// ---- the "What's new" line --------------------------------------------------------

#[test]
fn the_banner_names_the_short_version() {
    let banner = fixtures::scene_named("banner-whats-new")
        .unwrap()
        .model
        .banner();
    assert_eq!(
        banner,
        Some(BannerView {
            text: "What's new in 0.19".into()
        })
    );
    let mut model = fixtures::scene_named("banner-whats-new").unwrap().model;
    model.dismiss_whats_new();
    assert!(model.banner().is_none());
}

#[test]
fn the_banner_needs_notes_for_that_version() {
    let mut model = UpdateModel::new();
    model.set_whats_new(Some("9999.0.0".into()));
    assert!(model.banner().is_none());
}

// ---- the actions reach the engine ---------------------------------------------------

#[derive(Default)]
struct Fake {
    calls: Mutex<Vec<String>>,
    installs: AtomicUsize,
    check_answer: Mutex<Option<Result<UpdateCheckResult, CommandError>>>,
    refuse_settings: Mutex<bool>,
    refuse_install: Mutex<bool>,
}

impl Fake {
    fn log(&self, call: impl Into<String>) {
        self.calls.lock().unwrap().push(call.into());
    }
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl UpdateEngine for Fake {
    fn snapshot(&self) -> UpdateSnapshot {
        fixtures::offering(NEWER, Some(SHORT_NOTES))
    }
    fn check(&self, background: bool) -> Result<UpdateCheckResult, CommandError> {
        self.log(format!("check {background}"));
        self.check_answer.lock().unwrap().take().unwrap_or_else(|| {
            Ok(UpdateCheckResult {
                current_version: CURRENT.into(),
                latest_version: NEWER.into(),
                update_available: true,
                release_url: "https://github.com/n8watkins/scribe/releases/tag/v0.20.0".into(),
                release_notes: None,
            })
        })
    }
    fn install(&self) -> Result<(), CommandError> {
        self.log("install");
        self.installs.fetch_add(1, Ordering::SeqCst);
        if *self.refuse_install.lock().unwrap() {
            return Err(CommandError::new("update_install_failed", "Not now."));
        }
        Ok(())
    }
    fn whats_new_pending(&self) -> Result<Option<String>, CommandError> {
        self.log("whats_new_pending");
        Ok(Some(CURRENT.to_string()))
    }
    fn dismiss_whats_new(&self, version: &str) -> Result<(), CommandError> {
        self.log(format!("dismiss {version}"));
        Ok(())
    }
    fn open_release_page(&self, url: &str) -> Result<(), CommandError> {
        self.log(format!("open {url}"));
        Ok(())
    }
    fn settings(&self) -> Result<UpdateSettings, CommandError> {
        self.log("settings");
        Ok(UpdateSettings {
            auto_check: true,
            auto_install: false,
            beta: false,
        })
    }
    fn set_setting(&self, setting: UpdateSetting, value: bool) -> Result<(), CommandError> {
        self.log(format!("set {} {value}", setting.key()));
        if *self.refuse_settings.lock().unwrap() {
            return Err(CommandError::new("invalid_settings", "Could not save."));
        }
        Ok(())
    }
}

fn screens() -> (UpdateScreens, Arc<Fake>) {
    let fake = Arc::new(Fake::default());
    (UpdateScreens::new(fake.clone()), fake)
}

#[test]
fn loading_reads_the_switches_and_the_pending_card() {
    let (screens, fake) = screens();
    screens.load();
    assert_eq!(fake.calls(), ["settings", "whats_new_pending"]);
    let model = screens.model();
    assert!(!model.settings().auto_install);
    assert_eq!(
        model.banner().map(|b| b.text),
        Some("What's new in 0.19".to_string())
    );
}

#[test]
fn check_for_updates_asks_the_engine_and_shows_its_answer() {
    let (screens, fake) = screens();
    let changes = Arc::new(AtomicUsize::new(0));
    let count = changes.clone();
    screens.on_change(move || {
        count.fetch_add(1, Ordering::SeqCst);
    });
    *fake.check_answer.lock().unwrap() = Some(Ok(UpdateCheckResult {
        current_version: CURRENT.into(),
        latest_version: CURRENT.into(),
        update_available: false,
        release_url: String::new(),
        release_notes: None,
    }));
    screens.check_now();
    assert_eq!(fake.calls(), ["check false"]);
    assert_eq!(
        screens.model().panel().status,
        "You're on the latest version."
    );
    assert!(!screens.model().panel().checking);
    // Once as the check began, once as it ended.
    assert_eq!(changes.load(Ordering::SeqCst), 2);
}

#[test]
fn a_failed_check_shows_the_reason() {
    let (screens, fake) = screens();
    *fake.check_answer.lock().unwrap() = Some(Err(CommandError::new(
        "update_check_failed",
        "No route to GitHub.",
    )));
    screens.check_now();
    assert_eq!(screens.model().panel().status, "No route to GitHub.");
}

#[test]
fn install_goes_to_the_engine_once() {
    let (screens, fake) = screens();
    screens.install_now();
    screens.install_now();
    assert_eq!(
        fake.installs.load(Ordering::SeqCst),
        1,
        "the click holds the button"
    );
    assert!(screens.model().panel().action_busy);
}

#[test]
fn a_refused_install_is_shown_and_can_be_retried() {
    let (screens, fake) = screens();
    *fake.refuse_install.lock().unwrap() = true;
    screens.install_now();
    assert_eq!(screens.model().panel().status, "Not now.");
    *fake.refuse_install.lock().unwrap() = false;
    screens.install_now();
    assert_eq!(fake.installs.load(Ordering::SeqCst), 2);
}

#[test]
fn the_engines_state_events_move_the_screens() {
    let (screens, _) = screens();
    assert!(screens.model().overlay().is_none());
    let snapshot = fixtures::scene_named("overlay-downloading")
        .unwrap()
        .model
        .snapshot()
        .unwrap()
        .clone();
    screens.on_event(&CoreEvent::UpdateState(snapshot));
    assert_eq!(screens.model().overlay().unwrap().phase, Phase::Downloading);
    // Events that are not about updates change nothing.
    screens.on_event(&CoreEvent::HotkeyAction("toggle_dictation".into()));
    assert_eq!(screens.model().overlay().unwrap().phase, Phase::Downloading);
}

#[test]
fn download_and_view_releases_open_the_release_pages() {
    let (screens, fake) = screens();
    // The calls run off the interface thread; wait for them.
    screens.view_releases();
    screens.download();
    for _ in 0..200 {
        if fake.calls().len() == 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let mut calls = fake.calls();
    calls.sort();
    assert_eq!(
        calls,
        [
            "open https://github.com/n8watkins/scribe/releases",
            "open https://github.com/n8watkins/scribe/releases/tag/v0.20.0",
        ]
    );
}

#[test]
fn a_switch_is_stored_and_goes_back_when_refused() {
    let (screens, fake) = screens();
    screens.load();
    let before = screens.model().settings();
    screens.store_setting(UpdateSetting::AutoCheck, false, before);
    assert_eq!(
        fake.calls().last().unwrap(),
        "set autoUpdateCheckEnabled false"
    );
    assert!(
        screens.model().panel().auto_check,
        "accepted: nothing to undo here"
    );
    *fake.refuse_settings.lock().unwrap() = true;
    screens.change(|m| m.set(UpdateSetting::Beta, true));
    screens.store_setting(UpdateSetting::Beta, true, before);
    let panel = screens.model().panel();
    assert!(!panel.beta, "refused: the switch goes back");
    assert_eq!(panel.status, "Could not save.");
}

#[test]
fn the_banner_close_remembers_and_see_what_changed_opens_the_notes() {
    let (screens, fake) = screens();
    screens.load();
    let opened = Arc::new(AtomicUsize::new(0));
    let count = opened.clone();
    screens.on_open_release_notes(move || {
        count.fetch_add(1, Ordering::SeqCst);
    });
    screens.open_whats_new();
    assert_eq!(opened.load(Ordering::SeqCst), 1);
    assert!(screens.model().banner().is_none());
    for _ in 0..200 {
        if fake.calls().iter().any(|c| c.starts_with("dismiss")) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(fake.calls().contains(&format!("dismiss {CURRENT}")));
}

#[test]
fn the_focus_check_is_the_engines_background_check() {
    let (screens, fake) = screens();
    screens.focus_check();
    for _ in 0..200 {
        if !fake.calls().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(fake.calls(), ["check true"]);
    // It never shows as a manual check.
    assert!(!screens.model().panel().checking);
}

#[test]
fn every_fixture_scene_has_a_name_once() {
    let scenes = fixtures::scenes();
    let mut names: Vec<_> = scenes.iter().map(|s| s.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), scenes.len());
}

// ---- the top bar's update button -----------------------------------------------------------

#[test]
fn the_top_bar_offers_the_engines_newer_release() {
    let mut model = UpdateModel::new();
    assert!(model.topbar().is_none(), "no state yet");
    model.set_snapshot(fixtures::snapshot());
    assert!(model.topbar().is_none(), "nothing on offer");
    model.set_snapshot(fixtures::offering(NEWER, None));
    assert_eq!(
        model.topbar(),
        Some(TopbarView {
            text: "Update v0.20.0".into(),
            hint: "Scribe v0.20.0 is available. Open General to install it".into(),
        })
    );
    // A copy that cannot install itself downloads instead.
    model.set_snapshot(UpdateSnapshot {
        install_in_app: false,
        ..fixtures::offering(NEWER, None)
    });
    assert_eq!(
        model.topbar().map(|t| t.hint),
        Some("Scribe v0.20.0 is available. Open General to download it".into())
    );
    // As today's `updateInfoFrom`: the engine's offer, beta or not, and
    // whatever an install is doing.
    model.set_snapshot(UpdateSnapshot {
        activity: UpdateActivity::Installing {
            version: BETA.into(),
            automatic: true,
        },
        ..fixtures::offering(BETA, None)
    });
    assert_eq!(
        model.topbar().map(|t| t.text),
        Some(format!("Update v{BETA}"))
    );
}

// ---- the proofs' engine ------------------------------------------------------------------------

#[test]
fn the_fixture_engine_answers_from_its_state_and_writes_what_it_hears() {
    let dir = tempfile::tempdir().unwrap();
    let journal = dir.path().join("calls.txt");
    let engine = Arc::new(fixtures::FixtureEngine::new(Some(journal.clone())));
    let screens = UpdateScreens::new(engine.clone());
    assert!(screens.model().topbar().is_none(), "it starts idle");
    let offered = fixtures::engine_state("available").unwrap();
    engine.set_snapshot(offered.clone());
    screens.on_event(&CoreEvent::UpdateState(offered));
    assert!(screens.model().topbar().is_some());
    engine.set_whats_new(Some(CURRENT.into()));
    screens.load();
    assert!(screens.model().banner().is_some());
    assert_eq!(engine.check(true).unwrap().latest_version, NEWER);
    engine.dismiss_whats_new(CURRENT).unwrap();
    assert_eq!(engine.whats_new_pending().unwrap(), None);
    assert_eq!(
        engine.calls(),
        ["check background", "dismiss-whats-new 0.19.0"]
    );
    assert_eq!(
        std::fs::read_to_string(&journal).unwrap(),
        "check background\ndismiss-whats-new 0.19.0\n"
    );
    // Every overlay scene names an engine state.
    for name in [
        "idle",
        "overlay-preparing",
        "overlay-downloading",
        "overlay-downloading-unsized",
        "overlay-restarting",
        "overlay-failed",
    ] {
        assert!(fixtures::engine_state(name).is_some(), "{name}");
    }
    assert!(fixtures::engine_state("nope").is_none());
}
