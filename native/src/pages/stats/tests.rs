//! The Stats page's numbers from invented totals, and its controller on the
//! fixture engine.

use std::sync::Arc;
use std::time::Duration as Time;

use chrono::{DateTime, Duration, NaiveDate};
use scribe_core::app_state::{AppStateSnapshot, AppStatus};
use scribe_core::events::CoreEvent;
use scribe_core::hotkey_uses::{HotkeyUse, HotkeyUseCount};
use scribe_core::usage_stats::{DayTotal, Kind};

use super::StatsController;
use super::fixtures::{FixtureStats, Scene, read, today, year_of_days};
use super::model::{
    Day, Days, HOME_WEEKS, Numbers, Range, Read, View, YEAR_WEEKS, days, heat_map, squares,
    streak_text, view,
};

fn date(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

fn total(day: &str, kind: Kind, name: &str, amount: u64) -> DayTotal {
    DayTotal {
        day: date(day),
        kind,
        name: name.into(),
        amount,
    }
}

/// A read with these totals alone, on Tuesday, December 29.
fn of(totals: Vec<DayTotal>) -> Read {
    let mut read = read(Scene::New);
    read.since = Some(date("2026-01-01"));
    read.stats.totals = totals;
    read
}

fn numbers(read: &Read, range: Range) -> Numbers {
    match view(read, range) {
        View::Numbers { numbers, .. } => *numbers,
        other => panic!("{other:?}"),
    }
}

/// Days counted back from today, with their words.
fn dictated(words: &[(i64, u64)]) -> Days {
    let day = |words| Day {
        words,
        dictations: 1,
        spoken_ms: 0,
    };
    words
        .iter()
        .map(|(back, words)| (today() - Duration::days(*back), day(*words)))
        .collect()
}

fn tile(numbers: &Numbers, label: &str) -> String {
    let tile = numbers.tiles.iter().find(|t| t.label == label).unwrap();
    format!("{} {}", tile.value, tile.unit).trim().to_string()
}

fn record(numbers: &Numbers, label: &str) -> String {
    let row = numbers.records.iter().find(|r| r.label == label).unwrap();
    row.value.clone()
}

#[test]
fn the_map_ends_today_a_week_to_a_column() {
    let map = heat_map(&dictated(&[(0, 40)]), today(), YEAR_WEEKS, NaiveDate::MIN);
    // Sunday to Tuesday of this week.
    assert_eq!(map.cells.len(), 52 * 7 + 3);
    let last = map.cells.last().unwrap();
    assert_eq!(last.level, 4, "a day alone is the brightest there is");
    assert_eq!(last.text, "Tue, Dec 29: 40 words, 1 dictation");
    assert!(map.cells[0].text.starts_with("Sun, Dec 28, 2025: no dic"));
    assert_eq!(map.cells[0].level, 0);

    // A name over the first week that starts in the month; the end of last
    // December has no room for its own.
    let months: Vec<(usize, &str)> = map
        .months
        .iter()
        .map(|month| (month.week, month.name.as_str()))
        .collect();
    assert_eq!(months.len(), 12);
    assert_eq!(months[0], (1, "Jan"));
    assert_eq!(months[11], (49, "Dec"));
    assert!(months.windows(2).all(|two| two[1].0 - two[0].0 >= 3));

    let half = heat_map(&dictated(&[]), today(), HOME_WEEKS, NaiveDate::MIN);
    assert_eq!(half.cells.len(), 27 * 7 + 3);
    assert!(half.cells.iter().all(|cell| cell.level == 0));

    // On a Sunday the week has just begun, and on a Saturday it is whole.
    let ends = |day: &str| {
        heat_map(&Days::new(), date(day), 4, NaiveDate::MIN)
            .cells
            .len()
    };
    assert_eq!(ends("2026-12-27"), 3 * 7 + 1);
    assert_eq!(ends("2026-12-26"), 4 * 7);
}

#[test]
fn one_marathon_does_not_darken_the_other_days() {
    let mut words: Vec<(i64, u64)> = (1..20).map(|back| (back, 400)).collect();
    words.push((0, 60_000));
    words.push((20, 0));
    words.push((21, 150));
    let map = heat_map(&dictated(&words), today(), 8, NaiveDate::MIN);
    let level = |back: usize| map.cells[map.cells.len() - 1 - back].level;
    assert_eq!([level(0), level(1), level(21)], [4, 4, 2]);
    assert_eq!(level(20), 1, "a dictation without words is still one");
    assert_eq!(level(22), 0);
}

#[test]
fn a_streak_waits_for_today() {
    let streak = |back: &[i64]| {
        let words: Vec<(i64, u64)> = back.iter().map(|back| (*back, 9)).collect();
        streak_text(&dictated(&words), today())
    };
    assert_eq!(streak(&[0, 1, 2, 4]), "3-day streak");
    assert_eq!(streak(&[1, 2, 4]), "2-day streak");
    assert_eq!(streak(&[0]), "", "one day is no streak");
    assert_eq!(streak(&[2, 3]), "");
    assert_eq!(streak(&[]), "");
}

#[test]
fn a_day_without_a_dictation_is_not_one() {
    let sums = days(&[
        total("2026-12-29", Kind::Sent, "transform", 3),
        total("2026-12-28", Kind::Words, "", 12),
        total("2026-12-28", Kind::Dictations, "", 2),
    ]);
    assert_eq!(sums.len(), 1);
    assert_eq!(sums[&date("2026-12-28")].words, 12);
}

#[test]
fn the_page_is_what_there_is_to_show() {
    assert_eq!(view(&read(Scene::New), Range::Year), View::New);
    assert_eq!(view(&read(Scene::OffEmpty), Range::Year), View::Off);
    for (scene, off) in [(Scene::Year, false), (Scene::Off, true)] {
        match view(&read(scene), Range::Year) {
            View::Numbers { off: is, .. } => assert_eq!(is, off),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn each_range_has_its_own_days() {
    let day = |day: &str, words| {
        [
            total(day, Kind::Words, "", words),
            total(day, Kind::Dictations, "", 1),
        ]
    };
    let read = of([
        day("2024-06-01", 10_000),
        day("2025-12-29", 5_000),
        day("2025-12-30", 1_000),
        day("2026-11-29", 500),
        day("2026-11-30", 100),
        day("2026-12-22", 50),
        day("2026-12-23", 10),
        day("2026-12-29", 1),
    ]
    .concat());
    let words = |range| tile(&numbers(&read, range), "Words");
    assert_eq!(words(Range::Week), "11");
    assert_eq!(words(Range::Month), "161");
    assert_eq!(words(Range::Year), "1,661");
    assert_eq!(words(Range::All), "16,661");

    // The map is always the year; the days a number is not of are faded.
    let faded = |range| {
        let map = numbers(&read, range).map;
        map.cells.iter().filter(|cell| cell.faded).count()
    };
    assert_eq!(faded(Range::Week), 52 * 7 + 3 - 7);
    assert_eq!(faded(Range::Month), 52 * 7 + 3 - 30);
    assert_eq!([faded(Range::Year), faded(Range::All)], [0, 0]);
    assert!(numbers(&read, Range::All).map_hint.contains("last year"));
    assert!(!numbers(&read, Range::Year).map_hint.contains("last year"));
}

#[test]
fn the_tiles_say_what_was_saved() {
    let of_words = |words: u64, minutes: u64| {
        let read = of(vec![
            total("2026-12-29", Kind::Words, "", words),
            total("2026-12-29", Kind::Dictations, "", 1),
            total("2026-12-29", Kind::SpokenMs, "", minutes * 60_000),
        ]);
        let numbers = numbers(&read, Range::Year);
        [
            tile(&numbers, "Time saved"),
            tile(&numbers, "Speaking speed"),
        ]
    };
    // The approved picture's: 212,480 words at 148 a minute.
    assert_eq!(of_words(212_480, 1_436), ["65 hours, estimate", "148 wpm"]);
    assert_eq!(of_words(400, 3), ["7 minutes, estimate", "133 wpm"]);
    assert_eq!(of_words(80, 1), ["1 minute, estimate", "80 wpm"]);
    assert_eq!(of_words(3_200, 20), ["1 hour, estimate", "160 wpm"]);
    assert_eq!(of_words(12_000, 90), ["3.5 hours, estimate", "133 wpm"]);
    // Someone who speaks slower than they would type saved nothing.
    assert_eq!(of_words(20, 1), ["0 minutes, estimate", "20 wpm"]);
    assert_eq!(of_words(20, 0)[1], "-", "no length, no speed");
}

#[test]
fn the_apps_past_the_sixth_are_one() {
    let year = numbers(&read(Scene::Year), Range::Year);
    let names: Vec<&str> = year.apps.iter().map(|app| app.label.as_str()).collect();
    assert_eq!(names.len(), 7);
    assert_eq!(
        [names[0], names[1], names[6]],
        ["Terminal", "Chrome", "Other apps"]
    );
    assert!(year.apps[6].rest && !year.apps[5].rest);
    assert!((year.apps[0].length - 1.0).abs() < f32::EPSILON);
    assert_eq!(year.from, "", "all of it has apps");

    let app = |name: &str, amount| total("2026-12-29", Kind::App, name, amount);
    let mut read = of(vec![
        total("2026-12-29", Kind::Dictations, "", 1),
        app("pwsh.exe", 150),
        app("powershell.exe", 49),
        app("editor.exe", 1),
    ]);
    for exe in ["pwsh.exe", "powershell.exe"] {
        read.stats.app_names.insert(exe.into(), "PowerShell".into());
    }
    let shown = numbers(&read, Range::Week);
    let shown: Vec<(&str, &str)> = shown
        .apps
        .iter()
        .map(|app| (app.label.as_str(), app.percent.as_str()))
        .collect();
    // One name is one bar, and a program without a name has its file's.
    assert_eq!(shown, [("PowerShell", "99%"), ("editor.exe", "1%")]);

    // Seven fit: none is put behind "Other apps" alone.
    let seven = (0..7).map(|n| app(&format!("{n}.exe"), 1000));
    let mut totals: Vec<DayTotal> = seven.collect();
    totals.push(total("2026-12-29", Kind::Dictations, "", 1));
    totals.push(app("rare.exe", 0));
    let shown = numbers(&of(totals), Range::Week);
    assert_eq!(shown.apps.len(), 7);
    assert!(shown.apps.iter().all(|app| !app.rest));
}

#[test]
fn days_from_history_have_no_apps() {
    let read = read(Scene::Before);
    assert_eq!(numbers(&read, Range::Year).from, "from Dec 24");
    assert_eq!(numbers(&read, Range::Month).from, "from Dec 24");
    let mut later = read.clone();
    later.since = Some(date("2026-12-20"));
    assert_eq!(
        numbers(&later, Range::Week).from,
        "",
        "known on all of them"
    );
    // One that has counted since its first dictation leaves out nothing.
    later.since = Some(date("2025-01-01"));
    assert_eq!(numbers(&later, Range::All).from, "");
}

#[test]
fn what_went_out_and_when() {
    let mut read = of(vec![
        total("2026-12-29", Kind::Dictations, "", 400),
        total("2026-12-29", Kind::Sent, "text", 397),
        total("2026-12-29", Kind::Sent, "audio", 2),
        total("2026-12-29", Kind::Sent, "transform", 1),
        total("2026-12-28", Kind::Hour, "0", 3),
        total("2026-12-29", Kind::Hour, "0", 3),
        total("2026-12-29", Kind::Hour, "15", 12),
        total("2026-12-29", Kind::Hour, "a later kind", 99),
    ]);
    let shown = numbers(&read, Range::Year);
    let sent: Vec<&str> = shown.sent.iter().map(|b| b.percent.as_str()).collect();
    assert_eq!(sent, ["99%", "1%", "0%", "<1%"]);
    assert_eq!((shown.busiest, shown.hours.len()), (Some(15), 24));
    assert_eq!(shown.busiest_text, "Busiest at 3 PM");
    assert!((shown.hours[0] - 0.5).abs() < f32::EPSILON);

    // Each key that pastes something again, and no other.
    let used = |date: &str, action: HotkeyUse, uses: u32| HotkeyUseCount {
        date: date.parse().unwrap(),
        action,
        uses,
    };
    read.stats.hotkeys.days = vec![
        used("2026-11-02", HotkeyUse::PasteLastAudio, 100),
        used("2026-12-28", HotkeyUse::PasteLastTranscript, 5),
        used("2026-12-28", HotkeyUse::DiscardDictation, 7),
        used("2026-12-29", HotkeyUse::PasteLastAudio, 3),
        used("2026-12-29", HotkeyUse::PasteLastNote, 2),
        used("2026-12-29", HotkeyUse::HoldToTalk, 40),
    ];
    let counts = |range: Range| {
        let rows = numbers(&read, range).counts.into_iter();
        rows.map(|row| (row.label, row.value)).collect::<Vec<_>>()
    };
    let row = |label: &str, value: &str| (label.to_string(), value.to_string());
    assert_eq!(
        counts(Range::Week),
        [row("Pasted again", "10"), row("Canceled", "7")]
    );
    assert_eq!(counts(Range::Year)[0], row("Pasted again", "110"));

    // Only midnight's: the first hour is one too.
    read.stats.totals.retain(|t| t.name != "15");
    assert_eq!(numbers(&read, Range::Week).busiest_text, "Busiest at 12 AM");
    let year = numbers(&super::fixtures::read(Scene::Year), Range::Year);
    assert_ne!(year.counts[0].value, "0");
    assert_ne!(year.counts[1].value, "0");
}

#[test]
fn a_replacement_without_its_rule_is_not_shown() {
    let mut read = read(Scene::Year);
    let shown = numbers(&read, Range::Year).fixes;
    assert_eq!(shown.len(), 5);
    assert_eq!(
        (shown[0].from.as_str(), shown[0].to.as_str()),
        ("nate builds", "n8builds")
    );
    assert!(shown[0].times.ends_with(" times"));
    read.rules.remove("nate builds");
    assert_eq!(numbers(&read, Range::Year).fixes[0].from, "cloud code");
    read.rules.clear();
    let none = numbers(&read, Range::Year);
    assert!(none.fixes.is_empty() && none.fixes_empty.contains("Words page"));
}

#[test]
fn the_records_name_their_day() {
    let day = |day: &str, words, dictations, ms| {
        [
            total(day, Kind::Words, "", words),
            total(day, Kind::Dictations, "", dictations),
            total(day, Kind::SpokenMs, "", ms),
            total(day, Kind::LongestMs, "", ms),
            total(day, Kind::Model, "small.en-q5_1", dictations),
        ]
    };
    let mut read = of([
        day("2025-12-31", 4_812, 3, 2_000_000),
        day("2026-10-03", 880, 2, 300_000),
        day("2026-12-09", 700, 74, 664_000),
        // Fast, but three words say nothing of a speed.
        day("2026-12-20", 3, 1, 500),
    ]
    .concat());
    read.models
        .insert("small.en-q5_1".into(), "Small English Q5_1".into());
    let shown = numbers(&read, Range::Year);
    assert_eq!(
        record(&shown, "Most words in a day"),
        "4,812, on Dec 31, 2025"
    );
    assert_eq!(record(&shown, "Longest dictation"), "33 min 20 s");
    assert_eq!(record(&shown, "Fastest day"), "176 wpm, on Oct 3");
    assert_eq!(record(&shown, "Most dictations in a day"), "74, on Dec 9");
    assert_eq!(record(&shown, "Most used model"), "Small English Q5_1");
    let month = numbers(&read, Range::Month);
    assert_eq!(record(&month, "Longest dictation"), "11 min 4 s");
    let week = numbers(&read, Range::Week);
    assert!(week.records.iter().all(|row| row.value == "-"));
    assert_eq!(week.busiest_text, "Nothing dictated in this time");
}

// ---- the controller --------------------------------------------------------

fn page(scene: Scene) -> (Arc<FixtureStats>, StatsController) {
    let engine = Arc::new(FixtureStats::showing(scene));
    let page = StatsController::settling(engine.clone(), Time::ZERO);
    page.refresh();
    page.wait_idle();
    (engine, page)
}

fn state(status: AppStatus) -> CoreEvent {
    CoreEvent::AppState(AppStateSnapshot {
        status,
        error: None,
        updated_at: DateTime::UNIX_EPOCH,
    })
}

#[test]
fn it_reads_again_when_a_dictation_is_over() {
    let (engine, page) = page(Scene::Year);
    assert_eq!(engine.calls(), ["read"]);
    for status in [
        AppStatus::Recording,
        AppStatus::Stopping,
        AppStatus::Transcribing,
        AppStatus::Pasting,
    ] {
        page.on_event(&state(status));
    }
    page.wait_idle();
    assert_eq!(engine.calls().len(), 1, "nothing is counted yet");
    page.on_event(&state(AppStatus::Idle));
    page.wait_idle();
    assert_eq!(engine.calls().len(), 2);
}

#[test]
fn many_events_are_one_read() {
    let engine = Arc::new(FixtureStats::showing(Scene::Year));
    let page = StatsController::settling(engine.clone(), Time::from_millis(100));
    let (send, changed) = std::sync::mpsc::channel();
    page.on_change(move || {
        let _ = send.send(());
    });
    for _ in 0..20 {
        page.on_event(&state(AppStatus::Ready));
        page.refresh();
    }
    changed.recv_timeout(Time::from_secs(20)).unwrap();
    page.wait_idle();
    assert_eq!(engine.calls(), ["read"]);
}

#[test]
fn a_range_is_chosen_without_a_read() {
    let (engine, page) = page(Scene::Year);
    let words = |page: &StatsController| match page.model().view() {
        Some(View::Numbers { numbers, .. }) => tile(&numbers, "Words"),
        other => panic!("{other:?}"),
    };
    let year = words(&page);
    page.choose(Range::Week);
    assert_ne!(words(&page), year);
    assert_eq!(engine.calls().len(), 1);
}

#[test]
fn turned_on_it_reads_again() {
    let (engine, page) = page(Scene::OffEmpty);
    assert_eq!(page.model().view(), Some(View::Off));
    engine.fail_next("The database is locked.");
    page.turn_on();
    page.wait_idle();
    page.wait_idle();
    let model = page.model();
    assert!(!model.turning_on);
    assert!(model.error.unwrap().contains("locked"));
    assert!(!model.read.unwrap().stats.on);

    page.turn_on();
    page.wait_idle();
    page.wait_idle();
    assert_eq!(page.model().view(), Some(View::New));
    assert_eq!(page.model().error, None);
}

#[test]
fn a_failed_read_is_said_and_can_be_tried_again() {
    let engine = Arc::new(FixtureStats::showing(Scene::Year));
    let page = StatsController::settling(engine.clone(), Time::ZERO);
    engine.fail_next("The database is locked.");
    page.refresh();
    page.wait_idle();
    assert_eq!(page.model().view(), None);
    assert!(page.model().error.unwrap().contains("locked"));
    page.retry();
    page.wait_idle();
    assert_eq!(page.model().error, None);
    assert!(page.model().view().is_some());

    // A later read that works takes the line away without Refresh.
    engine.fail_next("The database is locked.");
    page.refresh();
    page.wait_idle();
    assert!(page.model().error.is_some());
    page.refresh();
    page.wait_idle();
    assert_eq!(page.model().error, None);
}

/// "Turn on" clicked just before the page closed still reaches the engine.
#[test]
fn a_closed_page_drops_nothing_it_was_asked() {
    let (engine, page) = page(Scene::OffEmpty);
    page.turn_on();
    drop(page);
    for _ in 0..200 {
        if engine.calls().contains(&"turn-on".to_string()) {
            return;
        }
        std::thread::sleep(Time::from_millis(20));
    }
    panic!("{:?}", engine.calls());
}

/// Home's map in the fixtures is the Stats page's year, and holds no more
/// than the engine reads for it.
#[test]
fn homes_fixture_days_are_the_pages_year() {
    let days = year_of_days();
    let mut year = read(Scene::Year).stats.totals;
    year.retain(|t| matches!(t.kind, Kind::Words | Kind::Dictations | Kind::SpokenMs));
    assert_eq!(days, year);
    assert_eq!(days.capacity(), days.len());
}

/// Every day is in the shape of its shade alone, on whole pixels.
#[test]
fn the_days_of_a_shade_are_one_shape() {
    let map = heat_map(
        &days(&read(Scene::Year).stats.totals),
        today(),
        HOME_WEEKS,
        today() - Duration::days(6),
    );
    let shades = map.shades();
    assert_eq!(shades.len(), map.cells.len());
    let mut squares_drawn = 0;
    for shade in 0..10 {
        let path = squares(&shades, shade, 14.3, 11.2, 1.25);
        let cells = map.cells.iter();
        let of_it = cells.filter(|c| c.level + 5 * u8::from(c.faded) == shade);
        assert_eq!(path.matches('M').count(), of_it.count(), "shade {shade}");
        squares_drawn += path.matches('M').count();
    }
    assert_eq!(squares_drawn, map.cells.len());

    // Halfway between two pixels, a hair to either side, is the same pixel.
    for pitch in [10.499_999, 10.5, 10.500_001] {
        let path = squares("01", 1, pitch, 8.0, 1.0);
        assert!(path.starts_with("M1.6 10h"), "{path}");
    }

    // The second week's Tuesday, 10 wide with corners of 2.
    let path = squares("000000000100", 1, 10.4, 10.0, 2.0);
    assert!(path.starts_with("M12.5 21h6a2 2 0 0 1 2 2v6"), "{path}");
    assert_eq!(path.matches('M').count(), 1);
}
