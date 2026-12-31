//! The History page's model onto Slint (`ui/pages/history.slint`, through
//! its `HistoryData` global) and the page's controls back to the
//! controller. Runs on the interface thread; the controller's changes
//! arrive from its engine thread and are drawn through the event loop.
//!
//! The list's rows live in one `VecModel` that is updated in place: a row
//! whose transcript is still there keeps its element, so a control that
//! has the keyboard focus keeps it across a reload (a Copy, a selection).

use std::rc::Rc;

use chrono::{Datelike, NaiveDate, Utc};
use scribe_core::transcript::TranscriptSort;
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use super::fix::FixView;
use super::model::{Confirm, HistoryView, RowView, Tab};
use super::space::{Ask, RemovalView, SpaceView};
use super::{HistoryController, WeakHistory, words};
use crate::nav::Page;
use crate::ui::{Day, FixRule, HistoryData, HistoryRow, ScribeWindow, WordSpan};

/// Closes a confirm dialog that stayed open, busy, after its confirm (from
/// any thread).
pub type DialogDone = Box<dyn FnOnce() + Send>;
/// What runs on a confirm, with the dialog's [`DialogDone`].
pub type OnConfirm = Box<dyn FnOnce(DialogDone)>;
/// The same, with whether the dialog's choice was ticked.
pub type OnConfirmWith = Box<dyn FnOnce(bool, DialogDone)>;

/// What the page needs from the window around it.
pub trait PageShell {
    /// A confirm dialog, red when `danger`. On confirm, `then` runs with a
    /// `done` that closes the dialog; until then it shows "Working…". On
    /// cancel nothing runs.
    fn confirm(&self, confirm: Confirm, danger: bool, then: OnConfirm);
    /// [`Self::confirm`], not red, that opens on Cancel: for what a stray
    /// Enter must not do, though it deletes nothing by itself (what an
    /// assistant may read, an entry that is kept for less time from then on).
    fn confirm_carefully(&self, confirm: Confirm, then: OnConfirm);
    /// A red confirm dialog with a choice in it, `option`, not ticked.
    fn confirm_with(&self, confirm: Confirm, _option: &str, then: OnConfirmWith) {
        self.confirm(confirm, true, Box::new(move |done| then(false, done)));
    }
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
        kind_label: view.kind_label.as_str().into(),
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
        words_before: ModelRc::new(VecModel::from(
            view.words_before
                .iter()
                .map(|&n| int(n))
                .collect::<Vec<_>>(),
        )),
        fix_from: view.fixing.map_or(-1, |(from, _)| int(from)),
        fix_to: view.fixing.map_or(-1, |(_, to)| int(to)),
    }
}

fn int(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

fn index(n: i32) -> usize {
    usize::try_from(n).unwrap_or(0)
}

fn strings(lines: &[String]) -> ModelRc<slint::SharedString> {
    ModelRc::new(VecModel::from(
        lines
            .iter()
            .map(|l| slint::SharedString::from(l.as_str()))
            .collect::<Vec<_>>(),
    ))
}

/// `new` with the line lists `old` has where they say the same. The lists
/// are models, compared by identity: a new one would make its lines' elements
/// again, under a pointer that is just choosing a word there.
fn keeping_lines(old: &HistoryRow, mut new: HistoryRow) -> HistoryRow {
    if old.text == new.text {
        new.paragraphs = old.paragraphs.clone();
        if old.expanded == new.expanded {
            new.words_before = old.words_before.clone();
        }
    }
    if old.analysis == new.analysis {
        new.analysis_lines = old.analysis_lines.clone();
    }
    new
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
            let Some(old) = model.row_data(i) else {
                continue;
            };
            let r = keeping_lines(&old, r);
            if r != old {
                model.set_row_data(i, r);
            }
        }
    } else {
        model.set_vec(rows);
    }
}

