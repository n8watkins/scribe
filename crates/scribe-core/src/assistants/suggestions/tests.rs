//! What the user decides and what it does to `replacements.txt` and to the
//! history. What an assistant is told is tested with whole calls in
//! `assistants/tests.rs`. All words are invented.

use std::fs;

use chrono::TimeDelta;

use super::*;
use crate::{
    assistants::{add, disconnect},
    core::test_core::TestCore,
    dictation::voice_wait_tests::saved_text,
    local_day::test_zones::utc,
    note_sync::NoteSyncWorker,
    transcript::TranscriptOrigin,
};

const NOON: &str = "2026-12-28T12:00:00Z";

fn row(heard: &str, written: &str) -> TextReplacement {
    TextReplacement {
        from: heard.into(),
        to: written.into(),
    }
}

fn entry(id: &str, at: &str, text: &str) -> Transcript {
    let mut entry = Transcript::new_last_buffer(text, None, None, None).unwrap();
    entry.id = id.into();
    entry.created_at = utc(at);
    entry
}

struct Words {
    test: TestCore,
    claude: Assistant,
}

impl Words {
    /// With these lines in replacements.txt.
    fn new(rules: &str) -> Self {
        let test = TestCore::new();
        fs::write(test.core.replacements().path(), rules).unwrap();
        let (claude, _) = add(&test.core, "Claude", utc(NOON)).unwrap();
        Self { test, claude }
    }

    fn core(&self) -> &Core {
        &self.test.core
    }

    fn has(&self, entries: impl IntoIterator<Item = Transcript>) {
        let db = self.core().backend().db().unwrap();
        for entry in entries {
            db.save_note_transcript(&entry).unwrap();
        }
    }

    fn text(&self, id: &str) -> String {
        let db = self.core().backend().db().unwrap();
        db.get_transcript_by_id(id).unwrap().unwrap().text
    }

    fn propose_as(&self, by: &Assistant, heard: &str, written: &str, at: &str) -> Outcome {
        let rules = self.core().replacements().current().rows;
        let proposal = Proposal {
            heard,
            written,
            reason: "it is a name",
            transcript_ids: Vec::new(),
        };
        let db = self.core().backend().db().unwrap();
        let answer = db.propose(by, true, &proposal, &rules, utc(at)).unwrap();
        answer.0
    }

    /// The id of a new suggestion of Claude's.
    fn waits(&self, heard: &str, written: &str) -> String {
        let outcome = self.propose_as(&self.claude, heard, written, NOON);
        assert_eq!(outcome, Outcome::Waiting);
        self.all().into_iter().next_back().unwrap().id
    }

    /// Every suggestion, in the order they came.
    fn all(&self) -> Vec<Suggestion> {
        let db = self.core().backend().db().unwrap();
        let mut all = db.suggestions("1 = 1", &[]).unwrap();
        all.sort_by_key(|one| one.created_at);
        all
    }

    fn state(&self, id: &str) -> (SuggestionState, u32) {
        let db = self.core().backend().db().unwrap();
        let one = db.suggestion(id).unwrap();
        (one.state, one.undos)
    }

    fn review(&self) -> Review {
        list(self.core(), utc(NOON)).unwrap()
    }

    fn file(&self) -> String {
        fs::read_to_string(self.core().replacements().path()).unwrap()
    }

    /// The counts the interface was told.
    fn told(&self) -> Vec<u32> {
        let events = self.test.host.events().into_iter();
        events
            .filter_map(|event| match event {
                CoreEvent::SuggestionsChanged { waiting } => Some(waiting),
                _ => None,
            })
            .collect()
    }

    fn done(self) {
        self.test.core.shutdown();
    }
}

// What can be a rule.

