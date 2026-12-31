//! The History page's rules and actions, without a window: today's words,
//! the search each filter makes, and every button reaching the engine.

use std::sync::Arc;
use std::time::Duration;

use chrono::{FixedOffset, NaiveDate, TimeZone, Utc};
use scribe_core::settings::{AppSettings, AudioRetention, DeleteFromTimelineToo};
use scribe_core::transcript::TranscriptSort;

use super::engine::{EveryTime, Space};
use super::fix::FixView;
use super::fixtures::{FixtureHistory, FixturePlayer, dictated, fixed_now, space, transcript};
use super::model::*;
use super::player::{Clip, tone_wav};
use super::space::{Ask, RemovalView, SpaceRead};
use super::*;

fn utc() -> Zone {
    Zone::Fixed(FixedOffset::east_opt(0).unwrap())
}

fn page(count: usize) -> (HistoryController, Arc<FixtureHistory>, Arc<FixturePlayer>) {
    let engine = Arc::new(FixtureHistory::new(count, None));
    let player = Arc::new(FixturePlayer::new(None, true));
    let controller = HistoryController::with(engine.clone(), player.clone(), utc(), Duration::ZERO);
    controller.start();
    controller.wait_idle();
    (controller, engine, player)
}

#[test]
fn dates_numbers_and_details_read_as_today() {
    let at = Utc.with_ymd_and_hms(2026, 12, 8, 5, 39, 12).unwrap();
    assert_eq!(format_date_time(at, utc()), "Dec 8, 2026, 5:39\u{202f}AM");
    let noon = Utc.with_ymd_and_hms(2026, 1, 31, 12, 0, 0).unwrap();
    assert_eq!(
        format_date_time(noon, utc()),
        "Jan 31, 2026, 12:00\u{202f}PM"
    );
    let midnight = Utc.with_ymd_and_hms(2026, 3, 1, 0, 5, 0).unwrap();
    assert_eq!(
        format_date_time(midnight, utc()),
        "Mar 1, 2026, 12:05\u{202f}AM"
    );
    // A zone moves the clock and the day.
    let west = Zone::Fixed(FixedOffset::west_opt(8 * 3600).unwrap());
    assert_eq!(format_date_time(at, west), "Dec 7, 2026, 9:39\u{202f}PM");

    assert_eq!(format_number(0), "0");
    assert_eq!(format_number(999), "999");
    assert_eq!(format_number(1_000), "1,000");
    assert_eq!(format_number(1_234_567), "1,234,567");
    assert_eq!(format_count(1, "word"), "1 word");
    assert_eq!(format_count(2_500, "word"), "2,500 words");
    assert_eq!(format_duration(None), "No audio duration");
    assert_eq!(format_duration(Some(640)), "640 ms audio");
    assert_eq!(format_duration(Some(4_560)), "4.6s audio");

    let mut t = transcript(0);
    t.word_count = 12;
    t.duration_ms = Some(4_560);
    assert_eq!(transcript_meta(&t), "12 words | small.en-q5_1 | 4.6s audio");
    t.is_note = true;
    t.model_id = None;
    t.duration_ms = None;
    assert_eq!(
        transcript_meta(&t),
        "Note | 12 words | No model | No audio duration"
    );
}

#[test]
fn see_more_is_offered_only_past_the_clamp() {
    assert!(!can_expand("short"));
    assert!(can_expand("one\ntwo"));
    assert!(!can_expand(&"a".repeat(200)));
    assert!(can_expand(&"a".repeat(201)));
    // Trimmed first, as today's `trim().length`.
    assert!(!can_expand(&format!("  {}  ", "a".repeat(200))));
    assert_eq!(clamp_text("one\n two\t\tthree "), "one two three");
}

#[test]
fn sizes_read_as_people_say_them() {
    const MB: u64 = 1024 * 1024;
    for (bytes, text) in [
        (0, "0 MB"),
        (1, "1 byte"),
        (820, "820 bytes"),
        (14 * 1024, "14 KB"),
        (231_084, "0.2 MB"),
        (2 * MB, "2 MB"),
        (607 * MB, "607 MB"),
        (1_000 * MB, "1 GB"),
        (1_800 * MB, "1.8 GB"),
        (8_888 * 1024 * MB, "8,888 GB"),
    ] {
        assert_eq!(size_text(bytes), text);
    }
}

