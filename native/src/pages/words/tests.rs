mod suggestions;

use std::sync::Arc;

use scribe_core::{
    error::CommandError, events::CoreEvent, replacements_file::ReplacementsInfo,
    settings::AppSettings, settings_store::merge_patch, text_replace::TextReplacement,
};

use super::WordsController;
use super::engine::{Approved, Patch, Review, WordsSettings};
use super::fixtures::{self, FixtureWords};
use super::model::{
    More, WordsModel, digits, format_replacement_lines, missing_from, parse_filler_words,
    parse_replacement_lines, pause_of, readable_ms,
};

fn row(from: &str, to: &str) -> TextReplacement {
    TextReplacement {
        from: from.into(),
        to: to.into(),
    }
}

fn loaded() -> WordsModel {
    let mut model = WordsModel::default();
    model.follow(fixtures::settings());
    model.info = Some(fixtures::scene("default").unwrap().info);
    model
}

#[test]
fn every_patch_names_a_stored_setting() {
    for patch in [
        Patch::Vocabulary("Tauri".into()),
        Patch::FillerOn(true),
        Patch::FillerWords(vec!["um".into()]),
        Patch::Pause(400),
    ] {
        let mut map = serde_json::Map::new();
        map.insert(patch.key().into(), patch.value());
        let merged = merge_patch(&AppSettings::default(), &map)
            .unwrap_or_else(|e| panic!("{}: {}", patch.key(), e.message));
        assert_eq!(
            WordsSettings::from_settings(&merged),
            WordsSettings::default().with(&patch),
            "{patch:?}"
        );
    }
}

#[test]
fn the_parakeet_model_is_told_apart() {
    let settings = AppSettings {
        selected_model_id: Some(scribe_core::models::PARAKEET_V3_ID.into()),
        ..AppSettings::default()
    };
    assert!(WordsSettings::from_settings(&settings).parakeet);
    assert!(!WordsSettings::default().parakeet);
}

#[test]
fn the_counter_warning_and_buttons_follow_the_typed_words() {
    let mut model = loaded();
    let view = model.view();
    assert_eq!(view.counter, "56 / 450");
    assert!(!view.over && view.over_text.is_none());
    assert!(view.hint_buttons && view.offer_sentence && !view.offer_keep);
    model.vocabulary = fixtures::LONG_HINT.into();
    let view = model.view();
    let length = fixtures::LONG_HINT.len();
    assert!(length > 450, "the long hint is over the limit");
    assert_eq!(view.counter, format!("{length} / 450"));
    assert!(view.over && view.offer_keep && view.offer_sentence);
    assert_eq!(
        view.over_text.as_deref(),
        Some(
            format!(
                "Over by {} characters. Whisper won't see the end. Move words it keeps getting wrong to Replacements.",
                length - 450
            )
            .as_str()
        )
    );
    // A sentence offers no rewrite; nothing typed shows no buttons at all.
    model.vocabulary = "My notes mention Tauri, Claude.".into();
    assert!(!model.view().offer_sentence);
    model.vocabulary = "   ".into();
    assert!(!model.view().hint_buttons);
    // With Parakeet the words are kept but nothing is offered or warned.
    model.vocabulary = fixtures::LONG_HINT.into();
    model.settings.parakeet = true;
    let view = model.view();
    assert!(view.parakeet && view.over && view.over_text.is_none() && !view.hint_buttons);
}

#[test]
fn custom_words_save_when_left_and_the_helpers_save_at_once() {
    let mut model = loaded();
    assert!(model.leave_vocabulary().is_none(), "nothing changed");
    model.vocabulary = "Tauri, Claude, worktree".into();
    let save = model.leave_vocabulary().expect("a save");
    assert_eq!(
        save.patch,
        Patch::Vocabulary("Tauri, Claude, worktree".into())
    );
    assert!(model.saving);
    let stored = model.settings.clone();
    assert!(!model.saved(&save, Ok(stored)));
    let save = model.as_sentence().expect("the sentence is saved");
    assert_eq!(
        save.patch,
        Patch::Vocabulary("My notes mention Tauri, Claude and worktree.".into())
    );
    assert_eq!(
        model.vocabulary,
        "My notes mention Tauri, Claude and worktree."
    );
    model.saved(&save, Ok(model.settings.clone()));
    model.vocabulary = fixtures::LONG_HINT.into();
    let save = model.keep_what_fits().expect("kept");
    let Patch::Vocabulary(kept) = &save.patch else {
        panic!()
    };
    assert!(kept.len() <= 450 && fixtures::LONG_HINT.starts_with(kept.as_str()));
}