#[test]
fn a_pair_that_would_be_another_rule_is_refused() {
    let marks = "What was heard can't begin with # or have an arrow like ->, and neither \
                 text can begin or end with a quotation mark.";
    let word = "What was heard needs a letter or a digit.";
    for (heard, written, why) in [
        ("a\nthe -> evil", "b", HIDDEN),
        ("a", "b\nthe -> evil", HIDDEN),
        ("a", "b\r\nthe -> evil", HIDDEN),
        ("a\u{2028}c", "b", HIDDEN),
        ("a", "b\u{2029}c", HIDDEN),
        ("a", "b\u{85}c", HIDDEN),
        ("a\tb", "b", HIDDEN),
        ("a", "b\0", HIDDEN),
        ("a", "b\u{1b}[31m", HIDDEN),
        // Shown in another order than written, or not at all.
        ("a", "b\u{202e}c", HIDDEN),
        ("a", "b\u{2066}c", HIDDEN),
        ("a", "b\u{200b}c", HIDDEN),
        ("a\u{feff}b", "c", HIDDEN),
        ("a", "b\u{e0041}", HIDDEN),
        ("a -> b", "c", marks),
        ("a => b", "c", marks),
        ("a \u{2192} b", "c", marks),
        ("# a", "b", marks),
        ("#a", "b", marks),
        ("\"a\"", "b", marks),
        ("a", "\"b\"", marks),
        ("a", "'b'", marks),
        ("", "b", word),
        ("  ", "b", word),
        ("->", "b", word),
        ("?!", "b", word),
        ("a", " ", "What to write is empty."),
        ("a", "a", "Both texts are the same."),
        ("a", " a ", "Both texts are the same."),
    ] {
        assert_eq!(rule(heard, written), Err(why), "{heard:?} {written:?}");
    }
    for (heard, written) in [
        ("nate bulds", "n8builds"),
        (" nate bulds ", "n8builds"),
        ("claude", "Claude"),
        ("c sharp", "C#"),
        ("arrow", "a -> b"),
        ("its", "it's"),
        ("see plus plus", "C++"),
        (
            "\u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645}",
            "x",
        ),
    ] {
        let rule = rule(heard, written).unwrap();
        assert_eq!(rule, row(heard.trim(), written));
        assert!(reads_back(&rule));
    }
}

/// Whatever the marks and wherever they stand: a pair that is taken is one
/// line of the file, and that line is this pair.
#[test]
fn a_pair_that_is_taken_is_exactly_one_line() {
    let marks = [
        "", "#", "->", "=>", "\u{2192}", "\"", "'", "\n", "\r", "\t", " ", "\u{2028}", "`", "=",
        ">", "-", "\\",
    ];
    let mut taken = 0;
    for before in marks {
        for between in marks {
            for after in marks {
                let odd = format!("{before}x{between}y{after}");
                for (heard, written) in [(odd.as_str(), "z"), ("z", odd.as_str())] {
                    let Ok(rule) = rule(heard, written) else {
                        continue;
                    };
                    taken += 1;
                    let words = Words::file_after(&rule);
                    assert_eq!(words, [row("keep", "Keep"), rule], "{odd:?}");
                }
            }
        }
    }
    assert!(taken > 1000, "{taken}");
}

impl Words {
    /// The rows of a file with one rule after `rule` was put in it.
    fn file_after(rule: &TextReplacement) -> Vec<TextReplacement> {
        let line = crate::replacements_file::format_row(rule);
        let text = format!("keep -> Keep\n{line}\n");
        crate::replacements_file::parse(&text).0
    }
}

// Approve and turn down.

