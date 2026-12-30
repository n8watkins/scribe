//! The Your data page's model onto Slint (`ui/pages/your_data.slint`,
//! through its `YourDataData` global) and the page's controls back to the
//! controller. Runs on the interface thread; the controller's changes
//! arrive from its engine thread and are drawn through the event loop.
//! "All audio" and "All history" ask through the frame's danger dialog (the
//! window's [`PageShell`], as History's deletes do).

use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, VecModel};

use super::engine::{Change, ExportFormat, ExportScope, Folder, RETENTIONS, Retention};
use super::fixtures::{Dialogs, FixtureYourData};
use super::model::{
    CLEAR_CONFIRM, CLEAR_MESSAGE, CLEAR_STATS_TOO, CLEAR_TITLE, REMOVE_BACKUP_CONFIRM,
    REMOVE_BACKUP_MESSAGE, REMOVE_BACKUP_TITLE, YourDataModel, audio_choices, audio_confirm,
    free_text, import_message, keep_older_label, older_message, retention_index, shorter_confirm,
    size_texts, stats_confirm, switch_backup_note,
};
use super::{WeakYourData, YourDataController};
use crate::pages::history::model::Confirm;
use crate::pages::history::show::PageShell;
use crate::ui::{ScribeWindow, YourDataData};

fn index_of<T: PartialEq>(all: &[T], item: &T) -> i32 {
    all.iter().position(|x| x == item).unwrap_or(0) as i32
}

fn folder(index: i32) -> Option<Folder> {
    usize::try_from(index)
        .ok()
        .and_then(|i| Folder::ALL.get(i).copied())
}

/// What the "All history" dialog says.
pub fn clear_confirm() -> Confirm {
    Confirm {
        title: CLEAR_TITLE.into(),
        message: CLEAR_MESSAGE.into(),
        confirm: CLEAR_CONFIRM.into(),
    }
}

/// What the "Remove now" dialog says.
pub fn remove_backup_confirm() -> Confirm {
    Confirm {
        title: REMOVE_BACKUP_TITLE.into(),
        message: REMOVE_BACKUP_MESSAGE.into(),
        confirm: REMOVE_BACKUP_CONFIRM.into(),
    }
}

/// Draws `model`.
pub fn show(ui: &ScribeWindow, model: &YourDataModel) {
    let data = ui.global::<YourDataData>();
    let s = &model.settings;
    // The times as they work, not as stored: audio goes with its text.
    let kept = s.windows();
    data.set_keep_history(s.keep_history);
    data.set_keep_dictations(retention_index(kept.dictations) as i32);
    data.set_dictation_audio_choices(audio_choices(kept.dictations) as i32);
    data.set_keep_dictation_audio(retention_index(kept.dictation_audio) as i32);
    data.set_keep_notes(retention_index(kept.notes) as i32);
    data.set_note_audio_choices(audio_choices(kept.notes) as i32);
    data.set_keep_note_audio(retention_index(kept.note_audio) as i32);
    data.set_save_clips(s.save_clips);
    data.set_keep_usage_stats(s.keep_usage_stats);
    data.set_saving(model.saving);
    data.set_error(model.error.as_deref().unwrap_or_default().into());
    data.set_data_error(model.data_error.as_deref().unwrap_or_default().into());
    let sizes = model.sizes.as_ref();
    data.set_measured(sizes.is_some());
    let texts = size_texts(sizes).map(slint::SharedString::from);
    data.set_sizes(ModelRc::new(VecModel::from(texts.to_vec())));
    data.set_free(free_text(sizes).into());
    data.set_backup_note(
        model
            .switch_backup
            .as_ref()
            .map(switch_backup_note)
            .unwrap_or_default()
            .into(),
    );
    data.set_removing_backup(model.removing_backup);
    data.set_clearing_last(model.clearing_last);
    data.set_deleting_audio(model.deleting_audio);
    data.set_clearing_history(model.clearing_history);
    data.set_deleting_stats(model.deleting_stats);
    data.set_export_format(index_of(&ExportFormat::ALL, &model.export_format));
    data.set_export_scope(index_of(&ExportScope::ALL, &model.export_scope));
    data.set_exporting(model.exporting);
    data.set_importing(model.importing);
    data.set_notice(model.notice.as_deref().unwrap_or_default().into());
    data.set_sync_error(model.sync_error.as_deref().unwrap_or_default().into());
    match &model.preview {
        Some(preview) => {
            let file = &preview.file;
            data.set_restore_message(import_message(file).into());
            data.set_restore_notes(file.notes as i32);
            data.set_restore_dictations(file.dictations as i32);
            data.set_restore_conflicts(file.conflicts as i32);
            data.set_replace(model.replace);
            data.set_older_message(older_message(&preview.older).into());
            data.set_keep_older_label(keep_older_label(&preview.older).into());
            data.set_keep_older(model.keep_older);
            data.set_restore_open(true);
        }
        None => {
            data.set_restore_open(false);
            data.set_replace(false);
        }
    }
}