#[test]
fn a_refused_save_puts_the_value_back_and_says_why_until_the_next_save() {
    let mut model = loaded();
    model.vocabulary = "Tauri".into();
    let save = model.leave_vocabulary().unwrap();
    model.saved(
        &save,
        Err(CommandError::new(
            "settings_write_failed",
            "The settings could not be saved.",
        )),
    );
    assert_eq!(
        model.vocabulary,
        fixtures::HINT,
        "today's field shows the stored value again"
    );
    assert_eq!(
        model.error.as_deref(),
        Some("The settings could not be saved.")
    );
    model.follow(fixtures::settings());
    assert!(model.error.is_some(), "Refresh keeps it");
    model.save(Patch::FillerOn(true)).unwrap();
    assert!(model.error.is_none());
}

#[test]
fn a_field_left_while_a_save_runs_is_saved_after_it() {
    let mut model = loaded();
    let flip = model.save(Patch::FillerOn(true)).unwrap();
    model.filler_words = "um, uh".into();
    assert!(model.leave_filler_words().is_none());
    assert!(
        model.saved(&flip, Ok(model.settings.clone())),
        "a save is pending"
    );
    let save = model.leave_filler_words().expect("now");
    assert_eq!(
        save.patch,
        Patch::FillerWords(vec!["um".into(), "uh".into()])
    );
}

#[test]
fn a_pause_committed_while_a_save_runs_is_saved_after_it() {
    let mut model = loaded();
    let flip = model.save(Patch::FillerOn(true)).unwrap();
    model.type_pause("900");
    assert!(model.commit_pause().is_none(), "a save is running");
    assert_eq!(model.pause, "900", "the field keeps what was committed");
    assert!(
        model.saved(&flip, Ok(model.settings.clone())),
        "a save is pending"
    );
    assert_eq!(model.leave_vocabulary(), None);
    assert_eq!(model.leave_filler_words(), None);
    let save = model.waiting_pause().expect("the pause follows");
    assert_eq!(save.patch, Patch::Pause(900));
    // Once: the next save's answer does not save it again.
    assert!(!model.saved(&save, Ok(model.settings.clone())));
    assert_eq!(model.waiting_pause(), None);
}

#[test]
fn a_pause_typed_and_not_committed_is_saved_when_the_page_closes() {
    let mut model = loaded();
    model.type_pause("900");
    assert_eq!(model.unsaved(), vec![Patch::Pause(900)]);
    model.type_pause("");
    assert!(model.unsaved().is_empty(), "an emptied field saves nothing");
}

#[test]
fn a_change_made_elsewhere_moves_the_fields_and_drops_what_was_typed() {
    let mut model = loaded();
    model.vocabulary = "typed".into();
    model.filler_words = "typed".into();
    let mut elsewhere = fixtures::settings();
    elsewhere.vocabulary = "Codex".into();
    model.follow(elsewhere);
    assert_eq!(model.vocabulary, "Codex");
    assert_eq!(
        model.filler_words, "typed",
        "its stored value did not change"
    );
}

#[test]
fn the_filler_list_is_read_as_today_reads_it() {
    assert_eq!(
        parse_filler_words("Um, uh\n  you know,, um"),
        ["um", "uh", "you", "know"]
    );
    let mut model = loaded();
    model.filler_words = "um,umm, uh, uhh, er, erm, hmm".into();
    assert!(
        model.leave_filler_words().is_none(),
        "the same list written another way saves nothing"
    );
    assert_eq!(model.filler_words, "um,umm, uh, uhh, er, erm, hmm");
    model.filler_words = "Um  Like".into();
    let save = model.leave_filler_words().unwrap();
    assert_eq!(model.filler_words, "um, like", "shown as it is stored");
    model.saved(&save, Ok(model.settings.clone()));
    assert!(model.unsaved().is_empty());
}

#[test]
fn the_pause_field_keeps_digits_and_commits_within_its_range() {
    assert_eq!(digits("3a0-0"), "300");
    assert_eq!(pause_of(""), None);
    assert_eq!(pause_of("50"), Some(100));
    assert_eq!(pause_of("99999"), Some(1500));
    assert_eq!(pause_of("450"), Some(450));
    let mut model = loaded();
    model.type_pause("");
    assert!(model.commit_pause().is_none());
    assert_eq!(model.pause, "300", "an empty field shows the stored value");
    model.type_pause("2000");
    let save = model.commit_pause().unwrap();
    assert_eq!(save.patch, Patch::Pause(1500));
    assert_eq!(model.pause, "1500");
    assert_eq!(readable_ms(300), "0.3 s");
    assert_eq!(readable_ms(1000), "1 s");
    assert_eq!(readable_ms(1250), "1.3 s");
    assert_eq!(readable_ms(1150), "1.1 s");
    assert_eq!(readable_ms(0), "0 s");
    assert_eq!(readable_ms(65_000), "1 min 5 s");
    assert_eq!(readable_ms(120_000), "2 min");
    assert_eq!(model.view().pause_readable, "\u{2248} 1.5 s");
}

