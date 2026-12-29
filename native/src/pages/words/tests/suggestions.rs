//! The Suggestions card: its model, and the controller on the fixture engine.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use scribe_core::{assistants::Action, error::CommandError, events::CoreEvent};

use super::super::WordsController;
use super::super::engine::{Approved, Decision, Review, WordsEngine};
use super::super::fixtures::{self, FixtureWords, reviews};
use super::super::suggestions::{Choice, Suggestions};
use super::{PanicsOnce, hold, row};

fn reviewing(review: Review) -> Suggestions {
    let mut suggestions = Suggestions::default();
    suggestions.answer(Ok(review));
    suggestions
}

fn approved(added: u32) -> Approved {
    Approved {
        added,
        info: fixtures::scene("default").unwrap().info,
    }
}

fn ticked(suggestions: &Suggestions) -> Vec<String> {
    let rows = suggestions.view().waiting;
    rows.into_iter()
        .filter(|row| row.ticked)
        .map(|row| row.id)
        .collect()
}

#[test]
fn the_card_is_there_only_with_something_to_show() {
    assert!(!Suggestions::default().view().any, "before the first read");
    assert!(!reviewing(Review::default()).view().any);
    let view = reviewing(reviews::one()).view();
    assert!(view.any);
    assert_eq!(view.count, "1 waiting");
    let view = reviewing(reviews::decisions()).view();
    assert!(view.any, "also with only decided ones");
    assert_eq!(view.count, "");
    assert_eq!(view.decided_title, "Decided in the last 30 days: 7");
    assert!(!view.decided_open);
}

#[test]
fn a_waiting_row_says_who_why_and_what_it_would_change() {
    let view = reviewing(reviews::one()).view();
    let row = &view.waiting[0];
    assert_eq!(
        (row.heard.as_str(), row.written.as_str()),
        ("lark spur", "Larkspur")
    );
    assert_eq!(row.from, "From Claude Code");
    assert_eq!(
        row.says,
        "Claude Code says: \u{201c}The project's package and domain are named Larkspur.\u{201d}"
    );
    assert_eq!(
        row.count,
        "Would have changed 7 of your last 500 dictations."
    );
    assert_eq!(row.examples.len(), 3);
    assert!(!row.examples_open);

    // No reason, one dictation, none.
    let mut review = reviews::one();
    review.waiting[0].reason = None;
    review.waiting[0].changed = 1;
    review.waiting[0].of = 1;
    let row = reviewing(review.clone()).view().waiting.remove(0);
    assert_eq!(row.says, "");
    assert_eq!(row.count, "Would have changed 1 of your last 1 dictation.");
    review.waiting[0].of = 0;
    assert_eq!(reviewing(review).view().waiting[0].count, "");
}

/// A pair that changes a rule has no count, and one with the warning that
/// says the count says it once.
#[test]
fn the_count_is_left_out_where_it_says_nothing() {
    let view = reviewing(reviews::warnings()).view();
    assert_eq!(
        view.waiting[1].warnings,
        ["Changes your rule: super base is now written as Supabase."]
    );
    assert_eq!(view.waiting[1].count, "");
    assert_eq!(view.waiting[0].warnings.len(), 5);
    assert_eq!(view.waiting[0].count, "");
    // The other warnings leave it.
    let view = reviewing(reviews::many()).view();
    assert_eq!(view.waiting[1].warnings, ["Contains a number."]);
    assert_eq!(
        view.waiting[1].count,
        "Would have changed 0 of your last 500 dictations."
    );
}