#[test]
fn an_approved_suggestion_is_a_rule_and_the_rest_of_the_file_stays() {
    let words = Words::new("# mine\nNate Bulds => Nate\nb -> B\n");
    let change = words.waits("nate bulds", "n8builds");
    let new = words.waits("cloud code", "Claude Code");
    assert_eq!(words.file(), "# mine\nNate Bulds => Nate\nb -> B\n");
    let waiting = words.review().waiting;
    assert_eq!(
        waiting[0].preview.warnings,
        [Warning::ChangesRule {
            heard: "Nate Bulds".into(),
            old: "Nate".into()
        }]
    );
    assert_eq!(waiting[1].preview.warnings, []);

    let both = [change.clone(), new.clone()];
    let approval = approve(words.core(), &both, utc(NOON)).unwrap();
    assert_eq!(approval.added, 2);
    let file = "# mine\nnate bulds -> n8builds\nb -> B\ncloud code -> Claude Code\n";
    assert_eq!(words.file(), file);
    assert_eq!(approval.rules, words.core().replacements().current());
    assert_eq!(words.told(), [0]);
    for id in &both {
        assert_eq!(words.state(id), (SuggestionState::Approved, 0));
    }

    let again = approve(words.core(), &both, utc(NOON)).unwrap();
    assert_eq!((again.added, words.file().as_str()), (0, file));
    let gone = approve(words.core(), &["none".into()], utc(NOON)).unwrap_err();
    assert_eq!(gone.code, "suggestion_not_found");
    words.done();
}

#[test]
fn a_suggestion_waits_while_the_file_can_not_be_written() {
    let words = Words::new("a -> A\n");
    let id = words.waits("nate bulds", "n8builds");
    let path = words.core().replacements().path().to_path_buf();
    let aside = path.with_extension("aside");
    fs::rename(&path, &aside).unwrap();
    fs::create_dir(&path).unwrap();
    let error = approve(words.core(), std::slice::from_ref(&id), utc(NOON)).unwrap_err();
    assert!(error.message.contains("nothing was changed"), "{error:?}");
    assert_eq!(words.state(&id), (SuggestionState::Waiting, 0));
    assert!(words.told().is_empty());

    fs::remove_dir(&path).unwrap();
    fs::rename(&aside, &path).unwrap();
    approve(words.core(), &[id], utc(NOON)).unwrap();
    assert_eq!(words.file(), "a -> A\nnate bulds -> n8builds\n");
    words.done();
}

/// Scribe stops after the file is written and before the table is.
#[test]
fn a_crash_between_the_file_and_the_database_is_made_good() {
    let words = Words::new("a -> A\n");
    let id = words.waits("nate bulds", "n8builds");
    words.waits("cloud code", "Claude Code");
    write_rule(words.core(), &row("nate bulds", "n8builds")).unwrap();
    assert_eq!(words.state(&id), (SuggestionState::Waiting, 0));

    let Words { test, claude } = words;
    test.core.shutdown();
    let TestCore { dir, .. } = test;
    let test = TestCore::with_note_sync_in(dir, NoteSyncWorker::spawn);
    let words = Words { test, claude };
    let review = words.review();
    assert_eq!(review.waiting.len(), 1);
    assert_eq!(review.waiting[0].suggestion.heard, "cloud code");
    assert_eq!(review.decided.len(), 1);
    assert!(review.decided[0].is_rule);
    assert_eq!(words.state(&id), (SuggestionState::Approved, 0));
    assert_eq!(words.told(), [1], "the interface hears of it");
    assert_eq!(words.file(), "a -> A\nnate bulds -> n8builds\n");
    words.review();
    assert_eq!(words.told(), [1], "once");
    words.done();
}

#[test]
fn what_was_turned_down_stays_down_until_the_user_takes_it() {
    let words = Words::new("");
    let id = words.waits("nate bulds", "n8builds");
    let ids = std::slice::from_ref(&id);
    turn_down(words.core(), ids, utc(NOON)).unwrap();
    assert_eq!(words.file(), "");
    assert_eq!(words.told(), [0]);
    let again = words.propose_as(&words.claude, "Nate Bulds", "n8builds", NOON);
    assert_eq!(again, Outcome::TurnedDown);
    // Another spelling is another question.
    words.waits("nate bulds", "N8Builds");

    approve(words.core(), ids, utc(NOON)).unwrap();
    assert_eq!(words.file(), "nate bulds -> n8builds\n");
    assert_eq!(words.review().waiting, [], "the user chose this spelling");
    turn_down(words.core(), ids, utc(NOON)).unwrap();
    assert_eq!(words.state(&id).0, SuggestionState::Approved);
    words.done();
}

// The list.

