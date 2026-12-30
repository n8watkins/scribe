use std::cell::Cell;

use chrono::{TimeZone, Utc};

use super::super::fake_github::{FakeGitHub, TestClock};
use super::super::{DaysSeen, Retry};
use super::*;
use crate::transcript::Transcript;

const MINE: &str = "notes/pc-aaaaaaaa/2026-12/2026-12-28.md";
const THEIRS: &str = "notes/phone-bbbbbbbb/2026-12/2026-12-28.md";
const SECOND: Duration = Duration::from_secs(1);

fn to<'a>(github: &FakeGitHub) -> GitHubBackup<'a> {
    GitHubBackup::with_base("tok", "alice", "notes", &github.base)
}

fn seen() -> (NotesSeen, TestClock) {
    let clock = TestClock::new();
    (NotesSeen::with_clock(Box::new(clock.clone())), clock)
}

/// Another run of Scribe: nothing is remembered.
fn fresh() -> NotesSeen {
    seen().0
}

fn paths(listing: &Listing) -> Vec<&str> {
    listing.files.iter().map(|file| &*file.path).collect()
}

fn one_file(error: NoteFileError) -> SyncError {
    match error {
        NoteFileError::File(error) => error,
        NoteFileError::Stop(error) => panic!("ends the round: {error:?}"),
    }
}

fn the_end(error: NoteFileError) -> SyncError {
    match error {
        NoteFileError::Stop(error) => error,
        NoteFileError::File(error) => panic!("only one file: {error:?}"),
    }
}

/// Nothing new costs two requests, and none of the hourly limit. What one
/// round found out is what the next one says, however that one ended.
#[test]
fn a_round_without_news_costs_two_requests_that_count_for_nothing() {
    let github = FakeGitHub::start();
    github.change(THEIRS, Some("one"));
    let backup = to(&github);
    let (mut seen, clock) = seen();
    let mut round = |unchanged: usize| {
        let round = backup.begin_round(&mut seen).unwrap();
        let found = (round.repository(), round.commit().unwrap().to_string());
        assert_eq!(github.asked(), ["GET ", "GET commits/HEAD"]);
        assert_eq!(github.unchanged(), unchanged);
        found
    };
    let first = round(0);
    assert_eq!(first.0, 4711);
    for _ in 0..3 {
        assert_eq!(round(2), first);
    }
    github.change(THEIRS, Some("two"));
    let news = round(1);
    assert_ne!(news.1, first.1);
    assert_eq!(round(2), news);
    assert_eq!(clock.waits(), []);
}

#[test]
fn answers_are_remembered_for_one_repository_and_one_sign_in() {
    let github = FakeGitHub::start();
    github.change(THEIRS, Some("one"));
    let seen = &mut fresh();
    for (token, repo, unchanged) in [
        ("tok", "notes", 0),
        ("tok", "notes", 2),
        ("other", "notes", 0),
        ("other", "notes", 2),
        ("other", "more-notes", 0),
        // Nor is the one before the last one kept.
        ("other", "notes", 0),
    ] {
        let backup = GitHubBackup::with_base(token, "alice", repo, &github.base);
        backup.begin_round(seen).unwrap();
        assert_eq!(github.unchanged(), unchanged, "{token} {repo}");
    }

    // The same name, but another repository.
    github.replace_repository();
    let backup = GitHubBackup::with_base("other", "alice", "notes", &github.base);
    let round = backup.begin_round(seen).unwrap();
    assert_eq!((round.repository(), round.commit()), (4712, None));
    assert_eq!(github.unchanged(), 0);

    // Even when it holds the very same commit.
    github.change(THEIRS, Some("one"));
    let commit = |seen: &mut NotesSeen| {
        let round = backup.begin_round(seen).unwrap();
        round.commit().unwrap().to_string()
    };
    let before = commit(seen);
    github.replace_repository();
    github.change(THEIRS, Some("one"));
    github.unchanged();
    assert_eq!(commit(seen), before);
    assert_eq!(github.unchanged(), 0);
}

