//! The Words page's real engine (`CoreWords`) on the real engine started
//! headless in a temporary folder, as `main` starts it: the settings read,
//! each of the four settings the page saves read back, adding (and adding
//! again) and removing on the real replacements.txt, the file read again
//! after another program wrote it, and the same saves through
//! `WordsController` end to end. Every call that takes the engine's locks
//! runs under a deadline, so a lock taken twice fails the test instead of
//! hanging it. The commands that reach the system (the clipboard, the file
//! picker, opening an editor) are left to the Windows proof.

use std::sync::{Arc, mpsc};
use std::time::Duration;

use scribe_core::{core::Core, host::Flavor, text_replace::TextReplacement};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::words::{
        WordsController,
        engine::{CoreWords, Patch, WordsEngine},
    },
    shutdown::EngineShutdown,
    state::ShellState,
};

/// Long enough for a slow runner, short enough that a deadlock fails.
const DEADLINE: Duration = Duration::from_secs(30);

fn row(from: &str, to: &str) -> TextReplacement {
    TextReplacement {
        from: from.into(),
        to: to.into(),
    }
}

/// Runs `body` on a thread named `name` and gives its answer, or fails the
/// test when it has not answered by the deadline.
fn within<T: Send + 'static>(name: &str, body: impl FnOnce() -> T + Send + 'static) -> T {
    let (send, receive) = mpsc::channel();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let _ = send.send(body());
        })
        .expect("the thread starts");
    receive.recv_timeout(DEADLINE).unwrap_or_else(|_| {
        panic!("{name} did not answer within {DEADLINE:?}: a lock taken twice?")
    })
}

fn start(root: &std::path::Path) -> Core {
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
    engine::start(host).expect("the engine starts")
}

#[test]
fn the_page_runs_on_the_real_engine() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path());
    let page = Arc::new(CoreWords(core.clone()));

    // The settings as stored, read back after each of the four saves.
    let words = page.clone();
    let first = within("words", move || words.settings()).unwrap();
    let patches = [
        Patch::Vocabulary("Tauri, Claude, worktree".into()),
        Patch::FillerOn(!first.filler_on),
        Patch::FillerWords(vec!["um".into(), "you know".into()]),
        Patch::Pause(900),
    ];
    for patch in patches {
        let words = page.clone();
        let saved = patch.clone();
        // On a thread named as the page's own, as the page runs it.
        let answer = within("words", move || words.patch(&saved)).unwrap();
        let words = page.clone();
        let read = within("words", move || words.settings()).unwrap();
        assert_eq!(answer, read, "{patch:?}: the answer is what is stored");
        match &patch {
            Patch::Vocabulary(text) => assert_eq!(&read.vocabulary, text),
            Patch::FillerOn(on) => assert_eq!(read.filler_on, *on),
            Patch::FillerWords(list) => assert_eq!(&read.filler_words, list),
            Patch::Pause(ms) => assert_eq!(read.pause_ms, *ms),
        }
    }
    // A pause out of range is refused and nothing changes.
    let words = page.clone();
    assert!(within("words", move || words.patch(&Patch::Pause(5))).is_err());
    let words = page.clone();
    assert_eq!(
        within("words", move || words.settings()).unwrap().pause_ms,
        900
    );

    // replacements.txt: add, add the same heard phrase again, remove.
    let words = page.clone();
    let before = within("words", move || words.replacements()).unwrap();
    let file = before.path.clone();
    let rows = before.rows.len();
    let words = page.clone();
    let added = within("words", move || {
        words.add(&[row("get hub", "GitHub"), row("clawed", "Claude")])
    })
    .unwrap();
    assert_eq!((added.added, added.duplicates), (2, 0));
    assert_eq!(added.info.rows.len(), rows + 2);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("get hub -> GitHub"), "{text}");
    let words = page.clone();
    let again = within("words", move || words.add(&[row("GET HUB", "Git Hub")])).unwrap();
    assert_eq!((again.added, again.duplicates), (0, 1));
    let words = page.clone();
    let removed = within("words", move || words.remove(&row("clawed", "Claude"))).unwrap();
    assert_eq!(removed.rows.len(), rows + 1);
    assert!(
        !std::fs::read_to_string(&file)
            .unwrap()
            .contains("clawed -> Claude")
    );

    // Another program writes the file: the next read has its rows and the
    // line it cannot read.
    std::fs::write(&file, "super base -> Supabase\nnot a replacement\n").unwrap();
    let words = page.clone();
    let current = within("words", move || words.replacements()).unwrap();
    assert_eq!(current.rows, vec![row("super base", "Supabase")]);
    assert_eq!(current.skipped_lines, vec![2]);

    // A file that cannot be read (a folder stands in for one another
    // program holds) is not an empty list: the page says so and keeps its
    // rows, an add is refused and the file is left alone, and the words go
    // once it reads again.
    let aside = std::path::Path::new(&file).with_file_name("aside.txt");
    let (path, controller_engine) = (std::path::PathBuf::from(&file), page.clone());
    within("words-unread", move || {
        let controller = WordsController::new(controller_engine);
        controller.start();
        controller.wait_idle();
        std::fs::rename(&path, &aside).unwrap();
        std::fs::create_dir(&path).unwrap();
        controller.refresh_replacements();
        controller.wait_idle();
        let view = controller.model().view();
        assert_eq!(view.count, "1", "the rows stay");
        let error = view.replacements_error.expect("the page says so");
        assert!(
            error.starts_with("Could not read replacements.txt"),
            "{error}"
        );
        controller.edit_heard("new");
        controller.edit_written("New");
        controller.add_one();
        controller.wait_idle();
        let error = controller.model().replacements_error.unwrap();
        assert!(error.contains("nothing was changed"), "{error}");
        std::fs::remove_dir(&path).unwrap();
        std::fs::rename(&aside, &path).unwrap();
        controller.refresh_replacements();
        controller.wait_idle();
        assert_eq!(controller.model().view().count, "1");
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .starts_with("super base -> Supabase")
        );
        controller.close();
        controller.wait_idle();
    });

    // The same through the page's controller, end to end: it opens, saves
    // what was typed when left, and what was typed when it closes.
    let controller_engine: Arc<dyn WordsEngine> = page.clone();
    let words = within("words-controller", move || {
        let controller = WordsController::new(controller_engine);
        controller.start();
        controller.wait_idle();
        let opened = controller.model();
        controller.edit_vocabulary("Codex, Gemini");
        controller.leave_vocabulary();
        controller.wait_idle();
        controller.edit_filler_words("um, uh");
        controller.close();
        controller.wait_idle();
        (opened, controller.model())
    });
    let (opened, left) = words;
    assert!(opened.loaded);
    assert_eq!(opened.vocabulary, "Tauri, Claude, worktree");
    assert_eq!(opened.view().count, "1");
    assert_eq!(left.error, None);
    let words = page.clone();
    let stored = within("words", move || words.settings()).unwrap();
    assert_eq!(stored.vocabulary, "Codex, Gemini");
    assert_eq!(stored.filler_words, ["um", "uh"]);

    let shutdown = EngineShutdown::new(move || core.shutdown());
    let _ = shutdown.run("test");
}
