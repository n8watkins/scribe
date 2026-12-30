//! Words the person deleted or corrected leave the GitHub backup: the whole
//! way from what a button calls, through the worker, to the files of a small
//! GitHub on this computer.

use std::sync::atomic::{AtomicUsize, Ordering};

use chrono::{FixedOffset, Local, NaiveTime, Offset, TimeDelta, TimeZone};

use super::*;
use crate::assistants::suggestions::{self, Place};
use crate::core::test_core::TestCore;
use crate::data_hygiene;
use crate::github_backup::fake_github::FakeGitHub;
use crate::transcript::KindChange;
use crate::usage_stats::tests::{have_secrets, tells_secrets};

const REPO: &str = "alice/notes";

/// An engine whose worker backs up to `github`: production's own sync but for
/// the look at the keychain.
struct Backup {
    test: TestCore,
    github: Arc<FakeGitHub>,
    /// How often the worker ran, also while the backup is off.
    runs: Arc<AtomicUsize>,
}

impl Backup {
    /// Both backups are on.
    fn new() -> Self {
        let backup = Self::start(tempfile::tempdir().unwrap(), Duration::ZERO);
        backup.connect(REPO);
        backup
    }

    fn start(dir: tempfile::TempDir, debounce: Duration) -> Self {
        Self::start_on(dir, debounce, Arc::new(FakeGitHub::start()))
    }

    fn start_on(dir: tempfile::TempDir, debounce: Duration, github: Arc<FakeGitHub>) -> Self {
        let runs = Arc::new(AtomicUsize::new(0));
        let (server, ran) = (github.clone(), runs.clone());
        let test = TestCore::with_note_sync_in(dir, move |cell| {
            let sync = move |core: &Core| {
                let retry = backup_on(core.backend())
                    .then(|| {
                        let mut seen = core.backend().github_sync_lock();
                        send(core, &server, &mut seen).retry
                    })
                    .flatten();
                ran.fetch_add(1, Ordering::SeqCst);
                Ended::now(retry)
            };
            let waits = Waits {
                first: Duration::from_millis(40),
                longest: Duration::from_millis(100),
            };
            NoteSyncWorker::start(move || cell.lookup(), sync, debounce, waits).0
        });
        Self { test, github, runs }
    }

    /// Scribe is closed and started again.
    fn restart(self) -> Self {
        let Self { test, github, .. } = self;
        let TestCore { core, dir, .. } = test;
        core.shutdown();
        drop(core);
        Self::start_on(dir, Duration::ZERO, github)
    }

    fn core(&self) -> &Core {
        &self.test.core
    }

    fn db(&self) -> std::sync::MutexGuard<'_, crate::db::Database> {
        self.core().backend().db().unwrap()
    }

    /// As the page saves it, without telling the worker.
    fn connect(&self, repo: &str) {
        let db = self.db();
        let mut settings = db.get_settings().unwrap();
        settings.github_repo = repo.into();
        settings.github_sync_enabled = true;
        settings.github_sync_all_transcripts = true;
        settings.history_retention_days = None;
        settings.notes_retention_days = None;
        db.save_settings(&settings).unwrap();
    }

    fn disconnect(&self) {
        let core = self.core();
        crate::github_oauth::reset_backup_settings(core.backend(), core.host().as_ref()).unwrap();
    }

    fn save(&self, entry: &Transcript) {
        self.db().save_note_transcript(entry).unwrap();
    }

    fn sync_now(&self) {
        sync_now_with(self.core(), |core, seen| send(core, &self.github, seen)).unwrap();
    }

    /// Every file of the backup, one after the other.
    fn all(&self) -> String {
        let paths = self.github.paths().into_iter();
        paths.map(|path| self.github.text(&path).unwrap()).collect()
    }

    fn done(self) {
        self.test.core.shutdown();
    }
}

fn send(core: &Core, github: &FakeGitHub, seen: &mut DaysSeen) -> SyncAttempt {
    let state = core.backend();
    let (repo, notes, dictations) = {
        let db = state.db().unwrap();
        let repo = db.get_settings().unwrap().github_repo;
        let notes = NotesHere::read(&db, repo.clone()).unwrap();
        let dictations = DictationsHere::read(&db, repo.clone()).unwrap();
        (repo, notes, dictations)
    };
    let backup = GitHubBackup::with_base("tok", "alice", "notes", &github.base);
    let sent = send_notes(state, &backup, &notes, None, seen);
    combine_sync_results(repo, sent, || {
        send_transcripts(state, &backup, &dictations, seen)
    })
}

