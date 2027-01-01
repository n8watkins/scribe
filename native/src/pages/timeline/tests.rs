//! What the Timeline page shows and does, on the fixture engine.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{NaiveDate, TimeDelta};

use super::engine::{
    About, Call, CallEnd, CallGap, Captures, Item, PhraseState, Reason, SavedAs, Side, Stay,
    Timeline, TimelineEngine,
};
use super::fixtures::{
    CALL_ID, FixtureTimeline, Scene, at, conversation, dictation, gap, now, now_named, phrase,
};
use super::model::{
    Choice, FOUND, Kind, LastMinutes, Main, Mark, MenuOf, Row, SHOWN, Tag, TimelineModel, day_text,
    hours_west, range, shorten,
};
use super::{ConversationId, Notices, PhraseId, TimelineController, export_text};
use crate::pages::history::fixtures::FixturePlayer;
use crate::pages::history::model::{Tab, Zone};
use crate::pages::history::outstanding::Outstanding;
use crate::toasts::model::Tone;

type Undo = Box<dyn FnOnce() + Send>;

/// The window's notices, written down.
#[derive(Default)]
struct Heard {
    said: Mutex<Vec<(Tone, String)>>,
    offers: Mutex<Vec<(String, Undo)>>,
}

impl Notices for Heard {
    fn say(&self, tone: Tone, text: String) {
        self.said.lock().unwrap().push((tone, text));
    }

    fn offer_undo(&self, text: String, undo: Undo) {
        self.offers.lock().unwrap().push((text, undo));
    }
}

impl Heard {
    fn said(&self) -> Vec<String> {
        let said = self.said.lock().unwrap();
        said.iter().map(|(_, text)| text.clone()).collect()
    }

    /// The last delete's notice, off the screen.
    fn offer(&self) -> (String, Undo) {
        self.offers.lock().unwrap().pop().expect("an offer to undo")
    }
}

struct Open {
    engine: Arc<FixtureTimeline>,
    player: Arc<FixturePlayer>,
    notices: Arc<Heard>,
    deletes: Outstanding,
    page: TimelineController,
}

fn zone() -> Zone {
    Zone::Fixed(hours_west(8))
}

/// The page on `scene`, with a player whose clips never end.
fn open(scene: Scene) -> Open {
    let engine = Arc::new(FixtureTimeline::showing(scene));
    let player = Arc::new(FixturePlayer::new(None, true));
    let notices = Arc::new(Heard::default());
    let deletes = Outstanding::default();
    let page = TimelineController::keeping(
        engine.clone(),
        player.clone(),
        notices.clone(),
        zone(),
        deletes.clone(),
    );
    page.start();
    page.wait_idle();
    Open {
        engine,
        player,
        notices,
        deletes,
        page,
    }
}

impl Open {
    fn rows(&self) -> Vec<Row> {
        self.page.model().rows()
    }

    fn row(&self, id: &str) -> Row {
        let row = self.rows().into_iter().find(|row| row.id == id);
        row.unwrap_or_else(|| panic!("the row {id}"))
    }

    fn choose(&self, menu: MenuOf, choice: Choice) {
        self.page.open_menu(menu);
        let items = self.page.model().menu_items();
        let at = items.iter().position(|item| item.choice == Some(choice));
        self.page.choose(at.expect("the choice"));
        self.page.wait_idle();
    }

    /// Waits for what a thread of its own does.
    fn wait_until(&self, what: &str, there: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !there() {
            assert!(Instant::now() < deadline, "waited for {what}");
            std::thread::yield_now();
        }
        self.page.wait_idle();
    }

    /// Waits until the engine heard `call`, which it may still be doing.
    fn wait_for(&self, call: &str) {
        self.wait_until(call, || self.engine.calls().iter().any(|c| c == call));
    }

    /// Waits until the first delete is undone and the page shows `phrase`
    /// again: it looks once more only after the engine is done.
    fn wait_for_undo(&self, phrase: i64) {
        self.wait_for("undo 1");
        self.wait_until("the page to show it again", || {
            let phrases = &self.page.model().timeline.phrases;
            phrases.iter().any(|p| p.id == PhraseId(phrase))
        });
    }
}

/// Each row as "time | text".
fn lines(rows: &[Row]) -> Vec<String> {
    let line = |row: &Row| format!("{} | {}", row.time, row.text);
    rows.iter().map(line).collect()
}

fn choices(model: &TimelineModel) -> Vec<&'static str> {
    model.menu_items().iter().map(|item| item.text).collect()
}

fn day(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
}

// ---- words ------------------------------------------------------------------

#[test]
fn times_read_as_people_write_them() {
    assert_eq!(range(at(28, 9, 14, 0), at(28, 9, 52, 0)), "9:14 - 9:52 AM");
    assert_eq!(
        range(at(28, 11, 50, 0), at(28, 12, 10, 0)),
        "11:50 AM - 12:10 PM"
    );
    // The same half of another day is not the same half.
    assert_eq!(
        range(at(27, 11, 50, 0), at(28, 0, 10, 0)),
        "11:50 AM - 12:10 AM"
    );
    assert_eq!(range(at(27, 1, 0, 0), at(28, 2, 0, 0)), "1:00 AM - 2:00 AM");
    assert_eq!(day_text(day(28), day(28)), "Mon, Dec 28");
    let next_year = NaiveDate::from_ymd_opt(2027, 1, 2).unwrap();
    assert_eq!(day_text(day(28), next_year), "Mon, Dec 28, 2026");
}

#[test]
fn long_text_is_cut_after_a_word() {
    assert_eq!(shorten("one  two\nthree", 40), "one two three");
    assert_eq!(shorten("one two, three", 10), "one two…");
    assert_eq!(shorten("abcdefghij", 4), "abcd…");
}

// ---- the header --------------------------------------------------------------

#[test]
fn the_header_says_why_and_never_marks_two_things_alike() {
    let mut open = open(Scene::Day);
    let header = |name: &str| {
        open.engine.set_now(now_named(name).unwrap());
        open.page.refresh();
        open.page.wait_idle();
        let header = open.page.model().header();
        (header.mark, header.text, header.main)
    };
    for (name, mark, text, main) in [
        (
            "listening",
            Mark::Listening,
            "Listening since 2:50 PM",
            Main::Pause,
        ),
        (
            "paused",
            Mark::Paused,
            "Paused: you paused it at 3:05 PM",
            Main::Resume,
        ),
        (
            "paused-until",
            Mark::Paused,
            "Paused: you paused it until 3:21 PM",
            Main::Resume,
        ),
        (
            "call-paused",
            Mark::Paused,
            "Paused: Discord is using the microphone",
            Main::Resume,
        ),
        (
            "locked",
            Mark::Away,
            "Away: PC locked since 3:05 PM",
            Main::Pause,
        ),
        (
            "nobody",
            Mark::Away,
            "Away: nobody answered at 3:05 PM",
            Main::Pause,
        ),
        (
            "call",
            Mark::Answer,
            "Needs your answer: Discord is using the microphone",
            Main::None,
        ),
        (
            "guest",
            Mark::Answer,
            "Needs your answer: paused for a guest",
            Main::None,
        ),
        // Put away: Resume brings the question back.
        (
            "guest-later",
            Mark::Answer,
            "Needs your answer: paused for a guest",
            Main::Resume,
        ),
        (
            "still-here",
            Mark::Answer,
            "Needs your answer: are you still here?",
            Main::Pause,
        ),
        // Whatever is asked: the microphone may be on.
        (
            "stuck",
            Mark::Problem,
            "Listening doesn't answer: restart Scribe to be sure it's off",
            Main::None,
        ),
        (
            "no-microphone",
            Mark::Problem,
            "Not listening: no microphone works",
            Main::Pause,
        ),
        ("off", Mark::None, "Listening is off", Main::TurnOn),
    ] {
        assert_eq!(header(name), (mark, text.to_string(), main), "{name}");
    }
    open = self::open(Scene::Off);
    let header = open.page.model().header();
    assert_eq!(header.text, "Listening is off");
    assert_eq!(header.main, Main::SetUp);
}

