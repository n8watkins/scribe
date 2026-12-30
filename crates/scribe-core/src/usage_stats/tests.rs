use chrono::{Duration, TimeDelta};

use super::*;
use crate::{
    core::test_core::TestCore,
    data_hygiene::{clear_history, run_startup_maintenance},
    dictation::voice_wait_tests::dictated,
    hotkey_uses::{count_now, HotkeyUse},
    local_day::test_zones::{pacific, utc},
    output::{ClipboardPreservation, OutputStatus},
    platform::PasteTarget,
    settings::OutputMode,
    test_log,
    transcript::TranscriptOrigin,
};

/// A program and an amount no other test has, for the proofs of what does not
/// leave this computer.
const SECRET_EXE: &str = "quokka-editor.exe";
const SECRET_APP: &str = "Quokka Editor";
const SECRET_AMOUNT: u64 = 7_654_321;

/// Stats of `day` with the names and the amount above in every kind.
pub(crate) fn have_secrets(db: &Database, day: NaiveDate) {
    let mut totals = Totals::default();
    for kind in Kind::ALL {
        totals.add(day, kind, SECRET_EXE, SECRET_AMOUNT);
    }
    db.count_usage(totals, None).unwrap();
    db.save_app_name(SECRET_EXE, SECRET_APP).unwrap();
    assert!(tells_secrets(&format!("{:?}", db.usage_stats().unwrap())));
}

pub(crate) fn tells_secrets(text: &str) -> bool {
    let text = text.to_lowercase();
    text.contains("quokka") || text.contains(&SECRET_AMOUNT.to_string())
}

fn rule(from: &str, to: &str) -> TextReplacement {
    TextReplacement {
        from: from.into(),
        to: to.into(),
    }
}

fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

/// The totals under `kind`, over all days, by name.
fn total(stats: &UsageStats, kind: Kind) -> Vec<(&str, u64)> {
    let mut sums: BTreeMap<&str, u64> = BTreeMap::new();
    for total in stats.totals.iter().filter(|total| total.kind == kind) {
        *sums.entry(&total.name).or_default() += total.amount;
    }
    sums.into_iter().collect()
}

/// The totals under `kind`, by day.
fn by_day(stats: &UsageStats, kind: Kind) -> Vec<(NaiveDate, u64)> {
    let totals = stats.totals.iter().filter(|total| total.kind == kind);
    totals.map(|total| (total.day, total.amount)).collect()
}

fn turn(core: &Core, on: bool) {
    let db = core.backend().db().unwrap();
    let mut settings = db.get_settings().unwrap();
    settings.keep_usage_stats = on;
    db.save_settings(&settings).unwrap();
}

fn output(action: OutputAction, pasted: bool) -> Result<Option<OutputResult>, CommandError> {
    Ok(Some(OutputResult {
        transcript_id: "t".into(),
        action,
        status: OutputStatus::Completed,
        output_mode: OutputMode::AutoPaste,
        paste_method: None,
        copied: true,
        pasted,
        clipboard_restored: None,
        clipboard_preservation: ClipboardPreservation::Untouched,
        clipboard_restore_error: None,
        message: String::new(),
    }))
}

fn entry(words: &str, at: &str) -> Transcript {
    let mut entry = Transcript::new_last_buffer(words, Some(4000), Some("m".into()), None).unwrap();
    entry.created_at = utc(at);
    entry.transcription_latency_ms = Some(500);
    entry.output_mode = Some(OutputMode::AutoPaste);
    entry.origin = Some(TranscriptOrigin::Spoken);
    entry
}

fn save(core: &Core, entry: &Transcript) {
    let db = core.backend().db().unwrap();
    db.save_note_transcript(entry).unwrap();
}

/// The stop found this very program in front.
fn in_front(core: &Core) {
    let target = PasteTarget {
        window: 1,
        process_id: std::process::id(),
    };
    core.backend()
        .set_paste_target(Some(StopTarget::App(target)));
}

