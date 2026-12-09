use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use scribe_core::error::CommandError;

use super::TranscribeController;
use super::engine::{FileText, TranscribeEngine};
use super::fixtures::{FixtureTranscribe, LATENCY_MS, PATH, TEXT};
use super::model::{TranscribeModel, readable_ms};

const WAIT: Duration = Duration::from_secs(10);

fn done() -> FileText {
    FileText {
        text: "Hello there.".into(),
        latency_ms: 1500,
    }
}

#[test]
fn today_s_capture_uses_the_fixture_s_invented_file() {
    // gallery/web/transcribe-scenes.mjs feeds today's page the same path,
    // text and time, so the two pictures show the same page.
    let scenes = include_str!("../../../gallery/web/transcribe-scenes.mjs");
    assert!(scenes.contains(&format!("String.raw`{PATH}`")));
    assert!(scenes.contains(&format!("\"{TEXT}\"")));
    assert!(scenes.contains(&format!("LATENCY_MS = {LATENCY_MS};")));
}

#[test]
fn durations_read_as_today() {
    assert_eq!(readable_ms(0), "0 s");
    assert_eq!(readable_ms(3200), "3.2 s");
    assert_eq!(readable_ms(3000), "3 s");
    assert_eq!(readable_ms(59_960), "60 s");
    assert_eq!(readable_ms(60_000), "1 min");
    assert_eq!(readable_ms(125_400), "2 min 5 s");
}

/// The line a refused transcription shows: what the model puts in its
/// error line for the engine's answer.
fn error_line(error: CommandError) -> Option<String> {
    let mut model = TranscribeModel::default();
    model.edit("a.wav");
    model.start();
    model.finished("a.wav".into(), Err(error));
    model.error
}

#[test]
fn errors_read_as_today() {
    // The shell's one table of today's friendly sentences, used here too.
    for (code, text) in crate::friendly_error::FRIENDLY {
        assert_eq!(
            error_line(CommandError::new(code, "engine words")).as_deref(),
            Some(text),
            "{code}"
        );
    }
    assert!(
        error_line(CommandError::new("missing_whisper_executable", "x"))
            .unwrap()
            .contains("resources/bin/windows/whisper-cli.exe")
    );
    // Else the engine's own words (a missing file, ffmpeg), else the code.
    let missing = CommandError::new(
        "file_not_found",
        "No file found at C:\\a.wav. Check the path and try again.",
    );
    assert_eq!(error_line(missing.clone()), Some(missing.message));
    let ffmpeg = CommandError::new(
        "ffmpeg_required",
        "This file format needs ffmpeg to decode. Install ffmpeg and add it to PATH, or provide a WAV, MP3, FLAC, or OGG file.",
    );
    assert_eq!(error_line(ffmpeg.clone()), Some(ffmpeg.message));
    assert_eq!(
        error_line(CommandError::new("odd", "")).as_deref(),
        Some("odd")
    );
}

#[test]
fn transcribe_waits_for_a_path_and_for_the_one_running() {
    let mut model = TranscribeModel::default();
    assert!(!model.can_start());
    assert_eq!(model.start(), None, "nothing typed");
    model.edit("   ");
    assert_eq!(model.start(), None, "only spaces");
    model.edit("  C:\\clip.wav ");
    assert!(model.can_start());
    assert_eq!(model.start().as_deref(), Some("C:\\clip.wav"), "trimmed");
    assert!(model.busy);
    assert!(!model.can_start());
    assert_eq!(model.start(), None, "a second while one runs");
    model.finished("C:\\clip.wav".into(), Ok(done()));
    assert!(!model.busy);
    assert_eq!(model.result, Some(done()));
    assert_eq!(model.result_path, "C:\\clip.wav");
}

#[test]
fn a_new_transcription_clears_the_last_one() {
    let mut model = TranscribeModel::default();
    model.edit("a.wav");
    model.start();
    model.finished("a.wav".into(), Ok(done()));
    let (generation, _) = model.copy().unwrap();
    model.copied(generation, Ok(()));
    let (generation, ..) = model.save().unwrap();
    model.saved(generation, Ok("a.wav.txt".into()));
    assert!(model.copied);
    assert_eq!(model.saved_path.as_deref(), Some("a.wav.txt"));
    model.edit("b.wav");
    model.start();
    assert_eq!(model.result, None);
    assert!(!model.copied);
    assert_eq!(model.saved_path, None);
    assert_eq!(model.error, None);
    model.finished(
        "b.wav".into(),
        Err(CommandError::new(
            "file_not_found",
            "No file found at b.wav.",
        )),
    );
    assert_eq!(model.error.as_deref(), Some("No file found at b.wav."));
    assert_eq!(model.result, None);
}