/// A proof run's request for the page (`your-data <request>` in the
/// window's request file), on its fixture engine and through the same
/// callbacks the page's controls call:
///
/// - `fail <message>`: the engine's next command fails;
/// - `dialogs choose|cancel`: what its save and open dialogs answer;
/// - `conflicts on|off`: whether the backup holds transcripts already here;
/// - `older <dictations>`: how many of the backup's are past the window;
/// - `past <entries> <recordings>`: what a shorter window would delete;
/// - `reset`: the defaults stored again (the next opening shows them);
/// - `old-install`: the settings of one from before audio had its own time;
/// - `keep-history on|off`, `open <row>`, `export`, `choose`, `clear`,
///   `delete-audio`, `delete-stats`: the History card's first switch, a
///   folder's open button, Export…, Choose backup…, All history, All audio
///   and the usage stats' Delete, as a click does.
pub fn proof_request(ui: Option<&ScribeWindow>, fixture: &FixtureYourData, words: &[&str]) {
    let data = ui.map(|ui| ui.global::<YourDataData>());
    match (words, data) {
        (["fail", message @ ..], _) => fixture.fail_next(&message.join(" ")),
        (["dialogs", answer], _) => fixture.set_dialogs(if *answer == "cancel" {
            Dialogs::Cancel
        } else {
            Dialogs::Choose
        }),
        (["conflicts", on], _) => fixture.set_no_conflicts(*on != "on"),
        (["older", n], _) => fixture.set_older(n.parse().unwrap_or(0)),
        (["past", entries, recordings], _) => fixture.set_past(
            entries.parse().unwrap_or(0),
            recordings.parse().unwrap_or(0),
        ),
        (["reset"], _) => fixture.set_settings(FixtureYourData::new(None).stored()),
        (["old-install"], _) => fixture.set_settings(super::fixtures::old_install()),
        (["keep-history", on], Some(data)) => {
            let on = *on == "on";
            data.set_keep_history(on);
            data.invoke_keep_history_changed(on);
        }
        (["open", row], Some(data)) => match row.parse::<i32>() {
            Ok(row) => data.invoke_open_folder(row),
            Err(_) => log::warn!("Proof run: no folder row {row}"),
        },
        (["export"], Some(data)) => data.invoke_export(),
        (["choose"], Some(data)) => data.invoke_choose_backup(),
        (["clear"], Some(data)) => data.invoke_clear_history(),
        (["delete-audio"], Some(data)) => data.invoke_delete_audio(),
        (["delete-stats"], Some(data)) => data.invoke_delete_usage_stats(),
        _ => log::warn!("Proof run: no such Your data request: {}", words.join(" ")),
    }
}

fn with(weak: &WeakYourData) -> Option<YourDataController> {
    weak.upgrade()
}

