//! The Assistants page's real engine (`CoreAssistants`) on the real engine
//! started headless in a temporary folder, as `main` starts it: adding one,
//! its levels, a new key, what it did, undoing the notes it saved (one that
//! GitHub has not seen, one that it has, one that is gone) and
//! disconnecting it. Nothing is copied: the clipboard is not a test's.

use std::sync::Arc;

use chrono::{DateTime, TimeDelta, Utc};
use scribe_core::{
    assistants::{Action, Level, NOTE_BACKUP_WAIT},
    core::Core,
    host::Flavor,
    sync_history::{GitHubSyncActivity, SyncOutcome, SyncSource},
    transcript::Transcript,
};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::assistants::{
        engine::{AssistantsEngine, CoreAssistants, Undone, What},
        setup::Kind,
    },
    shutdown::EngineShutdown,
    state::ShellState,
};

/// A note `key`'s assistant saves at `at`, with its line in the activity.
fn save_note(core: &Core, key: &str, at: DateTime<Utc>, text: &str) -> String {
    let db = core.backend().db().unwrap();
    let access = db.assistant_access(key, at, Utc).unwrap().unwrap();
    let saved = access.save_note(text).unwrap().unwrap();
    let assistant = access.assistant().id.clone();
    db.add_assistant_activity(
        &assistant,
        at,
        Action::SavedNote,
        1,
        None,
        Some(&saved.note.id),
    )
    .unwrap();
    saved.note.id
}

#[test]
fn the_page_s_calls_do_what_they_say_on_the_real_engine() {
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(ShellState::new());
    let host = Arc::new(
        NativeHost::new(
            Folders::under(dir.path()).paths(),
            Flavor::Dev,
            state.clone(),
            Box::new(NoWindow),
            false,
        )
        .unwrap(),
    );
    assert_eq!(state.assistant_copy(), None);
    let core = engine::start(host).expect("the engine starts");
    // A test copy never hands out the installed Scribe's name.
    let copy = state.assistant_copy().expect("the copy's name");
    assert_ne!(copy, "com.natkins.scribe");
    assert!(
        copy.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)),
        "{copy} fits in SCRIBE_ASSISTANT_COPY as it is"
    );
    let page = CoreAssistants {
        core: core.clone(),
        copy,
    };

    let empty = page.read(50).unwrap();
    assert!(empty.assistants.is_empty() && empty.activity.is_empty());
    assert!(!empty.more && !empty.unreachable);
    assert_eq!(page.oldest(What::Dictations).unwrap(), None);
    assert_eq!(page.oldest(What::Notes).unwrap(), None);
    // Nothing is added when no setup could work: this test's own folder has
    // no scribe-mcp.exe.
    assert_eq!(
        page.can_set_up(Kind::ClaudeCode).unwrap_err().code,
        "assistant_program_missing"
    );

    let (id, key) = page.add("Invented helper").unwrap();
    let listed = page.read(50).unwrap();
    assert_eq!(listed.assistants[0].name, "Invented helper");
    assert_eq!(listed.assistants[0].dictations, Level::Today);
    assert!(!listed.unreachable, "its pipe opened");
    assert_eq!(page.add(" ").unwrap_err().code, "invalid_assistant_name");

    // One level at a time, the other as it was.
    page.set_level(&id, What::Notes, Level::Everything).unwrap();
    page.set_level(&id, What::Dictations, Level::Off).unwrap();
    let stored = &page.read(50).unwrap().assistants[0];
    assert_eq!(
        (stored.dictations, stored.notes),
        (Level::Off, Level::Everything)
    );

    let new_key = page.new_key(&id).unwrap();
    assert_ne!(new_key, key);
    {
        let db = core.backend().db().unwrap();
        assert!(db.assistant_by_key(&key).unwrap().is_none());
        assert!(db.assistant_by_key(&new_key).unwrap().is_some());
    }

    // The oldest dictation, not the newest and not a note.
    let now = Utc::now();
    let old = now - TimeDelta::days(40);
    {
        let db = core.backend().db().unwrap();
        for at in [now, old, now - TimeDelta::days(3)] {
            let mut dictation =
                Transcript::new_last_buffer("invented words", None, None, None).unwrap();
            dictation.created_at = at;
            // This one deletes no old entry, as saving a dictation would.
            db.save_note_transcript(&dictation).unwrap();
        }
    }
    let oldest = page.oldest(What::Dictations).unwrap().unwrap();
    assert!((oldest - old).abs() < TimeDelta::seconds(1), "{oldest}");

    // Two notes: one GitHub took after its wait, one still waiting.
    let hour_ago = now - TimeDelta::hours(1);
    let sent = save_note(&core, &new_key, hour_ago, "Sent\n\nlong ago");
    let fresh = save_note(&core, &new_key, now, "Fresh");
    let first_note = page.oldest(What::Notes).unwrap().unwrap();
    assert!((first_note - hour_ago).abs() < TimeDelta::seconds(1));
    {
        let db = core.backend().db().unwrap();
        // The backup takes what has waited long enough.
        db.notes_for_backup(now).unwrap();
        db.save_github_sync_activity(&GitHubSyncActivity {
            completed_at: hour_ago + NOTE_BACKUP_WAIT + TimeDelta::minutes(1),
            outcome: SyncOutcome::Success,
            source: SyncSource::Automatic,
            repo: "invented/notes".into(),
            synced_items: 1,
            files_written: 1,
            error_code: None,
            error_message: None,
        })
        .unwrap();
    }
    let listed = page.read(1).unwrap();
    assert!(listed.more, "the older line is past the one asked for");
    assert_eq!(listed.activity[0].title.as_deref(), Some("Fresh"));
    let titles: Vec<_> = page
        .read(50)
        .unwrap()
        .activity
        .into_iter()
        .map(|line| line.title)
        .collect();
    assert_eq!(titles, [Some("Fresh".into()), Some("Sent".into())]);

    assert_eq!(page.undo_note(&fresh).unwrap(), Undone::Removed);
    assert_eq!(page.undo_note(&sent).unwrap(), Undone::BackedUp);
    assert_eq!(page.undo_note(&sent).unwrap(), Undone::AlreadyGone);
    let listed = page.read(50).unwrap();
    assert_eq!(listed.activity.len(), 2, "the lines stay");
    assert!(listed.activity.iter().all(|line| line.title.is_none()));

    page.disconnect(&id).unwrap();
    let listed = page.read(50).unwrap();
    assert!(listed.assistants.is_empty());
    assert_eq!(listed.activity.len(), 2, "what it did stays listed");
    assert_eq!(
        page.new_key(&id).unwrap_err().code,
        "assistant_not_connected"
    );
    assert_eq!(
        page.set_level(&id, What::Notes, Level::Off)
            .unwrap_err()
            .code,
        "assistant_not_connected"
    );

    drop(page);
    let shutdown = EngineShutdown::new(move || engine::stop(&core));
    let _ = shutdown.run("test");
}