/// Counts one dictation the way the engine does.
fn send(core: &Core, transcript: &Transcript, action: OutputAction, pasted: bool) {
    let settings = core.backend().db().unwrap().get_settings().unwrap();
    let mut usage = Finishing::new(&settings);
    in_front(core);
    usage.before_output(core.backend());
    let target = core.backend().take_paste_target();
    assert!(target.is_some(), "the output still finds it");
    usage.after_output(&output(action, pasted));
    let app = usage.count(core, transcript);
    name_app(core.backend(), app);
}

#[test]
fn a_dictation_stays_counted_when_history_is_cleared() {
    let rules = [rule("lamb", "lamp")];
    let test = dictated("lamb after lamb after lamp", &rules, false);
    let core = &test.core;
    let is_counted = || {
        let stats = read(core).unwrap();
        assert_eq!(total(&stats, Kind::Words), [("", 5)]);
        assert_eq!(total(&stats, Kind::Dictations), [("", 1)]);
        assert_eq!(total(&stats, Kind::SpokenMs), [("", 1000)]);
        assert_eq!(total(&stats, Kind::LongestMs), [("", 1000)]);
        assert_eq!(total(&stats, Kind::Hour).len(), 1);
        let model = crate::models::DEFAULT_MODEL_ID;
        assert_eq!(total(&stats, Kind::Model), [(model, 1)]);
        let key = replacement_key("Lamb");
        assert_eq!(total(&stats, Kind::Replacement), [(key.as_str(), 2)]);
        assert_eq!(total(&stats, Kind::Sent), [], "it was only saved");
        assert_eq!(total(&stats, Kind::App), []);
    };
    is_counted();
    clear_history(core.backend()).unwrap();
    is_counted();
    core.shutdown();
}

#[test]
fn a_note_is_counted_as_a_note() {
    let test = dictated("bring the small lamp", &[], true);
    let stats = read(&test.core).unwrap();
    assert_eq!(total(&stats, Kind::Sent), [("note", 1)]);
    assert_eq!(total(&stats, Kind::Words), [("", 4)]);
    test.core.shutdown();
}

/// The totals say what it was when it was spoken.
#[test]
fn a_change_of_kind_changes_no_total() {
    for was_note in [false, true] {
        let test = dictated("bring the small lamp", &[], was_note);
        let core = &test.core;
        let counted = read(core).unwrap();
        assert_eq!(total(&counted, Kind::Dictations), [("", 1)]);
        let id = {
            let db = core.backend().db().unwrap();
            db.last_recorded().unwrap().unwrap().id
        };
        for is_note in [!was_note, was_note] {
            let entry = crate::data_hygiene::set_kind(core, &id, is_note).unwrap();
            assert_eq!(entry.is_note, is_note);
            assert_eq!(read(core).unwrap(), counted);
        }
        core.shutdown();
    }
}

#[test]
fn what_went_out_and_where_to_is_counted() {
    let test = TestCore::new();
    let core = &test.core;
    let one = entry("one two", "2026-12-28T12:00:00Z");
    send(core, &one, OutputAction::Paste, true);
    send(core, &one, OutputAction::PasteAudio, true);
    // The paste was skipped, and the text is on the clipboard.
    send(core, &one, OutputAction::Paste, false);
    count_transform(core.backend(), &AppSettings::default());

    let stats = read(core).unwrap();
    assert_eq!(
        total(&stats, Kind::Sent),
        [("audio", 1), ("text", 2), ("transform", 1)]
    );
    assert_eq!(total(&stats, Kind::Dictations), [("", 3)]);

    let program = std::env::current_exe().unwrap();
    let exe = exe_name(&program).unwrap();
    assert_eq!(total(&stats, Kind::App), [(exe.as_str(), 2)]);
    assert!(!exe.contains(['/', '\\']), "no path: {exe}");
    let name = &stats.app_names[&exe];
    assert!(!name.is_empty() && !name.contains(['/', '\\']), "{name}");
    core.shutdown();
}

#[test]
fn a_failed_output_sent_nothing() {
    let test = TestCore::new();
    let mut usage = Finishing::new(&AppSettings::default());
    usage.app = Some("there.exe".into());
    usage.after_output(&Err(CommandError::new("no", "no")));
    let one = entry("one", "2026-12-28T12:00:00Z");
    assert_eq!(usage.count(&test.core, &one), None);
    let stats = read(&test.core).unwrap();
    assert_eq!(total(&stats, Kind::Words), [("", 1)]);
    assert_eq!(total(&stats, Kind::Sent), []);
    assert_eq!(total(&stats, Kind::App), []);
    test.core.shutdown();
}

