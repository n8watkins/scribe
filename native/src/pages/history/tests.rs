//! The History page's rules and actions, without a window: today's words,
//! the search each filter makes, and every button reaching the engine.

use std::sync::Arc;
use std::time::Duration;

use chrono::{FixedOffset, NaiveDate, TimeZone, Utc};
use scribe_core::transcript::TranscriptSort;

use super::fixtures::{FixtureHistory, FixturePlayer, fixed_now, transcript};
use super::model::*;
use super::player::{Clip, tone_wav};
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
fn the_delete_dialog_says_what_goes() {
    let mut t = transcript(0);
    t.audio_path = Some("x.wav".into());
    t.is_note = false;
    assert_eq!(
        delete_message(&t),
        "Its text and audio clip are removed from this device. This transcript can't be recovered."
    );
    t.audio_path = None;
    t.is_note = true;
    assert_eq!(
        delete_message(&t),
        "Its text is removed from this device. This note can't be recovered."
    );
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
        Some("No notes yet. Hold ~ and tap Q to dictate one.")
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

    let confirm = page.model().delete_confirm("fx00001").unwrap();
    assert_eq!(confirm.title, "Delete this transcript?");
    assert_eq!(confirm.confirm, "Delete transcript");
    let (done, heard) = std::sync::mpsc::channel();
    page.delete("fx00001", move || done.send(()).unwrap());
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
        failed(&|| page.delete("fx00002", || ())),
        "The entry could not be deleted. The database is busy."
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
