//! The History page's model onto Slint (`ui/pages/history.slint`, through
//! its `HistoryData` global) and the page's controls back to the
//! controller. Runs on the interface thread; the controller's changes
//! arrive from its engine thread and are drawn through the event loop.
//!
//! The list's rows live in one `VecModel` that is updated in place: a row
//! whose transcript is still there keeps its element, so a control that
//! has the keyboard focus keeps it across a reload (a Copy, a selection).

use std::rc::Rc;

use chrono::{Datelike, NaiveDate};
use scribe_core::transcript::TranscriptSort;
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use super::model::{Confirm, HistoryView, RowView, Tab};
use super::{HistoryController, WeakHistory};
use crate::nav::Page;
use crate::ui::{Day, HistoryData, HistoryRow, ScribeWindow};

/// Closes a confirm dialog that stayed open, busy, after its confirm (from
/// any thread).
pub type DialogDone = Box<dyn FnOnce() + Send>;
/// What runs on a confirm, with the dialog's [`DialogDone`].
pub type OnConfirm = Box<dyn FnOnce(DialogDone)>;

/// What the page needs from the window around it.
pub trait PageShell {
    /// A confirm dialog, red when `danger`. On confirm, `then` runs with a
    /// `done` that closes the dialog; until then it shows "Working…". On
    /// cancel nothing runs.
    fn confirm(&self, confirm: Confirm, danger: bool, then: OnConfirm);
    /// Opens another page (History's Settings button).
    fn navigate(&self, page: Page);
}

pub fn day(date: Option<NaiveDate>) -> Day {
    match date {
        Some(date) => Day {
            year: date.year(),
            month: date.month() as i32,
            day: date.day() as i32,
        },
        None => Day {
            year: 0,
            month: 0,
            day: 0,
        },
    }
}

pub fn date(day: &Day) -> Option<NaiveDate> {
    if day.year == 0 {
        return None;
    }
    NaiveDate::from_ymd_opt(day.year, day.month as u32, day.day as u32)
}

pub fn sort_of(index: i32) -> TranscriptSort {
    match index {
        1 => TranscriptSort::OldestFirst,
        2 => TranscriptSort::Longest,
        _ => TranscriptSort::NewestFirst,
    }
}

fn row(view: &RowView) -> HistoryRow {
    HistoryRow {
        id: view.id.as_str().into(),
        first: view.first,
        date: view.date.as_str().into(),
        clamp_text: view.clamp_text.as_str().into(),
        text: view.text.as_str().into(),
        meta: view.meta.as_str().into(),
        can_expand: view.can_expand,
        expanded: view.expanded,
        selected: view.selected,
        busy: view.busy,
        has_audio: view.has_audio,
        playing: view.playing,
        play_label: view.play_label.as_str().into(),
        insert_label: view.insert_label.as_str().into(),
        offer_analyze: view.offer_analyze,
        analyze_label: view.analyze_label.as_str().into(),
        analysis: view.analysis.as_str().into(),
        analysis_model: view.analysis_model.to_uppercase().into(),
        paragraphs: strings(&view.paragraphs),
        analysis_lines: strings(&view.analysis_lines),
    }
}

fn strings(lines: &[String]) -> ModelRc<slint::SharedString> {
    ModelRc::new(VecModel::from(
        lines
            .iter()
            .map(|l| slint::SharedString::from(l.as_str()))
            .collect::<Vec<_>>(),
    ))
}

/// Whether two rows show the same: the line lists are models (compared by
/// identity), and follow `text` and `analysis`, which are compared.
fn same_row(old: &HistoryRow, new: &HistoryRow) -> bool {
    let mut probe = new.clone();
    probe.paragraphs = old.paragraphs.clone();
    probe.analysis_lines = old.analysis_lines.clone();
    probe == *old
}

/// Brings the list's rows to `rows`, keeping every row element whose
/// transcript is in the same place.
fn sync_rows(model: &VecModel<HistoryRow>, rows: Vec<HistoryRow>) {
    let same_ids = model.row_count() == rows.len()
        && rows
            .iter()
            .enumerate()
            .all(|(i, r)| model.row_data(i).is_some_and(|old| old.id == r.id));
    if same_ids {
        for (i, r) in rows.into_iter().enumerate() {
            if !model.row_data(i).is_some_and(|old| same_row(&old, &r)) {
                model.set_row_data(i, r);
            }
        }
    } else {
        model.set_vec(rows);
    }
}