/// Off, a dictation on its way out holds nothing either, and one that was on
/// its way when the switch was turned is not counted.
#[test]
fn off_nothing_is_counted_or_held() {
    let test = TestCore::new();
    let core = &test.core;
    let one = entry("one two", "2026-12-28T12:00:00Z");
    let on = Finishing::new(&AppSettings::default());
    turn(core, false);
    on.count(core, &one);

    let settings = core.backend().db().unwrap().get_settings().unwrap();
    let mut off = Finishing::new(&settings);
    let rules = [rule("lamb", "lamp")];
    assert_eq!(off.replace("a lamb", &rules), "a lamp");
    in_front(core);
    off.before_output(core.backend());
    assert_eq!(off.app, None);
    off.after_output(&output(OutputAction::Paste, true));
    assert!(off.replaced.is_empty() && off.app.is_none() && off.sent.is_none());
    assert_eq!(off.count(core, &one), None);
    count_transform(core.backend(), &settings);
    count_now(core, HotkeyUse::HoldToTalk);

    let stats = read(core).unwrap();
    assert!(!stats.on);
    assert_eq!(stats.totals, []);
    assert!(stats.app_names.is_empty());
    assert_eq!(stats.hotkeys.days, []);

    turn(core, true);
    count_now(core, HotkeyUse::HoldToTalk);
    assert_eq!(read(core).unwrap().hotkeys.days.len(), 1);
    core.shutdown();
}

/// The first start fills in the days before from History, once, however often
/// it starts and whatever was dictated meanwhile.
#[test]
fn the_days_before_are_filled_in_once() {
    let test = TestCore::new();
    let core = &test.core;
    let at_noon = |words: &str, change: fn(&mut Transcript)| {
        let mut old = entry(words, "2026-03-04T12:00:00Z");
        old.utc_offset_minutes = Some(0);
        change(&mut old);
        save(core, &old);
    };
    at_noon("one two three", |_| {});
    at_noon("a note", |old| old.is_note = true);
    at_noon("kept only", |old| {
        old.output_mode = Some(OutputMode::SaveOnly)
    });
    // From before Scribe stored where an entry came from.
    at_noon("long ago", |old| old.origin = None);
    at_noon("two joined", |old| {
        old.origin = None;
        old.duration_ms = None;
    });
    at_noon("joined", |old| {
        old.origin = Some(TranscriptOrigin::Combined)
    });
    at_noon("not mine", |old| {
        old.origin = Some(TranscriptOrigin::Assistant)
    });
    // Still the evening before, where it was said.
    at_noon("far away", |old| {
        old.created_at = utc("2026-03-04T06:30:00Z");
        old.utc_offset_minutes = Some(-8 * 60);
        old.duration_ms = Some(9000);
    });

    // Made since then: it was counted when it was made.
    let since = core.backend().db().unwrap().usage_stats_since().unwrap();
    let mut new = entry("made just now", "2026-03-04T12:00:00Z");
    new.created_at = since.expect("from the migration") + TimeDelta::seconds(1);
    new.utc_offset_minutes = Some(0);
    save(core, &new);
    send(core, &new, OutputAction::Paste, true);

    for _ in 0..3 {
        run_startup_maintenance(core.backend(), None, false);
    }
    let stats = read(core).unwrap();
    let today = new.created_at.date_naive();
    assert_eq!(
        by_day(&stats, Kind::Dictations),
        [(day("2026-03-03"), 1), (day("2026-03-04"), 4), (today, 1)]
    );
    assert_eq!(
        by_day(&stats, Kind::Words),
        [(day("2026-03-03"), 2), (day("2026-03-04"), 9), (today, 3)]
    );
    assert_eq!(
        by_day(&stats, Kind::LongestMs),
        [
            (day("2026-03-03"), 9000),
            (day("2026-03-04"), 4000),
            (today, 4000)
        ],
        "not a sum"
    );
    assert_eq!(total(&stats, Kind::Sent), [("note", 1), ("text", 4)]);
    // Of that evening only: the new one has the hour this test runs in.
    let evening = |total: &&DayTotal| total.kind == Kind::Hour && total.day == day("2026-03-03");
    let hours = stats.totals.iter().filter(evening);
    let hours: Vec<_> = hours.map(|total| (&total.name[..], total.amount)).collect();
    assert_eq!(hours, [("22", 1)]);
    assert_eq!(by_day(&stats, Kind::App), [(today, 1)]);
    core.shutdown();
}

