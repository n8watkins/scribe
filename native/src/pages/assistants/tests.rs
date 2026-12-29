//! What the Assistants page shows and asks, against the fixture engine.

use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{FixedOffset, TimeDelta};
use scribe_core::assistants::{Action, Level};
use scribe_core::events::CoreEvent;

use super::engine::{Undone, What};
use super::fixtures::{FixtureAssistants, Scene, now};
use super::model::{
    Ask, AssistantsModel, LINES, Purpose, disconnect_confirm, everything_confirm, shorten,
};
use super::setup::Kind;
use super::{AssistantsController, engine::AssistantsEngine as _};
use crate::pages::history::model::Zone;
use crate::pages::history::outstanding::Outstanding;

fn zone() -> Zone {
    Zone::Fixed(FixedOffset::west_opt(8 * 3600).expect("a zone"))
}

fn open(scene: Scene) -> (Arc<FixtureAssistants>, AssistantsController) {
    let fixture = Arc::new(FixtureAssistants::showing(scene));
    let page = AssistantsController::new(fixture.clone(), zone());
    page.start();
    page.wait_idle();
    (fixture, page)
}

fn model(scene: Scene) -> AssistantsModel {
    open(scene).1.model()
}

fn statuses(model: &AssistantsModel) -> Vec<String> {
    model.rows().into_iter().map(|row| row.status).collect()
}

/// The text of every line, with its day in front of a day's first.
fn lines(model: &AssistantsModel) -> Vec<String> {
    model
        .activity()
        .into_iter()
        .map(|line| match line.day.as_str() {
            "" => format!("{} {}", line.time, line.text),
            day => format!("{day}: {} {}", line.time, line.text),
        })
        .collect()
}

#[test]
fn each_row_says_how_its_assistant_is_doing() {
    assert_eq!(statuses(&model(Scene::Empty)), Vec::<String>::new());
    assert_eq!(
        statuses(&model(Scene::Many)),
        [
            "Connected - last used 2 minutes ago",
            "Waiting for its first start",
            "Connected - last used yesterday",
            "Connected - not used yet",
        ]
    );
}

#[test]
fn last_used_is_said_in_the_nearest_words() {
    let mut model = model(Scene::One);
    for (minutes, expected) in [
        (0, "just now"),
        (1, "1 minute ago"),
        (59, "59 minutes ago"),
        (60, "1 hour ago"),
        (13 * 60, "13 hours ago"),
        // 11:21 PM the day before.
        (15 * 60, "yesterday"),
        (3 * 24 * 60, "on Dec 25"),
        (370 * 24 * 60, "on Dec 23, 2025"),
        // The clock was set back since.
        (-5, "just now"),
    ] {
        let listed = model.listed.as_mut().unwrap();
        listed.assistants[0].last_used_at = Some(now() - TimeDelta::minutes(minutes));
        assert_eq!(
            statuses(&model),
            [format!("Connected - last used {expected}")]
        );
    }
}

#[test]
fn the_activity_says_what_was_done_by_day() {
    assert_eq!(
        lines(&model(Scene::Many)),
        [
            "Today: 2:20 PM Claude Code saved a note: \"Site launch\"",
            "2:19 PM Claude Code suggested 3 replacements",
            "2:14 PM Claude Code read 12 dictations from today",
            "12:21 PM Claude Code read 1 note from today",
            "Yesterday: 2:21 PM Claude Desktop read 148 dictations, back to Nov 30",
            "1:41 PM Claude Code saved a note",
            "Wednesday, Dec 23: 2:21 PM Claude Code saved a note: \"Questions for the paint shop\"",
        ]
    );
}

/// "Back to" a day only when what was read can span more than that day.
#[test]
fn a_read_says_which_days_it_reached() {
    let mut model = model(Scene::Many);
    let today = model.today();
    let day = |ago: i64| today - TimeDelta::days(ago);
    let mut said = |line: usize, entries: u32, oldest: chrono::NaiveDate| {
        let activity = &mut model.listed.as_mut().unwrap().activity[line].activity;
        activity.action = Action::ReadDictations;
        activity.entries = entries;
        activity.oldest_day = Some(oldest);
        let text = model.activity()[line].text.clone();
        text[text.find("read").unwrap()..].to_string()
    };
    // Read today.
    assert_eq!(said(2, 5, day(0)), "read 5 dictations from today");
    assert_eq!(said(2, 5, day(1)), "read 5 dictations, back to yesterday");
    assert_eq!(said(2, 5, day(28)), "read 5 dictations, back to Nov 30");
    assert_eq!(said(2, 1, day(0)), "read 1 dictation from today");
    assert_eq!(said(2, 1, day(1)), "read 1 dictation from yesterday");
    assert_eq!(said(2, 1, day(28)), "read 1 dictation from Nov 30");
    // Read yesterday.
    assert_eq!(said(4, 5, day(1)), "read 5 dictations from yesterday");
    assert_eq!(said(4, 5, day(2)), "read 5 dictations, back to Dec 26");
}