/// The box that fixes a word (`fix-stage` numbers what it asks).
fn show_fix(data: &HistoryData, fix: Option<&FixView>) {
    let (stage, error) = match fix {
        None => (0, &None),
        Some(FixView::Asking { text, rules, error }) => {
            data.set_fix_text(text.as_str().into());
            let rules = rules.iter().map(|(line, put_back)| FixRule {
                line: line.as_str().into(),
                put_back: put_back.as_str().into(),
            });
            let rules = rules.collect::<Vec<_>>();
            // The same rules keep their buttons, and with them the focus.
            if !data.get_fix_rules().iter().eq(rules.iter().cloned()) {
                data.set_fix_rules(ModelRc::new(VecModel::from(rules)));
            }
            (1, error)
        }
        Some(FixView::Question {
            text,
            warnings,
            error,
        }) => {
            data.set_fix_message(text.as_str().into());
            data.set_fix_warnings(strings(warnings));
            (2, error)
        }
        Some(FixView::Done {
            message,
            turn_on,
            error,
        }) => {
            data.set_fix_message(message.as_str().into());
            data.set_fix_turn_on(*turn_on);
            (3, error)
        }
    };
    if stage != 3 {
        data.set_fix_turn_on(false);
    }
    data.set_fix_error(error.clone().unwrap_or_default().into());
    data.set_fix_stage(stage);
}

/// The header's button and its menu.
fn show_space(data: &HistoryData, space: &SpaceView) {
    data.set_space_size(space.size.as_str().into());
    data.set_space_about(space.about.as_str().into());
    data.set_audio_size(space.audio_size.as_str().into());
    data.set_audio_rule(space.audio_rule.as_str().into());
    data.set_text_size(space.text_size.as_str().into());
    data.set_text_rule(space.text_rule.as_str().into());
}

/// The question before a delete. Its words stay as it closes.
fn show_removal(data: &HistoryData, removal: Option<&RemovalView>) {
    if let Some(removal) = removal {
        data.set_removal_title(removal.title.as_str().into());
        data.set_removal_message(removal.message.as_str().into());
        data.set_removal_audio_note(removal.audio_note.as_str().into());
        data.set_removal_text_note(removal.text_note.as_str().into());
        data.set_removal_also(removal.also.as_str().into());
        data.set_removal_also_note(removal.also_note.as_str().into());
        data.set_removal_also_on(removal.also_on);
        data.set_removal_foot(removal.foot.as_str().into());
        data.set_removal_confirm(removal.confirm.as_str().into());
        data.set_removal_with_text(removal.with_text);
        data.set_removal_busy(removal.busy);
    }
    data.set_removal_open(removal.is_some());
}

/// Draws `view` on the window.
pub fn show(ui: &ScribeWindow, view: &HistoryView) {
    let data = ui.global::<HistoryData>();
    data.set_tab(match view.tab {
        Tab::Dictations => 0,
        Tab::Notes => 1,
    });
    show_space(&data, &view.space);
    show_removal(&data, view.removal.as_ref());
    data.set_delete_enabled(view.delete_enabled);
    data.set_delete_text(view.delete_text.as_str().into());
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
    if view.rows.iter().all(|row| row.fixing.is_none()) {
        data.set_fix_placed(false);
    }
    show_fix(&data, view.fix.as_ref());
    let rows: Vec<HistoryRow> = view.rows.iter().map(row).collect();
    let current = data.get_rows();
    match current.as_any().downcast_ref::<VecModel<HistoryRow>>() {
        Some(model) => sync_rows(model, rows),
        None => data.set_rows(ModelRc::new(VecModel::from(rows))),
    }
}

/// Asks before these entries are deleted: the page's own question when there
/// is audio or something to say of the Timeline, else the window's dialog.
fn ask_delete(controller: &HistoryController, ids: Vec<String>, shell: &dyn PageShell) {
    let model = controller.model();
    if model.timeline_matters(&ids) {
        return controller.ask_with_timeline(ids);
    }
    let confirm = match model.ask_delete(&ids) {
        Some(Ask::Choice(removal)) => return controller.ask(removal),
        Some(Ask::Plain(confirm)) => confirm,
        None => return,
    };
    let page = controller.downgrade();
    shell.confirm(
        confirm,
        true,
        Box::new(move |done| match page.upgrade() {
            Some(page) => page.delete(&ids, done),
            None => done(),
        }),
    );
}

