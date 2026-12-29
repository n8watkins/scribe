//! The Words page's model onto Slint (`ui/pages/words.slint`, through its
//! `WordsData` global) and the page's controls back to the controller. Runs
//! on the interface thread; the controller's changes arrive from its engine
//! thread and are drawn through the event loop.
//!
//! A field's text is set only when the model's differs from what the field
//! shows, so a field being typed in keeps its caret.

use std::rc::Rc;

use scribe_core::text_replace::TextReplacement;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::WordsController;
use super::model::{More, PARAKEET_NOTE, Paragraph, WordsView};
use super::suggestions::{DecidedRow, SuggestionsView, WaitingRow};
use crate::nav::Page;
use crate::pages::history::show::PageShell;
use crate::ui::{
    ScribeWindow, WordsData, WordsDecided, WordsExample, WordsParagraph, WordsRow,
    WordsSuggestions, WordsWaiting,
};

fn set_text(get: SharedString, value: &str, set: impl FnOnce(SharedString)) {
    if get.as_str() != value {
        set(value.into());
    }
}

/// A paragraph, set only when its text changed, so its words are not laid
/// out again on every redraw.
fn set_paragraph(get: WordsParagraph, value: &Paragraph, set: impl FnOnce(WordsParagraph)) {
    let words: Vec<SharedString> = value.words.iter().map(|w| w.as_str().into()).collect();
    let same_words =
        get.words.row_count() == words.len() && get.words.iter().zip(&words).all(|(a, b)| a == *b);
    if get.text.as_str() != value.text || !same_words {
        set(WordsParagraph {
            text: value.text.as_str().into(),
            words: ModelRc::from(Rc::new(VecModel::from(words))),
        });
    }
}

/// A list model that changes only where it differs, so the list keeps its
/// elements (and the focus in them) when a row is added or removed at the
/// end.
fn update<T: Clone + PartialEq + 'static>(
    current: ModelRc<T>,
    rows: Vec<T>,
    set: impl FnOnce(ModelRc<T>),
) {
    if let Some(model) = current.as_any().downcast_ref::<VecModel<T>>() {
        for (i, row) in rows.iter().enumerate() {
            if i < model.row_count() {
                if model.row_data(i).as_ref() != Some(row) {
                    model.set_row_data(i, row.clone());
                }
            } else {
                model.push(row.clone());
            }
        }
        while model.row_count() > rows.len() {
            model.remove(model.row_count() - 1);
        }
        return;
    }
    set(ModelRc::from(Rc::new(VecModel::from(rows))));
}

/// A list whose rows have an id: a row that stays keeps its element, and so
/// the keyboard's focus, when others come before it or go.
fn update_by_id<T: Clone + 'static>(
    current: ModelRc<T>,
    rows: Vec<T>,
    id: impl Fn(&T) -> SharedString,
    same: impl Fn(&T, &T) -> bool,
    set: impl FnOnce(ModelRc<T>),
) {
    let Some(model) = current.as_any().downcast_ref::<VecModel<T>>() else {
        set(ModelRc::from(Rc::new(VecModel::from(rows))));
        return;
    };
    let stays: Vec<SharedString> = rows.iter().map(&id).collect();
    for at in (0..model.row_count()).rev() {
        if model
            .row_data(at)
            .is_some_and(|row| !stays.contains(&id(&row)))
        {
            model.remove(at);
        }
    }
    for (at, row) in rows.into_iter().enumerate() {
        match (at..model.row_count())
            .find(|i| model.row_data(*i).is_some_and(|have| id(&have) == id(&row)))
        {
            Some(found) if found == at => {
                if model.row_data(at).is_none_or(|have| !same(&have, &row)) {
                    model.set_row_data(at, row);
                }
            }
            found => {
                if let Some(found) = found {
                    model.remove(found);
                }
                model.insert(at, row);
            }
        }
    }
}