/// What was dictated while it was off does not turn up when it is turned on.
#[test]
fn off_at_the_first_start_the_days_before_stay_unknown() {
    let test = TestCore::new();
    let core = &test.core;
    save(core, &entry("one two", "2026-03-04T12:00:00Z"));
    turn(core, false);
    fill_from_history(core.backend()).unwrap();
    turn(core, true);
    fill_from_history(core.backend()).unwrap();
    assert_eq!(read(core).unwrap().totals, []);
    core.shutdown();
}

#[test]
fn a_delete_takes_all_of_it_for_good() {
    let test = TestCore::new();
    let core = &test.core;
    let old = entry("one two", "2026-03-04T12:00:00Z");
    save(core, &old);
    fill_from_history(core.backend()).unwrap();
    have_secrets(&core.backend().db().unwrap(), day("2026-03-05"));
    count_now(core, HotkeyUse::PasteLastTranscript);
    let started = Utc::now();

    delete_all(core.backend()).unwrap();
    fill_from_history(core.backend()).unwrap();
    let stats = read(core).unwrap();
    assert_eq!(stats.totals, []);
    assert!(stats.app_names.is_empty());
    assert_eq!(stats.hotkeys.days, []);
    assert!(stats.since.unwrap() >= started);
    assert!(stats.hotkeys.counted_since.unwrap() >= started);
    assert!(stats.on, "it goes on counting");
    {
        let db = core.backend().db().unwrap();
        assert!(db.get_transcript_by_id(&old.id).unwrap().is_some());
        db.clean_up().finish();
    }
    let data = core.backend().dirs().data_dir.clone();
    for file in std::fs::read_dir(data).unwrap().flatten() {
        let bytes = std::fs::read(file.path()).unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        assert!(!tells_secrets(&text), "{:?}", file.file_name());
    }
    core.shutdown();
}

#[test]
fn the_count_of_a_replacement_goes_with_it() {
    let rules = [rule("lamb", "lamp"), rule("nate", "Nat")];
    let test = dictated("lamb and nate", &rules, false);
    let core = &test.core;
    let keys = || -> Vec<String> {
        let db = core.backend().db().unwrap();
        let totals = db.daily_totals(&[Kind::Replacement]).unwrap();
        totals.into_iter().map(|total| total.name).collect()
    };
    let mut both = [replacement_key("lamb"), replacement_key("nate")];
    both.sort();
    assert_eq!(keys(), both);

    // What it writes can change; its count is the same rule's.
    let file = core.replacements();
    file.put(&rule("Nate", "Nathaniel")).unwrap();
    file.remove(&rules[0]).unwrap();
    let next = entry("one", "2026-12-28T12:00:00Z");
    send(core, &next, OutputAction::Paste, true);
    assert_eq!(keys(), [replacement_key("nate")]);

    file.remove(&rule("Nate", "Nathaniel")).unwrap();
    read(core).unwrap();
    assert_eq!(keys(), [""; 0]);
    core.shutdown();
}

#[test]
fn a_day_is_the_one_on_the_clock_then() {
    let clock = |at: &str, offset| on_the_clock(utc(at), offset, &pacific()).to_string();
    // Without an offset, by the computer's zone, on both sides of the night
    // the clocks go back.
    assert_eq!(clock("2026-11-01T06:30:00Z", None), "2026-10-31 23:30:00");
    assert_eq!(clock("2026-11-02T07:30:00Z", None), "2026-11-01 23:30:00");
    let there = clock("2026-11-01T06:30:00Z", Some(120));
    assert_eq!(there, "2026-11-01 08:30:00");
    let impossible = clock("2026-11-01T06:30:00Z", Some(i32::MAX));
    assert_eq!(impossible, "2026-10-31 23:30:00");
}