#[test]
fn more_opens_each_row_on_its_own() {
    let mut model = loaded();
    model.more.push(More::Words);
    assert_eq!(model.view().more, [More::Words]);
}

#[test]
fn a_pasted_list_is_read_as_today_reads_it() {
    // app/src/lib/promptBudget.test.ts, "reads every separator".
    let parsed = parse_replacement_lines(
        &[
            "nate builds -> n8builds",
            "superbase => Supabase",
            "- clawed → Claude",
            "2. tory = Tauri",
            "get hub\tGitHub",
            "\"view ex\", \"Vue X\"",
            "# a comment",
            "// another",
            "",
            "no separator here",
            "-> nothing heard",
            "a ->",
        ]
        .join("\r\n"),
    );
    assert_eq!(
        parsed.pairs,
        [
            row("nate builds", "n8builds"),
            row("superbase", "Supabase"),
            row("clawed", "Claude"),
            row("tory", "Tauri"),
            row("get hub", "GitHub"),
            row("view ex", "Vue X"),
        ]
    );
    assert_eq!(
        parsed.errors,
        [
            (10, "no separator here".to_string()),
            (11, "-> nothing heard".to_string()),
            (12, "a ->".to_string()),
        ]
    );
    // The arrow is found before a comma, and spaces around it go.
    assert_eq!(
        parse_replacement_lines("a, b -> c").pairs,
        [row("a, b", "c")]
    );
    // A tab after spaces is one separator.
    assert_eq!(parse_replacement_lines("a \t-> b").pairs, [row("a", "b")]);
}

#[test]
fn new_entries_and_the_copied_text() {
    let current = [row("Clawed", "Claude")];
    assert_eq!(
        missing_from(
            &current,
            &[row("clawed", "Claude"), row("superbase", "Supabase")]
        ),
        [row("superbase", "Supabase")]
    );
    assert_eq!(
        format_replacement_lines(&[row(" a ", "b"), row("", "x"), row("c", "d")]),
        "a -> b\nc -> d"
    );
}

#[test]
fn the_summary_list_and_preview_say_what_today_says() {
    let mut model = WordsModel::default();
    let view = model.view();
    assert_eq!((view.count.as_str(), view.noun), ("...", "replacements"));
    assert_eq!(view.empty, None, "nothing said before the file is read");
    model.info = Some(ReplacementsInfo {
        path: fixtures::PATH.into(),
        rows: vec![row("clawed", "Claude")],
        skipped_lines: vec![4],
    });
    let view = model.view();
    assert_eq!((view.count.as_str(), view.noun), ("1", "replacement"));
    assert_eq!(
        view.skipped.as_deref(),
        Some("1 line skipped: 4. Each needs \"heard -> written\".")
    );
    model.query = "CLAUDE".into();
    assert_eq!(model.view().rows.len(), 1, "Find looks at both phrases");
    model.query = "zzz".into();
    assert_eq!(model.view().empty, Some("No match."));
    model.query.clear();
    model.info.as_mut().unwrap().rows.clear();
    assert_eq!(model.view().empty, Some("None yet."));
    assert!(!model.view().can_copy);

    let mut model = loaded();
    model.importing = Some(fixtures::PASTE.into());
    let view = model.view();
    let preview = view.preview.expect("a preview");
    assert_eq!(
        preview.rows,
        ["get hub \u{2192} GitHub", "view ex \u{2192} Vue X"]
    );
    assert_eq!(preview.summary, "2 new, 1 already there, 1 not understood");
    assert_eq!(
        preview.errors,
        ["Line 3: \"not a pair\" needs \"heard -> written\"."]
    );
    assert_eq!(view.add_pasted, "Add 2");
    model.importing = Some("  ".into());
    let view = model.view();
    assert!(view.preview.is_none());
    assert_eq!(view.add_pasted, "Add ");
    assert!(!view.can_add_pasted);
}

