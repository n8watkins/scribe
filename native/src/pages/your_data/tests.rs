use std::sync::{Arc, Mutex};

use scribe_core::{
    error::CommandError, events::CoreEvent, import::ImportReport, settings::AppSettings,
};

use super::engine::{
    AudioRetention, Change, DataSettings, ExportFormat, ExportScope, Folder, PastWindow,
    RETENTIONS, Sizes, YourDataEngine, default_export_name, drive_letter,
};
use super::fixtures::{self, Dialogs, FixtureYourData, old_install};
use super::model::{
    Shorter, YourDataModel, audio_choices, audio_confirm, count, free_text, import_message,
    keep_older_label, older_message, report_text, retention_index, shorter_confirm, size_texts,
    stats_confirm,
};
use super::{WeakYourData, YourDataController};
use crate::pages::history::model::Confirm;
use crate::pages::history::outstanding::Outstanding;
use crate::pages::settings_sync::pause::{Pause, stopped};

#[test]
fn every_change_names_a_stored_setting() {
    // The engine rejects a key that is not a setting, so each must merge,
    // and the stored value must be the one sent.
    for change in [
        Change::KeepHistory(false),
        Change::KeepDictations(Some(7)),
        Change::KeepDictations(None),
        Change::KeepDictationAudio(Some(7)),
        Change::KeepDictationAudio(None),
        Change::KeepNotes(Some(365)),
        Change::KeepNotes(None),
        Change::KeepNoteAudio(Some(90)),
        Change::KeepNoteAudio(None),
        Change::SaveClips(false),
        Change::KeepUsageStats(false),
    ] {
        for before in [DataSettings::default(), old_install()] {
            let stored = before.to_settings();
            let patch = change.patch(&stored);
            assert_eq!(patch.get(change.key()), Some(&change.value()));
            let merged = scribe_core::settings_store::merge_patch(&stored, &patch)
                .unwrap_or_else(|e| panic!("{change:?}: {}", e.message));
            let mut expected = before;
            expected.apply(change);
            assert_eq!(DataSettings::from_settings(&merged), expected, "{change:?}");
        }
    }
}

/// An install from before audio had its own time shows the time in force.
/// The first time a text timer changes, both audio times shown are stored
/// with it, so the audio column stays as it was.
#[test]
fn a_text_time_never_moves_the_audio_times() {
    let old = old_install();
    let shown = old.windows();
    assert_eq!(shown.dictations, Some(30));
    assert_eq!(shown.notes, None);
    assert_eq!(shown.dictation_audio, Some(30));
    assert_eq!(shown.note_audio, Some(30));

    // The brief's own case: text from 30 days to Forever, audio stays.
    let mut after = old;
    after.apply(Change::KeepDictations(None));
    assert_eq!(after.keep_dictation_audio, AudioRetention::Days(30));
    assert_eq!(after.keep_note_audio, AudioRetention::Days(30));
    let patch = Change::KeepDictations(None).patch(&old.to_settings());
    assert_eq!(
        serde_json::Value::Object(patch),
        serde_json::json!({
            "historyRetentionDays": null,
            "historyAudioRetentionDays": 30,
            "notesAudioRetentionDays": 30
        })
    );

    // Every start and every text choice: audio is what it was, or as short
    // as its own text when that is shorter; the other text never moves.
    let mut starts = vec![old, DataSettings::default()];
    for days in RETENTIONS {
        starts.push(DataSettings {
            keep_dictations: days,
            ..old
        });
    }
    let shorter = |a: Option<u16>, b: Option<u16>| match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    for start in starts {
        let was = start.windows();
        for text in RETENTIONS {
            let mut s = start;
            s.apply(Change::KeepDictations(text));
            let now = s.windows();
            assert_eq!(now.dictations, text);
            assert_eq!(now.dictation_audio, shorter(was.dictation_audio, text));
            assert_eq!((now.notes, now.note_audio), (was.notes, was.note_audio));
            let mut s = start;
            s.apply(Change::KeepNotes(text));
            let now = s.windows();
            assert_eq!(now.notes, text);
            assert_eq!(now.note_audio, shorter(was.note_audio, text));
            assert_eq!(
                (now.dictations, now.dictation_audio),
                (was.dictations, was.dictation_audio)
            );
        }
    }
}

/// An audio time changed changes that one alone.
#[test]
fn an_audio_time_moves_nothing_else() {
    for start in [old_install(), DataSettings::default()] {
        let was = start.windows();
        for audio in [Some(7), Some(30)] {
            let mut s = start;
            s.apply(Change::KeepDictationAudio(audio));
            let now = s.windows();
            assert_eq!(now.dictation_audio, audio);
            assert_eq!(
                (now.dictations, now.notes, now.note_audio),
                (was.dictations, was.notes, was.note_audio)
            );
            let patch = Change::KeepDictationAudio(audio).patch(&start.to_settings());
            assert!(!patch.contains_key("notesAudioRetentionDays"));
            let mut s = start;
            s.apply(Change::KeepNoteAudio(audio));
            let now = s.windows();
            assert_eq!(now.note_audio, audio);
            assert_eq!(
                (now.dictations, now.notes, now.dictation_audio),
                (was.dictations, was.notes, was.dictation_audio)
            );
        }
    }
}