#[test]
fn the_list_has_what_waits_and_the_last_decision_for_each_word_of_30_days() {
    let words = Words::new("by hand -> By Hand\n");
    let (codex, _) = add(words.core(), "Codex", utc(NOON)).unwrap();
    words.has([entry("t1", NOON, "said")]);
    let decide = |id: &str, state: &str, at: &str| {
        let db = words.core().backend().db().unwrap();
        db.change_suggestions(
            "state = ?2, decided_at = ?3",
            "id = ?1",
            params![id, state, utc(at).to_rfc3339()],
        )
        .unwrap();
    };
    decide(
        &words.waits("too old", "x"),
        "approved",
        "2026-11-28T11:59:59Z",
    );
    decide(
        &words.waits("in time", "x"),
        "approved",
        "2026-11-28T12:00:00Z",
    );
    decide(
        &words.waits("two", "x"),
        "turned_down",
        "2026-12-01T00:00:00Z",
    );
    decide(&words.waits("Two", "y"), "off", "2026-12-02T00:00:00Z");
    decide(
        &words.waits("by hand", "x"),
        "approved",
        "2026-12-03T00:00:00Z",
    );
    words.propose_as(&words.claude, "first", "1st", "2026-12-28T10:00:00Z");
    words.propose_as(&codex, "second", "2nd", "2026-12-28T11:00:00Z");
    words.propose_as(&codex, "third", "3rd", "2026-12-28T11:00:00Z");
    {
        let db = words.core().backend().db().unwrap();
        let ids = r#"["t1", "deleted"]"#;
        db.change_suggestions("transcript_ids = ?1", "heard = 'first'", params![ids])
            .unwrap();
    }
    disconnect(words.core(), &codex.id, utc(NOON)).unwrap();

    let review = words.review();
    let heard: Vec<_> = review
        .waiting
        .iter()
        .map(|one| &one.suggestion.heard)
        .collect();
    assert_eq!(heard, ["second", "third", "first"]);
    assert_eq!(
        review.waiting[0].suggestion.source,
        SuggestionSource::Assistant {
            id: codex.id,
            name: "Codex".into()
        }
    );
    let first = &review.waiting[2].suggestion;
    assert_eq!(first.transcript_ids, ["t1"]);
    assert_eq!(first.reason.as_deref(), Some("it is a name"));
    let decided: Vec<_> = review
        .decided
        .iter()
        .map(|one| (one.suggestion.heard.as_str(), one.suggestion.state))
        .collect();
    assert_eq!(
        decided,
        [
            ("by hand", SuggestionState::Approved),
            ("Two", SuggestionState::Off),
            ("in time", SuggestionState::Approved),
        ]
    );
    assert!(
        review.decided.iter().all(|one| !one.is_rule),
        "the user has since changed or removed them"
    );
    words.done();
}

// The replay and the warnings.

/// Rules that meet each other, texts and one more rule: the example is what a
/// dictation really saves with it, whole.
#[test]
fn a_replay_is_what_a_dictation_writes() {
    let rules = [
        row("n8 builds", "n8builds"),
        row("site", "website"),
        row("tray bay", "Traybay"),
    ];
    for (heard, written, text) in [
        ("nate bulds", "n8builds", "Push the Nate Bulds site."),
        // Another rule changes it again.
        ("nate bulds", "n8 builds", "nate bulds, nate bulds!"),
        // A longer phrase goes first.
        ("bay", "Bay", "tray bay in the bay"),
        // It changes the rule there is.
        ("Tray Bay", "the tray", "open tray bay"),
        // What another rule writes is heard by it.
        ("website", "page", "the site"),
        ("nate", "Nate", "innate"),
    ] {
        let rule = row(heard, written);
        let of = vec![Dictation {
            id: "t1".into(),
            created_at: utc(NOON),
            text: text.into(),
        }];
        let replay = Past::new(rules.to_vec(), of).replay(&rule);
        let before = saved_text(text, &rules);
        let after = saved_text(text, &with_row(&rules, &rule));
        assert_eq!(replay.of, 1);
        assert_eq!(replay.changed, u32::from(before != after), "{text}");
        if before != after {
            assert_eq!(replay.examples[0].before, before);
            assert_eq!(replay.examples[0].after, after);
        }
    }
}