#[test]
fn a_repository_that_is_not_private_ends_the_round_before_anything_is_read() {
    let github = FakeGitHub::start();
    github.change(THEIRS, Some("one"));
    let backup = to(&github);
    let seen = &mut fresh();
    backup.begin_round(seen).unwrap();
    github.asked();
    github.make_public(true);
    for _ in 0..2 {
        let error = backup.begin_round(seen).err().unwrap();
        assert_eq!(error.error.code, "github_repo_public");
        assert_eq!(error.retry, None);
        assert_eq!(github.asked(), ["GET "]);
    }
    github.make_public(false);
    backup.begin_round(seen).unwrap();

    // Open to a whole company, or not said at all.
    for said in [
        r#"{"id":1,"private":true,"visibility":"internal"}"#,
        r#"{"id":1}"#,
    ] {
        github.answer_with("GET ", 200, said);
        let error = backup.begin_round(seen).err().unwrap();
        assert_eq!(error.error.code, "github_repo_public", "{said}");
    }
    github.answer_with("GET ", 404, "{}");
    let error = backup.begin_round(seen).err().unwrap();
    assert_eq!(error.error.code, "github_repo_missing");
}

/// The first upload can last for an hour.
#[test]
fn a_long_round_finds_out_that_the_repository_was_made_public_or_replaced() {
    let github = FakeGitHub::start();
    github.change("README.md", Some("Notes"));
    let backup = to(&github);
    let (mut seen, clock) = seen();
    let mut round = backup.begin_round(&mut seen).unwrap();
    let _ = round.write(MINE, None, "one").unwrap();
    clock.pass(ASK_AGAIN);
    github.asked();
    let _ = round.write(THEIRS, None, "one").unwrap();
    assert_eq!(github.asked(), ["GET ", &format!("PUT contents/{THEIRS}")]);
    assert_eq!(github.unchanged(), 1);

    github.make_public(true);
    clock.pass(ASK_AGAIN);
    let sha = github.sha(MINE);
    let error = the_end(round.write(MINE, sha.as_deref(), "two").unwrap_err());
    assert_eq!(error.error.code, "github_repo_public");
    assert_eq!(
        round.list().map(|_| ()).err().map(|e| e.error.code),
        Some("github_repo_public".into())
    );
    github.make_public(false);
    github.replace_repository();
    let error = the_end(round.write(MINE, sha.as_deref(), "two").unwrap_err());
    assert_eq!(error.retry, Some(Retry::Failed));
    assert!(github.paths().is_empty());
}

#[test]
fn a_commits_files_are_the_notes_and_nothing_else() {
    let github = FakeGitHub::start();
    let readme = "notes/pc-aaaaaaaa/README.md";
    for path in [
        MINE,
        THEIRS,
        readme,
        "README.md",
        "2026-12/2026-12-28.md",
        "transcripts/2026-12/2026-12-28.md",
        "scribe/replacements.txt",
        "notes/README.md",
        "notes/pc-aaaaaaaa/2026-12/2026-12-32.md",
        "notes/pc-aaaaaaaa/2026-11/2026-12-28.md",
        "notes/pc-aaaaaaaa/../../2026-12-28.md",
        "notes/PC-aaaaaaaa/README.md",
        "notes/pc-aaaaaaaa/2026-12/2026-12-27.md/README.md",
        "other/notes/pc-aaaaaaaa/README.md",
    ] {
        github.change(path, Some(path));
    }
    let backup = to(&github);
    let seen = &mut fresh();
    let mut round = backup.begin_round(seen).unwrap();
    let commit = round.commit().unwrap().to_string();
    // What is written after the question belongs to the next round.
    github.change(THEIRS, Some("newer"));
    github.asked();
    let listing = round.list().unwrap();
    assert_eq!(
        github.asked(),
        [format!("GET git/trees/{commit}?recursive=1")]
    );
    assert!(!listing.cut_off);
    assert_eq!(paths(&listing), [MINE, readme, THEIRS]);
    let theirs = &listing.files[2];
    assert_eq!(theirs.size, THEIRS.len() as u64);
    assert_eq!(theirs.at, note_file::parse_path(THEIRS).unwrap());
    assert_eq!(round.read(theirs).unwrap(), THEIRS);
}