fn ids(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

/// The two-choice question about these entries, as it is shown.
fn question(page: &HistoryController, about: &[&str]) -> RemovalView {
    match page.model().ask_delete(&ids(about)).unwrap() {
        Ask::Choice(removal) => page.ask(removal),
        Ask::Plain(confirm) => panic!("no choice: {confirm:?}"),
    }
    page.model().removal_view().unwrap()
}

fn plain(ask: Option<Ask>) -> Confirm {
    match ask {
        Some(Ask::Plain(confirm)) => confirm,
        other => panic!("not the plain question: {other:?}"),
    }
}

#[test]
fn the_details_have_the_recordings_size() {
    let (page, engine, _) = page(12);
    let meta = |at: usize| page.model().view().rows[at].meta.clone();
    assert_eq!(meta(0), "19 words | small.en-q5_1 | 7.2s audio | 0.2 MB");
    assert_eq!(meta(1), "Note | 19 words | small.en-q5_1 | 7.2s audio");
    // A file that is gone has no size, and Show file says what Play says.
    engine.lose_file("fx00001");
    page.retry();
    page.wait_idle();
    assert_eq!(meta(0), "19 words | small.en-q5_1 | 7.2s audio");
    page.play("fx00001");
    page.wait_idle();
    let played = page.model().error;
    assert!(played.is_some());
    page.retry();
    page.wait_idle();
    assert_eq!(page.model().error, None);
    page.show_file("fx00001");
    page.wait_idle();
    assert_eq!(page.model().error, played);
    page.show_file("fx00004");
    page.wait_idle();
    assert_eq!(page.model().error, None);
    assert!(engine.calls().contains(&"show-file fx00004".to_string()));
}

#[test]
fn the_header_says_the_space_and_how_long_audio_is_kept() {
    let mut model = HistoryModel::default();
    let button = |model: &HistoryModel| {
        let view = model.space_view();
        format!("{}|{}", view.size, view.about)
    };
    // Nothing is said before it is read, or when it can't be.
    assert_eq!(button(&model), "|Audio, kept 30 days");
    assert_eq!(model.space_view().audio_size, "\u{2026}");
    model.space = SpaceRead::Failed;
    assert_eq!(button(&model), "|Audio, kept 30 days");
    assert_eq!(model.space_view().text_size, "Unknown");
    model.space = SpaceRead::Read(space());
    assert_eq!(button(&model), "1.8 GB|audio, kept 30 days");
    let view = model.space_view();
    assert_eq!(
        [
            view.audio_size,
            view.audio_rule,
            view.text_size,
            view.text_rule
        ],
        ["1.8 GB", "Deleted after 30 days", "3 MB", "Kept forever"]
    );
    model.settings.keep.dictation_audio = Some(1);
    assert_eq!(button(&model), "1.8 GB|audio, kept 1 day");
    assert_eq!(model.space_view().audio_rule, "Deleted after 1 day");
    model.settings.keep.dictation_audio = None;
    assert_eq!(button(&model), "1.8 GB|audio, kept forever");
    // The Notes tab has the notes' own.
    model.settings.keep.notes = Some(90);
    model.reset_for(Tab::Notes);
    assert_eq!(button(&model), "42 MB|audio, kept 30 days");
    assert_eq!(model.space_view().text_rule, "Deleted after 90 days");
}

#[test]
fn a_delete_with_audio_asks_what_goes() {
    let (page, _, _) = page(12);
    let one = question(&page, &["fx00001"]);
    assert_eq!(one.title, "Delete this dictation?");
    assert_eq!(one.audio_note, "Frees 0.2 MB. The text stays in History.");
    assert_eq!(
        one.text_note,
        "The whole entry goes and can't be recovered."
    );
    assert_eq!(one.confirm, "Delete audio");
    assert!(!one.with_text && !one.busy, "audio only is chosen first");
    page.choose_removal(true);
    let view = page.model().removal_view().unwrap();
    assert_eq!(view.confirm, "Delete dictation");
    page.cancel_removal();
    assert_eq!(page.model().removal_view(), None);

    // A note says so; the next question starts on audio only again.
    let note = question(&page, &["fx00010"]);
    assert_eq!(note.title, "Delete this note?");
    assert!(!note.with_text);
    // Several, and some of each. Entries without audio go along.
    let two = question(&page, &["fx00001", "fx00004", "fx00003"]);
    assert_eq!(two.title, "Delete 3 dictations?");
    assert_eq!(two.audio_note, "Frees 0.7 MB. Every text stays in History.");
    assert_eq!(two.text_note, "All 3 dictations go and can't be recovered.");
    page.choose_removal(true);
    let view = page.model().removal_view().unwrap();
    assert_eq!(view.confirm, "Delete 3 dictations");
    let mixed = question(&page, &["fx00001", "fx00002"]);
    assert_eq!(mixed.title, "Delete 2 entries?");
}

#[test]
fn a_recording_that_is_gone_frees_nothing() {
    let (page, engine, _) = page(12);
    engine.lose_file("fx00001");
    engine.lose_file("fx00004");
    page.retry();
    page.wait_idle();
    let one = question(&page, &["fx00001"]);
    assert_eq!(
        one.audio_note,
        "The recording's file is already gone. The text stays in History."
    );
    let two = question(&page, &["fx00001", "fx00004"]);
    assert_eq!(
        two.audio_note,
        "The recordings' files are already gone. Every text stays in History."
    );
    // Asked before the sizes are read, it says nothing about them.
    let mut model = page.model();
    model.seen.clear();
    let shown = model.transcripts.clone();
    model.see(&shown);
    model.removal = None;
    let Some(Ask::Choice(removal)) = model.ask_delete(&ids(&["fx00001"])) else {
        panic!("it has a recording");
    };
    model.removal = Some(removal);
    assert_eq!(
        model.removal_view().unwrap().audio_note,
        "The text stays in History."
    );
}

#[test]
fn a_delete_without_audio_asks_as_today() {
    let (page, _, _) = page(12);
    let model = page.model();
    let one = plain(model.ask_delete(&ids(&["fx00003"])));
    assert_eq!(one.title, "Delete this transcript?");
    assert_eq!(
        one.message,
        "Its text is removed from this device. This transcript can't be recovered."
    );
    assert_eq!(one.confirm, "Delete transcript");
    let note = plain(model.ask_delete(&ids(&["fx00002"])));
    assert_eq!(note.title, "Delete this note?");
    assert_eq!(
        note.message,
        "Its text is removed from this device. This note can't be recovered."
    );
    let two = plain(model.ask_delete(&ids(&["fx00002", "fx00006"])));
    assert_eq!(two.title, "Delete 2 notes?");
    assert_eq!(
        two.message,
        "Their text is removed from this device. These notes can't be recovered."
    );
    assert_eq!(two.confirm, "Delete notes");
    assert_eq!(model.ask_delete(&[]), None);
}

#[test]
fn clear_all_asks_what_goes() {
    let ask = |model: &mut HistoryModel| match model.ask_clear() {
        Ask::Choice(removal) => {
            model.removal = Some(removal);
            model.removal_view()
        }
        Ask::Plain(_) => None,
    };
    let mut model = HistoryModel {
        space: SpaceRead::Read(space()),
        ..HistoryModel::default()
    };
    let view = ask(&mut model).unwrap();
    assert_eq!(view.title, "Clear all dictations?");
    assert_eq!(
        view.audio_note,
        "Frees about 1.8 GB. The text of every dictation stays."
    );
    assert!(view.text_note.starts_with("Every dictation goes"));
    assert!(view.text_note.contains("last transcript"));
    assert_eq!(
        view.foot,
        "Recordings without a dictation, such as failed ones, go too. Your notes and their audio are kept either way."
    );
    assert_eq!(view.confirm, "Delete all audio");
    model.removal.as_mut().unwrap().with_text = true;
    assert_eq!(
        model.removal_view().unwrap().confirm,
        "Delete all dictations"
    );
    // Nothing loose: nothing is said about it. Only loose ones: they count.
    model.space = SpaceRead::Read(Space {
        loose_audio: 0,
        ..space()
    });
    assert_eq!(
        ask(&mut model).unwrap().foot,
        "Your notes and their audio are kept either way."
    );
    model.space = SpaceRead::Read(Space {
        loose_audio: 2 * 1024 * 1024,
        ..Space::default()
    });
    let view = ask(&mut model).unwrap();
    assert!(view.audio_note.starts_with("Frees about 2 MB."));
    // Known to have none: as today. Not known: the choice, with no number.
    model.space = SpaceRead::Read(Space::default());
    assert_eq!(ask(&mut model), None);
    model.space = SpaceRead::Failed;
    let view = ask(&mut model).unwrap();
    assert_eq!(view.audio_note, "The text of every dictation stays.");
    assert!(view.foot.starts_with("Recordings without a dictation"));

    model.reset_for(Tab::Notes);
    model.space = SpaceRead::Read(space());
    let view = ask(&mut model).unwrap();
    assert_eq!(view.title, "Clear all notes?");
    assert!(view.audio_note.starts_with("Frees about 42 MB."));
    assert_eq!(
        view.foot,
        "Your dictations and their audio are kept either way."
    );
}

/// Each answer to the question reaches the engine as what was chosen, and
/// the page shows what is left.
#[test]
fn the_answer_deletes_what_was_chosen() {
    let (page, engine, _) = page(12);
    let answer = |about: &[&str], with_text: bool| {
        question(&page, about);
        page.choose_removal(with_text);
        page.confirm_removal();
        page.wait_idle();
        assert_eq!(page.model().removal, None, "the question is closed");
        engine
            .calls()
            .iter()
            .rfind(|c| c.starts_with("delete"))
            .cloned()
    };
    page.toggle_select("fx00001");
    page.toggle_select("fx00004");
    page.toggle_select("fx00005");
    let call = answer(&["fx00001", "fx00004"], false);
    assert_eq!(call.as_deref(), Some("delete-audio fx00001,fx00004"));
    let m = page.model();
    assert_eq!(m.total, 12, "every text stays");
    assert_eq!(m.selected, ids(&["fx00005"]), "the others stay ticked");
    assert!(!m.view().rows[0].has_audio);
    assert_eq!(
        m.view().rows[0].meta,
        "19 words | small.en-q5_1 | 7.2s audio"
    );
    let SpaceRead::Read(left) = m.space else {
        panic!("the space is measured again");
    };
    assert!(left.dictation_audio < space().dictation_audio);

    let call = answer(&["fx00007", "fx00005"], true);
    assert_eq!(call.as_deref(), Some("delete fx00007,fx00005"));
    let m = page.model();
    assert_eq!((m.total, m.selected.len()), (10, 0));

    // Clear all, audio only: the notes keep theirs.
    let Ask::Choice(removal) = page.model().ask_clear() else {
        panic!("there is audio");
    };
    page.ask(removal);
    page.confirm_removal();
    page.wait_idle();
    let m = page.model();
    assert!(engine.calls().contains(&"clear-history-audio".to_string()));
    assert_eq!(m.total, 10);
    assert!(
        m.transcripts
            .iter()
            .all(|t| t.audio_path.is_none() || t.is_note)
    );
    assert!(m.transcripts.iter().any(|t| t.audio_path.is_some()));
    assert_eq!(m.view().space.size, "0 MB");
    assert!(!m.clearing);
}

#[test]
fn a_refused_delete_closes_the_question_and_says_why() {
    let (page, engine, _) = page(12);
    question(&page, &["fx00001"]);
    engine.fail_next("The database is busy.");
    page.confirm_removal();
    page.wait_idle();
    let m = page.model();
    assert_eq!(m.removal, None);
    assert!(m.busy.is_none());
    assert_eq!(
        m.error.as_deref(),
        Some("The audio could not be deleted. The database is busy.")
    );
    assert_eq!(m.total, 12);
}

/// A recording that plays stops before its file goes.
#[test]
fn deleting_the_audio_that_plays_stops_it() {
    let (page, _, player) = page(12);
    page.play("fx00001");
    page.wait_idle();
    assert!(page.model().playing.is_some());
    page.delete_audio(&ids(&["fx00004"]), || ());
    page.wait_idle();
    assert!(page.model().playing.is_some(), "another row's plays on");
    let stops = player.calls().iter().filter(|c| *c == "stop").count();
    page.delete_audio(&ids(&["fx00001"]), || ());
    page.wait_idle();
    assert!(page.model().playing.is_none());
    let now = player.calls().iter().filter(|c| *c == "stop").count();
    assert!(now > stops);
}

// ---- the Timeline's copies ----

use DeleteFromTimelineToo::{Always, Ask as AskFirst, Never};

/// A page of twelve entries with all-day listening set up.
fn listening(
    rule: DeleteFromTimelineToo,
    copies: &[(&str, bool)],
) -> (HistoryController, Arc<FixtureHistory>) {
    let (page, engine, _) = page(0);
    engine.set_count(12);
    engine.listen(rule, copies);
    page.start();
    page.wait_idle();
    (page, engine)
}

/// The question about these entries once the Timeline was asked, with the
/// audio only or the text too.
fn asked(page: &HistoryController, about: &[&str], with_text: bool) -> RemovalView {
    assert!(page.model().timeline_matters(&ids(about)));
    page.cancel_removal();
    page.ask_with_timeline(ids(about));
    page.wait_idle();
    if with_text {
        page.choose_removal(true);
    }
    page.model().removal_view().unwrap()
}

/// What it says of the Timeline: the box and its line, or the line at the
/// foot.
fn of_the_timeline(view: &RemovalView) -> String {
    match (view.also.as_str(), view.foot.as_str()) {
        ("", foot) => foot.into(),
        (also, "") => format!("[] {also} / {}", view.also_note),
        both => panic!("one of the two: {both:?}"),
    }
}

/// Today's users: the Timeline is neither asked nor spoken of, whatever is
/// on it.
#[test]
fn nothing_speaks_of_the_timeline_before_it_is_set_up() {
    let defaults = super::engine::HistorySettings::from(&AppSettings::default());
    assert_eq!(defaults.timeline, None);
    let settings = AppSettings {
        listening_set_up: true,
        delete_from_timeline_too: Always,
        ..AppSettings::default()
    };
    // As the engine says it, which is never before its pages exist.
    let set_up = scribe_core::ambient::is_set_up(&settings);
    assert_eq!(keeping(settings).timeline, set_up.then_some(Always));

    let (page, engine, _) = page(12);
    let mut before = engine.settings().unwrap();
    engine.listen(Always, &[("fx00001", true), ("fx00002", true)]);
    before.timeline = None;
    engine.set_settings(before);
    for about in [&["fx00001"][..], &["fx00002"], &["fx00001", "fx00002"]] {
        assert!(!page.model().timeline_matters(&ids(about)));
    }
    let view = question(&page, &["fx00001"]);
    assert_eq!(of_the_timeline(&view) + &view.message, "");
    page.choose_removal(true);
    let view = page.model().removal_view().unwrap();
    assert_eq!(of_the_timeline(&view) + &view.message, "");
    page.confirm_removal();
    page.wait_idle();
    assert_eq!(engine.on_timeline(), ids(&["fx00001", "fx00002"]));
    let asked = |call: &String| call.starts_with("delete-on-timeline");
    assert!(!engine.calls().iter().any(asked));
}

#[test]
fn a_delete_asks_about_the_copy_with_a_box_that_is_not_ticked() {
    let copies = [("fx00001", true), ("fx00002", false), ("fx00004", false)];
    let (page, _) = listening(AskFirst, &copies);
    let view = asked(&page, &["fx00001"], true);
    assert_eq!(view.title, "Delete this dictation?");
    assert_eq!(view.also, "Also delete it from the Timeline");
    assert_eq!(view.also_note, "The Timeline keeps its own copy.");
    assert!(!view.also_on && view.foot.is_empty() && view.message.is_empty());
    page.tick_timeline(true);
    let view = page.model().removal_view().unwrap();
    assert!(view.also_on);
    assert_eq!(view.confirm, "Delete dictation");

    // Only the audio: there is nothing to ask, and it says what stays.
    page.choose_removal(false);
    let view = page.model().removal_view().unwrap();
    assert_eq!(
        of_the_timeline(&view),
        "The Timeline still has its own audio. You can delete that there."
    );
    // The next question starts over.
    assert!(!asked(&page, &["fx00001"], true).also_on);
    // A copy without audio, and an entry without a copy.
    assert_eq!(of_the_timeline(&asked(&page, &["fx00004"], false)), "");
    assert_eq!(of_the_timeline(&asked(&page, &["fx00007"], false)), "");
    assert_eq!(of_the_timeline(&asked(&page, &["fx00007"], true)), "");

    // Without audio in History there is no choice, only the box.
    let view = asked(&page, &["fx00002"], false);
    assert_eq!(view.title, "Delete this note?");
    assert_eq!(
        view.message,
        "Its text is removed from this device. This note can't be recovered."
    );
    assert_eq!(view.confirm, "Delete note");
    assert_eq!(view.also, "Also delete it from the Timeline");
    assert!(view.with_text && !view.also_on);
    let view = asked(&page, &["fx00003"], false);
    assert!(!view.message.is_empty());
    assert_eq!(of_the_timeline(&view), "", "no copy, nothing to say");
}

#[test]
fn several_entries_are_counted() {
    let three = ["fx00001", "fx00004", "fx00005"];
    let all = three.map(|id| (id, true));
    for (rule, copies, with_text, says) in [
        (
            AskFirst,
            &all[..],
            true,
            "[] Also delete them from the Timeline / The Timeline keeps its own copies.",
        ),
        (
            AskFirst,
            &all[..2],
            true,
            "[] Also delete 2 of them from the Timeline / Only 2 of the 3 have a copy there.",
        ),
        (
            AskFirst,
            &all[..1],
            true,
            "[] Also delete 1 of them from the Timeline / Only 1 of the 3 has a copy there.",
        ),
        (AskFirst, &[], true, ""),
        (Always, &all, true, "Their copies on the Timeline go too."),
        (
            Always,
            &all[..2],
            true,
            "The Timeline's copies of 2 of them go too.",
        ),
        (
            Always,
            &all[..1],
            true,
            "The Timeline's copy of 1 of them goes too.",
        ),
        (Always, &[], true, ""),
        (Never, &all, true, ""),
        (
            Never,
            &all,
            false,
            "The Timeline still has its own audio of them. You can delete that there.",
        ),
        (
            Always,
            &all[..2],
            false,
            "The Timeline still has its own audio of 2 of them. You can delete that there.",
        ),
    ] {
        let (page, _) = listening(rule, copies);
        let view = asked(&page, &three, with_text);
        assert_eq!(of_the_timeline(&view), says);
    }
    let (page, _) = listening(Always, &all);
    let one = asked(&page, &three[..1], true);
    assert_eq!(of_the_timeline(&one), "Its copy on the Timeline goes too.");
    // Never, and no audio: today's question, and the Timeline isn't asked.
    let (page, _) = listening(Never, &[("fx00002", true)]);
    assert!(!page.model().timeline_matters(&ids(&["fx00002"])));
    plain(page.model().ask_delete(&ids(&["fx00002"])));
}

/// What reaches the engine for each rule and answer, and what the Timeline
/// has afterwards.
#[test]
fn the_copy_goes_only_when_the_user_wants_it() {
    for (rule, with_text, tick, goes) in [
        (AskFirst, true, true, true),
        (AskFirst, true, false, false),
        (AskFirst, false, true, false),
        (Always, true, false, true),
        (Always, false, false, false),
        (Never, true, true, false),
    ] {
        let about = format!("{rule:?}, text {with_text}, ticked {tick}");
        let copies = [("fx00001", true), ("fx00004", true), ("fx00005", true)];
        let (page, engine) = listening(rule, &copies);
        asked(&page, &["fx00001", "fx00004"], with_text);
        page.tick_timeline(tick);
        page.confirm_removal();
        page.wait_idle();
        let m = page.model();
        assert_eq!((m.removal, m.error), (None, None), "{about}");
        let deletes: Vec<_> = engine.calls();
        let deletes: Vec<_> = deletes.iter().filter(|c| c.starts_with("delete")).collect();
        if goes {
            let both = [
                "delete fx00001,fx00004",
                "delete-on-timeline fx00001,fx00004",
            ];
            assert_eq!(deletes, both, "{about}");
            assert_eq!(engine.on_timeline(), ids(&["fx00005"]), "{about}");
        } else {
            assert_eq!(deletes.len(), 1, "{about}");
            assert_eq!(engine.on_timeline().len(), 3, "{about}");
        }
    }
    // Clearing never asks about it.
    let (page, engine) = listening(Always, &[("fx00001", true)]);
    let Ask::Choice(removal) = page.model().ask_clear() else {
        panic!("there is audio");
    };
    assert_eq!(removal.timeline, None);
    page.ask(removal);
    page.choose_removal(true);
    page.confirm_removal();
    page.wait_idle();
    assert!(engine.calls().contains(&"clear-history".to_string()));
    assert_eq!(engine.on_timeline(), ids(&["fx00001"]));
}

#[test]
fn a_copy_that_could_not_go_is_told_and_history_is_deleted_anyway() {
    for (about, says) in [
        (
            &["fx00001"][..],
            "It is gone from History, but its copy on the Timeline could not be deleted. You can delete it there.",
        ),
        (
            &["fx00001", "fx00004"],
            "They are gone from History, but their copies on the Timeline could not be deleted. You can delete them there.",
        ),
    ] {
        let (page, engine) = listening(AskFirst, &[("fx00001", true), ("fx00004", true)]);
        for id in about {
            page.toggle_select(id);
        }
        asked(&page, about, true);
        page.tick_timeline(true);
        engine.fail_timeline(true);
        page.confirm_removal();
        page.wait_idle();
        let m = page.model();
        assert_eq!(m.error.as_deref(), Some(says));
        assert_eq!(m.total as usize, 12 - about.len());
        assert!(m.selected.is_empty() && m.busy.is_none() && m.removal.is_none());
        assert_eq!(engine.on_timeline().len(), 2);
    }

    // History's own failure is the one that is told, and what is still there
    // keeps its copy.
    let (page, engine) = listening(Always, &[("fx00001", true)]);
    asked(&page, &["fx00001"], true);
    engine.fail_next("The database is busy.");
    page.confirm_removal();
    page.wait_idle();
    assert_eq!(
        page.model().error.as_deref(),
        Some("The entry could not be deleted. The database is busy.")
    );
    assert_eq!(engine.on_timeline(), ids(&["fx00001"]));
    assert_eq!(page.model().total, 12);

    // Both fail: for several, some may have gone before History stopped.
    engine.fail_timeline(true);
    let busy = "could be deleted. The database is busy.";
    let may = "The Timeline may still have copies of those that are gone.";
    for (about, says) in [
        (
            &["fx00001"][..],
            "The entry could not be deleted. The database is busy.".into(),
        ),
        (
            &["fx00001", "fx00004"],
            format!("Not every entry {busy} {may}"),
        ),
    ] {
        asked(&page, about, true);
        engine.fail_next("The database is busy.");
        page.confirm_removal();
        page.wait_idle();
        assert_eq!(page.model().error, Some(says));
    }
}

/// The Timeline can't be read: the delete is still offered, and nothing is
/// promised.
#[test]
fn a_timeline_that_cannot_be_read_holds_nothing_up() {
    for (rule, with_text, one, two) in [
        (
            AskFirst,
            true,
            "The Timeline can't be read right now. A copy there stays.",
            "The Timeline can't be read right now. Copies there stay.",
        ),
        (
            Always,
            true,
            "If the Timeline has a copy, it goes too.",
            "Copies on the Timeline go too.",
        ),
        (Never, true, "", ""),
        (
            AskFirst,
            false,
            "The Timeline can't be read right now. Audio it has stays there.",
            "The Timeline can't be read right now. Audio it has stays there.",
        ),
    ] {
        let (page, engine) = listening(rule, &[("fx00001", true)]);
        engine.fail_timeline(true);
        let view = asked(&page, &["fx00001"], with_text);
        assert_eq!(of_the_timeline(&view), one);
        let view = asked(&page, &["fx00001", "fx00004"], with_text);
        assert_eq!(of_the_timeline(&view), two);
        // It is back by the time of the answer: Always still holds.
        engine.fail_timeline(false);
        page.confirm_removal();
        page.wait_idle();
        assert_eq!(page.model().error, None);
        let gone = with_text && rule == Always;
        assert_eq!(engine.on_timeline().is_empty(), gone, "{rule:?}");
    }
}

/// The settings of a page with these timers, in days, and this backup.
fn keeping(settings: AppSettings) -> super::engine::HistorySettings {
    (&settings).into()
}

#[test]
fn a_dictation_is_made_a_note_and_a_note_a_dictation() {
    let (page, engine, player) = page(12);
    let row = |id: &str| {
        let rows = page.model().view().rows;
        rows.into_iter().find(|row| row.id == id)
    };
    assert_eq!(row("fx00001").unwrap().kind_label, "Make this a note");
    assert_eq!(row("fx00002").unwrap().kind_label, "Make this a dictation");

    // Its text, time and audio stay, and it stays open and ticked.
    let before = page.model().transcript("fx00004").unwrap().clone();
    let audio = page.model().view().space.size;
    page.toggle_select("fx00004");
    page.toggle_expanded("fx00004");
    page.play("fx00004");
    page.set_kind("fx00004", true, || ());
    page.wait_idle();
    assert!(engine.calls().contains(&"set-kind fx00004 note".into()));
    let m = page.model();
    let after = m.transcript("fx00004").unwrap();
    assert!(after.is_note);
    assert_eq!(
        (&after.text, after.created_at, &after.audio_path),
        (&before.text, before.created_at, &before.audio_path)
    );
    assert_eq!((m.busy, m.playing.as_deref()), (None, Some("fx00004")));
    let now = row("fx00004").unwrap();
    assert!(now.expanded && now.selected && now.meta.starts_with("Note | "));
    assert_eq!(now.kind_label, "Make this a dictation");
    assert_eq!(audio, "1.8 GB");
    let SpaceRead::Read(space) = m.space else {
        panic!("not measured")
    };
    assert!(space.note_audio > super::fixtures::space().note_audio);

    // On Notes it leaves the list, and takes its playback along.
    page.set_tab(Tab::Notes);
    page.wait_idle();
    assert_eq!(page.model().total, 4);
    page.toggle_select("fx00004");
    page.play("fx00004");
    page.wait_idle();
    page.set_kind("fx00004", false, || ());
    page.wait_idle();
    let m = page.model();
    assert_eq!((m.total, m.selected.len(), m.playing), (3, 0, None));
    assert_eq!(player.calls().last().map(String::as_str), Some("stop"));

    // A refusal says so, and changes nothing.
    engine.fail_next("The database is busy.");
    page.set_kind("fx00002", false, || ());
    page.wait_idle();
    let m = page.model();
    assert_eq!(
        m.error.as_deref(),
        Some("This could not be made a dictation. The database is busy.")
    );
    assert_eq!((m.total, m.busy), (3, None));
}

/// Only a change that would lose something asks, and says what and when.
#[test]
fn a_change_of_kind_says_before_what_it_would_lose() {
    let (page, _, _) = page(12);
    let mut m = page.model();
    let ask = |m: &HistoryModel, id: &str, days: i64| {
        let now = fixed_now() + chrono::Duration::days(days);
        m.ask_kind(id, now).unwrap()
    };
    assert_eq!(ask(&m, "fx00001", 0), (true, None));
    assert_eq!(ask(&m, "fx00002", 0), (false, None));
    assert!(m.ask_kind("nobody", fixed_now()).is_none());

    // Notes stay for good and dictations 30 days; the notes' audio 7 days.
    let settings = AppSettings {
        history_retention_days: Some(30),
        history_audio_retention_days: AudioRetention::Days(30),
        notes_retention_days: None,
        notes_audio_retention_days: AudioRetention::Days(7),
        github_repo: "alice/notes".into(),
        github_sync_enabled: true,
        github_sync_all_transcripts: false,
        ..AppSettings::default()
    };
    m.settings = keeping(settings.clone());
    let (to_note, question) = ask(&m, "fx00001", 0);
    let question = question.unwrap();
    // It opens on Cancel: audio is lost by it.
    assert!(to_note && question.deletes);
    let question = question.confirm;
    assert_eq!(
        (question.title.as_str(), question.confirm.as_str()),
        ("Make this a note?", "Make it a note")
    );
    assert_eq!(
        question.message,
        "The audio of your notes is deleted after 7 days, so this recording goes on Dec 14, 2026."
    );
    // One without a recording loses nothing.
    assert_eq!(ask(&m, "fx00003", 0), (true, None));
    let question = ask(&m, "fx00002", 0).1.unwrap();
    assert!(question.deletes);
    let question = question.confirm;
    assert_eq!(
        (question.title.as_str(), question.confirm.as_str()),
        ("Make this a dictation?", "Make it a dictation")
    );
    assert_eq!(
        question.message,
        "Your dictations are deleted after 30 days, so this one goes on Jan 6, 2027. It leaves your GitHub backup, which has no dictations."
    );
    // Its time is over already.
    let question = ask(&m, "fx00002", 40).1.unwrap();
    assert!(question.deletes);
    let question = question.confirm;
    assert!(question.message.starts_with(
        "Your dictations are deleted after 30 days, and this one is older: it goes the next time you dictate or Scribe starts. "
    ));

    // Only the backup: nothing is deleted here.
    m.settings = keeping(AppSettings {
        history_retention_days: None,
        ..settings.clone()
    });
    let question = ask(&m, "fx00002", 0).1.unwrap();
    assert!(!question.deletes);
    assert_eq!(
        question.confirm.message,
        "It leaves your GitHub backup, which has no dictations."
    );

    // Text and audio, each on its day.
    m.settings = keeping(AppSettings {
        history_retention_days: None,
        notes_retention_days: Some(30),
        notes_audio_retention_days: AudioRetention::Days(7),
        github_repo: String::new(),
        ..settings
    });
    assert_eq!(
        ask(&m, "fx00001", 10).1.unwrap().confirm.message,
        "Your notes are deleted after 30 days, so this one goes on Jan 6, 2027. The audio of your notes is deleted after 7 days, and this recording is older: it goes the next time you dictate or Scribe starts."
    );
}

#[test]
fn new_times_show_at_once_and_a_dictation_is_measured() {
    let (page, engine, _) = page(12);
    let settings = AppSettings {
        history_audio_retention_days: AudioRetention::Days(7),
        ..AppSettings::default()
    };
    page.on_event(&CoreEvent::SettingsChanged(settings));
    assert_eq!(page.model().view().space.about, "audio, kept 7 days");
    engine.set_space(Some(Space {
        dictation_audio: 5 * 1024 * 1024,
        ..Space::default()
    }));
    page.on_event(&dictated());
    page.wait_idle();
    assert_eq!(page.model().view().space.size, "5 MB");
}

#[test]
fn the_date_filter_is_a_half_open_range_of_local_days() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
    assert_eq!(
        local_day_bound(day, 0, utc()).as_deref(),
        Some("2026-12-07T00:00:00")
    );
    assert_eq!(
        local_day_bound(day, 1, utc()).as_deref(),
        Some("2026-12-08T00:00:00")
    );
    // Local midnight in UTC-8 is 08:00 UTC.
    let west = Zone::Fixed(FixedOffset::west_opt(8 * 3600).unwrap());
    assert_eq!(
        local_day_bound(day, 0, west).as_deref(),
        Some("2026-12-07T08:00:00")
    );
    // The last day of a month rolls over.
    let end = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
    assert_eq!(
        local_day_bound(end, 1, utc()).as_deref(),
        Some("2027-01-01T00:00:00")
    );

    let model = HistoryModel {
        zone: utc(),
        filters: Filters {
            query: "  rye ".into(),
            from: Some(day),
            to: Some(day),
            sort: TranscriptSort::Longest,
        },
        ..HistoryModel::default()
    };
    let query = model.query_at(25);
    assert_eq!(query.query.as_deref(), Some("rye"));
    assert_eq!(query.from.as_deref(), Some("2026-12-07T00:00:00"));
    assert_eq!(query.to.as_deref(), Some("2026-12-08T00:00:00"));
    assert_eq!((query.limit, query.offset), (25, 25));
    assert!(!query.notes_only);
}