/// Listening is set up and could not start: the page says so and why, offers
/// to try again, and never says that there is nothing.
#[test]
fn listening_that_could_not_start_says_why_and_offers_to_try_again() {
    for (state, why, help) in [
        (
            "no-detector",
            "Listening couldn't start: its voice detector can't be read",
            "install Scribe again",
        ),
        (
            "no-list",
            "Listening couldn't start: Windows' microphone list is missing",
            "restart your PC",
        ),
    ] {
        let open = open(Scene::Quiet);
        open.engine.set_now(now_named(state).unwrap());
        open.page.refresh();
        open.page.ask_last_minutes_now();
        open.page.wait_idle();
        let model = open.page.model();
        let header = model.header();
        assert_eq!(
            (header.mark, header.text.as_str(), header.main),
            (Mark::Problem, why, Main::TryAgain)
        );
        assert!(model.empty_text().unwrap().contains("still on this PC"));
        assert!(model.empty_help().unwrap().contains(help));
        // Close is the only button, and the words don't say it is empty.
        assert!(model.no_delete() && !model.nothing_to_delete());
        assert!(model.last_text().starts_with("Listening couldn't start"));

        open.page.keep_last_minutes();
        open.page.resume();
        open.page.wait_idle();
        assert_eq!(open.page.model().header().main, Main::Pause);
        assert_eq!(open.page.model().empty_help(), None);
        assert_eq!(open.engine.calls().last().unwrap(), "resume");
    }
}

#[test]
fn while_listening_starts_nothing_is_said_to_be_missing() {
    let open = open(Scene::Quiet);
    open.engine.set_now(now_named("starting").unwrap());
    open.page.refresh();
    open.page.ask_last_minutes_now();
    open.page.wait_idle();
    let model = open.page.model();
    let header = model.header();
    assert_eq!(
        (header.mark, header.text.as_str(), header.main),
        (Mark::None, "Starting to listen", Main::None)
    );
    assert!(!model.no_delete());
    assert!(!model.last_text().starts_with("Nothing to delete"));
    assert!(model.empty_text().unwrap().contains("in a moment"));
}

#[test]
fn the_header_says_how_far_text_is_behind() {
    let open = open(Scene::Day);
    assert_eq!(open.page.model().behind_text(), "", "it keeps up");
    let mut now = now_named("behind").unwrap();
    for (minutes, text) in [
        (4, "Text is 4 min behind"),
        (65, "Text is 1 h 5 min behind"),
        (0, ""),
    ] {
        now.behind = minutes;
        open.engine.set_now(now.clone());
        open.page.refresh();
        open.page.wait_idle();
        assert_eq!(open.page.model().behind_text(), text);
        assert_eq!(open.page.model().header().mark, Mark::Listening);
    }
}

#[test]
fn nothing_is_said_of_listening_before_it_was_read() {
    let model = TimelineModel::new(zone(), super::fixtures::now());
    assert_eq!(model.header().text, "");
    assert_eq!(model.header().main, Main::None);
    assert_eq!(model.empty_text(), None);
}

#[test]
fn the_header_is_about_today_on_every_day() {
    let open = open(Scene::Day);
    open.page.earlier();
    open.page.wait_idle();
    let model = open.page.model();
    assert_eq!(model.day, day(27));
    assert_eq!(model.header().text, "Listening since 2:50 PM");
}

#[test]
fn a_question_is_answered_with_its_own_answers() {
    let open = open(Scene::Day);
    for (name, title, yes, no) in [
        (
            "call",
            "Call in Discord. Has everyone agreed to be recorded?",
            "answer keep-listening",
            "answer pause-for-this-call",
        ),
        (
            "guest",
            "Is everyone all right with recording?",
            "answer everyone-said-yes",
            "answer stay-paused",
        ),
        (
            "still-here",
            "Are you still here?",
            "answer still-here",
            "pause",
        ),
    ] {
        for (answer, call) in [(1, yes), (0, no)] {
            open.engine.set_now(now_named(name).unwrap());
            open.page.refresh();
            open.page.wait_idle();
            assert_eq!(open.page.model().question().unwrap().title, title);
            open.page.answer(answer);
            open.page.wait_idle();
            assert_eq!(open.engine.calls().last().unwrap(), call);
            assert_eq!(open.page.model().question(), None);
        }
    }
}

/// The microphone is open while it asks that, so the page can pause it.
#[test]
fn are_you_still_here_is_asked_while_it_listens() {
    let open = open(Scene::Day);
    let mut now = now_named("still-here").unwrap();
    for (by_voice, words) in [
        (
            true,
            "Say \"keep listening\", or touch the mouse or keyboard. \
             Scribe pauses at 3:07 PM if nobody answers.",
        ),
        (
            false,
            "Touch the mouse or keyboard. Scribe pauses at 3:07 PM if nobody answers.",
        ),
    ] {
        now.question.as_mut().unwrap().about = About::StillThere { by_voice };
        open.engine.set_now(now.clone());
        open.page.refresh();
        open.page.wait_idle();
        let model = open.page.model();
        assert_eq!(model.question().unwrap().words, words);
        let header = model.header();
        assert_eq!(header.mark, Mark::Answer);
        assert_eq!(header.text, "Needs your answer: are you still here?");
        assert_eq!(header.main, Main::Pause);
    }
}

/// "Not at the PC" lies over talk: it is no gap, and what was said stays.
#[test]
fn talk_nobody_confirmed_is_marked_and_no_gap() {
    let open = open(Scene::Day);
    let before = open.rows();
    open.engine.nobody_confirmed();
    open.page.refresh();
    open.page.wait_idle();
    let after = open.rows();
    assert_eq!(lines(&after), lines(&before));
    let marked: Vec<&str> = after
        .iter()
        .filter(|row| !row.badge.is_empty())
        .map(|row| row.id.as_str())
        .collect();
    assert_eq!(marked, ["c4"]);
    assert_eq!(open.row("c4").badge, "Not at the PC");
    assert_eq!(open.page.model().header().text, "Listening since 2:50 PM");
    // The phrases from 2:14 on, and not the ones before.
    open.page.toggle_open("c4");
    assert_eq!(open.row("p4002").badge, "");
    assert_eq!(open.row("p4003").badge, "Not at the PC");
    // It hides no other mark.
    open.engine
        .set_private(&[Item::Phrase(PhraseId(4003))], true)
        .unwrap();
    open.page.refresh();
    open.page.wait_idle();
    assert_eq!(open.row("p4003").badge, "Private, not at the PC");
}