#[test]
fn save_writes_beside_the_result_s_file_even_after_the_field_changed() {
    let mut model = TranscribeModel::default();
    assert_eq!(model.save(), None, "no result yet");
    model.edit("a.wav");
    model.start();
    model.finished("a.wav".into(), Ok(done()));
    model.edit("something else");
    assert_eq!(
        model.save(),
        Some((1, "a.wav".to_string(), "Hello there.".to_string()))
    );
    assert!(model.saving);
    assert_eq!(model.save(), None, "a second while one saves");
    model.saved(
        1,
        Err(CommandError::new(
            "save_text_failed",
            "Could not write a.wav.txt. Access is denied.",
        )),
    );
    assert!(!model.saving);
    assert_eq!(
        model.error.as_deref(),
        Some("Could not write a.wav.txt. Access is denied.")
    );
    // The next save clears the line.
    model.save();
    assert_eq!(model.error, None);
}

#[test]
fn the_controller_transcribes_copies_and_saves_through_the_engine() {
    let engine = Arc::new(FixtureTranscribe::new(None));
    let page = TranscribeController::new(engine.clone());
    page.start();
    assert!(page.wait_idle(WAIT));
    assert!(engine.calls().is_empty(), "nothing typed, nothing asked");

    page.edit(&format!("  {PATH}  "));
    page.start();
    assert!(page.wait_idle(WAIT));
    assert_eq!(engine.calls(), vec!["transcribe fixture path"]);
    let model = page.model();
    assert_eq!(model.result.as_ref().map(|r| r.text.as_str()), Some(TEXT));
    assert_eq!(model.result.map(|r| r.latency_ms), Some(LATENCY_MS));

    page.copy();
    assert!(page.wait_idle(WAIT));
    assert!(page.model().copied);
    page.save();
    assert!(page.wait_idle(WAIT));
    assert_eq!(
        page.model().saved_path.as_deref(),
        Some(format!("{PATH}.txt").as_str())
    );

    engine.fail_next(
        "ffmpeg_required",
        "This file format needs ffmpeg to decode.",
    );
    page.start();
    assert!(page.wait_idle(WAIT));
    assert_eq!(
        page.model().error.as_deref(),
        Some("This file format needs ffmpeg to decode.")
    );
}