fn same_items<T: PartialEq + 'static>(a: &ModelRc<T>, b: &ModelRc<T>) -> bool {
    a.row_count() == b.row_count() && a.iter().zip(b.iter()).all(|(a, b)| a == b)
}

/// The struct's own `==` compares its lists by identity, and every redraw
/// makes new ones.
fn same_waiting(a: &WordsWaiting, b: &WordsWaiting) -> bool {
    same_items(&a.warnings, &b.warnings)
        && same_items(&a.examples, &b.examples)
        && *a
            == WordsWaiting {
                warnings: a.warnings.clone(),
                examples: a.examples.clone(),
                ..b.clone()
            }
}

fn waiting(row: &WaitingRow) -> WordsWaiting {
    let warnings: Vec<SharedString> = row.warnings.iter().map(|w| w.as_str().into()).collect();
    let examples: Vec<WordsExample> = row
        .examples
        .iter()
        .map(|(before, after)| WordsExample {
            before: before.as_str().into(),
            after: after.as_str().into(),
        })
        .collect();
    WordsWaiting {
        id: row.id.as_str().into(),
        heard: row.heard.as_str().into(),
        written: row.written.as_str().into(),
        from: row.from.as_str().into(),
        says: row.says.as_str().into(),
        warnings: ModelRc::from(Rc::new(VecModel::from(warnings))),
        count: row.count.as_str().into(),
        examples: ModelRc::from(Rc::new(VecModel::from(examples))),
        examples_open: row.examples_open,
        ticked: row.ticked,
    }
}

fn decided(row: &DecidedRow) -> WordsDecided {
    WordsDecided {
        id: row.id.as_str().into(),
        heard: row.heard.as_str().into(),
        written: row.written.as_str().into(),
        note: format!("{}. {}", row.from, row.state).into(),
        can_turn_on: row.can_turn_on,
    }
}

/// Draws the Suggestions card.
fn show_suggestions(ui: &ScribeWindow, view: &SuggestionsView) {
    let data = ui.global::<WordsSuggestions>();
    data.set_count(view.count.as_str().into());
    update_by_id(
        data.get_waiting(),
        view.waiting.iter().map(waiting).collect(),
        |row| row.id.clone(),
        same_waiting,
        |m| data.set_waiting(m),
    );
    data.set_more(view.more.as_str().into());
    data.set_can_tick(view.can_tick);
    data.set_can_decide(view.can_decide);
    data.set_can_turn_on(view.can_turn_on);
    data.set_said(view.said.as_str().into());
    data.set_error(view.error.as_str().into());
    data.set_decided_title(view.decided_title.as_str().into());
    data.set_decided_open(view.decided_open);
    update_by_id(
        data.get_decided(),
        view.decided.iter().map(decided).collect(),
        |row| row.id.clone(),
        |a, b| a == b,
        |m| data.set_decided(m),
    );
    data.set_reveal(view.reveal);
    // Last, so the card appears with its rows.
    data.set_any(view.any);
}

/// The main window's handle, for a dialog it owns (Windows only).
#[cfg(windows)]
fn window_handle(ui: &ScribeWindow) -> Option<isize> {
    crate::win::hwnd_of(ui.window()).map(|hwnd| hwnd.0)
}

#[cfg(not(windows))]
fn window_handle(_ui: &ScribeWindow) -> Option<isize> {
    None
}