/// Filtered to today, History asks for exactly what Home counts as today
/// (`Database::get_basic_stats`), on either side of UTC.
#[test]
fn todays_dates_are_the_day_home_counts() {
    use scribe_core::local_day::{created_at_bound, today_bounds};
    // 16:01 at UTC-8, 09:01 the next day at UTC+9.
    let now = Utc.with_ymd_and_hms(2026, 12, 29, 0, 1, 0).unwrap();
    for minutes in [-8 * 60, 0, 5 * 60 + 30, 9 * 60] {
        let offset = FixedOffset::east_opt(minutes * 60).unwrap();
        let today = now.with_timezone(&offset).date_naive();
        let query = HistoryModel {
            zone: Zone::Fixed(offset),
            filters: Filters {
                from: Some(today),
                to: Some(today),
                ..Filters::default()
            },
            ..HistoryModel::default()
        }
        .query_at(0);
        let (from, to) = today_bounds(now, &offset);
        assert_eq!(query.from, Some(created_at_bound(from)), "{offset}");
        assert_eq!(query.to, Some(created_at_bound(to)), "{offset}");
    }
}

#[test]
fn an_empty_history_says_so_and_offers_nothing() {
    let (page, engine, _) = page(0);
    let view = page.model().view();
    assert_eq!(view.records, "0-0 of 0 local records");
    assert_eq!(
        view.empty_message.as_deref(),
        Some("No local transcript records match this view yet.")
    );
    assert!(!view.loading_panel);
    assert!(!view.select_all_enabled && !view.clear_enabled && !view.combine_enabled);
    assert!(!view.can_previous && !view.can_next);
    assert_eq!(view.combine_text, "Combine (0)");
    assert!(engine.calls().iter().any(|c| c.starts_with("search")));

    page.set_tab(Tab::Notes);
    page.wait_idle();
    let view = page.model().view();
    assert_eq!(view.heading, "Notes");
    assert!(view.notes_hint && !view.clear_shown);
    assert_eq!(
        view.empty_message.as_deref(),
        Some("No notes yet. Tap ~, then Q, to dictate one.")
    );
}