/// Draws `view` on the window.
pub fn show(ui: &ScribeWindow, view: &HistoryView) {
    let data = ui.global::<HistoryData>();
    data.set_tab(match view.tab {
        Tab::Dictations => 0,
        Tab::Notes => 1,
    });
    data.set_heading(view.heading.as_str().into());
    data.set_records(view.records.as_str().into());
    data.set_notes_hint(view.notes_hint);
    data.set_history_disabled(view.history_disabled);
    data.set_loading_panel(view.loading_panel);
    data.set_empty_message(view.empty_message.clone().unwrap_or_default().into());
    data.set_error(view.error.clone().unwrap_or_default().into());
    data.set_can_previous(view.can_previous);
    data.set_can_next(view.can_next);
    data.set_all_selected(view.all_selected);
    data.set_select_all_enabled(view.select_all_enabled);
    data.set_combine_enabled(view.combine_enabled);
    data.set_combine_text(view.combine_text.as_str().into());
    data.set_clear_shown(view.clear_shown);
    data.set_clear_enabled(view.clear_enabled);
    data.set_clear_text(view.clear_text.as_str().into());
    match &view.combine {
        Some(combine) => {
            data.set_combined_text(combine.text.as_str().into());
            data.set_combined_count(combine.count.as_str().into());
            data.set_saving_combined(combine.saving);
            data.set_combine_copied(combine.copied);
            data.set_combine_open(true);
        }
        None => data.set_combine_open(false),
    }
    let rows: Vec<HistoryRow> = view.rows.iter().map(row).collect();
    let current = data.get_rows();
    match current.as_any().downcast_ref::<VecModel<HistoryRow>>() {
        Some(model) => sync_rows(model, rows),
        None => data.set_rows(ModelRc::new(VecModel::from(rows))),
    }
}

/// Wires the window's History page to `controller`: a fresh view (today's
/// page starts empty each time it opens), every control to its action, and
/// each change of the model drawn. Every callback holds the controller
/// weakly, so the page's state goes when the window drops the controller.
pub fn bind(ui: &ScribeWindow, controller: &HistoryController, shell: Rc<dyn PageShell>) {
    bind_with(ui, controller, shell, |_| {});
}