#[test]
fn few_buttons_the_other_ways_to_pause_are_in_the_menu() {
    let open = open(Scene::Day);
    open.page.open_menu(MenuOf::Pause);
    let plain = [
        "Pause for 15 minutes",
        "Pause for 1 hour",
        "Pause for a guest",
    ];
    assert_eq!(choices(&open.page.model()), plain);
    // Only while Scribe asks can it be told not to.
    open.engine.set_asks_when_away(true);
    open.page.refresh();
    open.page.wait_idle();
    let model = open.page.model();
    assert_eq!(choices(&model)[..3], plain);
    assert_eq!(
        choices(&model)[3..],
        [
            "Don't ask if I'm still here",
            "For 1 hour",
            "For 2 hours",
            "Until I lock the PC"
        ]
    );
    open.choose(MenuOf::Pause, Choice::Stay(Stay::UntilLocked));
    open.choose(MenuOf::Pause, Choice::PauseFor(15));
    assert_eq!(open.engine.calls(), ["stay until-locked", "pause-for 15"]);
    assert_eq!(open.page.model().header().main, Main::Resume);
    open.page.resume();
    open.page.wait_idle();
    open.choose(MenuOf::Pause, Choice::Guest);
    assert_eq!(open.engine.calls()[2..], ["resume", "guest"]);
    assert_eq!(open.page.model().header().mark, Mark::Answer);
}

// ---- the list ----------------------------------------------------------------

#[test]
fn a_day_begins_with_the_morning() {
    let open = open(Scene::Day);
    let rows = open.rows();
    assert_eq!(
        lines(&rows),
        [
            "Midnight - 9:12 AM | Not listening: Scribe was closed",
            "9:14 - 9:52 AM | Plans for the garage shelves",
            "10:26 AM | Buy wood screws and a longer level before Saturday.",
            "10:40 - 11:05 AM | \"The soup needs something sour\"",
            "1:48 PM | This is how the tune goes, the second half is the good part.",
            "2:02 - 2:31 PM | \"So if the beds go along the fence, they get sun until about four.\"",
            "2:31 - 2:50 PM | Not listening: PC locked",
            "2:54 PM - now | \"Is the kettle on already?\"",
        ]
    );
    assert_eq!(rows[1].duration, "38 min");
    assert_eq!(rows[0].mark, Mark::Away);
    assert_eq!((rows[2].tag, rows[4].tag), (Tag::Note, Tag::Audio));
}

#[test]
fn a_conversation_opens_to_its_phrases_and_shows_more_on_request() {
    let open = open(Scene::Day);
    let closed = open.rows().len();
    open.page.toggle_open("c4");
    let rows = open.rows();
    assert_eq!(rows.len(), closed + SHOWN + 1);
    let at = rows.iter().position(|row| row.id == "c4").unwrap();
    assert!(rows[at].on && !rows[at].last);
    assert_eq!(rows[at + 1].time, "2:02:10");
    // The dictation of 2:11 PM is where it was said.
    assert_eq!(rows[at + 4].kind, Kind::Dictation);
    assert!(rows[at + 4].inside);
    let more = &rows[at + SHOWN + 1];
    assert_eq!(
        (more.id.as_str(), more.text.as_str()),
        ("m4", "15 more phrases")
    );
    assert!(more.last);
    // One box around them all: only its last row closes it.
    assert!(
        rows[at + 1..=at + SHOWN]
            .iter()
            .all(|row| row.inside && !row.last)
    );
    open.page.toggle_open("m4");
    let rows = open.rows();
    assert_eq!(rows.len(), closed + 65);
    assert!(rows[at + 65].last && rows.iter().all(|row| row.kind != Kind::More));
    open.page.toggle_open("c4");
    assert_eq!(open.rows().len(), closed);
}

#[test]
fn every_kind_of_phrase_says_what_it_is() {
    let open = open(Scene::Long);
    open.page.toggle_open("c2");
    assert_eq!(open.row("p2002").badge, "Private");
    assert_eq!(open.row("p2003").badge, "Edited");
    let waiting = open.row("p2004");
    assert_eq!(waiting.text, "Waiting for its text");
    assert!(waiting.faint && !waiting.can_edit);
    let failed = open.row("p2005");
    assert_eq!(failed.text, "No text could be made of this");
    assert!(failed.can_edit, "it can be written by hand");
    // What the speech engine made up is no talk.
    assert!(open.rows().iter().all(|row| row.id != "p2006"));
    assert!(!open.row("p2007").has_sound);
    assert_eq!(open.row("d5").text, "No text was saved");
    let gaps: Vec<(Mark, String)> = open
        .rows()
        .into_iter()
        .filter(|row| row.kind == Kind::Gap)
        .map(|row| (row.mark, row.text))
        .collect();
    let expected = [
        (Mark::Away, "Scribe was closed"),
        (Mark::Paused, "you paused it"),
        (Mark::Paused, "another app was using the microphone"),
        (Mark::Answer, "waiting for everyone to say yes"),
        (Mark::Problem, "no microphone"),
        (Mark::Away, "PC asleep"),
        (Mark::Away, "PC locked"),
    ];
    assert_eq!(
        gaps,
        expected.map(|(mark, why)| (mark, format!("Not listening: {why}")))
    );
}

#[test]
fn a_gap_that_goes_on_and_one_too_short_to_tell() {
    let open = open(Scene::Quiet);
    open.engine.set_timeline(Timeline {
        stretches: vec![
            gap(1, Reason::Paused, at(28, 10, 0, 0), Some(at(28, 10, 0, 29))),
            gap(2, Reason::Paused, at(28, 11, 0, 0), Some(at(28, 11, 0, 30))),
        ],
        ..Timeline::default()
    });
    open.engine.set_now(now_named("paused").unwrap());
    open.page.refresh();
    open.page.wait_idle();
    assert_eq!(
        lines(&open.rows()),
        [
            "11:00 - 11:00 AM | Not listening: you paused it",
            "3:05 PM - now | Not listening: you paused it",
        ]
    );
}

#[test]
fn an_empty_day_says_why() {
    let quiet = open(Scene::Quiet);
    let empty = |open: &Open| open.page.model().empty_text().unwrap_or_default();
    assert_eq!(empty(&quiet), "Nothing was heard yet today.");
    quiet.page.earlier();
    quiet.page.wait_idle();
    assert_eq!(empty(&quiet), "Nothing was heard on this day.");
    assert_eq!(
        empty(&open(Scene::Off)),
        "Nothing here yet. What is said in the room shows up here once you set up listening."
    );
}

#[test]
fn the_days_end_with_today() {
    let open = open(Scene::Day);
    assert!(open.page.model().is_today());
    open.page.later();
    assert_eq!(open.page.model().day, day(28));
    open.page.tick("p4000");
    open.page.earlier();
    open.page.wait_idle();
    let model = open.page.model();
    assert_eq!((model.day, model.ticked_text().as_str()), (day(27), ""));
    assert_eq!(
        lines(&model.rows())[0],
        "6:30 - 6:52 PM | What to cook on Friday"
    );
    // Its gap goes on after midnight.
    assert_eq!(model.rows()[1].time, "11:10 PM - midnight");
    open.page.go_to(day(31));
    assert_eq!(open.page.model().day, day(28), "no day to come");
    open.page.earlier();
    open.page.go_to_today();
    open.page.wait_idle();
    assert_eq!(open.rows().len(), 8);
}