#[test]
fn adding_reports_what_was_added_and_empties_the_form() {
    let mut model = loaded();
    model.heard = " get hub ".into();
    assert!(model.add_one().is_none(), "Written is empty");
    model.written = "GitHub".into();
    let rows = model.add_one().unwrap();
    assert_eq!(rows, [row("get hub", "GitHub")]);
    assert!(model.busy && !model.view().can_add);
    let engine = FixtureWords::new(None);
    use super::engine::WordsEngine as _;
    model.added(false, engine.add(&rows));
    assert_eq!(model.notice.as_deref(), Some("Added 1."));
    assert!(model.heard.is_empty() && model.written.is_empty());
    model.importing = Some("get hub -> GitHub\nview ex -> Vue X\nview ex -> Vue X".into());
    let rows = model.add_pasted().unwrap();
    assert_eq!(rows.len(), 2, "the pasted duplicate counts twice, as today");
    model.added(true, engine.add(&rows));
    assert_eq!(model.notice.as_deref(), Some("Added 1; 1 you already had."));
    assert!(model.importing.is_none());
    model.heard = "x".into();
    model.written = "y".into();
    model.add_one();
    model.added(
        false,
        Err(CommandError::new(
            "replacements_write_failed",
            "Could not save replacements.txt. denied",
        )),
    );
    assert_eq!(
        model.replacements_error.as_deref(),
        Some("Could not save replacements.txt. denied")
    );
    assert_eq!(model.heard, "x", "a failed add keeps the form");
}