#[test]
fn an_app_is_called_what_people_call_it() {
    let name = |file: &str, says: Option<&str>| {
        let path = Path::new("apps").join(file);
        let exe = exe_name(&path).unwrap();
        friendly_name(&exe, &path, |_| says.map(str::to_string))
    };
    let terminal = name("WindowsTerminal.exe", Some("Windows Terminal Host"));
    assert_eq!(terminal, "Terminal");
    assert_eq!(name("Quill.exe", Some(" Quill Notes ")), "Quill Notes");
    assert_eq!(name("Quill.exe", None), "Quill");
    let long = "long ".repeat(9);
    for no_name in ["", "  ", "C:\\work\\quill", "a/b", "one\ntwo", &long] {
        assert_eq!(name("Quill.exe", Some(no_name)), "Quill");
    }
}

/// The log is that of all the tests of this crate.
#[test]
fn neither_a_report_nor_the_log_tells_of_it() {
    test_log::start();
    let test = TestCore::new();
    let core = &test.core;
    have_secrets(&core.backend().db().unwrap(), Utc::now().date_naive());
    let one = entry("one two", "2026-12-28T12:00:00Z");
    let mut usage = Finishing::new(&AppSettings::default());
    usage.app = Some(Path::new("folder").join(SECRET_EXE));
    usage.sent = Some(Sent::Text);
    let app = usage.count(core, &one);
    assert!(app.is_some());
    name_app(core.backend(), app);
    read(core).unwrap();

    let report = crate::diagnostics::collect(core).unwrap();
    assert!(report.contains("keepUsageStats"), "{report}");
    assert!(!tells_secrets(&report), "{report}");

    delete_all(core.backend()).unwrap();
    assert_eq!(test_log::lines_with("uokka"), [""; 0]);
    assert_eq!(test_log::lines_with(&SECRET_AMOUNT.to_string()), [""; 0]);
    core.shutdown();
}

/// A year with every day full. The times are printed; the limit only catches
/// a read that became slow in kind.
#[test]
fn home_reads_the_days_alone_and_nothing_when_it_is_off() {
    let test = dictated("one two three", &[], false);
    let core = &test.core;
    let days = read_days(core).unwrap();
    assert!(days.on);
    let kinds: Vec<Kind> = days.totals.iter().map(|total| total.kind).collect();
    assert!(kinds.contains(&Kind::Words) && kinds.contains(&Kind::Dictations));
    assert!(!kinds.contains(&Kind::Hour) && !kinds.contains(&Kind::Model));

    turn(core, false);
    assert_eq!(read_days(core).unwrap(), DictatedDays::default());
    core.shutdown();
}

#[test]
fn a_year_is_read_quickly() {
    let test = TestCore::new();
    let core = &test.core;
    let mut totals = Totals::default();
    for day in (0..365).map(|days| day("2026-01-01") + Duration::days(days)) {
        for kind in Kind::ALL {
            let names = match kind {
                Kind::Hour => 14,
                Kind::App => 8,
                Kind::Replacement => 10,
                Kind::Sent => 4,
                Kind::Model => 2,
                _ => 1,
            };
            for name in 0..names {
                totals.add(day, kind, name.to_string(), 100);
            }
        }
    }
    let rows = totals.0.len();
    let db = core.backend().db().unwrap();
    db.count_usage(totals, None).unwrap();

    let started = std::time::Instant::now();
    let stats = db.usage_stats().unwrap();
    let took = started.elapsed();
    drop(db);
    assert_eq!(stats.totals.len(), rows);
    println!("a year of usage stats: {rows} rows in {took:?}");
    assert!(took < std::time::Duration::from_secs(1), "{took:?}");

    let started = std::time::Instant::now();
    let days = read_days(core).unwrap();
    println!("a year of days for Home: {:?}", started.elapsed());
    assert_eq!(days.totals.len(), 3 * 365);

    let started = std::time::Instant::now();
    let one = entry("one two three", "2026-12-28T12:00:00Z");
    Finishing::new(&AppSettings::default()).count(core, &one);
    println!("counting one more dictation: {:?}", started.elapsed());
    core.shutdown();
}