fn delete(core: &Core, id: &str) {
    data_hygiene::delete_transcript(core, id).unwrap();
}

fn edit(core: &Core, id: &str, text: &str) {
    data_hygiene::update_transcript(core, id, text).unwrap();
}

/// Whether it is `done` before long.
fn soon(done: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() {
        if Instant::now() > deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(5));
    }
    true
}

fn entry(text: &str, at: DateTime<Utc>, is_note: bool) -> Transcript {
    let mut entry = Transcript::new_last_buffer(text, None, None, None).unwrap();
    entry.created_at = at;
    entry.is_note = is_note;
    entry
}

/// The PC's zone then, in minutes.
fn here_at(at: DateTime<Utc>) -> i32 {
    let offset = at.with_timezone(&Local).offset().fix();
    offset.local_minus_utc() / 60
}

/// A zone five hours from the PC's.
fn away_at(at: DateTime<Utc>) -> i32 {
    let here = here_at(at);
    here + if here > 0 { -300 } else { 300 }
}

/// This time three days ago on the PC's clock.
fn local(hour: u32, minute: u32) -> DateTime<Utc> {
    let day = Local::now().date_naive() - TimeDelta::days(3);
    let time = NaiveTime::from_hms_opt(hour, minute, 0).unwrap();
    let at = Local.from_local_datetime(&day.and_time(time));
    at.earliest().unwrap().with_timezone(&Utc)
}

/// Shortly before or after midnight here: another day in [`away_at`]'s zone.
fn near_midnight() -> DateTime<Utc> {
    if here_at(local(12, 0)) > 0 {
        local(0, 17)
    } else {
        local(23, 17)
    }
}

/// The file and the time line of `at` as a PC in that zone writes them.
fn written(at: DateTime<Utc>, offset: i32, is_note: bool) -> (String, String) {
    let there = at.with_timezone(&FixedOffset::east_opt(offset * 60).unwrap());
    let folder = if is_note { "" } else { "transcripts/" };
    (
        format!("{folder}{}", there.format("%Y-%m/%Y-%m-%d.md")),
        there.format("%-I:%M %p").to_string(),
    )
}

fn file(entries: &[(&str, &str)]) -> String {
    let mut out = "# A day\n\n".to_string();
    for (time, text) in entries {
        out.push_str(&format!("**{time}**\n\n{text}\n\n"));
    }
    out
}

/// Every button that takes an entry's words away, or changes them.
#[test]
fn deleted_and_corrected_words_leave_github_by_themselves() {
    type Change = fn(&Core, &Transcript);
    let changes: [(&str, Change, Option<&str>); 5] = [
        ("deleted", |core, old| delete(core, &old.id), None),
        (
            "edited",
            |core, old| edit(core, &old.id, "right"),
            Some("right"),
        ),
        (
            "a word fixed",
            |core, old| {
                let place = Place {
                    start: 0,
                    text: "n8builds".into(),
                };
                suggestions::fix(core, &old.id, &place, "right").unwrap();
            },
            Some("right"),
        ),
        (
            "a word put back",
            |core, old| {
                let word = suggestions::written_by(core, &old.id, 0).unwrap().remove(0);
                suggestions::put_back(core, &old.id, &word, Utc::now()).unwrap();
            },
            Some("nate bulds"),
        ),
        (
            "replaced by a restore",
            |core, old| {
                let restored = Transcript {
                    text: "right".into(),
                    ..old.clone()
                };
                let older = crate::db::OlderEntries::FollowWindow;
                data_hygiene::restore_backup(core, &[restored], true, older).unwrap();
            },
            Some("right"),
        ),
    ];
    let mut stayed = Vec::new();
    for (name, change, after) in changes {
        for is_note in [false, true] {
            let backup = Backup::start(tempfile::tempdir().unwrap(), Duration::ZERO);
            // A rule that can have written the words. It wakes the worker
            // itself: that is over before anything is backed up.
            let earlier = Utc::now() - TimeDelta::days(30);
            suggestions::every_time(backup.core(), "none", "nate bulds", "n8builds", earlier)
                .unwrap();
            assert!(soon(|| backup.runs.load(Ordering::SeqCst) == 1));
            backup.connect(REPO);
            let old = entry("n8builds", local(12, 17), is_note);
            backup.save(&old);
            backup.save(&entry("another", local(12, 20), is_note));
            backup.sync_now();
            assert!(backup.all().contains("n8builds"), "{name}");

            change(backup.core(), &old);

            if soon(|| !backup.all().contains("n8builds")) {
                let all = backup.all();
                assert!(all.contains("another"), "{name}: {all}");
                assert!(after.is_none_or(|after| all.contains(after)), "{name}");
            } else {
                stayed.push((name, is_note));
            }
            backup.done();
        }
    }
    assert!(stayed.is_empty(), "stayed on GitHub: {stayed:?}");
}