/// The audio drop-down lists the times up to its text's, so the time in
/// force is always one of them.
#[test]
fn audio_offers_no_time_longer_than_its_text() {
    let choices = RETENTIONS.map(audio_choices);
    assert_eq!(choices, [1, 2, 3, 4, 5]);
    for text in RETENTIONS {
        for audio in RETENTIONS {
            let shown = DataSettings {
                keep_dictations: text,
                keep_dictation_audio: audio.into(),
                ..DataSettings::default()
            }
            .windows();
            assert!(retention_index(shown.dictation_audio) < audio_choices(text));
        }
    }
}

/// Which of the changes shorten a window, on an install whose audio
/// follows its dictations: a text timer that takes audio along does.
#[test]
fn shorter_is_told_for_all_four_times() {
    let mut model = YourDataModel::default();
    for (change, shortens) in [
        (Change::KeepDictations(Some(365)), true),
        (Change::KeepDictations(None), false),
        (Change::KeepDictationAudio(Some(7)), true),
        (Change::KeepDictationAudio(Some(90)), false),
        (Change::KeepNotes(Some(7)), true),
        (Change::KeepNoteAudio(Some(7)), true),
        (Change::KeepNoteAudio(None), false),
        (Change::KeepHistory(false), false),
        (Change::SaveClips(false), false),
    ] {
        assert_eq!(model.shortens(change), shortens, "{change:?}");
    }
    model.settings = old_install();
    assert!(!model.shortens(Change::KeepDictations(None)));
    assert!(!model.shortens(Change::KeepDictations(Some(90))));
    assert!(model.shortens(Change::KeepDictations(Some(7))));
    assert!(model.shortens(Change::KeepNotes(Some(90))));
}

/// The question about audio alone says that the text stays.
#[test]
fn a_shorter_audio_time_says_what_goes_and_what_stays() {
    let ask = |change, recordings| {
        shorter_confirm(&Shorter {
            change,
            past: PastWindow {
                entries: 0,
                recordings,
            },
        })
        .expect("a question")
    };
    let confirm = ask(Change::KeepDictationAudio(Some(7)), 8);
    assert_eq!(
        confirm.title,
        "Delete the audio of dictations older than 7 days?"
    );
    assert_eq!(
        confirm.message,
        "This permanently deletes 8 recordings older than 7 days now, failed ones included. The text of every dictation stays. Choosing a longer time later doesn't bring them back."
    );
    assert_eq!(confirm.confirm, "Delete older audio");
    let confirm = ask(Change::KeepNoteAudio(Some(90)), 1);
    assert_eq!(
        confirm.title,
        "Delete the audio of notes older than 90 days?"
    );
    assert_eq!(
        confirm.message,
        "This permanently deletes 1 recording older than 90 days now. The text of every note stays. Choosing a longer time later doesn't bring them back."
    );
    // A text timer nothing written is past, but audio is.
    assert_eq!(
        ask(Change::KeepDictations(Some(30)), 2).confirm,
        "Delete older audio"
    );
}

/// The sizes: a quiet mark until they are read, then every row's own; the
/// free space with its drive.
#[test]
fn the_sizes_are_said_once_read() {
    assert_eq!(size_texts(None), ["\u{2026}"; 5]);
    assert_eq!(free_text(None), "");
    let sizes = fixtures::sizes();
    assert_eq!(
        size_texts(Some(&sizes)),
        ["1.8 GB", "3 MB", "607 MB", "12 MB", "0.3 MB"]
    );
    assert_eq!(free_text(Some(&sizes)), "118 GB free on C:");
    let mut elsewhere = sizes;
    elsewhere.drive = None;
    assert_eq!(free_text(Some(&elsewhere)), "118 GB free");
    elsewhere.storage.free_bytes = None;
    assert_eq!(free_text(Some(&elsewhere)), "", "not known: not said");
    assert_eq!(size_texts(Some(&Sizes::default())), ["0 MB"; 5]);

    // "All audio" says what it takes besides, what stays, and what it frees.
    let confirm = audio_confirm(Some(&sizes));
    assert_eq!(confirm.title, "Delete all dictation audio?");
    assert_eq!(
        confirm.message,
        "This permanently deletes the recording of every dictation on this computer, all failed recordings, and audio files that belong to no entry any more. It frees about 1.8 GB. Every text stays, and notes keep their audio. This can't be undone."
    );
    assert_eq!(confirm.confirm, "Delete all audio");
    for nothing in [None, Some(&Sizes::default())] {
        assert!(!audio_confirm(nothing).message.contains("frees"));
    }
}

#[test]
fn a_drive_is_named_only_when_the_data_is_on_one() {
    use std::path::Path;
    assert_eq!(drive_letter(Path::new("relative/folder")), None);
    assert_eq!(drive_letter(Path::new("/home/you")), None);
    #[cfg(windows)]
    {
        assert_eq!(drive_letter(Path::new(r"c:\Users\you")), Some('C'));
        assert_eq!(drive_letter(Path::new(r"\\?\D:\data")), Some('D'));
        assert_eq!(drive_letter(Path::new(r"\\server\share\data")), None);
    }
}