#[test]
fn what_is_said_meanwhile_shows_up() {
    let open = open(Scene::Day);
    open.page.toggle_open("c5");
    let before = open.rows().len();
    open.engine.pass(20);
    open.engine.say("One more thing.");
    open.page.refresh();
    open.page.wait_idle();
    let rows = open.rows();
    assert_eq!(rows.len(), before + 1);
    assert_eq!(rows.last().unwrap().text, "One more thing.");
}

// ---- the search --------------------------------------------------------------

#[test]
fn a_search_goes_over_every_day_and_leads_to_the_line() {
    let open = open(Scene::Day);
    open.page.search(" garlic ");
    open.page.wait_idle();
    let model = open.page.model();
    assert_eq!(model.list_label(), "Found for garlic");
    assert_eq!(
        lines(&model.rows()),
        ["Dec 27, 6:30 PM | Only with more garlic."]
    );
    open.page.search("xylophone");
    open.page.wait_idle();
    assert_eq!(
        open.page.model().empty_text().unwrap(),
        "Nothing found for \"xylophone\"."
    );
    // To the last phrase of a long conversation, past those that show first.
    open.page.search("screws");
    open.page.wait_idle();
    let first = open.rows()[0].id.clone();
    assert_eq!(first, "p4059");
    open.page.open_found(&first);
    open.page.wait_idle();
    assert_eq!(open.page.model().query, "");
    assert_eq!(open.page.take_reveal(), Some(first.clone()));
    assert_eq!(open.page.take_reveal(), None, "once");
    assert!(open.row(&first).inside);
    // And to another day.
    open.page.search("garlic");
    open.page.wait_idle();
    let row = open.rows()[0].id.clone();
    open.page.open_found(&row);
    open.page.wait_idle();
    assert_eq!(open.page.model().day, day(27));
    assert!(open.row(&row).inside);
}

#[test]
fn a_search_says_when_it_lists_only_some() {
    let open = open(Scene::Long);
    open.page.search("e");
    open.page.wait_idle();
    let model = open.page.model();
    assert_eq!(model.rows().len(), FOUND);
    assert_eq!(
        model.cut_text(),
        "These are the latest 100. Add a word to find fewer."
    );
    open.page.search("");
    assert_eq!(open.page.model().cut_text(), "");
    assert_eq!(open.page.model().found, None);
}

// ---- deleting and taking it back ----------------------------------------------

#[test]
fn a_delete_happens_at_once_and_can_be_undone() {
    let open = open(Scene::Day);
    open.page.toggle_open("c4");
    open.page.tick("p4001");
    open.page.tick("p4000");
    assert_eq!(open.page.model().ticked_text(), "2 phrases");
    open.page.delete_ticked();
    open.page.wait_idle();
    assert_eq!(open.engine.calls(), ["delete p4000,p4001"]);
    assert_eq!(open.page.model().ticked_text(), "");
    assert!(open.rows().iter().all(|row| row.id != "p4000"));
    let (text, undo) = open.notices.offer();
    assert_eq!(text, "2 phrases deleted.");
    undo();
    open.wait_for_undo(4000);
    assert_eq!(open.row("p4000").text.len(), 65);
}

#[test]
fn a_notice_says_what_a_delete_does_not_reach() {
    let open = open(Scene::Day);
    open.engine.sent_to("Claude Code");
    open.choose(
        MenuOf::Conversation(ConversationId(4)),
        Choice::Delete(ConversationId(4)),
    );
    let (text, undo) = open.notices.offer();
    assert_eq!(
        text,
        "Conversation deleted. Part of this went to Claude Code at 2:02 PM."
    );
    open.engine.set_too_late(true);
    undo();
    open.wait_until("the notice", || !open.notices.said().is_empty());
    assert_eq!(open.notices.said(), ["It was too late to undo that."]);
}

#[test]
fn a_delete_goes_on_when_the_page_closes() {
    let open = open(Scene::Day);
    open.page.tick("p4000");
    open.engine.hold_calls(true);
    open.page.delete_ticked();
    let Open {
        engine,
        notices,
        deletes,
        page,
        ..
    } = open;
    page.close();
    drop(page);
    let soon = Instant::now() + Duration::from_millis(20);
    assert_eq!(deletes.wait_until(soon), ["a delete on the Timeline"]);
    engine.hold_calls(false);
    let running = deletes.wait_until(Instant::now() + Duration::from_secs(20));
    assert!(running.is_empty(), "a quit waited for it");
    assert_eq!(engine.calls(), ["delete p4000"]);
    assert_eq!(notices.offer().0, "1 phrase deleted.");
}

#[test]
fn a_refused_delete_says_so_and_keeps_the_phrases() {
    let open = open(Scene::Day);
    open.page.tick("p4000");
    open.engine.fail_next("The database is locked.");
    open.page.delete_ticked();
    open.page.wait_idle();
    let error = open.page.model().error.unwrap();
    assert!(
        error.starts_with("1 phrase could not be deleted."),
        "{error}"
    );
    assert!(open.notices.offers.lock().unwrap().is_empty());
    open.page.retry();
    assert_eq!(open.page.model().error, None);
}

// ---- the last 10 minutes -------------------------------------------------------

#[test]
fn the_last_minutes_are_asked_about_first() {
    let open = open(Scene::Day);
    open.page.ask_last_minutes_now();
    let last = open.page.model().last.unwrap();
    assert!(!last.open && !last.in_history && !last.busy);
    open.page.wait_idle();
    let last = open.page.model().last.unwrap();
    assert_eq!(
        last.text(zone()),
        "2:56 to 3:06 PM: 3 phrases and 1 dictation. Their text and audio go from the Timeline."
    );
    let said: Vec<_> = last.said.unwrap().into_iter().map(|s| s.text).collect();
    assert_eq!(
        said,
        [
            "I'll tell you the plan for the party.",
            "The cake is hidden at the neighbor's.",
            "Ask Sam to bring the candles.",
            "And nobody says a word.",
        ]
    );
    open.page.keep_last_minutes();
    open.page.wait_idle();
    assert_eq!(open.page.model().last, None);
    assert!(open.engine.calls().is_empty(), "Cancel deletes nothing");
}

/// The range is the one that was asked about, however late Delete is
/// pressed, and what was said since then stays.
#[test]
fn the_range_counts_back_from_the_question() {
    let open = open(Scene::Day);
    open.page.ask_last_minutes_now();
    open.page.wait_idle();
    // At once the engine cuts, so that a sentence being said goes too.
    open.engine.pass(12);
    open.page.delete_last_minutes();
    open.page.wait_idle();
    assert_eq!(open.engine.calls(), ["delete-last 612"]);
    let (text, undo) = open.notices.offer();
    assert_eq!(
        text,
        "Last 10 minutes deleted. History still has its copy of the dictation."
    );
    undo();
    open.wait_for_undo(5001);

    open.page.ask_last_minutes_now();
    open.page.wait_idle();
    open.engine.pass(180);
    open.engine.say("This came later.");
    // A second press of the key doesn't move the question.
    open.page.ask_last_minutes_now();
    open.page.delete_last_minutes();
    open.page.wait_idle();
    assert_eq!(open.engine.calls()[2], "delete p5001,p5002,p5003,d4");
    open.page.toggle_open("c5");
    assert_eq!(open.rows().last().unwrap().text, "This came later.");
}