/// Makes the entry a note, or a dictation; asks first when something would be
/// lost by it.
fn change_kind(controller: &HistoryController, id: String, shell: &dyn PageShell) {
    let Some((note, question)) = controller.model().ask_kind(&id, Utc::now()) else {
        return;
    };
    let Some(question) = question else {
        return controller.set_kind(&id, note, || {});
    };
    let page = controller.downgrade();
    let then: OnConfirm = Box::new(move |done| match page.upgrade() {
        Some(page) => page.set_kind(&id, note, done),
        None => done(),
    });
    if question.deletes {
        shell.confirm_carefully(question.confirm, then);
    } else {
        shell.confirm(question.confirm, false, then);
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
    data.set_space_open(false);
    data.on_words(|text| {
        let spans = words::words(&text).into_iter().map(|word| WordSpan {
            start: int(word.start),
            end: int(word.end),
        });
        ModelRc::new(VecModel::from(spans.collect::<Vec<_>>()))
    });
    data.on_reach(|text, from, to| int(words::reach(&text, index(from), index(to))));
    data.on_said(|text, from, to| {
        words::place(&text, index(from), index(to))
            .map(|place| place.text)
            .unwrap_or_default()
            .into()
    });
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
    let weak_ui = ui.as_weak();
    data.on_tab_changed(move |tab| {
        // The menu is the other tab's.
        if let Some(ui) = weak_ui.upgrade() {
            ui.global::<HistoryData>().set_space_open(false);
        }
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
        let confirm = match c.model().ask_clear() {
            Ask::Choice(removal) => return c.ask(removal),
            Ask::Plain(confirm) => confirm,
        };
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
    let s = shell.clone();
    data.on_delete(move |id| {
        if let Some(c) = with(&w) {
            ask_delete(&c, vec![id.to_string()], s.as_ref());
        }
    });
    let w = controller.downgrade();
    let s = shell.clone();
    data.on_delete_selected(move || {
        if let Some(c) = with(&w) {
            ask_delete(&c, c.model().selected, s.as_ref());
        }
    });
    let w = controller.downgrade();
    let s = shell.clone();
    data.on_change_kind(move |id| {
        if let Some(c) = with(&w) {
            change_kind(&c, id.to_string(), s.as_ref());
        }
    });
    let w = controller.downgrade();
    data.on_choose_removal(move |with_text| {
        if let Some(c) = with(&w) {
            c.choose_removal(with_text);
        }
    });
    let w = controller.downgrade();
    data.on_tick_timeline(move |on| {
        if let Some(c) = with(&w) {
            c.tick_timeline(on);
        }
    });
    let w = controller.downgrade();
    data.on_cancel_removal(move || {
        if let Some(c) = with(&w) {
            c.cancel_removal();
        }
    });
    let w = controller.downgrade();
    data.on_confirm_removal(move || {
        if let Some(c) = with(&w) {
            c.confirm_removal();
        }
    });
    let w = controller.downgrade();
    data.on_show_file(move |id| {
        if let Some(c) = with(&w) {
            c.show_file(&id);
        }
    });
    let w = controller.downgrade();
    data.on_open_audio_folder(move || {
        if let Some(c) = with(&w) {
            c.open_audio_folder();
        }
    });
    let s = shell;
    data.on_change_times(move || s.navigate(Page::YourData));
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
    let w = controller.downgrade();
    data.on_choose_words(move |id, text, from, to| {
        if let Some(c) = with(&w) {
            c.choose_words(&id, &text, index(from), index(to));
        }
    });
    let w = controller.downgrade();
    data.on_fix(move |written| {
        if let Some(c) = with(&w) {
            c.fix(&written);
        }
    });
    let w = controller.downgrade();
    data.on_fix_every_time(move || {
        if let Some(c) = with(&w) {
            c.fix_every_time();
        }
    });
    let w = controller.downgrade();
    data.on_put_back(move |rule| {
        if let Some(c) = with(&w) {
            c.put_back(index(rule));
        }
    });
    let w = controller.downgrade();
    data.on_turn_rule_on(move || {
        if let Some(c) = with(&w) {
            c.turn_rule_on();
        }
    });
    let w = controller.downgrade();
    data.on_close_fix(move || {
        if let Some(c) = with(&w) {
            c.close_fix();
        }
    });
}