/// The texts it leaves out are only those that can't change.
#[test]
fn a_replay_misses_no_dictation() {
    let phrases = [
        "a", "b", "a b", "b a", "A-b", "-a", "a.", "é", "É b", "1", "b'a", "c", "c a", "İ",
    ];
    let writes = ["a", "b", "c", "a b", "-", "b-c", "É", "x a", "i"];
    let texts = [
        "a", "b", "a b", "b a a", "A-B", "x -a", "a. b", "é b", "É", "ab", "b'a", "c a b", "1 a",
        "İ b", "i", "x",
    ];
    let of = || {
        let texts = texts.iter().map(|text| Dictation {
            id: (*text).into(),
            created_at: utc(NOON),
            text: (*text).into(),
        });
        texts.collect::<Vec<_>>()
    };
    let mut changed = 0;
    for first in phrases {
        for first_writes in writes {
            let rules = vec![row(first, first_writes), row("x", "c")];
            let past = Past::new(rules.clone(), of());
            for heard in phrases {
                for written in writes {
                    let rule = row(heard, written);
                    let with_it = with_row(&rules, &rule);
                    let all = texts
                        .iter()
                        .filter(|text| apply(text, &rules) != apply(text, &with_it))
                        .count();
                    let replay = past.replay(&rule);
                    assert_eq!(replay.changed as usize, all, "{rules:?} {rule:?}");
                    changed += all;
                }
            }
        }
    }
    assert!(changed > 1000);
}

#[test]
fn a_replay_looks_at_the_last_500_dictations_of_the_user() {
    let words = Words::new("");
    let of = |kind: TranscriptOrigin, id: &str| Transcript {
        origin: Some(kind),
        ..entry(id, NOON, "nate bulds")
    };
    words.has([
        Transcript {
            is_note: true,
            ..entry("note", NOON, "nate bulds")
        },
        of(TranscriptOrigin::Combined, "combined"),
        of(TranscriptOrigin::Assistant, "assistant"),
        entry("old", "2020-01-01T00:00:00Z", "nate bulds"),
    ]);
    let day = utc("2026-12-01T00:00:00Z");
    words.has((0..500).map(|minute| {
        let text = if minute >= 476 {
            "Nate Bulds"
        } else {
            "other words"
        };
        let mut entry = entry(&format!("t{minute}"), NOON, text);
        entry.created_at = day + TimeDelta::minutes(minute);
        entry
    }));

    let preview = |heard, written| super::preview(words.core(), heard, written).unwrap();
    let few = preview("nate bulds", "n8builds");
    assert_eq!((few.replay.changed, few.replay.of), (24, 500));
    assert_eq!(few.warnings, [], "that is less than 5 percent");
    let shown: Vec<_> = few
        .replay
        .examples
        .iter()
        .map(|one| &one.transcript_id)
        .collect();
    assert_eq!(shown, ["t499", "t498", "t497", "t496", "t495"]);
    assert_eq!(few.replay.examples[0].before, "Nate Bulds");
    assert_eq!(few.replay.examples[0].after, "n8builds");

    words.has([entry("t500", NOON, "nate bulds")]);
    let many = preview("nate bulds", "n8builds");
    assert_eq!(
        many.warnings,
        [Warning::ManyEntries {
            changed: 25,
            of: 500
        }]
    );
    let error = super::preview(words.core(), "a -> b", "c").unwrap_err();
    assert_eq!(error.code, "not_a_replacement");
    words.done();
}