#[test]
fn history_loses_its_copy_only_when_undo_is_over() {
    let open = open(Scene::Day);
    let delete = || {
        open.page.ask_last_minutes_now();
        open.page.wait_idle();
        open.page.also_in_history(true);
        open.page.delete_last_minutes();
        open.page.wait_idle();
        open.notices.offer()
    };
    let (text, undo) = delete();
    assert_eq!(text, "Last 10 minutes deleted.");
    undo();
    open.wait_for_undo(5001);
    let (_, undo) = delete();
    let soon = Instant::now() + Duration::from_millis(20);
    assert_eq!(open.deletes.wait_until(soon).len(), 1, "a quit waits");
    assert_eq!(open.engine.calls().len(), 3, "still kept");
    drop(undo);
    open.wait_for("delete-in-history entry-4");
    let left = open
        .deletes
        .wait_until(Instant::now() + Duration::from_secs(20));
    assert!(left.is_empty());
    // The first, undone one never came for it.
    let calls = open.engine.calls();
    let gone = calls
        .iter()
        .filter(|call| call.starts_with("delete-in-history"));
    assert_eq!(gone.count(), 1);
}

/// At once the engine deletes up to now, so a dictation from after the
/// question goes from the Timeline too. The question never counted it, and a
/// delete in History is for good: that copy stays.
#[test]
fn history_keeps_a_dictation_made_after_the_question() {
    let delete = |scene, made: i64| {
        let open = open(scene);
        open.page.ask_last_minutes_now();
        open.page.wait_idle();
        open.page.also_in_history(true);
        for id in 0..made {
            open.engine.dictate(20 + id, "Said after the question.");
        }
        open.page.delete_last_minutes();
        open.page.wait_idle();
        let (text, undo) = open.notices.offer();
        drop(undo);
        let left = open
            .deletes
            .wait_until(Instant::now() + Duration::from_secs(20));
        assert!(left.is_empty());
        (text, open.engine.calls())
    };
    let (text, calls) = delete(Scene::Day, 1);
    assert_eq!(calls, ["delete-last 608", "delete-in-history entry-4"]);
    assert_eq!(
        text,
        "Last 10 minutes deleted. History still has its copy of the newest dictation."
    );
    let (text, calls) = delete(Scene::Day, 2);
    assert_eq!(calls, ["delete-last 616", "delete-in-history entry-4"]);
    assert_eq!(
        text,
        "Last 10 minutes deleted. History still has its copies of the 2 newest dictations."
    );
    // The question counted none.
    let (text, calls) = delete(Scene::Quiet, 1);
    assert_eq!(calls, ["delete-last 608"]);
    assert_eq!(
        text,
        "Last 10 minutes deleted. History still has its copy of the dictation."
    );
}

#[test]
fn a_question_with_nothing_said_yet_and_one_that_is_refused() {
    let open = open(Scene::Quiet);
    open.page.ask_last_minutes_now();
    open.page.wait_idle();
    assert_eq!(
        open.page.model().last.unwrap().text(zone()),
        "2:56 to 3:06 PM: nothing is on the Timeline yet. What is being said right now goes too."
    );
    open.engine.fail_next("The database is locked.");
    open.page.delete_last_minutes();
    open.page.wait_idle();
    let last = open.page.model().last.expect("the question stays");
    assert!(!last.busy);
    assert!(
        last.error
            .unwrap()
            .starts_with("They could not be deleted.")
    );
}

// ---- the other actions ----------------------------------------------------------

#[test]
fn private_phrases_stay_out_of_what_leaves_and_are_counted() {
    let open = open(Scene::Long);
    let tick = || {
        for row in ["p2000", "p2002", "p2003", "p2004"] {
            open.page.tick(row);
        }
    };
    let left = "1 private phrase was left out. 1 phrase has no text yet.";
    tick();
    open.page.copy_ticked();
    open.page.wait_idle();
    assert_eq!(
        open.engine.calls(),
        ["copy I think two bags would do it. / We can go on Sunday then."]
    );
    open.page.note_ticked();
    open.page.wait_idle();
    assert_eq!(open.engine.calls()[1], "note p2000,p2003");
    assert_eq!(
        open.notices.said(),
        [format!("Copied. {left}"), format!("Note saved. {left}")]
    );
    assert_eq!(open.page.model().ticked_text(), "", "the note is made");
    // Nothing but a private one.
    open.page.tick("p2002");
    open.page.copy_ticked();
    open.page.wait_idle();
    assert_eq!(
        open.notices.said()[2],
        "Nothing to copy. 1 private phrase was left out."
    );
    assert_eq!(open.engine.calls().len(), 2);
}

#[test]
fn new_words_and_back_to_what_was_heard() {
    let open = open(Scene::Day);
    open.page.toggle_open("c4");
    open.page.edit("p4002");
    let edit = open.page.model().edit.unwrap();
    assert_eq!((edit.text.as_str(), edit.heard), (GARDEN_DOOR, None));
    open.page.type_text("Hang on,\nsomeone is at the door. ");
    open.engine.fail_next("The database is locked.");
    open.page.save_edit();
    open.page.wait_idle();
    let edit = open.page.model().edit.expect("what was typed stays");
    assert!(edit.error.is_some() && !edit.busy);
    open.page.save_edit();
    open.page.wait_idle();
    assert_eq!(open.page.model().edit, None);
    assert_eq!(open.row("p4002").text, "Hang on, someone is at the door.");
    assert_eq!(open.row("p4002").badge, "Edited");
    open.page.edit("p4002");
    let edit = open.page.model().edit.unwrap();
    assert_eq!(edit.heard.as_deref(), Some(GARDEN_DOOR));
    open.page.restore();
    open.page.wait_idle();
    assert_eq!(open.row("p4002").text, GARDEN_DOOR);
    assert_eq!(open.engine.calls().last().unwrap(), "restore p4002");
}

const GARDEN_DOOR: &str = "Hang on, the door.";

#[test]
fn a_conversation_s_menu() {
    let open = open(Scene::Day);
    let (soup, garden) = (ConversationId(3), ConversationId(4));
    // The day's first has none above it.
    open.page.open_menu(MenuOf::Conversation(ConversationId(2)));
    assert_eq!(
        choices(&open.page.model()),
        [
            "Make a note",
            "Rename",
            "Export",
            "Mark as private",
            "Delete"
        ]
    );
    open.choose(MenuOf::Conversation(soup), Choice::Rename(soup));
    open.page.type_text(" Soup ");
    open.page.save_edit();
    open.page.wait_idle();
    assert_eq!(open.row("c3").text, "Soup");
    open.choose(MenuOf::Conversation(soup), Choice::Export(soup));
    assert_eq!(
        open.engine.calls()[1],
        "export timeline-2026-12-28.md # Soup /  / December 28, 2026, 10:40 AM /  / \
         The soup needs something sour /  / Lemon, or a little vinegar. / "
    );
    assert_eq!(open.notices.said(), ["Exported."]);
    open.choose(MenuOf::Conversation(soup), Choice::Private(soup, true));
    assert_eq!(open.row("c3").badge, "Private");
    open.choose(MenuOf::Conversation(garden), Choice::Join(soup, garden));
    assert_eq!(open.engine.calls().last().unwrap(), "join c3 c4");
    assert!(open.rows().iter().all(|row| row.id != "c4"));
    // A menu of one that is gone doesn't open.
    open.page.open_menu(MenuOf::Conversation(garden));
    assert_eq!(open.page.model().menu, None);
}