#[test]
fn the_engines_suggestions_become_the_pages() {
    use chrono::{DateTime, Utc};
    use scribe_core::assistants::suggestions as core;
    let suggestion = |state, source| core::Suggestion {
        id: "s1".into(),
        heard: "lark spur".into(),
        written: "Larkspur".into(),
        reason: Some("The project's name.".into()),
        source,
        transcript_ids: Vec::new(),
        state,
        undos: 0,
        created_at: DateTime::<Utc>::UNIX_EPOCH,
        decided_at: None,
    };
    let helper = || core::SuggestionSource::Assistant {
        id: "a1".into(),
        name: "Helper".into(),
    };
    let waiting = |warnings| core::Waiting {
        suggestion: suggestion(core::SuggestionState::Waiting, helper()),
        preview: core::Preview {
            is_rule: false,
            warnings,
            replay: core::Replay {
                changed: 3,
                of: 40,
                examples: vec![core::Example {
                    transcript_id: "t1".into(),
                    created_at: DateTime::<Utc>::UNIX_EPOCH,
                    before: "at lark spur".into(),
                    after: "at Larkspur".into(),
                }],
            },
        },
    };
    let decided = |state, source| core::Decided {
        suggestion: suggestion(state, source),
        is_rule: true,
    };
    let review = Review::from(core::Review {
        waiting: vec![
            waiting(vec![core::Warning::Number]),
            waiting(vec![core::Warning::ChangesRule {
                heard: "lark spur".into(),
                old: "Lark".into(),
            }]),
        ],
        decided: vec![
            decided(core::SuggestionState::Approved, helper()),
            decided(core::SuggestionState::TurnedDown, helper()),
            decided(core::SuggestionState::Off, core::SuggestionSource::You),
        ],
    });
    let first = &review.waiting[0];
    assert_eq!(first.from, "Helper");
    assert_eq!(first.reason.as_deref(), Some("The project's name."));
    assert_eq!((first.changed, first.of), (3, 40));
    assert_eq!(
        first.examples,
        [("at lark spur".to_string(), "at Larkspur".to_string())]
    );
    assert!(first.count);
    assert!(!review.waiting[1].count, "a changed rule has no count");
    let of: Vec<_> = review
        .decided
        .iter()
        .map(|d| (d.decision, d.from.as_deref(), d.is_rule))
        .collect();
    assert_eq!(
        of,
        [
            (Decision::Approved, Some("Helper"), true),
            (Decision::TurnedDown, Some("Helper"), true),
            (Decision::Off, None, true),
        ]
    );
}

#[test]
fn nothing_is_ticked_at_first_and_a_decision_takes_the_ticked_ones_once() {
    let mut s = reviewing(reviews::many());
    assert!(ticked(&s).is_empty());
    assert!(!s.view().can_decide);
    assert_eq!(s.decide(Choice::Approve), None, "none ticked");
    s.tick("no such one", true);
    assert!(!s.view().can_decide);

    s.tick("s-fig", true);
    s.tick("s-larkspur", true);
    assert!(s.view().can_decide);
    let decide = s.decide(Choice::Approve).unwrap();
    assert_eq!(decide.ids, ["s-larkspur", "s-fig"], "in the card's order");
    let view = s.view();
    assert!(!view.can_decide && !view.can_tick && !view.can_turn_on);
    assert_eq!(s.decide(Choice::Approve), None, "a double press");
    assert_eq!(s.decide(Choice::TurnDown), None);
    s.tick("s-street", true);
    assert!(
        !ticked(&s).contains(&"s-street".into()),
        "no tick while it runs"
    );

    s.done(&decide, Ok(Some(&approved(2))));
    let view = s.view();
    assert_eq!(view.said, "2 replacements added.");
    assert_eq!(view.count, "5 waiting");
    assert!(ticked(&s).is_empty() && !view.can_decide && view.can_tick);
}

#[test]
fn a_decision_says_what_it_did() {
    let said = |ids: &[&str], choice, added: Option<u32>| {
        let mut s = reviewing(reviews::many());
        for id in ids {
            s.tick(id, true);
        }
        let decide = s.decide(choice).unwrap();
        let approved = added.map(approved);
        s.done(&decide, Ok(approved.as_ref()));
        s.view().said
    };
    assert_eq!(
        said(&["s-larkspur"], Choice::Approve, Some(1)),
        "lark spur is now written as Larkspur."
    );
    // One of the two was one already.
    assert_eq!(
        said(&["s-larkspur", "s-fig"], Choice::Approve, Some(1)),
        "1 replacement added."
    );
    assert_eq!(
        said(&["s-fig"], Choice::TurnDown, None),
        "Turned down. It won't be suggested again."
    );
    assert_eq!(
        said(&["s-fig", "s-street"], Choice::TurnDown, None),
        "Turned down. They won't be suggested again."
    );
}