/// Draws `view`.
pub fn show(ui: &ScribeWindow, view: &WordsView) {
    let data = ui.global::<WordsData>();
    // Custom words.
    data.set_parakeet(view.parakeet);
    set_paragraph(
        data.get_parakeet_note(),
        &Paragraph::by_words(PARAKEET_NOTE),
        |p| data.set_parakeet_note(p),
    );
    set_text(data.get_vocabulary(), &view.vocabulary, |t| {
        data.set_vocabulary(t)
    });
    data.set_counter(view.counter.as_str().into());
    data.set_counter_tip(view.counter_tip.as_str().into());
    data.set_over(view.over);
    data.set_over_text(view.over_text.as_deref().unwrap_or_default().into());
    data.set_hint_buttons(view.hint_buttons);
    data.set_offer_sentence(view.offer_sentence);
    data.set_offer_keep(view.offer_keep);
    // Filler words.
    data.set_filler_on(view.filler_on);
    set_text(data.get_filler_words(), &view.filler_words, |t| {
        data.set_filler_words(t)
    });
    set_text(data.get_pause(), &view.pause, |t| data.set_pause(t));
    data.set_pause_readable(view.pause_readable.as_str().into());
    data.set_more_remove(view.more.contains(&More::Remove));
    data.set_more_words(view.more.contains(&More::Words));
    data.set_more_pause(view.more.contains(&More::Pause));
    let description = |row: More| Paragraph::description(row, view.more.contains(&row));
    set_paragraph(
        data.get_remove_description(),
        &description(More::Remove),
        |p| data.set_remove_description(p),
    );
    set_paragraph(
        data.get_words_description(),
        &description(More::Words),
        |p| data.set_words_description(p),
    );
    set_paragraph(
        data.get_pause_description(),
        &description(More::Pause),
        |p| data.set_pause_description(p),
    );
    data.set_advanced(view.advanced);
    data.set_saving(view.saving);
    data.set_error(view.error.as_deref().unwrap_or_default().into());
    // Replacements.
    data.set_count(view.count.as_str().into());
    data.set_noun(view.noun.into());
    data.set_path(view.path.as_str().into());
    data.set_can_copy(view.can_copy);
    data.set_copied(view.copied);
    data.set_skipped(view.skipped.as_deref().unwrap_or_default().into());
    set_text(data.get_heard(), &view.heard, |t| data.set_heard(t));
    set_text(data.get_written(), &view.written, |t| data.set_written(t));
    data.set_can_add(view.can_add);
    set_text(data.get_query(), &view.query, |t| data.set_query(t));
    let rows: Vec<WordsRow> = view
        .rows
        .iter()
        .map(|row| WordsRow {
            from: row.from.as_str().into(),
            to: row.to.as_str().into(),
        })
        .collect();
    update(data.get_rows(), rows, |m| data.set_rows(m));
    data.set_empty(view.empty.unwrap_or_default().into());
    data.set_importing(view.importing.is_some());
    set_text(
        data.get_paste(),
        view.importing.as_deref().unwrap_or_default(),
        |t| data.set_paste(t),
    );
    let preview = view.preview.as_ref();
    data.set_show_preview(preview.is_some());
    let strings = |items: &[String]| -> Vec<SharedString> {
        items.iter().map(|s| s.as_str().into()).collect()
    };
    update(
        data.get_preview_rows(),
        preview.map(|p| strings(&p.rows)).unwrap_or_default(),
        |m| data.set_preview_rows(m),
    );
    data.set_preview_summary(
        preview
            .map(|p| p.summary.as_str())
            .unwrap_or_default()
            .into(),
    );
    update(
        data.get_preview_errors(),
        preview.map(|p| strings(&p.errors)).unwrap_or_default(),
        |m| data.set_preview_errors(m),
    );
    data.set_add_pasted(view.add_pasted.as_str().into());
    data.set_can_add_pasted(view.can_add_pasted);
    data.set_notice(view.notice.as_deref().unwrap_or_default().into());
    data.set_replacements_error(
        view.replacements_error
            .as_deref()
            .unwrap_or_default()
            .into(),
    );
    data.set_format_open(view.format_open);
    show_suggestions(ui, &view.suggestions);
}