#[test]
fn a_conversation_splits_at_the_first_ticked_phrase() {
    let open = open(Scene::Day);
    open.page.tick("p4000");
    open.page.open_menu(MenuOf::Ticked);
    assert_eq!(choices(&open.page.model()), ["Export", "Mark as private"]);
    open.page.tick("p4000");
    open.page.tick("p4003");
    let before = open.rows().len();
    open.choose(MenuOf::Ticked, Choice::Split(PhraseId(4003)));
    assert_eq!(open.engine.calls(), ["split p4003"]);
    assert_eq!(open.rows().len(), before + 1);
    assert_eq!(open.page.model().ticked_text(), "");
}

#[test]
fn a_whole_conversation_plays_and_stops() {
    let open = open(Scene::Day);
    open.page.play("c3");
    open.page.wait_idle();
    assert!(open.row("c3").playing);
    assert_eq!(open.engine.calls(), ["clip p3000"], "one after the other");
    open.page.play("c3");
    open.page.wait_idle();
    assert!(!open.row("c3").playing);
    open.page.play("d1");
    open.page.wait_idle();
    assert!(open.row("d1").playing);
    // Another day has another sound.
    open.page.earlier();
    open.page.wait_idle();
    assert_eq!(open.player.calls().last().unwrap(), "stop");
    assert_eq!(open.page.model().playing, None);
}

#[test]
fn a_dictation_leads_to_its_tab_in_history() {
    let open = open(Scene::Day);
    assert_eq!(open.page.history_tab("d1"), Some(Tab::Notes));
    assert_eq!(open.page.history_tab("d2"), Some(Tab::Dictations));
    assert_eq!(open.page.history_tab("d99"), None);
}

/// Talk across midnight is on both days, once on each.
#[test]
fn a_conversation_over_midnight_is_on_both_days() {
    let open = open(Scene::Quiet);
    let from = at(27, 23, 58, 0);
    open.engine.set_timeline(Timeline {
        conversations: vec![conversation(1, from, at(28, 0, 4, 0), Some("Late"))],
        phrases: vec![
            phrase(1, 1, from, 4, "It is late."),
            phrase(2, 1, at(28, 0, 3, 0), 4, "Now it is early."),
        ],
        dictations: vec![dictation(1, SavedAs::Text, at(28, 0, 2, 0), "Good night.")],
        ..Timeline::default()
    });
    open.page.refresh();
    open.page.wait_idle();
    let late = "11:58 PM - 12:04 AM | Late";
    assert_eq!(lines(&open.rows()), [late]);
    open.page.earlier();
    open.page.wait_idle();
    assert_eq!(lines(&open.rows()), [late]);
}

#[test]
fn an_export_without_a_title_is_named_by_its_time() {
    let note = super::NoteText {
        text: "One.\nTwo.".into(),
        started_at: Some(at(28, 14, 2, 0)),
        items: Vec::new(),
        private: 0,
        missing: 0,
    };
    assert_eq!(
        export_text(None, &note),
        "# December 28, 2026, 2:02 PM\n\nOne.\n\nTwo.\n"
    );
}

/// The question with nothing in its range. While the microphone is closed there
/// is nothing to delete, and nobody must read that they are being heard. While
/// it may hear a sentence, Delete has that to delete.
#[test]
fn with_nothing_in_the_range_the_question_says_so_only_when_it_is_sure() {
    const NOTHING: &str = "Nothing to delete. Scribe is not listening.";
    const YET: &str =
        "2:56 to 3:06 PM: nothing is on the Timeline yet. What is being said right now goes too.";
    let ask = |scene, state: Option<&str>| {
        let open = open(scene);
        if let Some(state) = state {
            open.engine.set_now(now_named(state).unwrap());
            open.page.refresh();
        }
        open.page.ask_last_minutes_now();
        open.page.wait_idle();
        let model = open.page.model();
        (model.nothing_to_delete(), model.last_text())
    };
    assert_eq!(ask(Scene::Off, None), (true, NOTHING.into()));
    for state in [
        "off",
        "paused",
        "paused-until",
        "locked",
        "nobody",
        "call-paused",
        "guest",
        "no-microphone",
    ] {
        let asked = ask(Scene::Quiet, Some(state));
        assert_eq!(asked, (true, NOTHING.into()), "{state}");
    }
    // A call that is asked about: what was said since it began is kept back.
    // Stuck: the microphone may be open.
    for state in ["listening", "still-here", "call", "stuck"] {
        assert_eq!(
            ask(Scene::Quiet, Some(state)),
            (false, YET.into()),
            "{state}"
        );
    }
    let (nothing, text) = ask(Scene::Day, Some("paused"));
    assert!(!nothing);
    assert!(text.starts_with("2:56 to 3:06 PM: 3 phrases and 1 dictation."));
    // Still being read, or it could not be read.
    assert!(!LastMinutes::new(now()).is_empty());
}

/// Something is said while the question says that there is nothing: it can be
/// deleted from it, however late that is.
#[test]
fn a_question_with_nothing_to_delete_offers_what_is_said_meanwhile() {
    let open = open(Scene::Quiet);
    let set_now = |state: &str| open.engine.set_now(now_named(state).unwrap());
    let look = || {
        open.page.refresh();
        open.page.wait_idle();
        open.page.model()
    };
    set_now("paused");
    look();
    open.page.ask_last_minutes_now();
    open.page.wait_idle();
    assert!(open.page.model().nothing_to_delete());

    open.engine.pass(120);
    set_now("listening");
    let model = look();
    assert!(!model.nothing_to_delete(), "a sentence may be under way");
    assert_eq!(
        model.last_text(),
        "2:58 to 3:08 PM: nothing is on the Timeline yet. What is being said right now goes too."
    );
    open.engine.say("It is said after all.");
    set_now("paused");
    let model = look();
    assert!(!model.nothing_to_delete());
    let one = "2:58 to 3:08 PM: 1 phrase. Its text and audio go from the Timeline.";
    assert_eq!(model.last_text(), one);
    // From here on it is the range that was asked about.
    open.engine.pass(120);
    assert_eq!(look().last_text(), one);
    open.page.delete_last_minutes();
    open.page.wait_idle();
    assert_eq!(open.engine.calls(), ["delete p100000"]);
    assert_eq!(open.page.model().last, None);
    assert_eq!(open.notices.offer().0, "Last 10 minutes deleted.");
}

/// Sound without words is not on the page, and it is something to delete.
#[test]
fn sound_without_words_can_be_deleted() {
    let open = open(Scene::Quiet);
    let mut hum = phrase(1, 0, at(28, 15, 1, 0), 4, "");
    hum.text = None;
    hum.state = PhraseState::NoText;
    open.engine.set_timeline(Timeline {
        phrases: vec![hum],
        ..Timeline::default()
    });
    open.engine.set_now(now_named("paused").unwrap());
    open.page.refresh();
    open.page.ask_last_minutes_now();
    open.page.wait_idle();
    let model = open.page.model();
    assert!(!model.nothing_to_delete());
    assert_eq!(
        model.last_text(),
        "2:56 to 3:06 PM: only sound without words. It goes from the Timeline."
    );
}

