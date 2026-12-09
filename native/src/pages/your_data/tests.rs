use std::sync::Arc;

use scribe_core::{
    error::CommandError, events::CoreEvent, import::ImportReport, settings::AppSettings,
};

use super::YourDataController;
use super::engine::{
    Change, DataSettings, ExportFormat, ExportScope, Folder, RETENTIONS, default_export_name,
};
use super::fixtures::{self, Dialogs, FixtureYourData};
use super::model::{YourDataModel, count, import_message, report_text, retention_index};

#[test]
fn every_change_names_a_stored_setting() {
    // The engine rejects a key that is not a setting, so each must merge,
    // and the stored value must be the one sent.
    for change in [
        Change::KeepHistory(false),
        Change::KeepDictations(Some(7)),
        Change::KeepDictations(None),
        Change::KeepNotes(Some(365)),
        Change::KeepNotes(None),
        Change::SaveClips(false),
    ] {
        let (key, value) = change.patch();
        let mut patch = serde_json::Map::new();
        patch.insert(key.into(), value);
        let merged = scribe_core::settings_store::merge_patch(&AppSettings::default(), &patch)
            .unwrap_or_else(|e| panic!("{key}: {}", e.message));
        let mut expected = DataSettings::default();
        expected.apply(change);
        assert_eq!(DataSettings::from_settings(&merged), expected, "{change:?}");
    }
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
fn the_models_folder_is_the_data_folders_with_its_separator() {
    let mut model = YourDataModel {
        data_dir: Some("C:\\Users\\you\\AppData\\Roaming\\com.natkins.scribe\\".into()),
        ..YourDataModel::default()
    };
    assert_eq!(
        model.models_dir().as_deref(),
        Some("C:\\Users\\you\\AppData\\Roaming\\com.natkins.scribe\\models")
    );
    model.data_dir = Some("/home/you/.local/share/scribe".into());
    assert_eq!(
        model.path(Folder::Models).as_deref(),
        Some("/home/you/.local/share/scribe/models")
    );
    model.data_dir = None;
    assert_eq!(model.path(Folder::Models), None);
}

#[test]
fn restore_words_are_todays() {
    let mut preview = fixtures::backup();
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
    assert_eq!(model.settings.keep_dictations, Some(30));
    assert_eq!(model.error.as_deref(), Some("Could not save the settings."));
    // The same value again asks nothing; the next save clears the line.
    assert!(model.change(Change::KeepDictations(Some(30))).is_none());
    model.change(Change::KeepHistory(false)).unwrap();
    assert!(model.error.is_none());
}

#[test]
fn the_controller_reaches_the_engine_for_every_control() {
    let engine = Arc::new(FixtureYourData::new(None));
    let page = YourDataController::new(engine.clone());
    page.start();
    page.wait_idle();
    let m = page.model();
    assert_eq!(m.settings, engine.stored());
    assert_eq!(m.data_dir.as_deref(), Some(fixtures::DATA_DIR));
    assert_eq!(m.logs_dir.as_deref(), Some(fixtures::LOGS_DIR));
    assert_eq!(m.failed_dir.as_deref(), Some(fixtures::FAILED_DIR));

    // Settings.
    page.set(Change::KeepNotes(Some(7)));
    page.wait_idle();
    assert_eq!(engine.stored().keep_notes, Some(7));
    assert!(
        engine
            .calls()
            .contains(&"set notesRetentionDays=7".to_string())
    );
    page.set(Change::KeepDictations(None));
    page.wait_idle();
    assert!(
        engine
            .calls()
            .contains(&"set historyRetentionDays=null".to_string())
    );

    // Folders: open, and a refused open on the card's line.
    page.open(Folder::Logs);
    page.wait_idle();
    assert!(engine.calls().contains(&"open logs".to_string()));
    engine.fail_next("Could not open folder.");
    page.open(Folder::Data);
    page.wait_idle();
    assert_eq!(
        page.model().data_error.as_deref(),
        Some("Could not open folder.")
    );
    // The next open clears it.
    page.open(Folder::Models);
    page.wait_idle();
    assert!(page.model().data_error.is_none());
    page.copy(Folder::Failed);
    page.wait_idle();
    assert!(
        engine
            .calls()
            .contains(&format!("copy {}", fixtures::FAILED_DIR))
    );
    assert_eq!(page.model().copies, [0, 0, 0, 1], "the check shows");
    // A copy that fails is quiet: no check, no error line.
    engine.fail_next("The clipboard is busy.");
    page.copy(Folder::Failed);
    page.wait_idle();
    assert_eq!(page.model().copies, [0, 0, 0, 1]);
    assert!(page.model().error.is_none() && page.model().data_error.is_none());

    // The two deletes.
    page.clear_last();
    page.wait_idle();
    assert!(engine.calls().contains(&"clear-last".to_string()));
    engine.fail_next("The database is locked.");
    page.clear_last();
    page.wait_idle();
    assert_eq!(
        page.model().error.as_deref(),
        Some("The database is locked.")
    );
    assert!(!page.model().clearing_last);
    let (tx, rx) = std::sync::mpsc::channel();
    page.clear_history(move |ok| tx.send(ok).unwrap());
    assert!(rx.recv().unwrap());
    assert!(engine.calls().contains(&"clear-history".to_string()));
    engine.fail_next("The history could not be cleared.");
    let (tx, rx) = std::sync::mpsc::channel();
    page.clear_history(move |ok| tx.send(ok).unwrap());
    assert!(!rx.recv().unwrap());
    assert_eq!(
        page.model().data_error.as_deref(),
        Some("The history could not be cleared.")
    );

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
    page.clear_history(move |ok| tx.send(ok).unwrap());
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
    page.clear_history(move |ok| tx.send(ok).unwrap());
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