#[test]
fn a_list_that_is_cut_off_is_asked_for_device_by_device() {
    let github = FakeGitHub::start();
    let files = [
        MINE,
        "notes/pc-aaaaaaaa/README.md",
        THEIRS,
        "notes/phone-bbbbbbbb/README.md",
    ];
    for path in files
        .iter()
        .chain(&["a.md", "notes/not-a-device/README.md"])
    {
        github.change(path, Some(path));
    }
    github.list_only(2);
    let backup = to(&github);
    let seen = &mut fresh();
    let mut round = backup.begin_round(seen).unwrap();
    github.asked();
    let listing = round.list().unwrap();
    assert!(!listing.cut_off);
    assert_eq!(paths(&listing), files);
    // The whole, its first level, "notes", and the two devices.
    assert_eq!(github.asked().len(), 5);
    for file in &listing.files {
        assert_eq!(round.read(file).unwrap(), file.path);
    }

    // One device has too many files: what is known is given, and that there
    // is more.
    github.list_only_in("notes/pc-aaaaaaaa", 0);
    let listing = round.list().unwrap();
    assert!(listing.cut_off);
    assert_eq!(paths(&listing), files[2..]);
}

/// Somebody else's folders can't make a round cost any number of requests.
#[test]
fn only_so_many_devices_are_listed_one_by_one() {
    let github = FakeGitHub::start();
    for device in 0..=MAX_FOLDERS {
        github.change(&format!("notes/pc-aaaaaa{device:02}/README.md"), Some("x"));
    }
    github.list_only(1);
    let backup = to(&github);
    let seen = &mut fresh();
    let mut round = backup.begin_round(seen).unwrap();
    let listing = round.list().unwrap();
    assert_eq!((listing.files.len(), listing.cut_off), (MAX_FOLDERS, true));
}

#[test]
fn an_empty_repository_has_no_files_and_takes_the_first_one() {
    let github = FakeGitHub::start();
    let backup = to(&github);
    let seen = &mut fresh();
    let mut round = backup.begin_round(seen).unwrap();
    assert_eq!(round.commit(), None);
    assert_eq!(round.list().unwrap(), Listing::default());
    assert_eq!(github.asked().len(), 2);
    let written = round.write(MINE, None, "first").unwrap();
    assert_eq!(Written::Yes(github.sha(MINE).unwrap()), written);
    assert!(backup.begin_round(seen).unwrap().commit().is_some());
}