/// The file was written before the PC moved to another time zone: the entry
/// is found there, on the day and at the time it has there, and the same
/// words said at other times, on the days around it too, stay.
#[test]
fn words_written_in_another_time_zone_leave_github() {
    for (name, at) in [("noon", local(12, 17)), ("midnight", near_midnight())] {
        for old_entry in [false, true] {
            for is_note in [false, true] {
                let name = format!("{name}, old entry: {old_entry}, note: {is_note}");
                let backup = Backup::new();
                let away = away_at(at);
                let mut said = entry("yes", at, is_note);
                said.utc_offset_minutes = (!old_entry).then_some(away);
                // What the PC's zone was is known from the others then.
                let mut other = entry("other words", at + TimeDelta::minutes(5), is_note);
                other.utc_offset_minutes = Some(away);
                backup.save(&said);
                backup.save(&other);

                let (path, time) = written(at, away, is_note);
                let there = file(&[("4:44 AM", "yes"), (&time, "yes"), ("11:44 PM", "yes")]);
                backup.github.change(&path, Some(&there));
                let around: Vec<String> = [-1, 1]
                    .map(|days| written(at + TimeDelta::days(days), away, is_note).0)
                    .to_vec();
                let neighbor = file(&[("4:44 AM", "yes"), (&time, "yes")]);
                for path in &around {
                    backup.github.change(path, Some(&neighbor));
                }

                delete(backup.core(), &said.id);
                backup.sync_now();

                let now = backup.github.text(&path).unwrap();
                assert!(!now.contains(&format!("**{time}**")), "{name}: {now}");
                assert_eq!(now.matches("\nyes\n").count(), 2, "{name}: {now}");
                for path in &around {
                    let now = backup.github.text(path).unwrap();
                    assert_eq!(now.matches("\nyes\n").count(), 2, "{name}, {path}: {now}");
                }
                assert!(backup.db().github_removed().unwrap().is_empty(), "{name}");
                backup.done();
            }
        }
    }
}

/// Deleted and corrected while GitHub is disconnected: gone once the same
/// repository is connected again, also after a restart.
#[test]
fn words_deleted_while_disconnected_leave_github_once_connected_again() {
    for restarted in [false, true] {
        let mut backup = Backup::new();
        let gone = entry("deleted", local(12, 17), false);
        let wrong = entry("misheard", local(12, 18), true);
        backup.save(&gone);
        backup.save(&wrong);
        backup.sync_now();
        backup.disconnect();
        delete(backup.core(), &gone.id);
        edit(backup.core(), &wrong.id, "corrected");
        if restarted {
            backup = backup.restart();
        }
        backup.connect(REPO);
        backup.sync_now();
        let all = backup.all();
        assert!(!all.contains("deleted"), "{restarted}: {all}");
        assert!(!all.contains("misheard"), "{restarted}: {all}");
        assert!(all.contains("corrected"), "{restarted}: {all}");
        assert!(backup.db().github_removed().unwrap().is_empty());
        backup.done();
    }
}