/// The sizes hold up nothing: the page's other work runs while they are
/// read. What was deleted meanwhile makes that read old, so it is made
/// again, and the ones shown stay until then.
#[test]
fn the_sizes_block_nothing_and_are_read_again_after_a_delete() {
    let engine = Arc::new(FixtureYourData::new(None));
    engine.hold_sizes(true);
    let page = YourDataController::new(engine.clone());
    page.start();
    page.wait_jobs();
    assert_eq!(page.model().sizes, None);
    page.set(Change::SaveClips(false));
    page.wait_jobs();
    assert!(!engine.stored().save_clips, "saved while they are read");
    let (tx, rx) = std::sync::mpsc::channel();
    page.delete_audio(move |ok| tx.send(ok).unwrap());
    assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)), Ok(true));
    page.wait_jobs();
    engine.hold_sizes(false);
    page.wait_idle();
    assert_eq!(engine.sizes_read(), 2, "once more, for the delete");
    assert_eq!(page.model().sizes, Some(fixtures::sizes()));

    // Read again after each delete; the old ones stay meanwhile.
    let mut less = fixtures::sizes();
    less.storage.dictation_audio = Default::default();
    engine.set_sizes(Ok(less));
    engine.hold_sizes(true);
    page.clear_last();
    page.wait_jobs();
    assert_eq!(page.model().sizes, Some(fixtures::sizes()));
    engine.hold_sizes(false);
    page.wait_idle();
    assert_eq!(page.model().sizes, Some(less));
    let reads = engine.sizes_read();
    page.clear_history(false, |_| ());
    page.wait_idle();
    assert!(engine.sizes_read() > reads);

    // They cannot be read: the last ones stay, and the card says so.
    engine.set_sizes(Err("The database is locked."));
    page.refresh();
    page.wait_idle();
    assert_eq!(page.model().sizes, Some(less));
    assert_eq!(
        page.model().data_error.as_deref(),
        Some("The space Scribe takes could not be measured. The database is locked.")
    );
}

/// What the drop-downs show is checked on the page (`tests/your_data.rs`);
/// here, the stored values' rows.
#[test]
fn retention_rows_are_todays() {
    assert_eq!(RETENTIONS, [Some(7), Some(30), Some(90), Some(365), None]);
    assert_eq!(retention_index(Some(30)), 1);
    assert_eq!(retention_index(None), 4);
    // A value the drop-down does not list shows as 30 days, as today's.
    assert_eq!(retention_index(Some(14)), 1);
}

#[test]
fn restore_words_are_todays() {
    let mut preview = fixtures::backup().file;
    assert_eq!(
        import_message(&preview),
        "scribe-export-2026-12-01.json contains 12 transcripts. 2 existing transcripts will be skipped unless replacement is selected."
    );
    preview.conflicts = 0;
    preview.total = 1;
    assert_eq!(
        import_message(&preview),
        "scribe-export-2026-12-01.json contains 1 transcript. No existing transcript ids conflict."
    );
    assert_eq!(
        report_text(&ImportReport {
            imported: 10,
            skipped: 2,
            replaced: 0
        }),
        "Restored 10 transcripts. Skipped 2 existing transcripts."
    );
    assert_eq!(
        report_text(&ImportReport {
            imported: 0,
            skipped: 0,
            replaced: 1
        }),
        "Restored 1 transcript. Replaced 1 existing transcript."
    );
    assert_eq!(count(0, "file"), "0 files");
    let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
    assert_eq!(
        default_export_name(ExportFormat::Csv, day),
        "scribe-export-2026-12-08.csv"
    );
}

#[test]
fn a_change_shows_at_once_waits_while_it_saves_and_goes_back_when_refused() {
    let mut model = YourDataModel::default();
    let save = model
        .change(Change::KeepDictations(Some(90)))
        .expect("a save");
    assert_eq!(model.settings.keep_dictations, Some(90));
    assert!(model.saving);
    // Another change while one saves does nothing, as today's disabled
    // controls.
    assert!(model.change(Change::SaveClips(false)).is_none());
    // Another window's change does not undo the running save.
    model.follow(DataSettings::default());
    assert_eq!(model.settings.keep_dictations, Some(90));
    model.saved(
        save,
        Err(CommandError::new("bad", "Could not save the settings.")),
    );
    assert_eq!(model.settings, DataSettings::default());
    assert_eq!(model.error.as_deref(), Some("Could not save the settings."));
    // The same value again asks nothing; the next save clears the line.
    assert!(model.change(Change::KeepDictations(None)).is_none());
    model.change(Change::KeepHistory(false)).unwrap();
    assert!(model.error.is_none());
}