#[test]
fn a_long_history_pages_by_25() {
    let (page, engine, _) = page(5_000);
    let view = page.model().view();
    assert_eq!(view.records, "1-25 of 5000 local records");
    assert_eq!(view.rows.len(), 25);
    assert!(view.rows[0].first && !view.rows[1].first);
    assert!(view.can_next && !view.can_previous);
    page.next();
    page.wait_idle();
    assert_eq!(page.model().view().records, "26-50 of 5000 local records");
    for _ in 0..3 {
        page.next();
        page.wait_idle();
    }
    assert_eq!(page.model().view().records, "101-125 of 5000 local records");
    page.previous();
    page.wait_idle();
    assert_eq!(page.model().offset, 75);
    // Newest first: the first row is the fixture's newest.
    page.load(0);
    page.wait_idle();
    assert_eq!(page.model().transcripts[0].id, "fx00001");
    page.set_sort(TranscriptSort::OldestFirst);
    page.wait_idle();
    assert_eq!(page.model().transcripts[0].id, "fx05000");
    assert!(
        engine
            .calls()
            .iter()
            .any(|c| c.contains("sort=OldestFirst offset=0"))
    );
}

#[test]
fn search_and_the_dates_filter_and_clear_the_selection() {
    let (page, engine, _) = page(12);
    page.toggle_select("fx00001");
    assert_eq!(page.model().selected, vec!["fx00001".to_string()]);
    page.set_query("RYE");
    page.wait_idle();
    let m = page.model();
    assert!(m.selected.is_empty(), "a filter clears the selection");
    assert_eq!(m.total, 1);
    assert!(m.transcripts[0].text.contains("rye loaf"));
    page.set_query("nothing like this");
    page.wait_idle();
    let view = page.model().view();
    assert_eq!(view.records, "0-0 of 0 local records");
    assert!(view.empty_message.is_some());
    page.set_query("");
    // The twelve fixtures are all from Dec 7 (UTC), 08:10 to 17:53.
    let day = fixed_now().date_naive();
    page.set_from(Some(day));
    page.set_to(Some(day));
    page.wait_idle();
    let m = page.model();
    assert_eq!(m.total, 12);
    assert!(
        m.transcripts
            .iter()
            .all(|t| t.created_at.date_naive() == day)
    );
    // The day after has none; the day before none either.
    page.set_from(day.succ_opt());
    page.set_to(None);
    page.wait_idle();
    assert_eq!(page.model().total, 0);
    page.set_from(None);
    page.set_to(day.pred_opt());
    page.wait_idle();
    assert_eq!(page.model().total, 0);
    assert!(
        engine
            .calls()
            .iter()
            .any(|c| c.contains("from=2026-12-07T00:00:00 to=2026-12-08T00:00:00 "))
    );
}