/// Deleted while GitHub can't be reached: the worker goes on trying, and a
/// restart in between forgets nothing and needs no new dictation.
#[test]
fn words_deleted_offline_leave_github_once_it_is_there_again() {
    for restarted in [false, true] {
        let mut backup = Backup::new();
        let gone = entry("deleted", local(12, 17), false);
        backup.save(&gone);
        backup.sync_now();
        backup.github.refuse_after(0, 503, &[], "{}");
        delete(backup.core(), &gone.id);
        assert!(soon(|| backup.runs.load(Ordering::SeqCst) >= 2));
        assert_eq!(backup.db().github_removed().unwrap().len(), 1);
        if restarted {
            backup = backup.restart();
        }
        backup.github.accept_again();
        assert!(soon(|| !backup.all().contains("deleted")), "{restarted}");
        assert!(soon(|| backup.db().github_removed().unwrap().is_empty()));
        backup.done();
    }
}

/// Twenty deletions in a row, with the backup on or off. `None` when this
/// computer was so busy that two of them were `debounce` apart: the worker
/// rightly takes those for two rows.
fn twenty_deletions(on: bool, debounce: Duration) -> Option<Backup> {
    let backup = Backup::start(tempfile::tempdir().unwrap(), debounce);
    backup.connect(REPO);
    let entries: Vec<_> = (0..20)
        .map(|minute| entry("deleted", local(12, minute), false))
        .collect();
    entries.iter().for_each(|entry| backup.save(entry));
    backup.sync_now();
    if !on {
        let db = backup.db();
        let mut settings = db.get_settings().unwrap();
        settings.github_sync_enabled = false;
        settings.github_sync_all_transcripts = false;
        db.save_settings(&settings).unwrap();
    }
    backup.github.asked();
    let mut in_a_row = true;
    let mut before = Instant::now();
    for entry in &entries {
        let began = Instant::now();
        delete(backup.core(), &entry.id);
        // From before the last one to after this one: never less than what
        // the worker saw between them.
        in_a_row &= before.elapsed() < debounce;
        before = began;
    }
    if in_a_row {
        return Some(backup);
    }
    backup.done();
    None
}

/// Twenty deletions in a row are one backup, and none while it is off.
#[test]
fn many_deletions_wake_the_backup_once_and_never_while_it_is_off() {
    for on in [true, false] {
        let backup = (0..10)
            .find_map(|_| twenty_deletions(on, Duration::from_secs(1)))
            .expect("twenty deletions without a second's pause, in ten tries");
        assert!(soon(|| backup.runs.load(Ordering::SeqCst) == 1));
        thread::sleep(Duration::from_millis(1500));
        assert_eq!(backup.runs.load(Ordering::SeqCst), 1);
        assert_eq!(backup.all().contains("deleted"), !on);
        let writes = backup.github.asked();
        if on {
            let writes = writes.iter().filter(|asked| asked.starts_with("PUT"));
            assert_eq!(writes.count(), 1, "one file, once");
        } else {
            assert!(writes.is_empty(), "{writes:?}");
            assert_eq!(backup.db().github_removed().unwrap().len(), 20);
        }
        backup.done();
    }
}

/// Another repository connected in between neither uses up what is to leave
/// the first one, nor keeps what it may hold itself.
#[test]
fn another_repository_does_not_make_the_first_ones_deletions_forgotten() {
    let backup = Backup::new();
    let gone = entry("deleted", local(12, 17), false);
    backup.save(&gone);
    backup.sync_now();
    let first = backup.github.paths().remove(0);
    let as_it_was = backup.github.text(&first).unwrap();
    backup.disconnect();
    delete(backup.core(), &gone.id);

    // The small GitHub has one repository, which is another one meanwhile:
    // one with a copy of the first one's file, as after a new name.
    backup.connect("alice/other");
    backup.sync_now();
    assert!(!backup.all().contains("deleted"));
    assert_eq!(backup.db().github_removed().unwrap().len(), 1);
    assert_eq!(
        backup.db().github_removed_from("alice/other").unwrap(),
        [],
        "done there, so not looked for at every backup"
    );

    backup.github.change(&first, Some(&as_it_was));
    backup.connect("Alice/Notes");
    backup.sync_now();
    assert!(!backup.all().contains("deleted"));
    assert!(backup.db().github_removed().unwrap().is_empty());
    backup.done();
}