/// A shorter window that would delete something is asked about first, with
/// how much: until the user agrees nothing is stored and the setting shows
/// what is. When it cannot be counted, nothing is stored either.
#[test]
fn a_shorter_window_asks_before_it_deletes() {
    let engine = Arc::new(FixtureYourData::new(None));
    engine.set_settings(old_install());
    let page = YourDataController::new(engine.clone());
    page.start();
    page.wait_idle();
    let stores = || {
        engine
            .calls()
            .iter()
            .filter(|c| c.starts_with("set "))
            .count()
    };
    engine.set_past(10, 8);

    // Longer deletes nothing and asks nothing.
    page.set(Change::KeepDictations(Some(90)));
    page.wait_idle();
    assert_eq!(engine.stored().keep_dictations, Some(90));
    // The first text time an older install changes keeps its audio's.
    assert_eq!(engine.stored().windows().dictation_audio, Some(30));
    assert_eq!(engine.stored().windows().note_audio, Some(30));
    assert!(
        engine.calls().contains(
            &"set historyRetentionDays=90 historyAudioRetentionDays=30 notesAudioRetentionDays=30"
                .to_string()
        ),
        "{:?}",
        engine.calls()
    );
    assert!(page.take_shorter().is_none());
    let before = stores();

    page.set(Change::KeepDictations(Some(7)));
    page.wait_idle();
    let model = page.model();
    assert_eq!(model.settings.keep_dictations, Some(90), "shown as stored");
    assert!(!model.saving && model.error.is_none());
    assert_eq!(stores(), before, "nothing stored");
    let shorter = page.take_shorter().expect("asked");
    assert!(page.take_shorter().is_none(), "once");
    assert_eq!(
        shorter_confirm(&shorter),
        Some(Confirm {
            title: "Delete dictations older than 7 days?".into(),
            message: "This permanently deletes 10 dictations and 8 recordings older than 7 days now. Saved notes are kept. Choosing a longer time later doesn't bring them back.".into(),
            confirm: "Delete older dictations".into(),
        })
    );
    let (done, closed) = std::sync::mpsc::channel();
    page.set_confirmed(shorter.change, move || done.send(()).unwrap());
    page.wait_idle();
    closed.try_recv().expect("the dialog closes");
    assert_eq!(engine.stored().keep_dictations, Some(7));
    assert_eq!(page.model().settings.keep_dictations, Some(7));

    // Notes, from Forever; one of a kind.
    engine.set_past(1, 0);
    page.set(Change::KeepNotes(Some(365)));
    page.wait_idle();
    let confirm = shorter_confirm(&page.take_shorter().unwrap()).unwrap();
    assert_eq!(confirm.title, "Delete notes older than 365 days?");
    assert_eq!(
        confirm.message,
        "This permanently deletes 1 note older than 365 days now. Choosing a longer time later doesn't bring them back."
    );
    assert_eq!(engine.stored().keep_notes, None);

    // It cannot be counted: said, and nothing stored.
    engine.fail_next("The database is locked.");
    page.set(Change::KeepNotes(Some(30)));
    page.wait_idle();
    assert!(page.take_shorter().is_none());
    assert_eq!(
        page.model().error.as_deref(),
        Some("The database is locked.")
    );
    assert_eq!(engine.stored().keep_notes, None);
    assert_eq!(page.model().settings.keep_notes, None);

    // The audio times ask too, about recordings alone.
    engine.set_past(0, 3);
    page.set(Change::KeepNoteAudio(Some(7)));
    page.wait_idle();
    assert!(
        engine
            .calls()
            .contains(&"past notesAudioRetentionDays=7".to_string())
    );
    let shorter = page.take_shorter().expect("asked");
    assert_eq!(
        shorter_confirm(&shorter).unwrap().title,
        "Delete the audio of notes older than 7 days?"
    );
    assert_eq!(engine.stored().windows().note_audio, Some(30));
    page.set_confirmed(shorter.change, || ());
    page.wait_idle();
    assert_eq!(engine.stored().windows().note_audio, Some(7));
    // Nothing that old: stored without a question.
    engine.set_past(0, 0);
    page.set(Change::KeepNotes(Some(90)));
    page.wait_idle();
    assert!(page.take_shorter().is_none());
    assert_eq!(engine.stored().keep_notes, Some(90));
    // The confirmed one refused: said, and shown as stored.
    engine.set_past(0, 3);
    page.set(Change::KeepNotes(Some(30)));
    page.wait_idle();
    let shorter = page.take_shorter().expect("asked");
    engine.fail_next("The database is locked.");
    page.set_confirmed(shorter.change, || ());
    page.wait_idle();
    assert_eq!(
        page.model().error.as_deref(),
        Some("The shorter time could not be saved. The database is locked.")
    );
    assert_eq!(page.model().settings.keep_notes, Some(90));
}

/// A backup with entries older than their window: said with the number, and
/// kept unless the user unticks it.
#[test]
fn a_restore_says_what_is_older_than_the_window() {
    let mut older = fixtures::backup().older;
    assert_eq!(older_message(&older), "");
    older.dictations = 9;
    assert_eq!(
        older_message(&older),
        "9 dictations are older than 30 days, which is how long Scribe keeps dictations."
    );
    assert_eq!(keep_older_label(&older), "Keep dictations forever");
    older.notes = 1;
    older.keep_notes = Some(7);
    assert_eq!(
        older_message(&older),
        "9 dictations are older than 30 days, which is how long Scribe keeps dictations. 1 note is older than 7 days, which is how long Scribe keeps notes."
    );
    assert_eq!(
        keep_older_label(&older),
        "Keep dictations and notes forever"
    );

    let engine = Arc::new(FixtureYourData::new(None));
    engine.set_older(9);
    let page = YourDataController::new(engine.clone());
    for (keep, answer) in [(true, "older=keep"), (false, "older=window")] {
        page.choose_backup();
        page.wait_idle();
        assert!(page.model().keep_older, "ticked each time");
        if !keep {
            page.set_keep_older(false);
        }
        page.restore();
        page.wait_idle();
        assert!(
            engine.calls().iter().any(|c| c.ends_with(answer)),
            "{:?}",
            engine.calls()
        );
    }
}