#[test]
fn a_debounced_search_runs_once_for_quick_typing() {
    let engine = Arc::new(FixtureHistory::new(12, None));
    let player = Arc::new(FixturePlayer::new(None, true));
    let page = HistoryController::with(engine.clone(), player, utc(), Duration::from_millis(60));
    page.start();
    page.wait_idle();
    let before = engine.calls().len();
    for typed in ["r", "ry", "rye"] {
        page.set_query(typed);
    }
    // Waits for the debounce, then for the search it queued.
    page.wait_idle();
    let searches: Vec<String> = engine.calls()[before..].to_vec();
    assert_eq!(searches.len(), 1, "{searches:?}");
    assert!(searches[0].contains("query=rye"));
}

#[test]
fn select_all_and_combine() {
    let (page, engine, _) = page(12);
    page.toggle_select_all();
    let view = page.model().view();
    assert!(view.all_selected);
    assert_eq!(view.combine_text, "Combine (12)");
    page.toggle_select_all();
    assert!(page.model().selected.is_empty());
    page.toggle_select("fx00002");
    page.toggle_select("fx00001");
    page.combine();
    page.wait_idle();
    let view = page.model().view();
    let combine = view.combine.expect("the preview opened");
    assert_eq!(combine.count, "2 selected, oldest first");
    // Oldest first: fx00002 is older than fx00001.
    assert!(combine.text.starts_with("Ask the bakery"));
    assert!(combine.text.contains("\n\nMove the tomato"));
    page.copy_combined();
    page.wait_idle();
    let m = page.model();
    assert!(m.combine_copied && m.selected.is_empty());
    page.save_combined();
    page.wait_idle();
    let m = page.model();
    assert!(m.combined.is_none());
    assert_eq!(m.total, 13);
    assert!(
        engine
            .calls()
            .contains(&"combine fx00002,fx00001".to_string())
    );
    assert!(
        engine
            .calls()
            .iter()
            .any(|c| c.starts_with("save-combined"))
    );
}