/// `bind`, with `after_show` called with the view after each change of the
/// model is drawn (not for the first view, which `bind` draws itself): the
/// web demo notes a little of it for its tests.
pub fn bind_with(
    ui: &ScribeWindow,
    controller: &HistoryController,
    shell: Rc<dyn PageShell>,
    after_show: impl Fn(&HistoryView) + Send + Sync + 'static,
) {
    let after_show = std::sync::Arc::new(after_show);
    let data = ui.global::<HistoryData>();
    data.set_query("".into());
    data.set_from(day(None));
    data.set_to(day(None));
    data.set_sort(0);
    data.set_today(day(Some(controller.model().zone.today())));
    data.set_rows(ModelRc::new(VecModel::<HistoryRow>::default()));
    show(ui, &controller.model().view());

    let weak_ui = ui.as_weak();
    let weak = controller.downgrade();
    controller.on_change(move || {
        let weak = weak.clone();
        let after_show = after_show.clone();
        let _ = weak_ui.upgrade_in_event_loop(move |ui| {
            if let Some(controller) = weak.upgrade() {
                let view = controller.model().view();
                show(&ui, &view);
                after_show(&view);
            }
        });
    });

    let with = |weak: &WeakHistory| weak.upgrade();
    let w = controller.downgrade();
    data.on_tab_changed(move |tab| {
        if let Some(c) = with(&w) {
            c.set_tab(if tab == 1 {
                Tab::Notes
            } else {
                Tab::Dictations
            });
        }
    });
    let w = controller.downgrade();
    data.on_query_edited(move |text| {
        if let Some(c) = with(&w) {
            c.set_query(&text);
        }
    });
    let w = controller.downgrade();
    data.on_from_changed(move |d| {
        if let Some(c) = with(&w) {
            c.set_from(date(&d));
        }
    });
    let w = controller.downgrade();
    data.on_to_changed(move |d| {
        if let Some(c) = with(&w) {
            c.set_to(date(&d));
        }
    });
    let w = controller.downgrade();
    data.on_sort_changed(move |i| {
        if let Some(c) = with(&w) {
            c.set_sort(sort_of(i));
        }
    });
    let w = controller.downgrade();
    let s = shell.clone();
    data.on_clear_all(move || {
        let Some(c) = with(&w) else { return };
        let confirm = c.model().clear_confirm();
        let w = c.downgrade();
        s.confirm(
            confirm,
            true,
            Box::new(move |done| match w.upgrade() {
                Some(c) => c.clear(done),
                None => done(),
            }),
        );
    });
    let w = controller.downgrade();
    let s = shell.clone();
    data.on_open_settings(move || {
        if let Some(c) = with(&w) {
            // `settingsTabToView`: "notes" opens Local AI, "history" Your data.
            s.navigate(if c.model().notes_only() {
                Page::LocalAi
            } else {
                Page::YourData
            });
        }
    });
    let w = controller.downgrade();
    data.on_combine(move || {
        if let Some(c) = with(&w) {
            c.combine();
        }
    });
    let w = controller.downgrade();
    data.on_select_all(move || {
        if let Some(c) = with(&w) {
            c.toggle_select_all();
        }
    });
    let w = controller.downgrade();
    data.on_retry(move || {
        if let Some(c) = with(&w) {
            c.retry();
        }
    });
    let w = controller.downgrade();
    data.on_previous(move || {
        if let Some(c) = with(&w) {
            c.previous();
        }
    });
    let w = controller.downgrade();
    data.on_next(move || {
        if let Some(c) = with(&w) {
            c.next();
        }
    });
    let w = controller.downgrade();
    data.on_toggle_select(move |id| {
        if let Some(c) = with(&w) {
            c.toggle_select(&id);
        }
    });
    let w = controller.downgrade();
    data.on_toggle_expand(move |id| {
        if let Some(c) = with(&w) {
            c.toggle_expanded(&id);
        }
    });
    let w = controller.downgrade();
    data.on_play(move |id| {
        if let Some(c) = with(&w) {
            c.play(&id);
        }
    });
    let w = controller.downgrade();
    data.on_copy_audio(move |id| {
        if let Some(c) = with(&w) {
            c.copy_audio(&id);
        }
    });
    let w = controller.downgrade();
    data.on_copy(move |id| {
        if let Some(c) = with(&w) {
            c.copy(&id);
        }
    });
    let w = controller.downgrade();
    data.on_open_externally(move |id| {
        if let Some(c) = with(&w) {
            c.open_externally(&id);
        }
    });
    let w = controller.downgrade();
    data.on_insert(move |id| {
        if let Some(c) = with(&w) {
            c.paste(&id);
        }
    });
    let w = controller.downgrade();
    let s = shell;
    data.on_delete(move |id| {
        let Some(c) = with(&w) else { return };
        let Some(confirm) = c.model().delete_confirm(&id) else {
            return;
        };
        let w = c.downgrade();
        s.confirm(
            confirm,
            true,
            Box::new(move |done| match w.upgrade() {
                Some(c) => c.delete(&id, done),
                None => done(),
            }),
        );
    });
    let w = controller.downgrade();
    data.on_analyze(move |id| {
        if let Some(c) = with(&w) {
            c.analyze(&id);
        }
    });
    let w = controller.downgrade();
    data.on_save_combined(move || {
        if let Some(c) = with(&w) {
            c.save_combined();
        }
    });
    let w = controller.downgrade();
    data.on_copy_combined(move || {
        if let Some(c) = with(&w) {
            c.copy_combined();
        }
    });
    let w = controller.downgrade();
    data.on_close_combine(move || {
        if let Some(c) = with(&w) {
            c.close_combine();
        }
    });
}