#[test]
fn the_controller_reaches_the_engine_for_every_control() {
    let engine = Arc::new(FixtureYourData::new(None));
    let page = YourDataController::new(engine.clone());
    page.start();
    page.wait_idle();
    let m = page.model();
    assert_eq!(m.settings, engine.stored());
    assert_eq!(m.sizes, Some(fixtures::sizes()));

    // Settings.
    page.set(Change::KeepNotes(Some(7)));
    page.wait_idle();
    assert_eq!(engine.stored().keep_notes, Some(7));
    assert!(
        engine
            .calls()
            .contains(&"set notesRetentionDays=7".to_string())
    );
    page.set(Change::KeepNotes(None));
    page.wait_idle();
    assert!(
        engine
            .calls()
            .contains(&"set notesRetentionDays=null notesAudioRetentionDays=7".to_string()),
        "the audio stays at the 7 days it was shown with: {:?}",
        engine.calls()
    );
    page.set(Change::KeepDictationAudio(None));
    page.wait_idle();
    assert!(
        engine
            .calls()
            .contains(&"set historyAudioRetentionDays=null".to_string())
    );

    // Folders: open, and a refused open on the card's line.
    for folder in Folder::ALL {
        page.open(folder);
        page.wait_idle();
        assert!(engine.calls().contains(&format!("open {}", folder.key())));
    }
    engine.fail_next("Could not open folder.");
    page.open(Folder::Text);
    page.wait_idle();
    assert_eq!(
        page.model().data_error.as_deref(),
        Some("Could not open folder.")
    );
    // The next open clears it.
    page.open(Folder::Models);
    page.wait_idle();
    assert!(page.model().data_error.is_none());

    // The three deletes.
    page.clear_last();
    page.wait_idle();
    assert!(engine.calls().contains(&"clear-last".to_string()));
    engine.fail_next("The database is locked.");
    page.clear_last();
    page.wait_idle();
    assert_eq!(
        page.model().error.as_deref(),
        Some("The last transcript could not be cleared. The database is locked.")
    );
    assert!(!page.model().clearing_last);
    for (fails, error) in [
        (false, None),
        (
            true,
            Some("The audio could not be deleted. The database is locked."),
        ),
    ] {
        if fails {
            engine.fail_next("The database is locked.");
        }
        let (tx, rx) = std::sync::mpsc::channel();
        page.delete_audio(move |ok| tx.send(ok).unwrap());
        assert_eq!(rx.recv().unwrap(), !fails);
        assert_eq!(page.model().data_error.as_deref(), error);
        assert!(!page.model().deleting_audio);
        assert!(engine.calls().contains(&"delete-audio".to_string()));
        assert!(!engine.calls().contains(&"clear-history".to_string()));
    }
    let (tx, rx) = std::sync::mpsc::channel();
    page.clear_history(false, move |ok| tx.send(ok).unwrap());
    assert!(rx.recv().unwrap());
    assert!(engine.calls().contains(&"clear-history".to_string()));
    engine.fail_next("The database is locked.");
    let (tx, rx) = std::sync::mpsc::channel();
    page.clear_history(false, move |ok| tx.send(ok).unwrap());
    assert!(!rx.recv().unwrap());
    assert_eq!(
        page.model().data_error.as_deref(),
        Some("The transcript history could not be cleared. The database is locked.")
    );

    // The usage stats: by their own button, and with the history when
    // chosen there; a history that could not be cleared takes them not.
    let stats = || {
        let calls = engine.calls();
        calls.iter().filter(|c| *c == "delete-usage-stats").count()
    };
    assert_eq!(stats(), 0, "a clear leaves them");
    let deleted = |too: bool| {
        let (tx, rx) = std::sync::mpsc::channel();
        if too {
            page.clear_history(true, move |ok| tx.send(ok).unwrap());
        } else {
            page.delete_usage_stats(move |ok| tx.send(ok).unwrap());
        }
        rx.recv().unwrap()
    };
    assert!(deleted(false));
    assert_eq!((stats(), page.model().data_error), (1, None));
    engine.fail_next("The database is locked.");
    assert!(!deleted(false));
    assert_eq!(
        page.model().data_error.as_deref(),
        Some("The usage stats could not be deleted. The database is locked.")
    );
    assert!(!page.model().deleting_stats);
    let before = stats();
    engine.fail_next("The database is locked.");
    assert!(!deleted(true));
    assert_eq!(stats(), before, "the history stayed, so they do");
    assert!(deleted(true));
    assert_eq!((stats(), page.model().data_error), (before + 1, None));

    // Export: the scope and format chosen, the path said; a cancelled
    // dialog says nothing.
    page.set_export_format(ExportFormat::Csv);
    page.set_export_scope(ExportScope::Notes);
    page.export();
    page.wait_idle();
    assert!(engine.calls().contains(&"export notes csv".to_string()));
    assert_eq!(
        page.model().notice.as_deref(),
        Some("Exported to C:\\Users\\you\\Documents\\scribe-export-2026-12-08.csv")
    );
    engine.set_dialogs(Dialogs::Cancel);
    page.export();
    page.wait_idle();
    assert!(page.model().notice.is_none());
    assert!(page.model().sync_error.is_none());
    page.choose_backup();
    page.wait_idle();
    assert!(page.model().preview.is_none());
    engine.set_dialogs(Dialogs::Choose);

    // Restore: preview, replace, a refused restore keeps the dialog, then
    // the report.
    page.choose_backup();
    page.wait_idle();
    assert_eq!(page.model().preview, Some(fixtures::backup()));
    page.set_replace(true);
    engine
        .fail_next("The backup changed after it was previewed. Choose it again before restoring.");
    page.restore();
    page.wait_idle();
    assert!(page.model().preview.is_some(), "the dialog stays");
    assert!(page.model().sync_error.is_some());
    let reads = engine.calls().iter().filter(|c| *c == "settings").count();
    page.restore();
    page.wait_idle();
    assert_eq!(
        engine.calls().iter().filter(|c| *c == "settings").count(),
        reads + 1,
        "a restore reads the settings again"
    );
    assert!(
        engine
            .calls()
            .iter()
            .any(|c| c.starts_with("restore ") && c.contains("replace=true"))
    );
    let m = page.model();
    assert!(m.preview.is_none());
    assert_eq!(
        m.notice.as_deref(),
        Some("Restored 12 transcripts. Replaced 2 existing transcripts.")
    );
    // Cancel closes the dialog and asks nothing.
    page.choose_backup();
    page.wait_idle();
    let before = engine.calls().len();
    page.cancel_restore();
    page.wait_idle();
    assert!(page.model().preview.is_none());
    assert_eq!(engine.calls().len(), before);

    // A change made elsewhere moves the settings.
    let settings = AppSettings {
        save_audio_clips: false,
        ..AppSettings::default()
    };
    page.on_event(&CoreEvent::SettingsChanged(settings));
    assert!(!page.model().settings.save_clips);
}