#[test]
fn row_buttons_reach_the_engine() {
    let (page, engine, _) = page(12);
    page.toggle_select("fx00001");
    page.copy("fx00001");
    page.wait_idle();
    assert!(
        page.model().selected.is_empty(),
        "a copied row leaves the selection"
    );
    page.paste("fx00002");
    page.open_externally("fx00003");
    page.wait_idle();
    let calls = engine.calls();
    for call in ["copy fx00001", "paste fx00002", "open fx00003"] {
        assert!(calls.contains(&call.to_string()), "{call}: {calls:?}");
    }
    assert!(page.model().busy.is_none());

    let (done, heard) = std::sync::mpsc::channel();
    page.delete(&ids(&["fx00001"]), move || done.send(()).unwrap());
    heard.recv_timeout(Duration::from_secs(5)).unwrap();
    let m = page.model();
    assert_eq!(m.total, 11);
    assert!(m.transcript("fx00001").is_none());

    // A refused delete or clear says what did not happen, and why.
    let failed = |act: &dyn Fn()| {
        engine.fail_next("The database is busy.");
        act();
        page.wait_idle();
        page.model().error.unwrap()
    };
    assert_eq!(
        failed(&|| page.delete(&ids(&["fx00002"]), || ())),
        "The entry could not be deleted. The database is busy."
    );
    assert_eq!(
        failed(&|| page.delete(&ids(&["fx00002", "fx00003"]), || ())),
        "Not every entry could be deleted. The database is busy."
    );
    assert_eq!(
        failed(&|| page.clear(|| ())),
        "The transcript history could not be cleared. The database is busy."
    );
    page.set_tab(Tab::Notes);
    page.wait_idle();
    assert_eq!(
        failed(&|| page.clear(|| ())),
        "The notes could not be cleared. The database is busy."
    );
    page.set_tab(Tab::Dictations);
    page.wait_idle();
    assert_eq!(page.model().total, 11);

    // An error shows on the line, and Refresh loads again.
    engine.fail_next("The database is busy.");
    page.copy("fx00002");
    page.wait_idle();
    assert_eq!(
        page.model().view().error.as_deref(),
        Some("The database is busy.")
    );
    page.retry();
    page.wait_idle();
    assert!(page.model().error.is_none());
}

#[test]
fn copy_audio_reaches_the_engine_and_says_when_the_recording_is_gone() {
    let (page, engine, _) = page(12);
    page.toggle_select("fx00001");
    page.copy_audio("fx00001");
    page.wait_idle();
    let m = page.model();
    assert!(engine.calls().contains(&"copy-audio fx00001".to_string()));
    assert!(m.error.is_none() && m.busy.is_none());
    assert!(
        m.selected.contains(&"fx00001".to_string()),
        "the text was not used, so the row stays in the selection"
    );

    // fx00002 has none: the message Play gives, and the row is free again.
    page.play("fx00002");
    page.wait_idle();
    let played = page.model().error;
    assert!(played.is_some());
    page.retry();
    page.copy_audio("fx00002");
    page.wait_idle();
    let m = page.model();
    assert_eq!(m.error, played);
    assert!(m.busy.is_none());

    // Another app holds the clipboard; the next copy clears the line.
    engine.fail_next("Could not open the clipboard; another app may be holding it.");
    page.copy_audio("fx00001");
    page.wait_idle();
    assert_eq!(
        page.model().view().error.as_deref(),
        Some("Could not open the clipboard; another app may be holding it.")
    );
    page.copy_audio("fx00001");
    page.wait_idle();
    assert!(page.model().error.is_none());
}

#[test]
fn clear_all_empties_the_tab() {
    let (page, engine, _) = page(12);
    assert_eq!(page.model().clear_confirm().confirm, "Clear history");
    let (done, heard) = std::sync::mpsc::channel();
    page.clear(move || done.send(()).unwrap());
    heard.recv_timeout(Duration::from_secs(5)).unwrap();
    // Notes stay: today's "Clear all" on Dictations clears dictations.
    assert!(engine.calls().contains(&"clear-history".to_string()));
    let notes = engine.count();
    assert!(notes > 0 && notes < 12);
    page.set_tab(Tab::Notes);
    page.wait_idle();
    assert_eq!(page.model().clear_confirm().title, "Clear all notes?");
}

#[test]
fn playback_starts_stops_and_ends() {
    let (page, engine, player) = page(12);
    // fx00001 has a clip (every third entry does), fx00002 none.
    assert!(page.model().view().rows[0].has_audio);
    assert!(!page.model().view().rows[1].has_audio);
    page.play("fx00001");
    page.wait_idle();
    let view = page.model().view();
    assert!(view.rows[0].playing);
    assert_eq!(view.rows[0].play_label, "Stop playback");
    assert!(player.calls().contains(&"play 1.5".to_string()));
    page.play("fx00001");
    page.wait_idle();
    assert!(!page.model().view().rows[0].playing);
    assert_eq!(page.model().view().rows[0].play_label, "Play recording");
    assert!(player.calls().contains(&"stop".to_string()));
    // A clip that is gone says so.
    page.play("fx00002");
    page.wait_idle();
    assert!(page.model().error.is_some());
    assert!(engine.calls().contains(&"clip fx00002".to_string()));

    // A clip that ends puts the row back to Play.
    let engine = Arc::new(FixtureHistory::new(12, None));
    let player = Arc::new(FixturePlayer::new(None, false));
    let page = HistoryController::with(engine, player, utc(), Duration::ZERO);
    page.start();
    page.wait_idle();
    page.play("fx00001");
    page.wait_idle();
    assert!(page.model().playing.is_some());
    std::thread::sleep(Duration::from_millis(1_800));
    assert!(page.model().playing.is_none(), "the clip ended");
}

/// The clear takes the time of the confirm along: what is dictated between
/// the confirm and the clear's own start stays.
#[test]
fn a_clear_leaves_what_was_dictated_after_the_confirm() {
    for tab in [Tab::Dictations, Tab::Notes] {
        let (page, engine, _) = page(12);
        page.set_tab(tab);
        page.wait_idle();
        // The first change the confirm makes, before the clear starts.
        let (dictates, once) = (engine.clone(), std::sync::Once::new());
        page.on_change(move || {
            once.call_once(|| {
                std::thread::sleep(Duration::from_millis(20));
                let mut new = transcript(99);
                new.created_at = Utc::now();
                new.is_note = tab == Tab::Notes;
                dictates.add(new);
            });
        });
        page.clear(|| ());
        page.wait_idle();
        let left: Vec<_> = engine
            .transcripts()
            .into_iter()
            .filter(|t| t.is_note == (tab == Tab::Notes))
            .map(|t| t.id)
            .collect();
        assert_eq!(left, [transcript(99).id], "{tab:?}");
    }
}