/// "No files" is only what GitHub says in so many words.
#[test]
fn a_list_that_makes_no_sense_is_not_an_empty_one() {
    let github = FakeGitHub::start();
    github.change(MINE, Some("one"));
    let backup = to(&github);
    let seen = &mut fresh();
    let mut round = backup.begin_round(seen).unwrap();
    let asked = format!("GET git/trees/{}?recursive=1", round.commit().unwrap());
    for (status, body) in [
        (200, ""),
        (200, "<html>"),
        (200, "{}"),
        (200, r#"{"tree":null,"truncated":false}"#),
        (404, "{}"),
        (409, "{}"),
        (500, "{}"),
    ] {
        github.answer_with(&asked, status, body);
        let error = round.list().unwrap_err();
        assert_eq!(error.retry, Some(Retry::Failed), "{status} {body}");
    }
    for body in ["", "HEAD", "../../user", "<html>"] {
        github.answer_with("GET commits/HEAD", 200, body);
        let error = backup.begin_round(&mut fresh()).err().unwrap();
        assert_eq!(error.retry, Some(Retry::Failed), "{body}");
    }
    // Not asked for.
    github.answer_with("GET ", 304, "");
    let error = backup.begin_round(&mut fresh()).err().unwrap();
    assert_eq!(error.retry, Some(Retry::Failed));
}

/// A file that can't be used is an error of its own: the next one is read.
#[test]
fn only_a_whole_file_is_given() {
    let github = FakeGitHub::start();
    let text = "Call the plumber.\r\n\u{feff}é 語\n";
    github.change(THEIRS, Some(text));
    github.change(MINE, Some("damaged"));
    let not_text = "notes/pc-aaaaaaaa/2026-12/2026-12-27.md";
    github.change_bytes(not_text, b"caf\xe9");
    let backup = to(&github);
    let seen = &mut fresh();
    let mut round = backup.begin_round(seen).unwrap();
    let listing = round.list().unwrap();
    let file = |path: &str| {
        let mut files = listing.files.iter();
        files.find(|file| file.path == path).unwrap().clone()
    };
    let mut read = |file: &ListedFile| {
        github.asked();
        let result = round.read(file).map_err(one_file);
        (result, github.asked().len())
    };

    // Cut off, and so still a day's file that looks whole.
    let mine = file(MINE);
    let blob = format!("GET git/blobs/{}", mine.sha);
    for body in ["dama", "", "damaged\n"] {
        github.answer_with(&blob, 200, body);
        let error = read(&mine).0.unwrap_err();
        assert_eq!(error.retry, Some(Retry::Failed), "{body}");
    }
    for (status, body) in [(422, "{}"), (403, r#"{"errors":[{"code":"too_large"}]}"#)] {
        github.answer_with(&blob, status, body);
        assert_eq!(read(&mine).0.unwrap_err().retry, None, "{status}");
    }
    assert_eq!(read(&file(not_text)).0.unwrap_err().retry, None);

    // Too large by its size: not even asked for.
    let large = ListedFile {
        size: MAX_FILE_BYTES as u64 + 1,
        ..mine.clone()
    };
    let (result, asked) = read(&large);
    assert_eq!((result.unwrap_err().retry, asked), (None, 0));
    let nonsense = ListedFile {
        sha: "../../../user".into(),
        ..mine.clone()
    };
    let (result, asked) = read(&nonsense);
    assert_eq!((result.unwrap_err().retry, asked), (None, 0));
    // Larger than its size: no more than the limit is taken in.
    github.answer_with(&blob, 200, &"x".repeat(MAX_FILE_BYTES + 1));
    assert_eq!(read(&mine).0.unwrap_err().retry, None);

    assert_eq!(read(&file(THEIRS)).0.unwrap(), text);
    github.accept_files();
    assert_eq!(read(&mine).0.unwrap(), "damaged");
}

/// Not found means that the access is gone, so the other files are not tried.
#[test]
fn a_listed_file_that_is_not_found_ends_the_round() {
    let github = FakeGitHub::start();
    github.change(MINE, Some("one"));
    let backup = to(&github);
    let seen = &mut fresh();
    let mut round = backup.begin_round(seen).unwrap();
    let file = round.list().unwrap().files.remove(0);
    github.answer_with(&format!("GET git/blobs/{}", file.sha), 404, "{}");
    let error = the_end(round.read(&file).unwrap_err());
    assert_eq!(error.retry, Some(Retry::Failed));
}

#[test]
fn a_file_is_created_and_updated_one_write_a_second() {
    let github = FakeGitHub::start();
    let backup = to(&github);
    let (mut seen, clock) = seen();
    let mut round = backup.begin_round(&mut seen).unwrap();
    github.asked();
    let Written::Yes(sha) = round.write(MINE, None, "one").unwrap() else {
        panic!("not written");
    };
    assert_eq!(github.sha(MINE).unwrap(), sha);
    assert_eq!(clock.waits(), []);
    let _ = round.write(MINE, Some(&sha), "two é").unwrap();
    assert_eq!(github.text(MINE).unwrap(), "two é");
    assert_eq!(clock.waits(), [SECOND]);
    clock.pass(SECOND * 3 / 4);
    let _ = round.write(THEIRS, None, "one").unwrap();
    assert_eq!(clock.waits(), [SECOND / 4]);
    // One request each, and the wait holds for the next round too.
    assert_eq!(github.asked().len(), 3);
    let mut round = backup.begin_round(&mut seen).unwrap();
    let _ = round.write(THEIRS, None, "one").unwrap();
    assert_eq!(clock.waits()[0], SECOND);
}

#[test]
fn only_the_notes_own_files_are_written() {
    let github = FakeGitHub::start();
    let backup = to(&github);
    let seen = &mut fresh();
    let mut round = backup.begin_round(seen).unwrap();
    github.asked();
    let large = "x".repeat(MAX_FILE_BYTES + 1);
    for (path, text) in [
        ("README.md", "x"),
        ("2026-12/2026-12-28.md", "x"),
        ("notes/pc-aaaaaaaa/2026-12/2026-12-32.md", "x"),
        ("notes/pc-aaaaaaaa/2026-12/../README.md", "x"),
        ("scribe/replacements.txt", "x"),
        (MINE, &large),
    ] {
        let error = one_file(round.write(path, None, text).unwrap_err());
        assert_eq!(error.error.code, "github_file_rejected", "{path}");
        assert_eq!(error.retry, None);
    }
    assert!(github.asked().is_empty());
}

/// Two devices write at the same time, to different files.
#[test]
fn a_write_that_met_another_devices_is_sent_again_three_times() {
    for known in [None, Some("before")] {
        for crossed in 0..=4 {
            let github = FakeGitHub::start();
            if let Some(text) = known {
                github.change(MINE, Some(text));
            }
            let sha = github.sha(MINE);
            github.cross_writes(crossed);
            let backup = to(&github);
            let (mut seen, clock) = seen();
            let mut round = backup.begin_round(&mut seen).unwrap();
            github.asked();
            let written = round.write(MINE, sha.as_deref(), "mine");
            let asked = github.asked();
            let count = |method: &str| asked.iter().filter(|a| a.starts_with(method)).count();
            let waits = clock.waits();
            // Longer than between any two writes, by chance.
            assert!(waits.iter().all(|wait| *wait == SECOND + APART / 4));
            if crossed <= SEND_AGAIN {
                assert_eq!(written.unwrap(), Written::Yes(github.sha(MINE).unwrap()));
                assert_eq!(github.text(MINE).unwrap(), "mine");
                assert_eq!(waits.len(), crossed as usize);
                assert_eq!(count("PUT "), crossed as usize + 1);
                assert_eq!(count("GET "), crossed as usize);
            } else {
                let error = one_file(written.unwrap_err());
                assert_eq!(error.retry, Some(Retry::Failed));
                assert_eq!(github.text(MINE).as_deref(), known);
                assert_eq!(count("PUT "), 4);
            }
        }
    }
}

/// The file itself is another one than the caller read: it may hold words
/// only it has.
#[test]
fn a_file_that_changed_there_is_never_written_over() {
    let github = FakeGitHub::start();
    github.change(MINE, Some("one"));
    let sha = github.sha(MINE).unwrap();
    let backup = to(&github);
    let seen = &mut fresh();
    let mut round = backup.begin_round(seen).unwrap();

    github.appears_before_write(MINE, "by hand");
    let written = round.write(MINE, Some(&sha), "two").unwrap();
    assert_eq!(written, Written::ChangedThere);
    assert_eq!(github.text(MINE).unwrap(), "by hand");
    // Not there as far as the caller knew.
    let written = round.write(MINE, None, "two").unwrap();
    assert_eq!(written, Written::ChangedThere);
    assert_eq!(github.text(MINE).unwrap(), "by hand");
    // Deleted there.
    github.change(MINE, None);
    let written = round.write(MINE, Some(&sha), "two").unwrap();
    assert_eq!(written, Written::ChangedThere);
    assert!(github.paths().is_empty());
}

/// GitHub took the file, but its answer never came.
#[test]
fn a_file_that_is_there_already_counts_as_written() {
    let github = FakeGitHub::start();
    let backup = to(&github);
    let seen = &mut fresh();
    let mut round = backup.begin_round(seen).unwrap();
    github.appears_before_write(MINE, "mine");
    let written = round.write(MINE, None, "mine").unwrap();
    assert_eq!(written, Written::Yes(github.sha(MINE).unwrap()));
}

/// What GitHub's answers to a write do to the round.
#[test]
fn an_answer_to_a_write_is_judged_as_in_todays_backup() {
    let secret = r#"{"message":"Repository rule violations found\n\nSecret detected in content"}"#;
    let rule = r#"{"message":"Repository rule violations found"}"#;
    let limit = r#"{"message":"You have exceeded a secondary rate limit."}"#;
    let failed = Some(Retry::Failed);
    for (status, body, goes_on, retry) in [
        (422, "{}", true, None),
        (413, "{}", true, None),
        (409, secret, true, None),
        // Taken, by an answer that does not say so.
        (200, "{}", true, failed),
        (200, "<html>", true, failed),
        (409, rule, false, None),
        (403, "{}", false, None),
        (404, "{}", false, None),
        (401, "{}", false, None),
        (500, "{}", false, failed),
        (403, limit, false, Some(Retry::Refused(None))),
    ] {
        let github = FakeGitHub::start();
        github.reject("PUT", MINE, status, body);
        let backup = to(&github);
        let seen = &mut fresh();
        let mut round = backup.begin_round(seen).unwrap();
        let error = round.write(MINE, None, "one").unwrap_err();
        let error = if goes_on {
            one_file(error)
        } else {
            the_end(error)
        };
        assert_eq!(error.retry, retry, "{status} {body}");
        assert_eq!(github.asked().len(), 3, "{status} {body}");
    }
}

/// Neither a write nor anything else, in this round or the next.
#[test]
fn nothing_is_asked_before_githubs_own_wait_is_over() {
    for (header, wait) in [(Some("90"), 90), (None, 60)] {
        let github = FakeGitHub::start();
        let backup = to(&github);
        let (mut seen, clock) = seen();
        let mut round = backup.begin_round(&mut seen).unwrap();
        let headers: Vec<_> = header
            .map(|value| ("Retry-After", value))
            .into_iter()
            .collect();
        github.refuse_after(1, 429, &headers, "{}");
        let _ = round.write(MINE, None, "one").unwrap();
        let error = the_end(round.write(THEIRS, None, "one").unwrap_err());
        assert_eq!(error.error.code, "github_rate_limited");
        let named = header.map(|_| Duration::from_secs(wait));
        assert_eq!(error.retry, Some(Retry::Refused(named)));

        github.accept_again();
        github.asked();
        clock.pass(Duration::from_secs(wait - 1));
        let error = the_end(round.write(THEIRS, None, "one").unwrap_err());
        assert_eq!(error.retry, Some(Retry::Refused(Some(SECOND))));
        // Also with another sign-in: the limit is the person's.
        let other = GitHubBackup::with_base("other", "alice", "notes", &github.base);
        let error = other.begin_round(&mut seen).err().unwrap();
        assert!(matches!(error.retry, Some(Retry::Refused(Some(_)))));
        assert!(github.asked().is_empty());

        clock.pass(SECOND);
        let mut round = backup.begin_round(&mut seen).unwrap();
        let _ = round.write(THEIRS, None, "one").unwrap();
        assert_eq!(github.paths().len(), 2);
    }
}

/// Turned off after any request of a round, nothing more is asked.
#[test]
fn a_round_stops_between_two_requests() {
    // The two questions, the list, a file, and a write that meets two others.
    const REQUESTS: usize = 2 + 1 + 1 + 5;
    let run = |allowed: usize| {
        let github = FakeGitHub::start();
        github.change(THEIRS, Some("theirs"));
        github.cross_writes(2);
        let left = Cell::new(allowed);
        // Asked once before each request.
        let wanted = || left.replace(left.get().saturating_sub(1)) > 0;
        let backup = to(&github).while_wanted(&wanted);
        let seen = &mut fresh();
        let result = (|| {
            let mut round = backup.begin_round(seen)?;
            let listing = round.list()?;
            round.read(&listing.files[0]).map_err(the_end)?;
            round.write(MINE, None, "mine").map_err(the_end)
        })();
        (result, github.asked().len(), github.paths().len())
    };
    for allowed in 0..REQUESTS {
        let (result, asked, _) = run(allowed);
        assert!(result.unwrap_err().is_stopped(), "{allowed}");
        assert_eq!(asked, allowed);
    }
    let (result, asked, files) = run(REQUESTS);
    assert!(matches!(result, Ok(Written::Yes(_))));
    // Theirs, mine, and the one that was written meanwhile.
    assert_eq!((asked, files), (REQUESTS, 3));
}

/// Not the repository, the token, a path, a word of a note or of GitHub's
/// answer, in any error; and nothing is logged.
#[test]
fn no_error_or_log_line_holds_anything_private() {
    crate::test_log::start();
    let path = "notes/pc-qzqzqzqz/2026-12/2026-12-28.md";
    let says = r#"{"message":"alice/zebranotes notes/pc-qzqzqzqz kitchen tap sekrit"}"#;
    let mut errors = Vec::new();
    let mut check = |base: &str, github: Option<&FakeGitHub>| {
        let backup = GitHubBackup::with_base("sekrit", "alice", "zebranotes", base);
        let seen = &mut fresh();
        let mut round = match backup.begin_round(seen) {
            Ok(round) => round,
            Err(error) => return errors.push(error),
        };
        match round.list() {
            Ok(listing) => {
                for file in &listing.files {
                    match round.read(file) {
                        Ok(_) => {}
                        Err(NoteFileError::Stop(error) | NoteFileError::File(error)) => {
                            errors.push(error)
                        }
                    }
                }
            }
            Err(error) => errors.push(error),
        }
        let sha = github.and_then(|github| github.sha(path));
        if let Err(NoteFileError::Stop(error) | NoteFileError::File(error)) =
            round.write(path, sha.as_deref(), "kitchen tap, now")
        {
            errors.push(error);
        }
    };

    let text = "Fix the kitchen tap.";
    let blob = format!("GET git/blobs/{}", blob_sha(text.as_bytes()));
    let put = format!("PUT contents/{path}");
    let get = format!("GET contents/{path}");
    for asked in ["GET ", "GET commits/HEAD", &blob, &put, &get] {
        for status in [200, 401, 403, 404, 409, 422, 429, 500] {
            let github = FakeGitHub::start();
            github.change(path, Some(text));
            github.answer_with(asked, status, says);
            if asked == get {
                github.cross_writes(1);
            }
            check(&github.base, Some(&github));
        }
    }
    let github = FakeGitHub::start();
    github.make_public(true);
    check(&github.base, Some(&github));
    let nobody = crate::note_analysis::test_unreachable::Unreachable::new();
    check(&nobody.endpoint(), None);

    assert!(errors.len() > 30, "{}", errors.len());
    for error in errors {
        let shown = format!("{error:?}");
        for private in [
            "alice", "zebra", "qzqz", "2026", "kitchen", "sekrit", "127.0",
        ] {
            assert!(!shown.contains(private), "{shown}");
        }
    }
    for private in ["zebranotes", "pc-qzqzqzqz", "kitchen tap", "sekrit"] {
        assert!(crate::test_log::lines_with(private).is_empty());
    }
}

/// Today's backup asks for what it asked for before notes were shared, and
/// never whether something changed.
#[test]
fn todays_backup_sends_the_same_requests_as_before() {
    let github = FakeGitHub::start();
    github.change(MINE, Some("another device's"));
    let backup = to(&github);
    let entry = |day: u32, text: &str| {
        let mut entry = Transcript::new_last_buffer(text, None, None, None).unwrap();
        entry.created_at = Utc.with_ymd_and_hms(2026, 6, day, 12, 0, 0).unwrap();
        entry.is_note = true;
        entry
    };
    let mut notes = vec![entry(10, "one"), entry(20, "two")];
    let days = &mut DaysSeen::default();
    let mut sync = |notes: &[Transcript]| {
        github.asked();
        backup.sync_notes(notes, &[], days).unwrap();
        github.asked()
    };
    assert_eq!(
        sync(&notes),
        [
            "GET ",
            "GET contents/2026-06/2026-06-20.md",
            "PUT contents/2026-06/2026-06-20.md",
            "GET contents/2026-06/2026-06-10.md",
            "PUT contents/2026-06/2026-06-10.md",
        ]
    );
    assert_eq!(sync(&notes), ["GET ", "GET git/trees/HEAD?recursive=1"]);
    notes.push(entry(20, "three"));
    // One day is unchanged, and for one no list is asked for.
    assert_eq!(
        sync(&notes),
        [
            "GET ",
            "GET contents/2026-06/2026-06-20.md",
            "PUT contents/2026-06/2026-06-20.md",
            "GET contents/2026-06/2026-06-10.md",
        ]
    );
    backup
        .sync_file("scribe/replacements.txt", days, |_| Some("a -> b".into()))
        .unwrap();
    assert_eq!(
        github.asked(),
        [
            "GET ",
            "GET contents/scribe/replacements.txt",
            "PUT contents/scribe/replacements.txt",
        ]
    );
    assert_eq!(github.unchanged(), 0);
    assert_eq!(github.text(MINE).unwrap(), "another device's");
}

#[test]
fn the_real_clocks_chance_stays_within_its_limit() {
    let clock = RealClock;
    let waits: Vec<Duration> = (0..200).map(|_| clock.random(APART)).collect();
    assert!(waits.iter().all(|wait| *wait <= APART));
    assert!(waits.iter().any(|wait| *wait != waits[0]));
}