/// What "Delete usage stats" says: what goes, what stays, and that counting
/// goes on while it is on.
#[test]
fn the_stats_dialog_says_what_goes_and_what_starts_again() {
    let on = stats_confirm(true);
    assert_eq!(on.title, "Delete usage stats?");
    assert!(
        on.message
            .contains("Your history, notes and settings stay as they are.")
    );
    assert!(on.message.contains("turn off Keep usage stats to stop it"));
    assert!(!stats_confirm(false).message.contains("starts again"));
}

/// Waits (a little) for `ready`.
fn soon(ready: impl Fn() -> bool) -> bool {
    for _ in 0..500 {
        if ready() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

#[test]
fn an_open_file_dialog_holds_up_no_save_and_no_clear() {
    let engine = Arc::new(FixtureYourData::new(None));
    let page = YourDataController::new(engine.clone());
    page.start();
    page.wait_jobs();
    // The save dialog stays open.
    engine.hold_dialogs(true);
    page.export();
    assert!(soon(|| engine
        .calls()
        .iter()
        .any(|c| c.starts_with("export "))));
    assert!(page.model().exporting);
    // A setting saves meanwhile, and the controls wait no longer than that.
    page.set(Change::KeepHistory(false));
    page.wait_jobs();
    assert!(
        engine
            .calls()
            .contains(&"set historyEnabled=false".to_string())
    );
    assert!(!page.model().saving, "the settings are free again");
    // A confirmed clear runs and says it is done.
    let (tx, rx) = std::sync::mpsc::channel();
    page.clear_history(false, move |ok| tx.send(ok).unwrap());
    assert_eq!(
        rx.recv_timeout(std::time::Duration::from_secs(5)),
        Ok(true),
        "the clear ran while the dialog was open"
    );
    // The open dialog for a backup too.
    page.choose_backup();
    assert!(soon(|| engine
        .calls()
        .contains(&"preview-import".to_string())));
    page.clear_last();
    page.wait_jobs();
    assert!(engine.calls().contains(&"clear-last".to_string()));
    // The dialogs answer once closed.
    engine.hold_dialogs(false);
    page.wait_idle();
    let m = page.model();
    assert!(!m.exporting && !m.importing);
    assert!(
        m.notice
            .as_deref()
            .is_some_and(|n| n.starts_with("Exported to "))
    );
    assert!(m.preview.is_some(), "the restore dialog opens");
}

#[test]
fn what_was_asked_reaches_the_engine_after_the_page_closed() {
    let engine = Arc::new(FixtureYourData::new(None));
    let page = YourDataController::new(engine.clone());
    // The engine is slow: everything asked waits in the queue.
    engine.hold_calls(true);
    page.set(Change::SaveClips(false));
    page.clear_last();
    let (tx, rx) = std::sync::mpsc::channel();
    page.clear_history(false, move |ok| tx.send(ok).unwrap());
    // The page closes before any of it ran.
    drop(page);
    engine.hold_calls(false);
    assert_eq!(
        rx.recv_timeout(std::time::Duration::from_secs(5)),
        Ok(true),
        "the confirmed clear ran and said so"
    );
    assert!(soon(|| {
        let calls = engine.calls();
        ["set saveAudioClips=false", "clear-last", "clear-history"]
            .iter()
            .all(|c| calls.contains(&c.to_string()))
    }));
    assert!(
        !engine.stored().save_clips,
        "the setting shown off was saved"
    );
}

#[test]
fn a_quit_waits_for_a_confirmed_clear() {
    let engine = Arc::new(FixtureYourData::new(None));
    let deletes = Outstanding::default();
    let page = YourDataController::keeping(engine.clone(), deletes.clone());
    engine.hold_calls(true);
    page.clear_history(false, |_| ());
    drop(page);
    let now = crate::clock::Instant::now;
    assert_eq!(deletes.wait_until(now()), ["a delete on Your data"]);
    engine.hold_calls(false);
    let bound = now() + std::time::Duration::from_secs(5);
    assert!(deletes.wait_until(bound).is_empty());
    assert!(engine.calls().contains(&"clear-history".to_string()));
}

/// The page closed on a clear and opened again before it is done: the open
/// page reads again when it worked, and says why when it did not.
#[test]
fn a_page_opened_again_is_told_how_the_clear_ended() {
    let engine = Arc::new(FixtureYourData::new(None));
    let deletes = Outstanding::default();
    let open = || {
        let page = YourDataController::keeping(engine.clone(), deletes.clone());
        page.start();
        page.wait_idle();
        page
    };
    let reads = || engine.calls().iter().filter(|c| *c == "settings").count();
    let within = |done: &dyn Fn() -> bool| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !done() && std::time::Instant::now() < end {
            std::thread::yield_now();
        }
        done()
    };
    let mut page = open();
    let refused = "The transcript history could not be cleared. The database is busy.";
    for fails in [false, true] {
        engine.hold_clears(true);
        page.clear_history(false, |_| ());
        drop(page);
        page = open();
        let before = reads();
        if fails {
            engine.fail_next("The database is busy.");
        }
        engine.hold_clears(false);
        assert!(within(&|| reads() > before), "it reads again");
        page.wait_idle();
        let shown = page.model().data_error;
        assert_eq!(shown.as_deref(), fails.then_some(refused));
    }
    // Nobody there to read it: the next opening says it, once.
    engine.hold_clears(true);
    page.clear_history(false, |_| ());
    drop(page);
    engine.fail_next("The database is busy.");
    engine.hold_clears(false);
    let bound = crate::clock::Instant::now() + std::time::Duration::from_secs(5);
    assert!(deletes.wait_until(bound).is_empty());
    assert_eq!(open().model().data_error.as_deref(), Some(refused));
    assert_eq!(open().model().data_error, None);
}

/// History opened while a clear asked for on Your data still waits: its
/// list is read again when the clear is done.
#[test]
fn history_reads_again_after_a_clear_on_your_data() {
    use crate::pages::history::{HistoryController, fixtures as history};
    let engine = Arc::new(FixtureYourData::new(None));
    let of_history = Outstanding::default();
    let page = YourDataController::keeping(engine.clone(), Outstanding::telling(&of_history));
    engine.hold_clears(true);
    page.clear_history(false, |_| ());
    drop(page);
    let entries = Arc::new(history::FixtureHistory::new(12, None));
    let listed = HistoryController::keeping(
        entries.clone(),
        Arc::new(history::FixturePlayer::new(None, true)),
        crate::pages::history::model::Zone::Local,
        std::time::Duration::ZERO,
        of_history,
    );
    listed.start();
    listed.wait_idle();
    assert_eq!(listed.model().total, 12);
    entries.set_transcripts(Vec::new());
    engine.hold_clears(false);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while listed.model().total > 0 && std::time::Instant::now() < end {
        std::thread::yield_now();
    }
    assert_eq!(listed.model().total, 0);
}

/// The fixture engine for everything but the settings, which it stores in
/// memory and announces to the page on every save, as the real engine does
/// (in the order of the saves); it can stop once after a read or a save,
/// with its answer made.
struct Announcing {
    inner: FixtureYourData,
    settings: Mutex<AppSettings>,
    page: Mutex<Option<WeakYourData>>,
    after_read: Pause,
    after_set: Pause,
    /// The next save is refused, storing and announcing nothing.
    refuse_next: Mutex<bool>,
}

impl Announcing {
    fn page() -> (Arc<Announcing>, YourDataController) {
        let engine = Arc::new(Announcing {
            inner: FixtureYourData::new(None),
            settings: Mutex::default(),
            page: Mutex::default(),
            after_read: Pause::default(),
            after_set: Pause::default(),
            refuse_next: Mutex::default(),
        });
        let page = YourDataController::new(engine.clone());
        *engine.page.lock().unwrap() = Some(page.downgrade());
        (engine, page)
    }

    /// A save, this page's or another window's: stored and announced.
    fn save(&self, change: Change) -> DataSettings {
        let mut settings = self.settings.lock().unwrap();
        let patch = change.patch(&settings);
        *settings = scribe_core::settings_store::merge_patch(&settings, &patch).unwrap();
        let open = self.page.lock().unwrap().as_ref().and_then(|p| p.upgrade());
        if let Some(page) = open {
            page.on_event(&CoreEvent::SettingsChanged(settings.clone()));
        }
        DataSettings::from_settings(&settings)
    }

    fn stored(&self) -> DataSettings {
        DataSettings::from_settings(&self.settings.lock().unwrap())
    }
}

impl YourDataEngine for Announcing {
    fn settings(&self) -> Result<DataSettings, CommandError> {
        let read = self.stored();
        self.after_read.here();
        Ok(read)
    }
    fn set(&self, change: Change) -> Result<DataSettings, CommandError> {
        if std::mem::take(&mut *self.refuse_next.lock().unwrap()) {
            return Err(CommandError::new("db", "The settings could not be saved."));
        }
        let answer = self.save(change);
        self.after_set.here();
        Ok(answer)
    }
    fn open(&self, folder: Folder) -> Result<(), CommandError> {
        self.inner.open(folder)
    }
    fn clear_last_transcript(&self) -> Result<(), CommandError> {
        self.inner.clear_last_transcript()
    }
    fn delete_audio(&self, at: chrono::DateTime<chrono::Utc>) -> Result<(), CommandError> {
        self.inner.delete_audio(at)
    }
    fn clear_history(&self, at: chrono::DateTime<chrono::Utc>) -> Result<(), CommandError> {
        self.inner.clear_history(at)
    }
    fn delete_usage_stats(&self) -> Result<(), CommandError> {
        self.inner.delete_usage_stats()
    }
    fn export(
        &self,
        scope: ExportScope,
        format: ExportFormat,
    ) -> Result<Option<String>, CommandError> {
        self.inner.export(scope, format)
    }
    fn preview_import(&self) -> Result<Option<super::engine::ChosenBackup>, CommandError> {
        self.inner.preview_import()
    }
    fn restore(
        &self,
        path: &str,
        replace_existing: bool,
        fingerprint: &str,
        older: super::engine::OlderEntries,
    ) -> Result<ImportReport, CommandError> {
        self.inner
            .restore(path, replace_existing, fingerprint, older)
    }
}

/// The page's read (it opened, or Refresh) made before another window
/// saved must not undo that window's change when it comes back after.
#[test]
fn a_late_read_does_not_undo_another_windows_change() {
    let (engine, page) = Announcing::page();
    let (stop, go) = engine.after_read.arm();
    let before = engine.stored().save_clips;
    page.refresh();
    stopped(&stop);
    engine.save(Change::SaveClips(!before));
    go.send(()).unwrap();
    page.wait_idle();
    assert_eq!(page.model().settings, engine.stored());
    assert_eq!(page.model().settings.save_clips, !before);
}

/// The same for the read after "Clear history" (today's refresh).
#[test]
fn the_read_after_a_clear_does_not_undo_another_windows_change() {
    let (engine, page) = Announcing::page();
    page.start();
    page.wait_idle();
    let (stop, go) = engine.after_read.arm();
    let before = engine.stored().save_clips;
    page.clear_history(false, |_| {});
    stopped(&stop);
    engine.save(Change::SaveClips(!before));
    go.send(()).unwrap();
    page.wait_idle();
    assert_eq!(page.model().settings.save_clips, !before);
}

/// A setting saved here while another window saves another one: this
/// save's answer was made before, so the other window's change is shown.
#[test]
fn a_saves_older_answer_does_not_undo_another_windows_change() {
    let (engine, page) = Announcing::page();
    page.start();
    page.wait_idle();
    let (stop, go) = engine.after_set.arm();
    let before = engine.stored().save_clips;
    page.set(Change::KeepHistory(!engine.stored().keep_history));
    stopped(&stop);
    engine.save(Change::SaveClips(!before));
    go.send(()).unwrap();
    page.wait_idle();
    assert!(!page.model().saving);
    assert_eq!(page.model().settings, engine.stored());
    assert_eq!(page.model().settings.save_clips, !before);
}

/// A setting changed before the page's first read lands drops that read;
/// when the save is refused and no event came, the page reads again rather
/// than keep showing the defaults.
#[test]
fn a_refused_save_reads_again_when_it_dropped_the_first_read() {
    let (engine, page) = Announcing::page();
    let clips = !DataSettings::default().save_clips;
    engine.settings.lock().unwrap().save_audio_clips = clips;
    let (stop, go) = engine.after_read.arm();
    page.refresh();
    stopped(&stop);
    *engine.refuse_next.lock().unwrap() = true;
    page.set(Change::KeepHistory(!page.model().settings.keep_history));
    go.send(()).unwrap();
    page.wait_idle();
    page.wait_idle();
    assert!(page.model().error.is_some());
    assert_eq!(page.model().settings, engine.stored());
    assert_eq!(page.model().settings.save_clips, clips);
}