#[test]
fn notes_offer_their_analysis() {
    let (page, engine, _) = page(12);
    page.set_tab(Tab::Notes);
    page.wait_idle();
    let view = page.model().view();
    assert!(view.rows.iter().all(|r| r.offer_analyze));
    let analysed = view.rows.iter().find(|r| !r.analysis.is_empty()).unwrap();
    assert_eq!(analysed.analyze_label, "Re-run notes analysis");
    let plain = view
        .rows
        .iter()
        .find(|r| r.analysis.is_empty())
        .unwrap()
        .id
        .clone();
    page.analyze(&plain);
    page.wait_idle();
    let m = page.model();
    assert_eq!(
        m.transcript(&plain).unwrap().analysis.as_deref(),
        Some("A fresh invented summary.")
    );
    assert!(engine.calls().contains(&format!("analyze {plain}")));
    // Not offered on Dictations, nor with analysis off.
    page.set_tab(Tab::Dictations);
    page.wait_idle();
    assert!(page.model().view().rows.iter().all(|r| !r.offer_analyze));
}

#[test]
fn see_more_opens_and_closes_a_row() {
    let (page, _, _) = page(12);
    // The fourth fixture is over 200 characters, the seventh has line breaks.
    let view = page.model().view();
    assert!(view.rows[3].can_expand && view.rows[6].can_expand);
    assert!(!view.rows[0].can_expand);
    page.toggle_expanded("fx00004");
    assert!(page.model().view().rows[3].expanded);
    page.toggle_expanded("fx00004");
    assert!(!page.model().view().rows[3].expanded);
}

// ---- fixing a word ----------------------------------------------------------

fn said(text: &str) -> Vec<&str> {
    words::words(text)
        .into_iter()
        .map(|word| &text[word])
        .collect()
}

#[test]
fn a_word_is_found_without_the_marks_around_it() {
    assert_eq!(
        said("\"Well,\" she said (twice): stop!"),
        ["Well", "she", "said", "twice", "stop"]
    );
    // What joins a word stays in it.
    assert_eq!(
        said("Don't use the well-known 3.5 mm jack; mail kim@example.com."),
        [
            "Don't",
            "use",
            "the",
            "well-known",
            "3.5",
            "mm",
            "jack",
            "mail",
            "kim@example.com"
        ]
    );
    assert_eq!(
        said("the clubs\u{2019} rock\u{2019}n\u{2019}roll night").len(),
        4
    );
    // A dash with room around it joins nothing.
    assert_eq!(said("one - two -three"), ["one", "two", "three"]);
    // Accents, whole or put together, and emoji between and on words.
    assert_eq!(
        said("Zo\u{eb} \u{1f33b} cafe\u{301} \u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}ok"),
        ["Zo\u{eb}", "cafe\u{301}", "ok"]
    );
    assert_eq!(said("one\ntwo\r\n\r\n  three"), ["one", "two", "three"]);
    assert!(said("").is_empty());
    assert!(said(" ... \u{1f33b} - \n").is_empty());
}

#[test]
fn a_word_on_the_screen_is_that_word_of_the_entry() {
    // The closed row runs white space together, the open one draws lines.
    let text = "  Trip   list\n\n\u{1f6a3} Ask Ren\u{e9},\r\nthen well-\nknown Sunday \n";
    let shown = clamp_text(text);
    assert_eq!(said(&shown), said(text));
    let lines = lines(text);
    let before = words::before_each(&lines);
    for (line, before) in lines.iter().zip(before) {
        for (i, word) in said(line).into_iter().enumerate() {
            assert_eq!(said(text)[before + i], word);
        }
    }
}

#[test]
fn chosen_words_are_a_place_in_the_text() {
    let text = "Caf\u{e9} \u{1f33b} \"open late\", they say.\nAsk Zo\u{eb}.";
    let place = |from, to| words::place(text, from, to).map(|p| (p.start, p.text));
    assert_eq!(place(0, 0), Some((0, "Caf\u{e9}".into())));
    assert_eq!(place(1, 2), Some((12, "open late".into())));
    // What stands between the words comes along; a line break never does.
    assert_eq!(place(2, 4), Some((17, "late\", they say".into())));
    assert_eq!(place(4, 6).unwrap().1, "say");
    assert_eq!(place(5, 6).unwrap().1, "Ask Zo\u{eb}");
    assert_eq!(place(7, 7), None);
    assert_eq!(words::reach(text, 4, 6), 4);
    assert_eq!(words::reach(text, 6, 0), 5);
    assert_eq!(words::reach(text, 3, 1), 1);
    assert_eq!(words::reach(text, 6, 40), 6);
    // Back from a place to its words.
    assert_eq!(words::words_in(text, 12, 9), Some((1, 2)));
    assert_eq!(words::words_in(text, 6, 4), None);
}

/// The `words` scene: entry 2 says "The brass lantern goes to fern wick on
/// Monday, not to the harbor.", and a rule wrote "lantern".
fn words_page() -> (HistoryController, Arc<FixtureHistory>) {
    let (page, engine, _) = page(0);
    engine.set_words_scene();
    page.load(0);
    page.wait_idle();
    (page, engine)
}

/// Words `from` to `to` of an entry chosen, as a click does.
fn choose(page: &HistoryController, id: &str, from: usize, to: usize) {
    let text = page.model().transcript(id).unwrap().text.clone();
    page.choose_words(id, &text, from, to);
    page.wait_idle();
}

fn text_of(page: &HistoryController, id: &str) -> String {
    page.model().transcript(id).unwrap().text.clone()
}

fn fix_view(page: &HistoryController) -> Option<FixView> {
    page.model().view().fix
}

const CHANGED: &str = "This entry has changed. Choose the word again.";

fn done(message: &str) -> Option<FixView> {
    Some(FixView::Done {
        message: message.into(),
        turn_on: false,
        error: None,
    })
}

#[test]
fn a_fix_changes_the_entry_and_then_asks() {
    let (page, engine) = words_page();
    choose(&page, "fx00002", 1, 1);
    assert_eq!(
        fix_view(&page),
        Some(FixView::Asking {
            text: "brass".into(),
            rules: vec![],
            error: None
        })
    );
    assert_eq!(page.model().view().rows[1].fixing, Some((1, 1)));
    // Nothing typed: the box says so and stays.
    page.fix("  ");
    page.wait_idle();
    assert!(matches!(
        fix_view(&page),
        Some(FixView::Asking { error: Some(error), .. }) if error == "Type what this should say."
    ));
    page.fix(" old bronze ");
    page.wait_idle();
    assert!(text_of(&page, "fx00002").starts_with("The old bronze lantern goes"));
    assert_eq!(
        fix_view(&page),
        Some(FixView::Question {
            text: "Fixed. Write old bronze every time? It would have changed 1 of your last 12 dictations."
                .into(),
            warnings: vec![],
            error: None
        })
    );
    // Both new words are marked.
    assert_eq!(page.model().view().rows[1].fixing, Some((1, 2)));
    page.fix_every_time();
    page.wait_idle();
    assert_eq!(fix_view(&page), done("brass is now written as old bronze."));
    assert!(engine.calls().contains(&"every-time fx00002".to_string()));
    page.close_fix();
    assert!(fix_view(&page).is_none());
    // The journal never has the words.
    assert!(!engine.calls().iter().any(|call| call.contains("bronze")));
}

#[test]
fn just_this_once_makes_no_rule_and_warnings_are_shown() {
    let (page, engine) = words_page();
    choose(&page, "fx00002", 5, 6);
    page.fix("Fernwick 2");
    page.wait_idle();
    assert!(matches!(
        fix_view(&page),
        Some(FixView::Question { warnings, .. }) if warnings == ["Contains a number."]
    ));
    page.close_fix();
    page.wait_idle();
    assert!(fix_view(&page).is_none());
    assert!(text_of(&page, "fx00002").contains("to Fernwick 2 on Monday"));
    assert!(!engine.calls().iter().any(|c| c.starts_with("every-time")));
}

#[test]
fn a_question_that_says_nothing_is_not_asked() {
    // What is a rule already, and what can't be one.
    let (page, engine) = words_page();
    choose(&page, "fx00002", 5, 6);
    page.fix("Fernwick");
    page.wait_idle();
    assert!(fix_view(&page).is_none());
    assert!(text_of(&page, "fx00002").contains("to Fernwick on"));
    // The same words again: nothing to fix.
    let calls = engine.calls().len();
    choose(&page, "fx00002", 1, 1);
    page.fix("brass");
    page.wait_idle();
    assert!(fix_view(&page).is_none());
    assert!(!engine.calls()[calls..].iter().any(|c| c.starts_with("fix")));
    // No dictations to look at: only the half that says something.
    let effect = EveryTime::default();
    assert_eq!(
        fix::question("Fernwick", &effect),
        "Fixed. Write Fernwick every time?"
    );
}