/// Wires the open page to `controller`: what it shows follows the model,
/// and its controls reach the controller. `shell` opens another page
/// (Change model).
pub fn bind(ui: &ScribeWindow, controller: &WordsController, shell: Rc<dyn PageShell>) {
    show(ui, &controller.model().view());
    let weak_ui = ui.as_weak();
    let weak = controller.downgrade();
    controller.on_change(move || {
        let weak = weak.clone();
        let _ = weak_ui.upgrade_in_event_loop(move |ui| {
            if let Some(controller) = weak.upgrade() {
                show(&ui, &controller.model().view());
            }
        });
    });
    let data = ui.global::<WordsData>();
    let suggestions = ui.global::<WordsSuggestions>();
    macro_rules! on {
        ($set:ident, |$c:ident $(, $arg:ident)*| $body:expr) => {
            on!(data, $set, |$c $(, $arg)*| $body)
        };
        ($on:ident, $set:ident, |$c:ident $(, $arg:ident)*| $body:expr) => {{
            let w = controller.downgrade();
            $on.$set(move |$($arg),*| {
                if let Some($c) = w.upgrade() {
                    $body;
                }
            });
        }};
    }
    // Custom words.
    on!(on_vocabulary_edited, |c, text| c.edit_vocabulary(&text));
    on!(on_vocabulary_left, |c| c.leave_vocabulary());
    on!(on_as_sentence, |c| c.as_sentence());
    on!(on_keep_fits, |c| c.keep_what_fits());
    data.on_change_model(move || shell.navigate(Page::ModelsLanguage));
    // Filler words.
    on!(on_filler_flipped, |c, on| c.flip_filler(on));
    on!(on_filler_words_edited, |c, text| c.edit_filler_words(&text));
    on!(on_filler_words_left, |c| c.leave_filler_words());
    on!(on_pause_edited, |c, text| c.edit_pause(&text));
    on!(on_pause_left, |c| c.commit_pause());
    on!(on_more, |c, which| c.open_more(match which {
        0 => More::Remove,
        1 => More::Words,
        _ => More::Pause,
    }));
    on!(on_advanced_changed, |c, open| c.set_advanced(open));
    on!(on_retry, |c| c.retry());
    // Replacements.
    on!(on_open_file, |c| c.open_file());
    on!(on_copy_all, |c| c.copy_all());
    on!(on_open_format, |c| c.set_format_open(true));
    on!(on_close_format, |c| c.set_format_open(false));
    on!(on_full_guide, |c| c.full_guide());
    on!(on_heard_edited, |c, text| c.edit_heard(&text));
    on!(on_written_edited, |c, text| c.edit_written(&text));
    on!(on_add, |c| c.add_one());
    on!(on_query_edited, |c, text| c.edit_query(&text));
    on!(on_remove, |c, row| c.remove(TextReplacement {
        from: row.from.to_string(),
        to: row.to.to_string(),
    }));
    on!(on_paste_list, |c| c.paste_list());
    // The picker is owned by the main window.
    let w = controller.downgrade();
    let picker_owner = ui.as_weak();
    data.on_import_file(move || {
        if let Some(c) = w.upgrade() {
            c.import_file(picker_owner.upgrade().and_then(|ui| window_handle(&ui)));
        }
    });
    on!(on_paste_edited, |c, text| c.edit_paste(&text));
    on!(on_add_pasted_rows, |c| c.add_pasted());
    on!(on_cancel_paste, |c| c.cancel_paste());
    // Suggestions.
    on!(suggestions, on_tick, |c, id, on| c.tick_suggestion(&id, on));
    on!(suggestions, on_show_examples, |c, id, on| c
        .show_examples(&id, on));
    on!(suggestions, on_show_all, |c| c.show_all_suggestions());
    on!(suggestions, on_turn_down, |c| c.turn_down_ticked());
    on!(suggestions, on_approve, |c| c.approve_ticked());
    on!(suggestions, on_open_decided, |c, open| c.open_decided(open));
    on!(suggestions, on_turn_back_on, |c, id| c.turn_back_on(&id));
}