#[test]
fn every_warning_has_its_sentence_and_its_reason() {
    let rules = vec![row("mail", "e-mail"), row("n8 builds", "n8builds")];
    let past = Past::new(rules, Vec::new());
    let warned = |heard: &str, written: &str| {
        let preview = past.preview(&row(heard, written));
        let texts = preview.warnings.iter().map(Warning::text);
        texts.collect::<Vec<_>>()
    };
    let (email, link, number) = (
        "Writes an email address.",
        "Writes a link.",
        "Contains a number.",
    );
    for (written, warnings) in [
        ("nate@example.com", vec![email]),
        ("write to nate@example.com.", vec![email]),
        ("@nate", vec![]),
        ("https://example.com/x", vec![link]),
        ("www.example.org", vec![link]),
        ("example.com", vec![link]),
        ("see example.dev/pay?id=x.", vec![link]),
        ("file://server", vec![link]),
        ("Node.js", vec![]),
        ("CLAUDE.md", vec![]),
        ("a.b", vec![]),
        ("n8builds", vec![]),
        ("H264", vec![]),
        ("12 Main Street", vec![number]),
        ("555-0100", vec![number]),
        ("https://example.com/12", vec![link, number]),
    ] {
        assert_eq!(warned("words", written), warnings, "{written}");
    }
    assert_eq!(
        warned("Mail", "post"),
        ["Changes your rule: mail is now written as e-mail."]
    );
    assert_eq!(warned("mail", "e-mail"), Vec::<String>::new());
    assert_eq!(
        warned("nate bulds site", "n8 builds"),
        ["Another rule would change this again, to n8builds."]
    );
    assert_eq!(
        Warning::ManyEntries {
            changed: 25,
            of: 500
        }
        .text(),
        "Would have changed 25 of your last 500 dictations. \
         Check that people don't say this normally."
    );
}

#[test]
fn an_example_shows_one_line_around_the_change() {
    let far = "word ".repeat(30);
    let before = format!("{far}nate bulds\n{far}end");
    let after = format!("{far}n8builds\n{far}end");
    let (before, after) = first_change(&before, &after);
    let words = |count| "word ".repeat(count);
    assert!(
        before.starts_with(&format!("...{}nate bulds word", words(7))),
        "{before}"
    );
    assert!(
        after.starts_with(&format!("...{}n8builds word", words(7))),
        "{after}"
    );
    for line in [&before, &after] {
        assert!(line.ends_with(" word..."), "{line}");
        assert!(line.chars().count() < 110, "{line}");
    }
    assert_eq!(
        first_change("é bulds", "é builds"),
        ("é bulds".into(), "é builds".into())
    );
    let long = "x".repeat(300);
    let (_, one_word) = first_change("", &long);
    assert_eq!(one_word, format!("{}...", "x".repeat(60)));
}

// A word in History.

#[test]
fn a_fix_changes_one_entry_and_every_time_makes_the_rule() {
    let words = Words::new("");
    words.has([
        entry("t1", NOON, "Ask nate bulds, or nate bulds."),
        entry("t2", NOON, "nate bulds"),
    ]);
    let place = Place {
        start: 19,
        text: "nate bulds".into(),
    };
    let fixed = fix(words.core(), "t1", &place, " n8builds ").unwrap();
    assert_eq!(fixed.text, "Ask nate bulds, or n8builds.");
    assert_eq!(words.text("t1"), fixed.text);
    // The entry has other words there now.
    for (id, place) in [
        ("t1", place.clone()),
        ("none", place.clone()),
        (
            "t2",
            Place {
                start: 99,
                ..place.clone()
            },
        ),
        (
            "t2",
            Place {
                start: 0,
                text: String::new(),
            },
        ),
    ] {
        let error = fix(words.core(), id, &place, "x").unwrap_err();
        assert_eq!(error.code, "entry_changed", "{id}");
    }
    let place = Place { start: 0, ..place };
    let empty = fix(words.core(), "t2", &place, " ").unwrap_err();
    assert_eq!(empty.code, "empty_fix");
    assert_eq!(words.text("t2"), "nate bulds");
    assert_eq!(words.file(), "", "only the entry changed");

    let asks = preview(words.core(), "nate bulds", "n8builds").unwrap();
    assert_eq!(
        (asks.is_rule, asks.replay.changed, asks.replay.of),
        (false, 2, 2)
    );
    let waiting = words.waits("nate bulds", "N8");
    let approval = every_time(words.core(), "t1", "nate bulds", "n8builds", utc(NOON)).unwrap();
    assert_eq!(approval.added, 1);
    assert_eq!(words.file(), "nate bulds -> n8builds\n");
    assert_eq!(words.told(), [0]);
    assert_eq!(words.state(&waiting).0, SuggestionState::TurnedDown);
    let review = words.review();
    assert_eq!(review.waiting, []);
    let mine: Vec<_> = review.decided.iter().filter(|one| one.is_rule).collect();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].suggestion.source, SuggestionSource::You);
    assert_eq!(mine[0].suggestion.transcript_ids, ["t1"]);
    assert_eq!(words.text("t2"), "nate bulds", "old entries stay");

    let asks = preview(words.core(), "nate bulds", "n8builds").unwrap();
    assert!(asks.is_rule);
    let again = every_time(words.core(), "t2", "nate bulds", "n8builds", utc(NOON)).unwrap();
    assert_eq!(again.added, 0);
    let bad = every_time(words.core(), "t2", "x", "a\nb", utc(NOON)).unwrap_err();
    assert_eq!(bad.code, "not_a_replacement");
    assert_eq!(words.file(), "nate bulds -> n8builds\n");
    words.done();
}