#[test]
fn a_refused_decision_keeps_the_ticks_and_says_why() {
    let mut s = reviewing(reviews::many());
    s.tick("s-larkspur", true);
    let decide = s.decide(Choice::Approve).unwrap();
    s.done(&decide, Err(&CommandError::new("x", "The file is locked.")));
    let view = s.view();
    assert_eq!(view.error, "The file is locked.");
    assert_eq!(view.said, "");
    assert!(view.can_decide);
    assert_eq!(ticked(&s), ["s-larkspur"]);
    // The next try takes the error away.
    s.decide(Choice::Approve).unwrap();
    assert_eq!(s.view().error, "");
}

#[test]
fn ticks_and_open_examples_stay_with_their_suggestion() {
    let mut s = reviewing(reviews::many());
    s.tick("s-larkspur", true);
    s.tick("s-fig", true);
    s.show_examples("s-fig", true);
    // One comes in above, and a ticked one goes.
    let mut review = reviews::many();
    review.waiting.remove(0);
    review.waiting.insert(0, reviews::newcomer());
    s.answer(Ok(review));
    assert_eq!(ticked(&s), ["s-fig"]);
    let open: Vec<_> = s
        .view()
        .waiting
        .into_iter()
        .filter(|row| row.examples_open)
        .map(|row| row.id)
        .collect();
    assert_eq!(open, ["s-fig"]);
    // One that comes back is not ticked by itself.
    s.answer(Ok(reviews::many()));
    assert_eq!(ticked(&s), ["s-fig"]);
    // A read that fails keeps everything.
    s.answer(Err(CommandError::new("x", "Not now.")));
    assert_eq!(ticked(&s), ["s-fig"]);
    assert_eq!(s.unread().map(String::as_str), Some("Not now."));
    s.answer(Ok(reviews::many()));
    assert_eq!(s.unread(), None);
}

#[test]
fn a_long_list_shows_five_and_every_ticked_one() {
    let mut s = reviewing(reviews::many());
    assert_eq!(s.view().waiting.len(), 5);
    assert_eq!(s.view().more, "Show 2 more");
    s.show_all();
    assert_eq!(s.view().waiting.len(), 7);
    assert_eq!(s.view().more, "");
    // Newer ones push a ticked one past the fifth place.
    let mut s = reviewing(reviews::many());
    s.tick("s-linden", true);
    let mut review = reviews::many();
    review.waiting.insert(0, reviews::newcomer());
    s.answer(Ok(review));
    assert_eq!(s.view().waiting.len(), 6);
    assert_eq!(ticked(&s), ["s-linden"]);
}

#[test]
fn a_decided_one_says_whether_it_is_a_rule_and_can_come_back() {
    let mut s = reviewing(reviews::decisions());
    let rows = s.view().decided;
    let of = |id: &str| rows.iter().find(|row| row.id == id).unwrap();
    assert_eq!(
        of("s-willow").state,
        "You put this back twice, so the rule is off."
    );
    assert_eq!(of("s-hazel").state, "Approved.");
    assert_eq!(of("s-own").from, "Your own fix");
    assert_eq!(
        of("s-gone").state,
        "Approved, but no longer one of your replacements."
    );
    assert_eq!(
        of("s-form").state,
        "Turned down. It won't be suggested again."
    );
    assert_eq!(
        of("s-again").state,
        "Turned down, but it is one of your replacements."
    );
    let off: Vec<_> = rows
        .iter()
        .filter(|row| row.can_turn_on)
        .map(|row| row.id.as_str())
        .collect();
    assert_eq!(off, ["s-willow", "s-long"]);
    assert_eq!(s.turn_back_on("s-hazel"), None, "it is on");
    let decide = s.turn_back_on("s-willow").unwrap();
    assert_eq!(decide.ids, ["s-willow"]);
    assert_eq!(decide.choice, Choice::Approve);
    assert_eq!(s.turn_back_on("s-willow"), None, "a double press");
}

#[test]
fn coming_to_review_scrolls_and_opens_the_decided_ones_when_none_waits() {
    let mut s = Suggestions::default();
    s.show();
    assert_eq!(s.view().reveal, 1);
    s.answer(Ok(reviews::decisions()));
    assert!(s.view().decided_open);
    let mut s = Suggestions::default();
    s.show();
    s.answer(Ok(reviews::many()));
    assert!(!s.view().decided_open);
    s.answer(Ok(reviews::decisions()));
    assert!(!s.view().decided_open, "only the first answer");
    s.show();
    assert!(s.view().decided_open);
}