#[test]
fn the_controller_reaches_the_engine_and_follows_its_events() {
    let engine = Arc::new(FixtureWords::new(None));
    let page = WordsController::new(engine.clone());
    page.start();
    page.wait_idle();
    assert_eq!(page.model().settings, engine.stored());
    assert_eq!(page.model().view().count, "6");

    page.flip_filler(true);
    page.wait_idle();
    assert!(engine.stored().filler_on);
    assert!(
        engine
            .calls()
            .contains(&"set fillerSuppressionEnabled=true".to_string())
    );

    page.edit_vocabulary("Tauri, Claude");
    page.leave_vocabulary();
    page.wait_idle();
    assert_eq!(engine.stored().vocabulary, "Tauri, Claude");

    engine.fail_next("The settings could not be saved.");
    page.edit_pause("900");
    page.commit_pause();
    page.wait_idle();
    assert_eq!(page.model().pause, "300");
    assert_eq!(
        page.model().error.as_deref(),
        Some("The settings could not be saved.")
    );

    page.remove(row("clawed", "Claude"));
    page.wait_idle();
    assert_eq!(engine.info().rows.len(), 5);
    assert!(
        engine
            .calls()
            .contains(&"remove clawed -> Claude".to_string())
    );

    page.copy_all();
    page.wait_idle();
    assert!(page.model().view().copied);
    assert!(
        engine
            .calls()
            .iter()
            .any(|c| c.starts_with("copy nate builds -> n8builds | "))
    );

    page.import_file(None);
    page.wait_idle();
    assert_eq!(
        page.model().importing.as_deref(),
        Some(fixtures::PICKED_FILE)
    );
    engine.set_picked(None);
    page.cancel_paste();
    page.import_file(None);
    page.wait_idle();
    assert_eq!(
        page.model().importing,
        None,
        "a canceled picker opens nothing"
    );

    page.open_file();
    page.full_guide();
    page.wait_idle();
    assert!(engine.calls().contains(&"open-file".to_string()));
    assert!(
        engine
            .calls()
            .contains(&format!("open {}", super::engine::GUIDE_URL))
    );

    // The engine's events: the file changed, the settings changed.
    let info = ReplacementsInfo {
        path: fixtures::PATH.into(),
        rows: vec![row("a", "b")],
        skipped_lines: vec![2],
    };
    page.on_event(&CoreEvent::ReplacementsChanged(info));
    assert_eq!(page.model().view().count, "1");
    let mut parakeet = engine.stored();
    parakeet.parakeet = true;
    page.on_event(&CoreEvent::SettingsChanged(fixtures::app_settings(
        &parakeet,
    )));
    assert!(page.model().view().parakeet);

    // What was typed and not saved is saved when the page closes, even
    // though the page is gone by then.
    page.edit_vocabulary("Codex");
    page.edit_filler_words("um uh");
    page.close();
    drop(page);
    for _ in 0..200 {
        if engine.stored().vocabulary == "Codex" && engine.stored().filler_words == ["um", "uh"] {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(engine.stored().vocabulary, "Codex");
    assert_eq!(engine.stored().filler_words, ["um", "uh"]);
}

/// The review's case: Import file's picker open, the words edited and left,
/// the page closed, then the picker canceled. Every change reaches the
/// engine, nothing waits on the picker, and a second click while it is open
/// opens no second picker.
#[test]
fn an_open_picker_holds_up_nothing_and_loses_nothing() {
    let engine = Arc::new(FixtureWords::new(None));
    let page = WordsController::new(engine.clone());
    page.start();
    page.wait_idle_queue();
    let picker = engine.hold_picker();
    page.import_file(None);
    page.import_file(None);
    page.edit_vocabulary("edited while picking");
    page.leave_vocabulary();
    page.edit_heard("get hub");
    page.edit_written("GitHub");
    page.add_one();
    page.remove(row("clawed", "Claude"));
    page.wait_idle_queue();
    // The picker runs on a thread of its own: wait until it has asked.
    for _ in 0..500 {
        if engine.calls().iter().any(|c| c == "pick-file") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let calls = engine.calls();
    assert!(
        calls.contains(&"set vocabularyPrompt=\"edited while picking\"".to_string()),
        "the save did not wait on the picker: {calls:?}"
    );
    assert_eq!(
        calls.iter().filter(|c| *c == "pick-file").count(),
        1,
        "one picker at a time"
    );
    page.close();
    drop(page);
    picker.send(None).unwrap();
    for _ in 0..200 {
        if engine
            .calls()
            .iter()
            .any(|c| c == "remove clawed -> Claude")
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(engine.stored().vocabulary, "edited while picking");
    assert!(engine.info().rows.iter().any(|r| r.from == "get hub"));
    assert!(!engine.info().rows.iter().any(|r| r.from == "clawed"));
}

/// A save refused after the page closed is not lost silently: the next
/// opening shows it on the error line.
#[test]
fn a_save_refused_after_closing_shows_when_words_opens_again() {
    let engine = Arc::new(FixtureWords::new(None));
    let left = super::WordsWorker::default();
    let page = WordsController::keeping(engine.clone(), left.clone());
    page.start();
    page.wait_idle();
    page.edit_vocabulary("lost?");
    engine.fail_next("The settings could not be saved.");
    page.close();
    page.wait_idle();
    drop(page);
    let again = WordsController::keeping(engine.clone(), left);
    again.start();
    again.wait_idle();
    assert_eq!(
        again.model().error.as_deref(),
        Some("The settings could not be saved.")
    );
}

#[test]
fn closing_advanced_commits_a_half_typed_pause() {
    let engine = Arc::new(FixtureWords::new(None));
    let page = WordsController::new(engine.clone());
    page.start();
    page.wait_idle();
    page.set_advanced(true);
    page.edit_pause("7");
    page.set_advanced(false);
    page.wait_idle();
    // 7 is under the range: held to 100 and saved, as on blur.
    assert!(
        engine
            .calls()
            .contains(&"set fillerPauseThresholdMs=100".to_string())
    );
    assert_eq!(page.model().pause, "100");
    page.set_advanced(true);
    page.edit_pause("");
    page.set_advanced(false);
    page.wait_idle();
    assert_eq!(
        page.model().pause,
        "100",
        "an emptied field shows the stored value"
    );
}

/// The pause committed while the switch's save is still running reaches the
/// engine after it.
#[test]
fn a_pause_committed_during_another_save_reaches_the_engine() {
    let engine = Arc::new(FixtureWords::new(None));
    let page = WordsController::new(engine.clone());
    page.start();
    page.wait_idle();
    // Hold the page's thread so the switch's save is still running.
    let (release, held) = std::sync::mpsc::channel::<()>();
    page.send(Box::new(move || {
        let _ = held.recv();
    }));
    page.flip_filler(true);
    page.set_advanced(true);
    page.edit_pause("900");
    page.commit_pause();
    assert!(page.model().saving);
    release.send(()).unwrap();
    // The switch's answer queues the pause's save behind the first wait.
    page.wait_idle();
    page.wait_idle();
    let calls = engine.calls();
    assert!(
        calls.contains(&"set fillerPauseThresholdMs=900".to_string()),
        "{calls:?}"
    );
    assert_eq!(engine.stored().pause_ms, 900);
}

#[test]
fn changes_queued_when_the_page_closes_still_reach_the_engine() {
    let engine = Arc::new(FixtureWords::new(None));
    let page = WordsController::new(engine.clone());
    page.start();
    page.wait_idle();
    // Shown as done at once, queued behind each other, then the page goes.
    page.flip_filler(true);
    for (from, to) in [
        ("nate builds", "n8builds"),
        ("clawed", "Claude"),
        ("super base", "Supabase"),
    ] {
        page.remove(row(from, to));
    }
    page.edit_vocabulary("typed");
    page.close();
    drop(page);
    for _ in 0..500 {
        if engine.calls().len() >= 7 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // Every change, in the order it was made.
    let calls = engine.calls();
    let made: Vec<&String> = calls
        .iter()
        .filter(|c| c.starts_with("set ") || c.starts_with("remove "))
        .collect();
    assert_eq!(
        made,
        [
            "set fillerSuppressionEnabled=true",
            "remove nate builds -> n8builds",
            "remove clawed -> Claude",
            "remove super base -> Supabase",
            "set vocabularyPrompt=\"typed\"",
        ],
        "{calls:?}"
    );
    assert_eq!(engine.info().rows.len(), 3);
}

/// Holds the page's engine thread until the returned sender is used.
fn hold(page: &WordsController) -> std::sync::mpsc::Sender<()> {
    let (release, held) = std::sync::mpsc::channel::<()>();
    page.send(Box::new(move || {
        let _ = held.recv();
    }));
    release
}

/// The same field edited and left twice while its first save runs: the
/// engine ends with the last text, not one in between.
#[test]
fn the_last_edit_made_while_a_save_runs_is_the_one_stored() {
    let engine = Arc::new(FixtureWords::new(None));
    let page = WordsController::new(engine.clone());
    page.start();
    page.wait_idle();
    let release = hold(&page);
    for text in ["first", "second", "third"] {
        page.edit_vocabulary(text);
        page.leave_vocabulary();
    }
    assert!(page.model().saving);
    release.send(()).unwrap();
    for _ in 0..3 {
        page.wait_idle();
    }
    assert_eq!(engine.stored().vocabulary, "third");
    let saves: Vec<String> = engine
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("set vocabularyPrompt="))
        .collect();
    assert_eq!(
        saves.last().map(String::as_str),
        Some("set vocabularyPrompt=\"third\"")
    );
    assert!(!saves.iter().any(|c| c.contains("second")), "{saves:?}");
    assert_eq!(page.model().vocabulary, "third");
    assert!(!page.model().saving);
}

/// Every opening of Words in a window runs its engine calls on the window's
/// one thread: a save queued behind a slow call when the page closed lands
/// before anything the next opening saves, so the newer text wins on disk.
#[test]
fn one_engine_thread_serves_every_opening_of_the_window() {
    let engine = Arc::new(FixtureWords::new(None));
    let worker = super::WordsWorker::default();
    let thread_of = |page: &WordsController| {
        let (send, receive) = std::sync::mpsc::channel();
        page.send(Box::new(move || {
            let _ = send.send(std::thread::current().id());
        }));
        receive
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
    };
    let first = WordsController::keeping(engine.clone(), worker.clone());
    first.start();
    first.wait_idle();
    let first_thread = thread_of(&first);
    // A slow call, and text typed behind it, as the page closes.
    let release = hold(&first);
    first.edit_vocabulary("old");
    first.close();
    drop(first);

    let second = WordsController::keeping(engine.clone(), worker.clone());
    second.start();
    release.send(()).unwrap();
    second.wait_idle();
    assert_eq!(thread_of(&second), first_thread, "one thread per window");
    assert_eq!(second.model().vocabulary, "old", "it opened after the save");
    second.edit_vocabulary("new");
    second.leave_vocabulary();
    second.wait_idle();
    assert_eq!(engine.stored().vocabulary, "new");
    let saves: Vec<String> = engine
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("set vocabularyPrompt="))
        .collect();
    assert_eq!(
        saves,
        [
            "set vocabularyPrompt=\"old\"",
            "set vocabularyPrompt=\"new\""
        ]
    );
}

/// A change made in another window while a save runs is ignored then (the
/// save's answer comes next); when that save is refused, the page reads the
/// settings again, so the other window's change shows.
#[test]
fn a_refused_save_reads_the_settings_again() {
    let engine = Arc::new(FixtureWords::new(None));
    let page = WordsController::new(engine.clone());
    page.start();
    page.wait_idle();
    let release = hold(&page);
    page.flip_filler(true);
    let elsewhere = WordsSettings {
        vocabulary: "from the other window".into(),
        ..engine.stored()
    };
    engine.set_settings(elsewhere.clone());
    page.on_event(&CoreEvent::SettingsChanged(fixtures::app_settings(
        &elsewhere,
    )));
    assert!(page.model().settings.filler_on, "the save shows at once");
    engine.fail_next("The settings could not be saved.");
    release.send(()).unwrap();
    page.wait_idle();
    page.wait_idle();
    let model = page.model();
    assert_eq!(model.settings, elsewhere);
    assert_eq!(model.vocabulary, "from the other window");
    assert!(!model.settings.filler_on, "the refused switch goes back");
    assert_eq!(
        model.error.as_deref(),
        Some("The settings could not be saved.")
    );
}

#[test]
fn every_scene_exists_and_is_written_for_today() {
    let json = fixtures::scenes_json();
    let scenes = json["scenes"].as_array().unwrap();
    assert_eq!(scenes.len(), fixtures::SCENES.len());
    assert_eq!(
        scenes[0]["replacements"]["skippedLines"],
        serde_json::json!([])
    );
    assert_eq!(scenes[1]["settings"]["fillerSuppressionEnabled"], true);
    assert_eq!(
        scenes[2]["settings"]["selectedModelId"],
        scribe_core::models::PARAKEET_V3_ID
    );
}

/// The busy scene's Keep what fits saves `LONG_HINT_KEPT`, the engine's own
/// trim; the Windows proof requires exactly that save, so its copy of the
/// text must be the same.
#[test]
fn keep_what_fits_on_the_busy_scene_saves_the_proofs_text() {
    use scribe_core::prompt_budget::{HINT_CHAR_LIMIT, trim_hint_to_chars};
    assert_eq!(
        trim_hint_to_chars(fixtures::LONG_HINT, HINT_CHAR_LIMIT),
        fixtures::LONG_HINT_KEPT
    );
    let proof = include_str!("../../../scripts/words.ps1");
    assert!(
        proof.contains(&format!(
            "$LONG_HINT_KEPT = \"{}\"",
            fixtures::LONG_HINT_KEPT
        )),
        "words.ps1's $LONG_HINT_KEPT differs from fixtures::LONG_HINT_KEPT"
    );
    let engine = Arc::new(FixtureWords::new(None));
    engine.set_scene(&fixtures::scene("busy").unwrap());
    let page = WordsController::new(engine.clone());
    page.start();
    page.wait_idle();
    page.keep_what_fits();
    page.wait_idle();
    assert_eq!(engine.stored().vocabulary, fixtures::LONG_HINT_KEPT);
}

/// The page's error texts are today's `commandErrorMessage`: a mapped code
/// shows its friendly sentence, anything else its message.
#[test]
fn errors_show_todays_friendly_texts() {
    let mapped = CommandError::new("recording_failed", "raw engine text");
    assert_eq!(
        super::model::error_text(&mapped),
        crate::friendly_error::friendly_message(&mapped)
    );
    assert_ne!(super::model::error_text(&mapped), "raw engine text");
    let plain = CommandError::new("fixture_failure", "The settings could not be saved.");
    assert_eq!(
        super::model::error_text(&plain),
        "The settings could not be saved."
    );
}

/// The fixture engine as the proofs use it, with one call that panics.
struct PanicsOnce {
    inner: FixtureWords,
    next: std::sync::atomic::AtomicBool,
}

impl PanicsOnce {
    fn check(&self) {
        if self.next.swap(false, std::sync::atomic::Ordering::SeqCst) {
            panic!("a test engine's call panicked");
        }
    }
}

impl super::engine::WordsEngine for PanicsOnce {
    fn settings(&self) -> Result<WordsSettings, CommandError> {
        self.inner.settings()
    }
    fn patch(&self, patch: &Patch) -> Result<WordsSettings, CommandError> {
        self.check();
        self.inner.patch(patch)
    }
    fn replacements(&self) -> Result<ReplacementsInfo, CommandError> {
        self.inner.replacements()
    }
    fn add(
        &self,
        rows: &[TextReplacement],
    ) -> Result<scribe_core::replacements_file::AddReport, CommandError> {
        self.inner.add(rows)
    }
    fn remove(&self, row: &TextReplacement) -> Result<ReplacementsInfo, CommandError> {
        self.inner.remove(row)
    }
    fn open_file(&self) -> Result<(), CommandError> {
        self.inner.open_file()
    }
    fn open_guide(&self) -> Result<(), CommandError> {
        self.inner.open_guide()
    }
    fn copy_text(&self, text: &str) -> Result<(), CommandError> {
        self.inner.copy_text(text)
    }
    fn pick_list_file(&self, parent: Option<isize>) -> Result<Option<String>, CommandError> {
        self.inner.pick_list_file(parent)
    }
    fn review(&self) -> Result<Review, CommandError> {
        self.inner.review()
    }
    fn approve(&self, ids: &[String]) -> Result<Approved, CommandError> {
        self.check();
        self.inner.approve(ids)
    }
    fn turn_down(&self, ids: &[String]) -> Result<(), CommandError> {
        self.inner.turn_down(ids)
    }
}

/// A save whose engine call panics ends as a refused save (the page is not
/// left "saving"), the calls queued behind it still run, and the page saves
/// again afterwards.
#[test]
fn a_panicking_engine_call_leaves_the_page_usable() {
    let engine = Arc::new(PanicsOnce {
        inner: FixtureWords::new(None),
        next: std::sync::atomic::AtomicBool::new(false),
    });
    let page = WordsController::new(engine.clone());
    page.start();
    page.wait_idle();
    engine.next.store(true, std::sync::atomic::Ordering::SeqCst);
    page.flip_filler(true);
    page.remove(row("clawed", "Claude"));
    page.wait_idle();
    let model = page.model();
    assert!(!model.saving, "the page is not left saving");
    assert!(!model.settings.filler_on, "the panicked save goes back");
    assert!(model.error.is_some(), "and says it was not saved");
    assert!(
        engine
            .inner
            .calls()
            .contains(&"remove clawed -> Claude".to_string()),
        "the call queued behind it ran"
    );
    page.flip_filler(true);
    page.wait_idle();
    assert!(engine.inner.stored().filler_on, "the page saves again");
    assert!(!page.model().saving);
}

/// A save whose engine call panics after the page has closed is left
/// behind like any other refused late save: Words says so when it opens
/// again.
#[test]
fn a_save_that_panics_after_closing_shows_when_words_opens_again() {
    let engine = Arc::new(PanicsOnce {
        inner: FixtureWords::new(None),
        next: std::sync::atomic::AtomicBool::new(false),
    });
    let worker = super::WordsWorker::default();
    let page = WordsController::keeping(engine.clone(), worker.clone());
    page.start();
    page.wait_idle();
    page.edit_vocabulary("lost?");
    engine.next.store(true, std::sync::atomic::Ordering::SeqCst);
    page.close();
    page.wait_idle();
    drop(page);
    let again = WordsController::keeping(engine.clone(), worker);
    again.start();
    again.wait_idle();
    assert_eq!(
        again.model().error.as_deref(),
        Some(crate::friendly_error::NOTHING_TO_SHOW)
    );
}

/// A job that panics on the window's Words thread does not end it: the
/// jobs queued behind it, an earlier opening's close-save among them, run on
/// the same thread.
#[test]
fn a_panicking_job_does_not_end_the_words_thread() {
    let engine = Arc::new(FixtureWords::new(None));
    let worker = super::WordsWorker::default();
    let first = WordsController::keeping(engine.clone(), worker.clone());
    first.start();
    first.wait_idle();
    let (send, receive) = std::sync::mpsc::channel();
    let before = send.clone();
    first.send(Box::new(move || {
        let _ = before.send(std::thread::current().id());
    }));
    first.send(Box::new(|| panic!("a job panicked")));
    first.edit_vocabulary("saved after the panic");
    first.close();
    drop(first);
    let second = WordsController::keeping(engine.clone(), worker);
    second.send(Box::new(move || {
        let _ = send.send(std::thread::current().id());
    }));
    second.wait_idle();
    let wait = std::time::Duration::from_secs(10);
    let (a, b) = (
        receive.recv_timeout(wait).unwrap(),
        receive.recv_timeout(wait).unwrap(),
    );
    assert_eq!(a, b, "the same thread runs on");
    assert_eq!(engine.stored().vocabulary, "saved after the panic");
}

/// The journal is written whole line by whole line, though several threads
/// (the page's, the picker's, Copy all's) record at once.
#[test]
fn the_journal_keeps_every_call_on_a_line_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let journal = dir.path().join("words-calls.txt");
    let engine = Arc::new(FixtureWords::new(Some(journal.clone())));
    let threads: Vec<_> = (0..8)
        .map(|t| {
            let engine = engine.clone();
            std::thread::spawn(move || {
                for i in 0..200 {
                    super::engine::WordsEngine::copy_text(engine.as_ref(), &format!("t{t} n{i}"))
                        .unwrap();
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    let text = std::fs::read_to_string(&journal).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 1600);
    for line in lines {
        let ok = line
            .strip_prefix("copy t")
            .and_then(|rest| rest.split_once(" n"))
            .is_some_and(|(t, i)| t.parse::<u8>().is_ok() && i.parse::<u16>().is_ok());
        assert!(ok, "a broken journal line: {line:?}");
    }
}