#[test]
fn words_with_accents_emoji_and_line_breaks_are_fixed_in_place() {
    let (page, _) = words_page();
    choose(&page, "fx00001", 5, 5);
    page.fix("Zoey");
    page.wait_idle();
    page.close_fix();
    assert!(text_of(&page, "fx00001").contains("to Zoey \u{1f33b} before"));
    choose(&page, "fx00001", 8, 8);
    assert!(matches!(fix_view(&page), Some(FixView::Asking { text, .. }) if text == "She'll"));
    page.close_fix();
    choose(&page, "fx00003", 8, 8);
    page.fix("Ren\u{e9}e");
    page.wait_idle();
    page.close_fix();
    assert_eq!(
        text_of(&page, "fx00003"),
        "Trip list\nRope, lamp and two maps.\nAsk Ren\u{e9}e \u{1f6a3} about the boat for Sunday."
    );
    // From one line into the next: the first line's words only.
    choose(&page, "fx00003", 0, 3);
    assert!(matches!(fix_view(&page), Some(FixView::Asking { text, .. }) if text == "Trip list"));
}

#[test]
fn a_rule_s_word_can_be_put_back_and_the_second_time_turns_it_off() {
    let (page, engine) = words_page();
    // Two rules write this word: the user picks.
    choose(&page, "fx00001", 2, 2);
    let line = |heard| {
        (
            format!("Written by your rule: {heard} -> Fernwick"),
            format!("Put back {heard}"),
        )
    };
    assert_eq!(
        fix_view(&page),
        Some(FixView::Asking {
            text: "Fernwick".into(),
            rules: vec![line("fern wick"), line("burn wick")],
            error: None
        })
    );
    page.put_back(1);
    page.wait_idle();
    assert!(text_of(&page, "fx00001").starts_with("Send the burn wick plans"));
    assert!(fix_view(&page).is_none(), "the first time needs no words");

    // This one was put back once before.
    choose(&page, "fx00002", 2, 2);
    page.put_back(0);
    page.wait_idle();
    assert!(text_of(&page, "fx00002").starts_with("The brass lan turn goes"));
    assert_eq!(
        fix_view(&page),
        Some(FixView::Done {
            message: "You put this back twice, so the rule is off.".into(),
            turn_on: true,
            error: None
        })
    );
    engine.fail_next("The database is busy.");
    page.turn_rule_on();
    page.wait_idle();
    assert!(matches!(
        fix_view(&page),
        Some(FixView::Done { turn_on: true, error: Some(error), .. }) if error == "The database is busy."
    ));
    page.turn_rule_on();
    page.wait_idle();
    assert_eq!(fix_view(&page), done("lan turn is now written as lantern."));
    assert!(engine.calls().contains(&"turn-on rule3".to_string()));
}

#[test]
fn a_rule_s_word_can_still_be_fixed() {
    let (page, _) = words_page();
    choose(&page, "fx00002", 2, 2);
    page.fix("lamp");
    page.wait_idle();
    assert!(text_of(&page, "fx00002").starts_with("The brass lamp goes"));
    assert!(matches!(fix_view(&page), Some(FixView::Question { .. })));
}

#[test]
fn an_entry_that_changed_or_went_is_said_and_left_alone() {
    // Changed while the box is open.
    let (page, engine) = words_page();
    choose(&page, "fx00002", 1, 1);
    engine.set_text("fx00002", "Something else by now.");
    page.fix("bronze");
    page.wait_idle();
    assert_eq!(fix_view(&page), done(CHANGED));
    page.close_fix();
    page.wait_idle();
    // Closing reads the list again, and the words are the new ones.
    assert_eq!(text_of(&page, "fx00002"), "Something else by now.");
    // Changed before the click, and the page has not heard.
    engine.set_text("fx00002", "And again.");
    choose(&page, "fx00002", 0, 0);
    page.fix("Nothing");
    page.wait_idle();
    assert_eq!(fix_view(&page), done(CHANGED));
    page.close_fix();
    page.wait_idle();

    // Deleted while the box is open, and before it opened.
    choose(&page, "fx00001", 2, 2);
    engine.delete(&ids(&["fx00001"])).unwrap();
    page.put_back(0);
    page.wait_idle();
    assert_eq!(fix_view(&page), done(CHANGED));
    engine.delete(&ids(&["fx00002"])).unwrap();
    page.close_fix();
    page.wait_idle();
    assert_eq!(page.model().total, 10);
    assert!(fix_view(&page).is_none());

    let (page, engine) = words_page();
    engine.delete(&ids(&["fx00003"])).unwrap();
    choose(&page, "fx00003", 0, 0);
    assert_eq!(fix_view(&page), done(CHANGED));

    // Words the page itself does not show any more are not chosen.
    let (page, _) = words_page();
    page.choose_words("fx00002", "An older text.", 0, 0);
    page.choose_words("nobody", "An older text.", 0, 0);
    page.wait_idle();
    assert!(page.model().fix.is_none());
}

#[test]
fn a_dictation_waits_until_the_box_closes() {
    let (page, engine) = words_page();
    choose(&page, "fx00002", 1, 1);
    engine.dictate();
    page.on_event(&dictated());
    page.wait_idle();
    let model = page.model();
    assert_eq!(model.transcripts[0].id, "fx00001", "the list stands still");
    assert!(!model.loading);
    assert!(matches!(fix_view(&page), Some(FixView::Asking { .. })));
    page.fix("bronze");
    page.wait_idle();
    assert!(text_of(&page, "fx00002").starts_with("The bronze lantern"));
    assert_eq!(page.model().transcripts[0].id, "fx00001");
    page.close_fix();
    page.wait_idle();
    let model = page.model();
    assert_eq!(model.transcripts[0].id, "fx-new", "and then it comes");
    assert_eq!((model.total, model.stale), (13, None));

    // The same when the answer itself closes the box.
    choose(&page, "fx00002", 5, 6);
    page.on_event(&dictated());
    page.fix("Fernwick");
    page.wait_idle();
    assert!(fix_view(&page).is_none());
    assert_eq!(page.model().stale, None);
}

#[test]
fn a_closed_box_is_over_and_a_second_answer_does_nothing() {
    let (page, engine) = words_page();
    // Closed while the fix is on its way: it was asked for, so it is made,
    // and nothing opens again.
    choose(&page, "fx00002", 1, 1);
    page.fix("bronze");
    page.close_fix();
    page.wait_idle();
    assert!(fix_view(&page).is_none());
    assert!(text_of(&page, "fx00002").contains("bronze"));
    // Enter twice fixes once.
    choose(&page, "fx00002", 2, 2);
    page.fix("lamp");
    page.fix("lamp");
    page.wait_idle();
    let fixes = engine.calls();
    let fixes = fixes.iter().filter(|c| c.starts_with("fix ")).count();
    assert_eq!(fixes, 2, "one for each word");
    // An open box keeps its words whatever else is clicked.
    choose(&page, "fx00001", 0, 0);
    assert_eq!(page.model().fix.unwrap().id, "fx00002");
    // Another tab starts over.
    page.set_tab(Tab::Notes);
    page.wait_idle();
    assert!(page.model().fix.is_none());
    // An answer with no box does nothing.
    page.fix("x");
    page.fix_every_time();
    page.put_back(0);
    page.turn_rule_on();
    page.close_fix();
    page.wait_idle();
    assert!(page.model().fix.is_none());
}

#[test]
fn a_note_is_fixed_like_a_dictation() {
    let (page, _) = words_page();
    page.set_tab(Tab::Notes);
    page.wait_idle();
    assert!(page.model().transcript("fx00002").unwrap().is_note);
    choose(&page, "fx00002", 1, 1);
    page.fix("bronze");
    page.wait_idle();
    let model = page.model();
    let note = model.transcript("fx00002").unwrap();
    assert!(note.is_note && note.text.contains("bronze"));
}

#[test]
fn a_clip_decodes_and_resamples() {
    let clip = Clip::decode(&tone_wav(0.5)).unwrap();
    assert_eq!((clip.rate, clip.channels), (16_000, 1));
    assert_eq!(clip.samples.len(), 8_000);
    assert!((clip.duration().as_secs_f32() - 0.5).abs() < 0.001);
    // At 48 kHz every third output frame is a clip frame.
    assert_eq!(clip.sample_at(3, 48_000, 0), Some(clip.samples[1]));
    assert_eq!(
        clip.sample_at(3, 48_000, 1),
        Some(clip.samples[1]),
        "mono on both channels"
    );
    assert_eq!(clip.sample_at(24_000, 48_000, 0), None, "past the end");
    assert!(Clip::decode(b"not a wav").is_err());
}