fn reviewed_page(review: Review) -> (Arc<FixtureWords>, WordsController) {
    let engine = Arc::new(FixtureWords::new(None));
    engine.set_review(review);
    let page = WordsController::new(engine.clone());
    page.start();
    page.wait_idle();
    (engine, page)
}

#[test]
fn approving_makes_the_rule_and_shows_it_in_the_list_below() {
    let (engine, page) = reviewed_page(reviews::many());
    let rules = engine.info().rows.len();
    page.tick_suggestion("s-larkspur", true);
    page.approve_ticked();
    page.approve_ticked();
    page.wait_idle();
    let approvals: Vec<_> = engine
        .calls()
        .into_iter()
        .filter(|call| call.starts_with("approve"))
        .collect();
    assert_eq!(approvals, ["approve s-larkspur"], "a double press is one");
    let view = page.model().view();
    assert_eq!(
        view.suggestions.said,
        "lark spur is now written as Larkspur."
    );
    assert_eq!(view.suggestions.count, "6 waiting");
    assert_eq!(view.suggestions.decided[0].state, "Approved.");
    assert_eq!(view.count, (rules + 1).to_string());
    assert!(view.rows.contains(&row("lark spur", "Larkspur")));

    // Removing the rule below: the sentence above is no longer true, and
    // the decided one says so.
    page.remove(row("lark spur", "Larkspur"));
    page.wait_idle();
    page.wait_idle();
    let view = page.model().view().suggestions;
    assert_eq!(view.said, "");
    assert_eq!(
        view.decided[0].state,
        "Approved, but no longer one of your replacements."
    );

    page.tick_suggestion("s-street", true);
    page.turn_down_ticked();
    page.wait_idle();
    assert!(engine.calls().contains(&"turn-down s-street".to_string()));
    assert_eq!(page.model().view().suggestions.count, "5 waiting");
}

#[test]
fn an_approval_that_stops_half_way_shows_what_is_a_rule() {
    let (engine, page) = reviewed_page(reviews::many());
    engine.approve_only(1, "Could not save replacements.txt.");
    page.tick_suggestion("s-larkspur", true);
    page.tick_suggestion("s-fig", true);
    page.approve_ticked();
    page.wait_idle();
    let view = page.model().view().suggestions;
    assert_eq!(view.error, "Could not save replacements.txt.");
    assert_eq!(view.count, "6 waiting", "the first is a rule");
    let still: Vec<_> = view.waiting.iter().filter(|w| w.ticked).collect();
    assert_eq!(still.len(), 1);
    assert_eq!(still[0].id, "s-fig");
    assert!(view.can_decide, "to try again");
    page.approve_ticked();
    page.wait_idle();
    let view = page.model().view().suggestions;
    assert_eq!(
        (view.error.as_str(), view.count.as_str()),
        ("", "5 waiting")
    );
}

#[test]
fn a_rule_that_is_off_is_turned_back_on() {
    let (engine, page) = reviewed_page(reviews::decisions());
    page.turn_back_on("s-willow");
    page.wait_idle();
    assert!(engine.calls().contains(&"approve s-willow".to_string()));
    let view = page.model().view();
    assert_eq!(view.suggestions.said, "will oh is now written as Willow.");
    assert!(view.rows.contains(&row("will oh", "Willow")));
    let willow = &view.suggestions.decided[0];
    assert_eq!(
        (willow.id.as_str(), willow.can_turn_on),
        ("s-willow", false)
    );
}