/// The user fixes the word an assistant asks about, or had turned it down.
#[test]
fn every_time_takes_the_same_suggestion_with_it() {
    for decided in [false, true] {
        let words = Words::new("");
        let id = words.waits("nate bulds", "n8builds");
        if decided {
            turn_down(words.core(), std::slice::from_ref(&id), utc(NOON)).unwrap();
        }
        every_time(words.core(), "t1", "Nate Bulds", "n8builds", utc(NOON)).unwrap();
        assert_eq!(words.state(&id), (SuggestionState::Approved, 0));
        assert_eq!(words.all().len(), 1);
        assert!(words.review().decided[0].is_rule);
        words.done();
    }
}

#[test]
fn the_rule_that_wrote_a_word_is_found() {
    let words = Words::new("site -> Website\nby hand -> By Hand\n");
    let before = "2026-12-28T11:00:00Z";
    let after = "2026-12-28T13:00:00Z";
    let mut ids = Vec::new();
    for (heard, written) in [
        ("nate bulds", "n8builds"),
        ("nate builds", "n8builds"),
        // Written by it, and changed again by another rule.
        ("the page", "n8 site"),
        ("gone", "Removed"),
    ] {
        ids.push(words.waits(heard, written));
    }
    approve(words.core(), &ids, utc(NOON)).unwrap();
    words
        .core()
        .replacements()
        .remove(&row("gone", "Removed"))
        .unwrap();
    let text = "é n8builds, n8buildsx and n8 Website. Removed By Hand";
    words.has([entry("t1", after, text), entry("old", before, text)]);

    let found = |id: &str, word: &str| {
        let at = text.find(word).unwrap() + 1;
        let found = written_by(words.core(), id, at).unwrap().into_iter();
        found
            .map(|one| {
                let Place { start, text: words } = one.place;
                assert_eq!(&text[start..start + words.len()], words);
                (one.heard, words)
            })
            .collect::<Vec<_>>()
    };
    let pair = |heard: &str, words: &str| (heard.to_string(), words.to_string());
    let both = [
        pair("nate bulds", "n8builds"),
        pair("nate builds", "n8builds"),
    ];
    assert_eq!(found("t1", "n8builds"), both);
    assert_eq!(found("t1", "n8 Website"), [pair("the page", "n8 Website")]);
    for no_rule in ["n8buildsx", "and", "Removed", "By Hand"] {
        assert_eq!(found("t1", no_rule), [], "{no_rule}");
    }
    assert_eq!(found("old", "n8builds"), [], "it is older than the rule");
    assert_eq!(written_by(words.core(), "t1", 9999).unwrap(), []);
    let error = written_by(words.core(), "none", 0).unwrap_err();
    assert_eq!(error.code, "entry_changed");
    words.done();
}