/// Wires the open page to `controller`: what it shows follows the model,
/// and its controls reach the controller (and the frame's dialog, through
/// `shell`).
pub fn bind(ui: &ScribeWindow, controller: &YourDataController, shell: Rc<dyn PageShell>) {
    show(ui, &controller.model());
    let weak_ui = ui.as_weak();
    let weak = controller.downgrade();
    controller.on_change(move || {
        let weak = weak.clone();
        let _ = weak_ui.upgrade_in_event_loop(move |ui| {
            if let Some(controller) = weak.upgrade() {
                let model = controller.model();
                show(&ui, &model);
                if model.shorter.is_some() {
                    ui.global::<YourDataData>().invoke_ask_shorter();
                }
            }
        });
    });
    let data = ui.global::<YourDataData>();

    // A shorter window that deletes something: the danger dialog first, with
    // how much; the drop-down shows what is stored until it is confirmed.
    let w = controller.downgrade();
    let shorter_shell = shell.clone();
    data.on_ask_shorter(move || {
        let Some(shorter) = with(&w).and_then(|c| c.take_shorter()) else {
            return;
        };
        let Some(confirm) = shorter_confirm(&shorter) else {
            return;
        };
        let w = w.clone();
        shorter_shell.confirm(
            confirm,
            true,
            Box::new(move |done| match w.upgrade() {
                Some(c) => c.set_confirmed(shorter.change, done),
                None => done(),
            }),
        );
    });

    let w = controller.downgrade();
    data.on_keep_history_changed(move |on| {
        if let Some(c) = with(&w) {
            c.set(Change::KeepHistory(on));
        }
    });
    let w = controller.downgrade();
    data.on_save_clips_changed(move |on| {
        if let Some(c) = with(&w) {
            c.set(Change::SaveClips(on));
        }
    });
    let w = controller.downgrade();
    data.on_keep_usage_stats_changed(move |on| {
        if let Some(c) = with(&w) {
            c.set(Change::KeepUsageStats(on));
        }
    });
    // The four times: a drop-down's row is the choice's place in `RETENTIONS`.
    let keep = |change: fn(Retention) -> Change| {
        let w = controller.downgrade();
        move |i: i32| {
            if let (Some(c), Some(r)) = (
                with(&w),
                usize::try_from(i).ok().and_then(|i| RETENTIONS.get(i)),
            ) {
                c.set(change(*r));
            }
        }
    };
    data.on_keep_dictations_changed(keep(Change::KeepDictations));
    data.on_keep_dictation_audio_changed(keep(Change::KeepDictationAudio));
    data.on_keep_notes_changed(keep(Change::KeepNotes));
    data.on_keep_note_audio_changed(keep(Change::KeepNoteAudio));
    let w = controller.downgrade();
    data.on_retry(move || {
        if let Some(c) = with(&w) {
            c.refresh();
        }
    });
    let w = controller.downgrade();
    data.on_open_folder(move |i| {
        if let (Some(c), Some(f)) = (with(&w), folder(i)) {
            c.open(f);
        }
    });
    // "Remove now": the danger dialog first, as "All history"; "Working…"
    // while it removes, closed when done.
    let w = controller.downgrade();
    let backup_shell = shell.clone();
    data.on_remove_backup(move || {
        if with(&w).is_none() {
            return;
        }
        let w = w.clone();
        backup_shell.confirm(
            remove_backup_confirm(),
            true,
            Box::new(move |done| match w.upgrade() {
                Some(c) => c.remove_backup(done),
                None => done(),
            }),
        );
    });
    let w = controller.downgrade();
    data.on_clear_last(move || {
        if let Some(c) = with(&w) {
            c.clear_last();
        }
    });
    // "All audio": the same dialog, with how much it frees.
    let w = controller.downgrade();
    let audio_shell = shell.clone();
    data.on_delete_audio(move || {
        let Some(page) = with(&w) else {
            return;
        };
        let w = w.clone();
        audio_shell.confirm(
            audio_confirm(page.model().sizes.as_ref()),
            true,
            Box::new(move |done| match w.upgrade() {
                Some(c) => c.delete_audio(move |_| done()),
                None => done(),
            }),
        );
    });
    // The usage stats' "Delete": the same dialog.
    let w = controller.downgrade();
    let stats_shell = shell.clone();
    data.on_delete_usage_stats(move || {
        let Some(page) = with(&w) else {
            return;
        };
        let w = w.clone();
        stats_shell.confirm(
            stats_confirm(page.model().settings.keep_usage_stats),
            true,
            Box::new(move |done| match w.upgrade() {
                Some(c) => c.delete_usage_stats(move |_| done()),
                None => done(),
            }),
        );
    });
    // "All history": the danger dialog, with the usage stats as a choice in
    // it, "Working…" while it clears, closed when done. A failure is said on
    // the card's error line; today's dialog stays open over it instead
    // (recorded in docs/PARITY.md).
    let w = controller.downgrade();
    data.on_clear_history(move || {
        if with(&w).is_none() {
            return;
        }
        let w = w.clone();
        shell.confirm_with(
            clear_confirm(),
            CLEAR_STATS_TOO,
            Box::new(move |stats_too, done| match w.upgrade() {
                Some(c) => c.clear_history(stats_too, move |_| done()),
                None => done(),
            }),
        );
    });
    let w = controller.downgrade();
    data.on_export_format_changed(move |i| {
        if let (Some(c), Some(f)) = (
            with(&w),
            usize::try_from(i)
                .ok()
                .and_then(|i| ExportFormat::ALL.get(i)),
        ) {
            c.set_export_format(*f);
        }
    });
    let w = controller.downgrade();
    data.on_export_scope_changed(move |i| {
        if let (Some(c), Some(s)) = (
            with(&w),
            usize::try_from(i)
                .ok()
                .and_then(|i| ExportScope::ALL.get(i)),
        ) {
            c.set_export_scope(*s);
        }
    });
    let w = controller.downgrade();
    data.on_export(move || {
        if let Some(c) = with(&w) {
            c.export();
        }
    });
    let w = controller.downgrade();
    data.on_choose_backup(move || {
        if let Some(c) = with(&w) {
            c.choose_backup();
        }
    });
    let w = controller.downgrade();
    data.on_replace_changed(move |on| {
        if let Some(c) = with(&w) {
            c.set_replace(on);
        }
    });
    let w = controller.downgrade();
    data.on_keep_older_changed(move |on| {
        if let Some(c) = with(&w) {
            c.set_keep_older(on);
        }
    });
    let w = controller.downgrade();
    data.on_restore(move || {
        if let Some(c) = with(&w) {
            c.restore();
        }
    });
    let w = controller.downgrade();
    data.on_cancel_restore(move || {
        if let Some(c) = with(&w) {
            c.cancel_restore();
        }
    });
}