#[test]
fn a_question_reaches_over_midnight() {
    let open = open(Scene::Quiet);
    open.engine.set_timeline(Timeline {
        phrases: vec![
            phrase(1, 0, at(27, 23, 40, 0), 4, "Too early."),
            phrase(2, 0, at(27, 23, 55, 0), 4, "Before."),
            phrase(3, 0, at(28, 0, 1, 0), 4, "After."),
        ],
        ..Timeline::default()
    });
    let asked = (at(28, 0, 1, 0) + TimeDelta::minutes(1)).to_utc();
    open.page.ask_last_minutes(asked);
    open.page.wait_idle();
    let last = open.page.model().last.unwrap();
    assert_eq!(
        last.text(zone()),
        "11:52 PM to 12:02 AM: 2 phrases. Their text and audio go from the Timeline."
    );
}

// ---- recorded calls ----------------------------------------------------------

/// A row's side and text, for the lines of a call.
fn sides(rows: &[Row]) -> Vec<String> {
    let line = |row: &Row| {
        let side = row.side.map_or("", Side::label);
        format!("{side} | {} | {}", row.time, row.text)
    };
    rows.iter().filter(|row| row.inside).map(line).collect()
}

impl Open {
    /// What the engine has now is read.
    fn look(&self) {
        self.page.refresh();
        self.page.wait_idle();
    }

    fn call_row(&self) -> Row {
        self.row(&format!("c{CALL_ID}"))
    }

    /// The recorded call, and what it says under its last line.
    fn ends_with(&self, change: impl FnOnce(&mut Call)) -> String {
        self.engine.change_call(|on_day| change(&mut on_day.call));
        self.look();
        self.row(&format!("e{CALL_ID}")).text
    }
}

/// It opens by itself, with Me and Them, and goes on while somebody speaks.
#[test]
fn a_call_that_is_recorded_is_one_conversation_and_live() {
    let open = open(Scene::Call);
    let header = open.page.model().header();
    assert_eq!(header.mark, Mark::Recording);
    assert_eq!(header.text, "Recording Discord");
    assert_eq!(header.main, Main::StopRecording);
    assert_eq!(open.page.recorded_for(), "0:40");
    let recording = open.page.model().recording().cloned().unwrap();
    assert_eq!(
        recording.saves,
        "Saving your microphone and Discord's sound. The room is not listened to."
    );
    // No "on a call" beside it: the time is the call's.
    assert_eq!(
        lines(&open.rows())[..2],
        [
            "6:48 - 7:15 PM | \"The soup needs something sour\"",
            "7:32 PM - now | Call in Discord",
        ]
    );
    let call = open.call_row();
    assert!(call.on && call.live && call.call);
    assert_eq!(
        sides(&open.rows()),
        [
            "Them | 7:32:08 | Hey, how did the move go?",
            "Me | 7:32:11 | Good. Only one lamp broke, and the couch just fit through the door.",
            "Them | 7:32:19 | Do you want help with the shelves on Saturday?",
            "Me | 7:32:24 | Yes please. I'll make lunch.",
        ]
    );
    open.engine.say("Great, see you then.");
    open.look();
    let last = open.rows().pop().unwrap();
    assert_eq!((last.side, last.last), (Some(Side::Them), true));
    assert_eq!(last.text, "Great, see you then.");
}

#[test]
fn a_long_call_shows_its_newest_words_first() {
    let open = open(Scene::CallLater);
    assert_eq!(open.page.recorded_for(), "12:04");
    assert_eq!(open.call_row().duration, "12 min");
    let before = format!("b{CALL_ID}");
    assert_eq!(open.row(&before).text, "15 phrases before this");
    assert_eq!(sides(&open.rows()).len(), SHOWN + 1);
    // What is said comes at the end, and takes nothing away above.
    open.engine.say("One more thing.");
    open.look();
    assert_eq!(open.rows().last().unwrap().text, "One more thing.");
    assert_eq!(open.row(&before).text, "15 phrases before this");
    open.page.toggle_open(&before);
    assert!(open.rows().iter().all(|row| row.id != before));
    assert_eq!(sides(&open.rows()).len(), 66);
    // Closed by hand, it stays closed.
    open.page.toggle_open(&open.call_row().id);
    open.engine.say("And another.");
    open.look();
    assert!(!open.call_row().on);
}

/// Hours of talk don't pile up in the window.
#[test]
fn a_call_that_goes_on_lets_go_of_its_oldest_lines() {
    let open = open(Scene::CallLater);
    for n in 0..260 {
        open.engine.say(&format!("Line {n}"));
        if n % 20 == 0 {
            open.look();
        }
    }
    open.look();
    let shown = sides(&open.rows()).len();
    assert!(shown <= 4 * SHOWN + 1, "{shown} lines");
    assert_eq!(open.rows().last().unwrap().text, "Line 259");
}

#[test]
fn a_call_that_is_over_says_what_is_missing_and_why_it_ended() {
    let open = open(Scene::CallOver);
    let call = open.call_row();
    assert_eq!(call.time, "7:32 - 8:14 PM");
    assert_eq!((call.duration.as_str(), call.on), ("42 min", false));
    assert!(call.call && !call.live);
    // Nothing else is about those minutes.
    assert_eq!(
        lines(&open.rows()),
        [
            "6:48 - 7:15 PM | \"The soup needs something sour\"",
            "7:32 - 8:14 PM | Call in Discord",
        ]
    );
    open.page.toggle_open(&call.id);
    open.page.toggle_open(&format!("m{CALL_ID}"));
    open.page.toggle_open(&format!("m{CALL_ID}"));
    let sides = sides(&open.rows());
    let gap = sides.iter().position(|line| line.contains("missing"));
    assert_eq!(
        sides[gap.unwrap() - 1..gap.unwrap() + 3],
        [
            "Me | 7:50:58 | The drill is still in a box somewhere.",
            "Me | 7:51 - 7:53 PM | Your side is missing: no microphone",
            "Them | 7:51:40 | I can bring mine. Hello? I can't hear you.",
            "Me | 7:53:06 | Sorry, the cable came loose.",
        ]
    );
    let end = open.rows().pop().unwrap();
    assert_eq!((end.kind, end.last), (Kind::End, true));
    assert_eq!(end.text, "Recording ended at 8:14 PM: you stopped it.");
}

#[test]
fn every_end_of_a_call_has_its_reason() {
    let open = open(Scene::CallOver);
    open.page.toggle_open(&open.call_row().id);
    for (why, text) in [
        (CallEnd::Stopped, "you stopped it."),
        (CallEnd::AppClosed, "Discord was closed."),
        (CallEnd::AppLetGo, "Discord stopped using the microphone."),
        (CallEnd::Locked, "the PC was locked."),
        (CallEnd::DiskFull, "the drive was full."),
        (CallEnd::Quit, "Scribe was closed."),
        (CallEnd::Crashed, "Scribe stopped unexpectedly."),
        (CallEnd::Problem, "something went wrong."),
    ] {
        let says = open.ends_with(|call| call.ended_by = Some(why));
        assert_eq!(says, format!("Recording ended at 8:14 PM: {text}"));
    }
    let says = open.ends_with(|call| {
        call.ended_by = Some(CallEnd::Stopped);
        call.captures = Some(Captures::Everything);
    });
    assert_eq!(
        says,
        "Recording ended at 8:14 PM: you stopped it. It has everything this PC played."
    );
}