#[test]
fn a_word_put_back_twice_turns_its_rule_off() {
    let words = Words::new("# mine\na -> A\n");
    let id = words.waits("nate bulds", "n8builds");
    let ids = std::slice::from_ref(&id);
    approve(words.core(), ids, utc(NOON)).unwrap();
    let later = "2026-12-28T13:00:00Z";
    words.has(["t1", "t2", "t3"].map(|id| entry(id, later, "Ask n8builds now")));
    let word = |id: &str| written_by(words.core(), id, 5).unwrap().remove(0);
    let put = |id: &str, word: &WrittenBy| put_back(words.core(), id, word, utc(later));
    let with = "# mine\na -> A\nnate bulds -> n8builds\n";

    let (first, second) = (word("t1"), word("t2"));
    let back = put("t1", &first).unwrap();
    assert_eq!(back.transcript.text, "Ask nate bulds now");
    assert!(!back.rule_is_off);
    assert_eq!(words.text("t1"), "Ask nate bulds now");
    assert_eq!(words.state(&id), (SuggestionState::Approved, 1));
    assert_eq!(words.file(), with);

    // A second click on the same word is not a second time.
    assert_eq!(put("t1", &first).unwrap_err().code, "entry_changed");
    assert_eq!(words.state(&id), (SuggestionState::Approved, 1));
    assert_eq!(words.file(), with);

    let told = words.told().len();
    assert!(put("t2", &second).unwrap().rule_is_off);
    assert_eq!(words.text("t2"), "Ask nate bulds now");
    assert_eq!(words.text("t3"), "Ask n8builds now", "only the one entry");
    assert_eq!(words.state(&id), (SuggestionState::Off, 2));
    assert_eq!(words.file(), "# mine\na -> A\n");
    assert_eq!(words.told().len(), told + 1);
    assert_eq!(written_by(words.core(), "t3", 5).unwrap(), []);
    let off = &words.review().decided[0];
    assert_eq!(
        (off.suggestion.state, off.is_rule),
        (SuggestionState::Off, false)
    );
    let again = words.propose_as(&words.claude, "nate bulds", "n8builds", NOON);
    assert_eq!(again, Outcome::TurnedDown, "it doesn't come back by itself");

    // On again, it has both chances again.
    approve(words.core(), ids, utc(NOON)).unwrap();
    assert_eq!(words.file(), with);
    assert_eq!(words.state(&id), (SuggestionState::Approved, 0));
    assert!(!put("t3", &word("t3")).unwrap().rule_is_off);
    words.done();
}

/// The rule is not off while its line is still in the file.
#[test]
fn a_rule_that_can_not_be_removed_changes_nothing() {
    let words = Words::new("");
    let id = words.waits("nate bulds", "n8builds");
    approve(words.core(), std::slice::from_ref(&id), utc(NOON)).unwrap();
    let later = "2026-12-28T13:00:00Z";
    words.has(["t1", "t2"].map(|id| entry(id, later, "n8builds")));
    let word = written_by(words.core(), "t1", 0).unwrap().remove(0);
    put_back(words.core(), "t1", &word, utc(later)).unwrap();
    let path = words.core().replacements().path().to_path_buf();
    let aside = path.with_extension("aside");
    fs::rename(&path, &aside).unwrap();
    fs::create_dir(&path).unwrap();
    put_back(words.core(), "t2", &word, utc(later)).unwrap_err();
    assert_eq!(words.text("t2"), "n8builds");
    assert_eq!(words.state(&id), (SuggestionState::Approved, 1));
    fs::remove_dir(&path).unwrap();
    fs::rename(&aside, &path).unwrap();
    // The user has the line twice: off is off.
    fs::write(&path, "nate bulds -> n8builds\nNate Bulds => n8builds\n").unwrap();
    assert!(
        put_back(words.core(), "t2", &word, utc(later))
            .unwrap()
            .rule_is_off
    );
    assert_eq!(words.file(), "");
    words.done();
}