/// The page's transcribe, copy and save threads write the journal at once
/// by design: each line must still be whole, never two calls on one line.
#[test]
fn the_fixture_s_journal_keeps_each_call_on_its_own_line_when_threads_write_at_once() {
    let folder = tempfile::tempdir().unwrap();
    let journal = folder.path().join("transcribe-calls.txt");
    let engine = Arc::new(FixtureTranscribe::new(Some(journal.clone())));
    const THREADS: usize = 8;
    const EACH: usize = 300;
    let start = Arc::new(std::sync::Barrier::new(THREADS));
    let workers: Vec<_> = (0..THREADS)
        .map(|i| {
            let engine = engine.clone();
            let start = start.clone();
            std::thread::spawn(move || {
                start.wait();
                for _ in 0..EACH {
                    match i % 3 {
                        0 => engine.copy_text("abc").unwrap(),
                        1 => drop(engine.save_text(PATH, "abcd").unwrap()),
                        _ => drop(engine.transcribe("a.wav").unwrap()),
                    }
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    let written = std::fs::read_to_string(&journal).unwrap();
    let lines: Vec<&str> = written.lines().collect();
    assert_eq!(lines.len(), THREADS * EACH, "one line per call");
    let whole = [
        "copy 3 characters",
        "save fixture path, 4 characters",
        "transcribe other path",
    ];
    let broken: Vec<&&str> = lines.iter().filter(|l| !whole.contains(l)).collect();
    assert!(broken.is_empty(), "lines that are not one call: {broken:?}");
    assert_eq!(
        engine.calls().join("\n") + "\n",
        written,
        "the journal is in the order of the calls"
    );
}

#[test]
fn the_fixture_s_journal_names_no_path_and_no_text() {
    let folder = tempfile::tempdir().unwrap();
    let journal = folder.path().join("transcribe-calls.txt");
    let engine = Arc::new(FixtureTranscribe::new(Some(journal.clone())));
    let page = TranscribeController::new(engine);
    let other = r"C:\Users\someone\Private\interview.wav";
    for path in [PATH, other] {
        page.edit(path);
        page.start();
        assert!(page.wait_idle(WAIT));
        page.copy();
        assert!(page.wait_idle(WAIT));
        page.save();
        assert!(page.wait_idle(WAIT));
    }
    let written = std::fs::read_to_string(&journal).unwrap();
    let characters = TEXT.chars().count();
    assert_eq!(
        written,
        format!(
            "transcribe fixture path\ncopy {characters} characters\n\
             save fixture path, {characters} characters\n\
             transcribe other path\ncopy {characters} characters\n\
             save other path, {characters} characters\n"
        )
    );
    assert!(!written.contains("Users"));
    assert!(!written.contains("kite"));
}

/// An engine whose clipboard write waits until let go, to show that a held
/// call holds up nothing else.
struct SlowClipboard {
    inner: FixtureTranscribe,
    held: Mutex<bool>,
    let_go: Condvar,
}

impl TranscribeEngine for SlowClipboard {
    fn transcribe(&self, path: &str) -> Result<FileText, CommandError> {
        self.inner.transcribe(path)
    }
    fn save_text(&self, path: &str, text: &str) -> Result<String, CommandError> {
        self.inner.save_text(path, text)
    }
    fn copy_text(&self, text: &str) -> Result<(), CommandError> {
        let mut held = self.held.lock().unwrap();
        while *held {
            held = self.let_go.wait(held).unwrap();
        }
        self.inner.copy_text(text)
    }
}

#[test]
fn a_held_clipboard_does_not_hold_up_a_save_or_a_transcription() {
    let engine = Arc::new(SlowClipboard {
        inner: FixtureTranscribe::new(None),
        held: Mutex::new(true),
        let_go: Condvar::new(),
    });
    let page = TranscribeController::new(engine.clone());
    page.edit("a.wav");
    page.start();
    assert!(page.wait_idle(WAIT));
    page.copy();
    page.save();
    page.edit("b.wav");
    page.start();
    // The save and the second transcription answer while Copy still waits.
    let deadline = std::time::Instant::now() + WAIT;
    while page.model().busy || page.model().saving {
        assert!(
            std::time::Instant::now() < deadline,
            "held up by the clipboard"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!page.model().copied);
    let transcriptions = engine
        .inner
        .calls()
        .iter()
        .filter(|call| call.starts_with("transcribe "))
        .count();
    assert_eq!(transcriptions, 2, "the second transcription answered");
    *engine.held.lock().unwrap() = false;
    engine.let_go.notify_all();
    assert!(page.wait_idle(WAIT));
}

/// An engine that panics in the calls named, to show that a job that
/// panics still answers the page.
struct Panicking {
    inner: FixtureTranscribe,
    transcribe: bool,
    copy: bool,
    save: bool,
}

impl TranscribeEngine for Panicking {
    fn transcribe(&self, path: &str) -> Result<FileText, CommandError> {
        assert!(!self.transcribe, "a test engine's transcription panicked");
        self.inner.transcribe(path)
    }
    fn save_text(&self, path: &str, text: &str) -> Result<String, CommandError> {
        assert!(!self.save, "a test engine's save panicked");
        self.inner.save_text(path, text)
    }
    fn copy_text(&self, text: &str) -> Result<(), CommandError> {
        assert!(!self.copy, "a test engine's copy panicked");
        self.inner.copy_text(text)
    }
}

#[test]
fn a_transcription_that_panics_ends_with_an_error_and_the_page_can_go_again() {
    let page = TranscribeController::new(Arc::new(Panicking {
        inner: FixtureTranscribe::new(None),
        transcribe: true,
        copy: false,
        save: false,
    }));
    page.edit("a.wav");
    page.start();
    assert!(
        page.wait_idle(WAIT),
        "the panicked job still counts as done"
    );
    let model = page.model();
    assert!(!model.busy, "Transcribe is back");
    assert_eq!(
        model.error.as_deref(),
        Some("Transcribing the file stopped unexpectedly. Try again.")
    );
    assert!(model.can_start(), "a second try can start");
}

#[test]
fn a_copy_or_a_save_that_panics_ends_with_an_error_and_saving_ends() {
    let page = TranscribeController::new(Arc::new(Panicking {
        inner: FixtureTranscribe::new(None),
        transcribe: false,
        copy: true,
        save: true,
    }));
    page.edit("a.wav");
    page.start();
    assert!(page.wait_idle(WAIT));
    page.copy();
    assert!(
        page.wait_idle(WAIT),
        "the panicked copy still counts as done"
    );
    assert!(!page.model().copied);
    assert_eq!(
        page.model().error.as_deref(),
        Some("Copying stopped unexpectedly. Try again.")
    );
    page.save();
    assert!(
        page.wait_idle(WAIT),
        "the panicked save still counts as done"
    );
    let model = page.model();
    assert!(!model.saving, "Save is back");
    assert_eq!(model.saved_path, None);
    assert_eq!(
        model.error.as_deref(),
        Some("Saving the text stopped unexpectedly. Try again.")
    );
    assert!(model.result.is_some(), "the result stays");
}

/// Copy result A, start B, B finishes, then the held Copy of A answers:
/// "Copied" must not show on B, whose text is not on the clipboard.
#[test]
fn a_late_copy_answer_does_not_land_on_a_newer_result() {
    let engine = Arc::new(SlowClipboard {
        inner: FixtureTranscribe::new(None),
        held: Mutex::new(true),
        let_go: Condvar::new(),
    });
    let page = TranscribeController::new(engine.clone());
    page.edit("a.wav");
    page.start();
    assert!(page.wait_idle(WAIT));
    page.copy();
    page.edit("b.wav");
    page.start();
    let deadline = std::time::Instant::now() + WAIT;
    while page.model().busy {
        assert!(std::time::Instant::now() < deadline, "B never finished");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(page.model().result_path, "b.wav");
    *engine.held.lock().unwrap() = false;
    engine.let_go.notify_all();
    assert!(page.wait_idle(WAIT));
    assert!(
        engine.inner.calls().iter().any(|c| c.starts_with("copy ")),
        "A's copy reached the clipboard"
    );
    assert!(!page.model().copied, "B shows no Copied");
    // A copy of B itself still says so.
    page.copy();
    assert!(page.wait_idle(WAIT));
    assert!(page.model().copied);
}

/// An engine whose save waits until let go.
struct SlowSave {
    inner: FixtureTranscribe,
    held: Mutex<bool>,
    let_go: Condvar,
}

impl TranscribeEngine for SlowSave {
    fn transcribe(&self, path: &str) -> Result<FileText, CommandError> {
        self.inner.transcribe(path)
    }
    fn save_text(&self, path: &str, text: &str) -> Result<String, CommandError> {
        let mut held = self.held.lock().unwrap();
        while *held {
            held = self.let_go.wait(held).unwrap();
        }
        self.inner.save_text(path, text)
    }
    fn copy_text(&self, text: &str) -> Result<(), CommandError> {
        self.inner.copy_text(text)
    }
}

/// Save result A, start B, B finishes, then the held Save of A answers:
/// "Saved to a.wav.txt" must not show beside B, and B can be saved.
#[test]
fn a_late_save_answer_does_not_land_on_a_newer_result() {
    let engine = Arc::new(SlowSave {
        inner: FixtureTranscribe::new(None),
        held: Mutex::new(true),
        let_go: Condvar::new(),
    });
    let page = TranscribeController::new(engine.clone());
    page.edit("a.wav");
    page.start();
    assert!(page.wait_idle(WAIT));
    page.save();
    assert!(page.model().saving);
    page.edit("b.wav");
    page.start();
    let deadline = std::time::Instant::now() + WAIT;
    while page.model().busy {
        assert!(std::time::Instant::now() < deadline, "B never finished");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        !page.model().saving,
        "B's Save is ready (its write would queue behind A's)"
    );
    *engine.held.lock().unwrap() = false;
    engine.let_go.notify_all();
    assert!(page.wait_idle(WAIT));
    assert!(
        engine.inner.calls().iter().any(|c| c.starts_with("save ")),
        "A's save reached the engine"
    );
    assert_eq!(page.model().saved_path, None, "B shows no Saved to");
    page.save();
    assert!(page.wait_idle(WAIT));
    assert_eq!(page.model().saved_path.as_deref(), Some("b.wav.txt"));
}

/// An engine whose saves wait until let go, counting how many write at once.
struct CountedSave {
    inner: FixtureTranscribe,
    held: Mutex<bool>,
    let_go: Condvar,
    writing: Mutex<(usize, usize)>,
}

impl TranscribeEngine for CountedSave {
    fn transcribe(&self, path: &str) -> Result<FileText, CommandError> {
        self.inner.transcribe(path)
    }
    fn save_text(&self, path: &str, text: &str) -> Result<String, CommandError> {
        {
            let mut writing = self.writing.lock().unwrap();
            writing.0 += 1;
            writing.1 = writing.1.max(writing.0);
        }
        {
            let mut held = self.held.lock().unwrap();
            while *held {
                held = self.let_go.wait(held).unwrap();
            }
        }
        let answer = self.inner.save_text(path, text);
        self.writing.lock().unwrap().0 -= 1;
        answer
    }
    fn copy_text(&self, text: &str) -> Result<(), CommandError> {
        self.inner.copy_text(text)
    }
}

/// The same file transcribed twice, each result saved: the second save
/// writes the same `<file>.txt`, so it must wait for the first, or two
/// truncate-then-write calls overlap and a longer text's tail can stay.
#[test]
fn saves_write_one_at_a_time() {
    let engine = Arc::new(CountedSave {
        inner: FixtureTranscribe::new(None),
        held: Mutex::new(true),
        let_go: Condvar::new(),
        writing: Mutex::new((0, 0)),
    });
    let page = TranscribeController::new(engine.clone());
    page.edit("a.wav");
    page.start();
    assert!(page.wait_idle(WAIT));
    page.save();
    page.start();
    let deadline = std::time::Instant::now() + WAIT;
    while page.model().busy {
        assert!(std::time::Instant::now() < deadline, "B never finished");
        std::thread::sleep(Duration::from_millis(5));
    }
    page.save();
    // A "never" is watched for a bounded while: with A's save held, a
    // second writer shows up at once when saves overlap (it did, before
    // the page took them one at a time), and never when they do not.
    let watch = std::time::Instant::now() + Duration::from_millis(500);
    while std::time::Instant::now() < watch && engine.writing.lock().unwrap().0 < 2 {
        std::thread::sleep(Duration::from_millis(5));
    }
    *engine.held.lock().unwrap() = false;
    engine.let_go.notify_all();
    assert!(page.wait_idle(WAIT));
    assert_eq!(
        engine
            .inner
            .calls()
            .iter()
            .filter(|c| c.starts_with("save"))
            .count(),
        2,
        "both saves were written"
    );
    assert_eq!(engine.writing.lock().unwrap().1, 1, "never two at once");
    assert_eq!(page.model().saved_path.as_deref(), Some("a.wav.txt"));
}

#[test]
fn a_transcription_outlives_every_handle_but_its_own() {
    let engine = Arc::new(FixtureTranscribe::new(None));
    engine.hold();
    let page = TranscribeController::new(engine.clone());
    let weak = page.downgrade();
    page.edit("a.wav");
    page.start();
    assert!(page.model().busy);
    // The window's handle goes; the running job keeps the state.
    drop(page);
    let held = weak.upgrade().expect("the job holds the page's state");
    engine.release();
    assert!(held.wait_idle(WAIT));
    assert_eq!(
        held.model().result.map(|r| r.text),
        Some(TEXT.to_string()),
        "the answer reached the state"
    );
}

#[test]
fn a_proof_run_s_requests_drive_the_page_and_its_fixture() {
    use super::show::proof_request;
    let engine = Arc::new(FixtureTranscribe::new(None));
    let page = TranscribeController::new(engine.clone());
    let ask = |words: &str| {
        let words: Vec<&str> = words.split_whitespace().collect();
        proof_request(Some(&page), &engine, &words);
    };
    // The look's busy scene: a path typed, held while it runs.
    ask("hold on");
    ask(&format!("path {PATH}"));
    ask("start");
    assert_eq!(page.model().path, PATH);
    assert!(page.model().busy);
    // Done, then Copy and Save.
    ask("hold off");
    assert!(page.wait_idle(WAIT));
    assert_eq!(page.model().result.map(|r| r.text), Some(TEXT.to_string()));
    ask("copy");
    assert!(page.wait_idle(WAIT));
    ask("save");
    assert!(page.wait_idle(WAIT));
    assert!(page.model().copied);
    assert_eq!(
        page.model().saved_path.as_deref(),
        Some(format!("{PATH}.txt").as_str())
    );
    // A refusal in the engine's words, which keep their spaces.
    ask("fail ffmpeg_required This file format needs ffmpeg to decode.");
    ask("start");
    assert!(page.wait_idle(WAIT));
    assert_eq!(
        page.model().error.as_deref(),
        Some("This file format needs ffmpeg to decode.")
    );
    // Before the page opens there is no page to drive, and nothing breaks.
    proof_request(None, &engine, &["start"]);
}