#[test]
fn a_read_that_found_nothing_names_no_day() {
    let mut model = model(Scene::Many);
    let line = &mut model.listed.as_mut().unwrap().activity[2].activity;
    assert_eq!(line.action, Action::ReadDictations);
    line.entries = 0;
    line.oldest_day = None;
    assert!(model.activity()[2].text.ends_with("read 0 dictations"));
}

/// Open and Undo stand only beside a note that is still there, Review only
/// beside suggestions.
#[test]
fn a_line_has_the_buttons_that_can_do_something() {
    let rows = model(Scene::Many).activity();
    let notes: Vec<_> = rows.iter().map(|row| row.note_id.as_str()).collect();
    assert_eq!(notes, ["note-12", "", "", "", "", "", "note-6"]);
    let reviews: Vec<_> = rows.iter().map(|row| row.review).collect();
    assert_eq!(reviews, [false, true, false, false, false, false, false]);
}

#[test]
fn a_long_name_leaves_room_for_what_was_done() {
    let row = &model(Scene::Long).activity()[1];
    assert_eq!(
        row.text,
        "Claude Code on the workshop lap… read 1,240 dictations, back to Jan 4"
    );
    assert_eq!(shorten("exactly ten", 11), "exactly ten");
    assert_eq!(shorten("one two three", 5), "one…");
    assert_eq!(shorten("äöüäöü", 4), "äöü…");
}

#[test]
fn the_questions_say_what_is_at_stake() {
    let today = model(Scene::One).today();
    let mut ask = Ask {
        id: "claude".into(),
        name: "Claude Code".into(),
        what: What::Dictations,
        oldest: chrono::NaiveDate::from_ymd_opt(2026, 11, 30),
    };
    let confirm = everything_confirm(&ask, today);
    assert_eq!(confirm.title, "Let Claude Code read everything?");
    assert_eq!(
        confirm.message,
        "It can read all dictations Scribe still has, back to Nov 30."
    );
    assert_eq!(confirm.confirm, "Allow");
    ask.oldest = Some(today);
    assert_eq!(
        everything_confirm(&ask, today).message,
        "It can read all dictations Scribe still has, for now only today's."
    );
    ask.what = What::Notes;
    ask.oldest = None;
    assert_eq!(
        everything_confirm(&ask, today).message,
        "It can read all notes Scribe still has."
    );
    let confirm = disconnect_confirm("Claude Code");
    assert_eq!(confirm.title, "Disconnect Claude Code?");
    assert_eq!(
        confirm.message,
        "It stops working at once. What it already read stays with it."
    );
}

#[test]
fn adding_one_copies_its_setup_and_waits_for_it() {
    let (fixture, page) = open(Scene::Empty);
    page.open_add();
    let dialog = page.model().dialog.unwrap();
    assert_eq!(
        (dialog.kind, dialog.name.as_str()),
        (Kind::ClaudeCode, "Claude Code")
    );
    // The name follows the kind until it is the user's own.
    page.choose_kind(Kind::Codex);
    assert_eq!(page.model().dialog.unwrap().name, "Codex");
    page.type_name("Release helper");
    page.choose_kind(Kind::ClaudeDesktop);
    assert_eq!(page.model().dialog.unwrap().name, "Release helper");
    page.make();
    page.wait_idle();
    assert_eq!(
        fixture.calls(),
        ["add Release helper", "copy-setup claude-desktop"]
    );
    let model = page.model();
    let dialog = model.dialog.as_ref().unwrap();
    assert!(dialog.copied && !dialog.busy && dialog.error.is_none());
    assert!(!model.dialog_connected());
    let row = &model.rows()[0];
    assert_eq!(row.name, "Release helper");
    // Today only, both.
    assert_eq!((row.dictations, row.notes), (1, 1));
    // Its first hello turns the page over without anyone asking.
    fixture.hello("Release helper");
    page.on_event(&CoreEvent::AssistantsChanged);
    page.wait_idle();
    let model = page.model();
    assert!(model.dialog_connected());
    assert_eq!(statuses(&model), ["Connected - not used yet"]);
}

#[test]
fn the_key_is_gone_once_the_dialog_closes() {
    let (fixture, page) = open(Scene::Empty);
    page.open_add();
    page.make();
    page.wait_idle();
    assert!(super::lock(&page.inner.made).is_some());
    page.copy_again();
    page.wait_idle();
    assert_eq!(fixture.calls().len(), 3);
    page.close_dialog();
    assert!(super::lock(&page.inner.made).is_none());
    // Nothing the page shows or logs holds one.
    assert!(!format!("{:?}", page.model()).contains("fixture-key"));
    assert!(!fixture.calls().join("\n").contains("fixture-key"));
    page.copy_again();
    page.wait_idle();
    assert_eq!(fixture.calls().len(), 3);
}