/// Someone who never connected a repository collects nothing. Someone who
/// did before Scribe kept a list of them, and is disconnected, is known by
/// the replacements that went there.
#[test]
fn only_who_backed_up_before_keeps_a_note_of_what_is_deleted() {
    let backup = Backup::start(tempfile::tempdir().unwrap(), Duration::ZERO);
    let delete_one = |text: &str| {
        let one = entry(text, local(12, 17), false);
        backup.save(&one);
        edit(backup.core(), &one.id, "other words");
        delete(backup.core(), &one.id);
        backup.db().github_removed().unwrap().len()
    };
    assert_eq!(delete_one("never backed up"), 0);
    let stored: u32 = backup
        .db()
        .conn
        .query_row(
            "SELECT COUNT(*) FROM settings WHERE key LIKE 'github%'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, 0);
    backup.db().save_github_replacements(REPO, &[]).unwrap();
    assert_eq!(delete_one("backed up before"), 2);
    backup.done();
}

/// Connected in an earlier version, and disconnected in this one before any
/// backup: the start of Scribe has seen the repository.
#[test]
fn a_start_remembers_the_connected_repository() {
    let backup = Backup::new().restart();
    backup.disconnect();
    let one = entry("deleted", local(12, 17), false);
    backup.save(&one);
    delete(backup.core(), &one.id);
    assert_eq!(backup.db().github_removed().unwrap().len(), 1);
    backup.done();
}

/// The PC moved twice, and nothing on the entry says so: the zones it backed
/// up in are remembered. Around midnight a copy is left on another day, in
/// each of them; all go.
#[test]
fn every_zone_backed_up_in_is_looked_in() {
    let backup = Backup::new();
    let at = near_midnight();
    let mut said = entry("yes", at, true);
    said.utc_offset_minutes = Some(here_at(at));
    backup.save(&said);
    backup.sync_now();
    let zones = |db: &crate::db::Database| -> String {
        let zones = db.conn.query_row(
            "SELECT value FROM settings WHERE key = 'github_backup_zones'",
            [],
            |row| row.get(0),
        );
        zones.unwrap()
    };
    let january = format!("{}-01-01T12:00:00Z", Utc::now().format("%Y"));
    let july = format!("{}-07-01T12:00:00Z", Utc::now().format("%Y"));
    let (january, july) = (january.parse().unwrap(), july.parse().unwrap());
    let here = (here_at(january), here_at(july));
    assert_eq!(zones(&backup.db()), format!("[[{},{}]]", here.0, here.1));

    // As if a backup had run in the zone away from here.
    let away = away_at(at);
    let (path, time) = written(at, away, true);
    backup
        .github
        .change(&path, Some(&file(&[(&time, "yes"), ("4:44 AM", "yes")])));
    let both = format!("[[{away},{away}],[{},{}]]", here.0, here.1);
    backup
        .db()
        .conn
        .execute(
            "UPDATE settings SET value = ?1 WHERE key = 'github_backup_zones'",
            [both],
        )
        .unwrap();

    delete(backup.core(), &said.id);
    assert!(soon(|| backup.db().github_removed().unwrap().is_empty()));
    let all = backup.all();
    assert_eq!(all.matches("\nyes\n").count(), 1, "{all}");
    assert!(all.contains("4:44 AM"), "{all}");
    backup.done();
}

/// One of the two files that can hold it can't be written: only that one is
/// looked in again, so the same words elsewhere in the other are safe.
#[test]
fn only_the_file_not_reached_is_looked_in_again() {
    let backup = Backup::new();
    let at = near_midnight();
    let away = away_at(at);
    let mut said = entry("yes", at, true);
    said.utc_offset_minutes = Some(away);
    backup.save(&said);
    backup.sync_now();
    let (there, time) = written(at, away, true);
    backup.github.change(&there, Some(&file(&[(&time, "yes")])));
    backup.github.reject("PUT", &there, 422, "{}");

    let gone = |backup: &Backup| {
        let db = backup.db();
        let removed = db.github_removed().unwrap();
        removed
            .iter()
            .flat_map(|gone| gone.days().map(str::to_owned).collect::<Vec<_>>())
            .collect::<Vec<_>>()
    };
    delete(backup.core(), &said.id);
    let day = there.rsplit('/').next().unwrap().trim_end_matches(".md");
    assert!(soon(|| gone(&backup) == [day]), "{:?}", gone(&backup));
    let (here, _) = written(at, here_at(at), true);
    assert!(!backup.github.text(&here).unwrap().contains("yes"));

    backup.github.accept_files();
    backup.sync_now();
    assert!(!backup.all().contains("yes"));
    assert!(backup.db().github_removed().unwrap().is_empty());
    backup.done();
}

/// "Clear history" and an entry's age are no deletion of its words: the
/// backup is there to outlive them.
#[test]
fn clearing_and_age_leave_the_backup_as_it_is() {
    let backup = Backup::new();
    backup.save(&entry("cleared", local(12, 17), false));
    backup.save(&entry("a cleared note", local(12, 17), true));
    backup.sync_now();
    data_hygiene::clear_history(backup.core().backend()).unwrap();
    data_hygiene::clear_notes(backup.core().backend()).unwrap();
    assert!(backup.db().github_removed().unwrap().is_empty());
    backup.sync_now();
    let all = backup.all();
    assert!(all.contains("\ncleared\n") && all.contains("a cleared note"));
    backup.done();
}

/// An entry that becomes the other kind moves to the other files by itself,
/// and back; twice between two syncs is no change at all.
#[test]
fn an_entry_moves_to_the_files_of_its_new_kind() {
    let at = local(12, 17);
    let file_of = |backup: &Backup, is_note: bool| {
        let (path, _) = written(at, here_at(at), is_note);
        backup.github.text(&path).unwrap_or_default()
    };
    for was_note in [false, true] {
        let backup = Backup::new();
        let said = entry("a thought", at, was_note);
        backup.save(&said);
        for is_note in [false, true] {
            backup.save(&entry("another", local(12, 20), is_note));
        }
        backup.sync_now();
        assert!(file_of(&backup, was_note).contains("a thought"));

        let moved = data_hygiene::set_kind(backup.core(), &said.id, !was_note).unwrap();
        assert_eq!(moved.id, said.id);
        assert!(soon(|| {
            !file_of(&backup, was_note).contains("a thought")
                && file_of(&backup, !was_note).contains("a thought")
        }));
        for is_note in [false, true] {
            assert!(file_of(&backup, is_note).contains("another"));
        }

        let before = backup.all();
        {
            let db = backup.db();
            db.set_kind(&said.id, was_note).unwrap();
            db.set_kind(&said.id, !was_note).unwrap();
        }
        backup.sync_now();
        assert_eq!(backup.all(), before);
        assert!(backup.db().github_removed().unwrap().is_empty());
        backup.done();
    }
}

/// With only one of the two backups on, an entry leaves the one it was in
/// and is not in the other.
#[test]
fn an_entry_of_a_kind_that_is_not_backed_up_only_leaves() {
    let backup = Backup::new();
    let said = entry("a thought", local(12, 17), true);
    backup.save(&said);
    backup.save(&entry("another", local(12, 20), true));
    backup.sync_now();
    {
        let db = backup.db();
        let mut settings = db.get_settings().unwrap();
        settings.github_sync_all_transcripts = false;
        db.save_settings(&settings).unwrap();
        assert!(
            KindChange::of(
                &said,
                &settings.retention_windows(),
                settings.backup_kinds()
            )
            .leaves_backup
        );
    }
    // As the worker of an app with that switch off would send it.
    backup.db().set_kind(&said.id, false).unwrap();
    let core = backup.core();
    let state = core.backend();
    let (repo, notes) = {
        let db = state.db().unwrap();
        let repo = db.get_settings().unwrap().github_repo;
        (repo.clone(), NotesHere::read(&db, repo).unwrap())
    };
    let to = GitHubBackup::with_base("tok", "alice", "notes", &backup.github.base);
    let mut seen = DaysSeen::default();
    let sent = send_notes(state, &to, &notes, None, &mut seen);
    assert!(sent.is_ok(), "{repo}");
    let all = backup.all();
    assert!(
        !all.contains("a thought") && all.contains("another"),
        "{all}"
    );
    backup.done();
}

/// The usage stats are for this computer alone.
#[test]
fn the_backup_has_none_of_the_usage_stats() {
    let backup = Backup::new();
    let entry = Transcript::new_last_buffer("the small lamp", Some(900), None, None).unwrap();
    backup.save(&entry);
    have_secrets(&backup.db(), entry.created_at.date_naive());
    backup.sync_now();
    let all = backup.all();
    assert!(all.contains("the small lamp"), "{all}");
    assert!(!tells_secrets(&all), "{all}");
    backup.done();
}
