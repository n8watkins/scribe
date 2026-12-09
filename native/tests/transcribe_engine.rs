//! The Transcribe a file page's real engine (`CoreTranscribe`) on the real
//! engine started headless in a temporary folder, as `main` starts it: it
//! runs the engine's own `file_transcribe`, so a path with no file gives
//! today's words, a file with no speech model gives today's model error
//! (no model is downloaded here), Save writes `<file>.txt` beside the file,
//! and nothing reaches the history. A real transcription and the clipboard
//! are left to the Windows proof; no real recording is used.

use std::sync::Arc;

use scribe_core::{core::CoreCell, host::Flavor};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::{
        history::player::tone_wav,
        transcribe::{
            engine::{CoreTranscribe, TranscribeEngine},
            model::error_text,
        },
    },
    shutdown::EngineShutdown,
    state::ShellState,
};

#[test]
fn the_page_runs_on_the_real_engine() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let host = Arc::new(
        NativeHost::new(
            Folders::under(root).paths(),
            Flavor::Dev,
            Arc::new(ShellState::new()),
            Box::new(NoWindow),
            false,
        )
        .unwrap(),
    );
    let core = engine::start(host).expect("the engine starts");
    // Before the shell hands the engine over: a sentence, not a hang.
    let early = CoreTranscribe::new(CoreCell::new());
    assert_eq!(
        early.transcribe("a.wav").unwrap_err().code,
        "engine_starting"
    );
    let cell = CoreCell::new();
    cell.fill(&core);
    let page = CoreTranscribe::new(cell);

    // No file there (and a folder is no file): today's sentence.
    let missing = root.join("missing.wav");
    let error = page
        .transcribe(&format!("  {}  ", missing.display()))
        .unwrap_err();
    assert_eq!(error.code, "file_not_found");
    assert_eq!(
        error_text(&error),
        format!(
            "No file found at {}. Check the path and try again.",
            missing.display()
        )
    );
    assert_eq!(
        page.transcribe(&root.display().to_string())
            .unwrap_err()
            .code,
        "file_not_found"
    );

    // A short generated tone: with no model downloaded, today's model error.
    let clip = root.join("tone.wav");
    std::fs::write(&clip, tone_wav(0.25)).unwrap();
    let error = page.transcribe(&clip.display().to_string()).unwrap_err();
    assert_eq!(error.code, "whisper_model_missing", "{}", error.message);
    assert_eq!(
        error_text(&error),
        "The selected speech model is missing. Re-download the model or choose another downloaded model."
    );

    // Save writes beside the file, the source untouched.
    let written = page
        .save_text(&clip.display().to_string(), "Invented words.")
        .unwrap();
    assert_eq!(std::path::Path::new(&written), root.join("tone.wav.txt"));
    assert_eq!(
        std::fs::read_to_string(&written).unwrap(),
        "Invented words."
    );
    assert_eq!(std::fs::read(&clip).unwrap(), tone_wav(0.25));
    // A second save writes over the first, as today's does, with no question.
    page.save_text(&clip.display().to_string(), "Newer words.")
        .unwrap();
    assert_eq!(std::fs::read_to_string(&written).unwrap(), "Newer words.");

    // A path pasted in quotes (Explorer's "Copy as path"), with the spaces
    // a paste brings: the engine finds the file (its model error, not "No
    // file found") and saves beside it, not beside a quoted name.
    let quoted = format!(" \"{}\" ", clip.display());
    let error = page.transcribe(&quoted).unwrap_err();
    assert_eq!(error.code, "whisper_model_missing", "{}", error.message);
    let from_quoted = page.save_text(&quoted, "Quoted words.").unwrap();
    assert_eq!(
        std::path::Path::new(&from_quoted),
        root.join("tone.wav.txt")
    );
    assert_eq!(std::fs::read_to_string(&written).unwrap(), "Quoted words.");

    // Nothing went to the history.
    let db = core.backend().db().unwrap();
    assert_eq!(db.list_recent_transcripts(10).unwrap().len(), 0);
    drop(db);

    let shutdown = EngineShutdown::new(move || core.shutdown());
    let _ = shutdown.run("test");
    drop(shutdown);

    // The page holds the engine weakly: once the shell has let it go, a
    // transcription says Scribe is closing.
    assert_eq!(
        page.transcribe(&clip.display().to_string())
            .unwrap_err()
            .code,
        "engine_stopped"
    );
}