#[test]
fn a_clipboard_that_refuses_can_be_tried_again() {
    let (fixture, page) = open(Scene::Empty);
    fixture.fail_copies(true);
    page.open_add();
    page.make();
    page.wait_idle();
    let model = page.model();
    let dialog = model.dialog.unwrap();
    assert!(dialog.made.is_some() && !dialog.copied && dialog.error.is_some());
    fixture.fail_copies(false);
    page.copy_again();
    page.wait_idle();
    let dialog = page.model().dialog.unwrap();
    assert!(dialog.copied && dialog.error.is_none());
    // Added once.
    assert_eq!(page.model().rows().len(), 1);
}

#[test]
fn a_refused_name_stays_in_the_dialog() {
    let (fixture, page) = open(Scene::Empty);
    page.open_add();
    page.type_name("   ");
    page.make();
    page.wait_idle();
    assert!(fixture.calls().is_empty());
    page.type_name("Codex");
    fixture.fail_next("Give the assistant a name of up to 60 characters.");
    page.make();
    page.wait_idle();
    let dialog = page.model().dialog.unwrap();
    assert_eq!(
        dialog.error.as_deref(),
        Some("Give the assistant a name of up to 60 characters.")
    );
    assert!(dialog.made.is_none() && !dialog.busy);
    assert!(super::lock(&page.inner.made).is_none());
}

/// Scribe has no key to copy a second time, so the row's "Copy setup" makes
/// a new one.
#[test]
fn a_waiting_one_gets_a_new_key() {
    let (fixture, page) = open(Scene::Many);
    page.open_new_key("codex");
    let dialog = page.model().dialog.unwrap();
    assert!(matches!(dialog.purpose, Purpose::NewKey { .. }));
    assert_eq!(dialog.kind, Kind::Codex);
    page.choose_kind(Kind::Other);
    assert_eq!(page.model().dialog.unwrap().name, "Codex");
    page.make();
    page.wait_idle();
    assert_eq!(fixture.calls(), ["new-key codex", "copy-setup other"]);
    assert_eq!(page.model().rows().len(), 4);
}

#[test]
fn a_second_one_of_a_kind_gets_a_free_name() {
    let model = model(Scene::Many);
    assert_eq!(model.free_name(Kind::ClaudeCode), "Claude Code 2");
    assert_eq!(model.free_name(Kind::Other), "");
}

#[test]
fn everything_is_stored_only_once_it_is_allowed() {
    let (fixture, page) = open(Scene::One);
    page.choose_level("claude", What::Notes, Level::Everything);
    page.wait_idle();
    assert_eq!(fixture.calls(), ["oldest notes"]);
    let ask = page.take_ask().expect("the question");
    assert_eq!((ask.name.as_str(), ask.what), ("Claude Code", What::Notes));
    assert!(ask.oldest.is_some());
    assert!(page.take_ask().is_none());
    // Until then, and after a cancel, the page shows what is stored.
    assert_eq!(page.model().rows()[0].notes, 1);
    page.set_level(&ask.id, ask.what, Level::Everything);
    assert_eq!(page.model().rows()[0].notes, 2);
    page.wait_idle();
    assert_eq!(fixture.calls()[1], "set-level claude notes everything");
    assert_eq!(fixture.assistants()[0].dictations, Level::Today);
}

#[test]
fn a_lower_level_is_stored_at_once_and_a_refused_one_goes_back() {
    let (fixture, page) = open(Scene::One);
    page.choose_level("claude", What::Dictations, Level::Off);
    assert_eq!(page.model().rows()[0].dictations, 0);
    page.wait_idle();
    assert_eq!(fixture.calls(), ["set-level claude dictations off"]);
    fixture.fail_next("The database is busy.");
    page.choose_level("claude", What::Dictations, Level::Today);
    page.wait_idle();
    let model = page.model();
    assert_eq!(model.rows()[0].dictations, 0);
    assert_eq!(model.error.as_deref(), Some("The database is busy."));
}

#[test]
fn a_disconnected_one_leaves_the_list() {
    let (fixture, page) = open(Scene::Many);
    let (done, closed) = std::sync::mpsc::channel();
    page.disconnect("codex", move || done.send(()).unwrap());
    closed.recv_timeout(Duration::from_secs(20)).unwrap();
    let model = page.model();
    assert_eq!(model.notice.as_deref(), Some("Codex is disconnected."));
    assert_eq!(model.rows().len(), 3);
    assert_eq!(fixture.calls(), ["disconnect codex"]);
}