/// A suggestion sends two events and an approval one, and each read of the
/// list replays hundreds of dictations: one read answers them all.
#[test]
fn events_read_the_suggestions_and_the_rules_once() {
    let (engine, page) = reviewed_page(Review::default());
    assert_eq!(engine.reviews(), 1);
    assert!(!page.model().view().suggestions.any);
    let rules = |engine: &FixtureWords| {
        let calls = engine.calls();
        calls.iter().filter(|call| *call == "replacements").count()
    };
    let read = rules(&engine);
    let activity = |action| {
        CoreEvent::AssistantActivity(scribe_core::assistants::Activity {
            id: 1,
            assistant_id: "a1".into(),
            assistant_name: "Helper".into(),
            at: chrono::DateTime::UNIX_EPOCH,
            action,
            entries: 1,
            oldest_day: None,
            note_id: None,
        })
    };
    let release = hold(&page);
    let waiting = engine.suggest(reviews::newcomer());
    page.on_event(&CoreEvent::SuggestionsChanged { waiting });
    page.on_event(&CoreEvent::SuggestionsChanged { waiting });
    page.on_event(&activity(Action::Suggested));
    release.send(()).unwrap();
    page.wait_idle();
    assert_eq!(engine.reviews(), 2, "one read for all of them");
    assert!(rules(&engine) > read, "the rules are read again too");
    assert_eq!(page.model().view().suggestions.count, "1 waiting");
    // Reading an entry is no suggestion.
    page.on_event(&activity(Action::ReadDictations));
    page.wait_idle();
    assert_eq!(engine.reviews(), 2);
}

/// Without the card a change of the rules reads nothing more, so nobody
/// without an assistant pays for the replay.
#[test]
fn a_changed_rule_reads_the_suggestions_only_with_the_card_there() {
    let (engine, page) = reviewed_page(Review::default());
    page.remove(row("clawed", "Claude"));
    page.on_event(&CoreEvent::ReplacementsChanged(engine.info()));
    page.wait_idle();
    page.wait_idle();
    assert_eq!(engine.reviews(), 1);
    let (engine, page) = reviewed_page(reviews::one());
    page.on_event(&CoreEvent::ReplacementsChanged(engine.info()));
    page.wait_idle();
    assert_eq!(engine.reviews(), 2);
}

#[test]
fn suggestions_that_cannot_be_read_are_said_on_the_pages_line() {
    let (engine, page) = reviewed_page(Review::default());
    engine.fail_review(Some("The suggestions could not be read."));
    page.retry();
    page.wait_idle();
    assert_eq!(
        page.model().view().error.as_deref(),
        Some("The suggestions could not be read.")
    );
    engine.fail_review(None);
    page.retry();
    page.wait_idle();
    assert_eq!(page.model().view().error, None);
}

/// A decision whose engine call panics is a refused one: the buttons work
/// again.
#[test]
fn a_decision_that_panics_leaves_the_card_usable() {
    let engine = Arc::new(PanicsOnce {
        inner: FixtureWords::new(None),
        next: AtomicBool::new(false),
    });
    engine.inner.set_review(reviews::one());
    let page = WordsController::new(engine.clone());
    page.start();
    page.wait_idle();
    page.tick_suggestion("s-larkspur", true);
    engine.next.store(true, Ordering::SeqCst);
    page.approve_ticked();
    page.wait_idle();
    let view = page.model().view().suggestions;
    assert_eq!(view.error, "Something went wrong.");
    assert!(view.can_decide);
}

/// Approve, then another page at once: the rule is still made, and the list
/// is not read for nobody.
#[test]
fn a_decision_made_as_the_page_closes_still_counts() {
    let (engine, page) = reviewed_page(reviews::one());
    page.tick_suggestion("s-larkspur", true);
    let release = hold(&page);
    page.approve_ticked();
    let worker = page.inner.worker.clone();
    page.close();
    drop(page);
    release.send(()).unwrap();
    let (done, wait) = std::sync::mpsc::channel::<()>();
    worker.send(Box::new(move || {
        let _ = done.send(());
    }));
    wait.recv_timeout(std::time::Duration::from_secs(20))
        .unwrap();
    assert!(engine.info().rows.contains(&row("lark spur", "Larkspur")));
    assert_eq!(engine.reviews(), 1);
}

/// The fixture decides as the engine does.
#[test]
fn an_unknown_suggestion_is_refused() {
    let engine = FixtureWords::new(None);
    assert!(engine.approve(&["none".into()]).is_err());
}

#[test]
fn the_long_scene_is_as_long_as_the_engine_allows() {
    assert_eq!(reviews::LONG_HEARD.chars().count(), 100);
    assert_eq!(reviews::LONG_WRITTEN.chars().count(), 200);
    assert_eq!(reviews::LONG_REASON.chars().count(), 200);
    assert_eq!(reviews::LONG_NAME.chars().count(), 60);
}