/// The two sides stop together when the whole recording does.
#[test]
fn what_both_sides_missed_is_said_once() {
    let open = open(Scene::CallOver);
    open.page.toggle_open(&open.call_row().id);
    let missed = |open: &Open| -> Vec<String> {
        let rows = open.rows().into_iter();
        let missed = rows.filter(|row| row.kind == Kind::Missing);
        missed
            .map(|row| format!("{} | {}", row.time, row.text))
            .collect()
    };
    let side = |side, reason, from, to| CallGap {
        side,
        gap: gap(70, reason, from, to),
    };
    let set = |gaps: Vec<CallGap>| {
        open.engine.change_call(|on_day| on_day.gaps = gaps);
        open.look();
        missed(&open)
    };
    let (from, to) = (at(28, 19, 33, 0), Some(at(28, 19, 34, 0)));
    assert_eq!(
        set(vec![
            side(Side::Me, Reason::Problem, from, to),
            side(Side::Them, Reason::Problem, at(28, 19, 33, 1), to),
        ]),
        ["7:33 - 7:34 PM | Both sides are missing: something went wrong"]
    );
    // For two reasons it is two.
    assert_eq!(
        set(vec![
            side(Side::Me, Reason::Unplugged, from, to),
            side(Side::Them, Reason::Unplugged, at(28, 19, 33, 30), to),
        ]),
        [
            "7:33 - 7:34 PM | Your side is missing: no microphone",
            "7:33 - 7:34 PM | Their side is missing: the call's sound could not be recorded",
        ]
    );
    // A device that was back at once is not worth a line.
    let soon = Some(at(28, 19, 33, 3));
    assert!(set(vec![side(Side::Me, Reason::Unplugged, from, soon)]).is_empty());
}

/// Before the yes and after the end it was "on a call" all the same.
#[test]
fn a_gap_is_cut_where_a_call_was_recorded() {
    let open = open(Scene::CallOver);
    open.engine.change_call(|on_day| {
        on_day.call.started_at = at(28, 19, 35, 0);
        on_day.call.ended_at = Some(at(28, 20, 10, 0));
    });
    open.look();
    assert_eq!(
        lines(&open.rows())[1..],
        [
            "7:31 - 7:35 PM | Not listening: another app was using the microphone",
            "7:35 - 8:10 PM | Call in Discord",
            "8:10 - 8:14 PM | Not listening: another app was using the microphone",
        ]
    );
}

#[test]
fn a_call_is_deleted_whole_and_comes_back() {
    let open = open(Scene::CallOver);
    open.choose(
        MenuOf::Conversation(ConversationId(CALL_ID)),
        Choice::Delete(ConversationId(CALL_ID)),
    );
    assert_eq!(open.engine.calls(), ["delete-call"]);
    let (text, undo) = open.notices.offer();
    assert_eq!(text, "Call deleted, both sides.");
    // The room was not listened to all the same.
    let rest = open.rows().pop().unwrap();
    assert_eq!(
        (rest.kind, rest.time.as_str()),
        (Kind::Gap, "7:31 - 8:14 PM")
    );
    undo();
    open.wait_for("undo 1");
    open.wait_until("the call", || !open.page.model().calls.is_empty());
    assert_eq!(open.call_row().text, "Call in Discord");
}

/// Deleting it ends its recording, which has to be said.
#[test]
fn a_call_deleted_while_it_is_recorded_stops_first() {
    let open = open(Scene::Call);
    open.choose(
        MenuOf::Conversation(ConversationId(CALL_ID)),
        Choice::Delete(ConversationId(CALL_ID)),
    );
    let (text, _) = open.notices.offer();
    assert_eq!(text, "Recording stopped. Call deleted, both sides.");
    assert_eq!(open.page.model().header().main, Main::Pause);
}

#[test]
fn stop_ends_the_recording_and_keeps_the_call() {
    let open = open(Scene::Call);
    open.page.stop_recording();
    open.page.wait_idle();
    assert_eq!(open.engine.calls(), ["stop-recording Discord"]);
    let model = open.page.model();
    assert_eq!((model.recording(), model.stopping), (None, None));
    assert_eq!(open.page.recorded_for(), "");
    assert_eq!(model.header().text, "Listening since 2:50 PM");
    let call = open.call_row();
    assert!(call.on && !call.live, "it stays open");
}

#[test]
fn a_stop_that_fails_says_that_the_microphone_may_be_open() {
    let open = open(Scene::Call);
    open.engine.fail_next("The microphone may still be open.");
    open.page.stop_recording();
    open.page.wait_idle();
    let model = open.page.model();
    let error = model.error.expect("it is said");
    assert!(error.contains("may still be open"), "{error}");
}

#[test]
fn a_call_can_be_named_and_noted_but_not_joined_or_split() {
    let open = open(Scene::CallOver);
    open.page
        .open_menu(MenuOf::Conversation(ConversationId(CALL_ID)));
    assert_eq!(
        choices(&open.page.model()),
        [
            "Make a note",
            "Rename",
            "Export",
            "Mark as private",
            "Delete"
        ]
    );
    // Nor does the one before it join a call.
    open.page.open_menu(MenuOf::Conversation(ConversationId(5)));
    assert!(!choices(&open.page.model()).contains(&"Join with the next one"));
    open.page.close_menu();
    open.page.toggle_open(&open.call_row().id);
    open.page.tick(&format!("p{}", CALL_ID * 1000 + 2));
    open.page.open_menu(MenuOf::Ticked);
    assert!(
        !choices(&open.page.model())
            .iter()
            .any(|text| text.contains("Split"))
    );
}

/// What leaves the Timeline says who said it.
#[test]
fn what_is_made_of_a_call_has_both_sides() {
    let open = open(Scene::Call);
    let text = open.engine.note_text(&[
        Item::Phrase(PhraseId(CALL_ID * 1000)),
        Item::Phrase(PhraseId(CALL_ID * 1000 + 1)),
    ]);
    let text = text.unwrap().text;
    assert!(text.contains("Them: Hey, how did the move go?"), "{text}");
    assert!(text.contains("Me: Good. Only one lamp broke"), "{text}");
}

/// The card's own question, with what each answer does.
#[test]
fn a_call_that_can_be_recorded_is_asked_about_here_too() {
    let open = open(Scene::Day);
    open.engine.set_now(now_named("call-records").unwrap());
    open.look();
    let question = open.page.model().question().unwrap();
    let texts: Vec<&str> = question.answers.iter().map(|one| one.text).collect();
    assert_eq!(
        texts,
        [
            "Yes, record this call",
            "Yes, keep listening",
            "Pause for this call"
        ]
    );
    open.page.answer(0);
    open.page.wait_idle();
    assert_eq!(open.engine.calls(), ["answer record-this-call"]);
    assert_eq!(open.page.model().header().main, Main::StopRecording);
    assert_eq!(open.page.recorded_for(), "0:00");
}

#[test]
fn an_answer_that_fails_keeps_the_question_and_says_so() {
    let open = open(Scene::Day);
    open.engine.set_now(now_named("call-records").unwrap());
    open.look();
    assert_eq!(open.page.model().answer_failed(), "");
    open.engine.fail_next("It did not open.");
    open.page.answer(0);
    open.page.wait_idle();
    let model = open.page.model();
    assert!(model.question().is_some());
    assert_eq!(
        model.answer_failed(),
        "That didn't work, so nothing is recorded. Try again."
    );
    assert_eq!(model.recording(), None);
    // Another question has not failed.
    open.engine.set_now(now_named("guest").unwrap());
    open.look();
    assert_eq!(open.page.model().answer_failed(), "");
}