#[test]
fn an_undo_says_whether_a_copy_stays_behind() {
    for (backed_up, expected) in [
        (false, "Note removed."),
        (
            true,
            "Note removed. It was already backed up, so a copy stays in your GitHub history.",
        ),
    ] {
        let (fixture, page) = open(Scene::One);
        fixture.set_backed_up(backed_up);
        page.undo(12);
        page.wait_idle();
        assert_eq!(fixture.calls(), ["undo-note note-12"]);
        let row = &page.model().activity()[0];
        assert_eq!(row.result, expected);
        assert_eq!(row.note_id, "");
    }
}

#[test]
fn a_note_deleted_in_history_leaves_a_plain_line() {
    let (fixture, page) = open(Scene::One);
    // Deleted after the page was read.
    fixture.delete_notes();
    page.undo(12);
    page.wait_idle();
    let row = &page.model().activity()[0];
    assert_eq!(row.result, "This note was already deleted.");
    assert_eq!(
        (row.text.as_str(), row.note_id.as_str()),
        ("Claude Code saved a note", "")
    );
}

#[test]
fn a_failed_undo_keeps_the_note_and_says_why() {
    let (fixture, page) = open(Scene::One);
    fixture.fail_next("The database is busy.");
    page.undo(12);
    page.wait_idle();
    let model = page.model();
    assert_eq!(
        model.error.as_deref(),
        Some("The note could not be removed. The database is busy.")
    );
    assert_eq!(model.activity()[0].note_id, "note-12");
    assert_eq!(model.activity()[0].result, "");
}

/// A quit waits for an undo the page no longer shows, and the next opening
/// says that it failed.
#[test]
fn an_undo_outlives_the_page() {
    let fixture = Arc::new(FixtureAssistants::showing(Scene::One));
    let deletes = Outstanding::default();
    let page = AssistantsController::keeping(fixture.clone(), zone(), deletes.clone());
    page.start();
    page.wait_idle();
    fixture.hold_calls(true);
    fixture.fail_next("The database is busy.");
    page.undo(12);
    drop(page);
    assert_eq!(
        deletes.wait_until(Instant::now()),
        ["an undo on Assistants"]
    );
    fixture.hold_calls(false);
    let left = deletes.wait_until(Instant::now() + Duration::from_secs(20));
    assert!(left.is_empty());
    let page = AssistantsController::keeping(fixture, zone(), deletes);
    page.start();
    page.wait_idle();
    // Told as it opens, or by the undo's end just after.
    let start = Instant::now();
    while page.model().error.is_none() && start.elapsed() < Duration::from_secs(20) {
        std::thread::yield_now();
    }
    assert_eq!(
        page.model().error.as_deref(),
        Some("The note could not be removed. The database is busy.")
    );
}

#[test]
fn a_long_activity_shows_in_steps() {
    let (_, page) = open(Scene::Long);
    let model = page.model();
    assert_eq!(model.activity().len(), LINES as usize);
    assert!(model.listed.unwrap().more);
    page.show_more();
    page.show_more();
    page.wait_idle();
    let model = page.model();
    assert_eq!(model.activity().len(), 130);
    assert!(!model.listed.unwrap().more);
}

/// The microphone's level comes 25 times a second: only what concerns the
/// page makes it read.
#[test]
fn only_the_assistants_own_events_read_again() {
    let (fixture, page) = open(Scene::Many);
    fixture.set_scene(Scene::One);
    page.on_event(&CoreEvent::Navigate(scribe_core::events::NavigatePayload {
        route: "home".into(),
    }));
    page.wait_idle();
    assert_eq!(page.model().rows().len(), 4);
    let line = fixture.read(1).unwrap().activity[0].activity.clone();
    page.on_event(&CoreEvent::AssistantActivity(line));
    page.wait_idle();
    assert_eq!(page.model().rows().len(), 1);
}

#[test]
fn a_taken_name_is_said_only_with_an_assistant_to_reach() {
    let (fixture, page) = open(Scene::Empty);
    fixture.set_unreachable(true);
    page.refresh();
    page.wait_idle();
    assert!(!page.model().listed.unwrap().unreachable);
    fixture.set_scene(Scene::One);
    page.refresh();
    page.wait_idle();
    assert!(page.model().listed.unwrap().unreachable);
}

#[test]
fn undone_lines_are_told_apart() {
    let (_, page) = open(Scene::Many);
    page.undo(6);
    page.undo(12);
    page.wait_idle();
    let model = page.model();
    assert_eq!(model.undone, [(6, Undone::Removed), (12, Undone::Removed)]);
    let results: Vec<_> = model
        .activity()
        .into_iter()
        .filter(|row| !row.result.is_empty())
        .map(|row| row.id)
        .collect();
    assert_eq!(results, [12, 6]);
}
