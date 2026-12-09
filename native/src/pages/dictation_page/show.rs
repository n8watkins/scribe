//! The Dictation page's model onto Slint (`ui/pages/dictation_page.slint`,
//! through its `DictationPageData` global) and the controls back to the
//! controller. Runs on the interface thread; the controller's changes
//! arrive from its engine thread and are drawn through the event loop.

use slint::ComponentHandle;

use super::DictationController;
use super::engine::{After, Change, Method, PILL_STYLES, pill_style_index};
use super::model::DictationModel;
use crate::ui::{DictationPageData, ScribeWindow};

/// Draws `model`.
pub fn show(ui: &ScribeWindow, model: &DictationModel) {
    let data = ui.global::<DictationPageData>();
    data.set_after(model.after().index() as i32);
    data.set_after_description(model.after_description().into());
    data.set_method(model.method().index() as i32);
    data.set_method_description(model.method_description().into());
    data.set_show_pill(model.settings.show_pill);
    data.set_pill_style(pill_style_index(&model.settings.pill_style) as i32);
    data.set_pill_note(model.pill_note().into());
    data.set_saving(model.saving);
    data.set_error(model.error.as_deref().unwrap_or_default().into());
}

fn pick<T: Copy>(all: &[T], index: i32) -> Option<T> {
    usize::try_from(index)
        .ok()
        .and_then(|i| all.get(i).copied())
}

/// Wires the open page to `controller`: what it shows follows the model,
/// and its controls and Refresh reach the controller.
pub fn bind(ui: &ScribeWindow, controller: &DictationController) {
    show(ui, &controller.model());
    let weak_ui = ui.as_weak();
    let weak = controller.downgrade();
    controller.on_change(move || {
        let weak = weak.clone();
        let _ = weak_ui.upgrade_in_event_loop(move |ui| {
            if let Some(controller) = weak.upgrade() {
                show(&ui, &controller.model());
            }
        });
    });
    let data = ui.global::<DictationPageData>();
    let w = controller.downgrade();
    data.on_after_chosen(move |i| {
        if let (Some(c), Some(after)) = (w.upgrade(), pick(&After::ALL, i)) {
            c.change(Change::After(after));
        }
    });
    let w = controller.downgrade();
    data.on_method_chosen(move |i| {
        if let (Some(c), Some(method)) = (w.upgrade(), pick(&Method::ALL, i)) {
            c.change(Change::Method(method));
        }
    });
    let w = controller.downgrade();
    data.on_pill_shown(move |on| {
        if let Some(c) = w.upgrade() {
            c.change(Change::ShowPill(on));
        }
    });
    let w = controller.downgrade();
    data.on_style_chosen(move |i| {
        let style = usize::try_from(i).ok().and_then(|i| PILL_STYLES.get(i));
        if let (Some(c), Some(style)) = (w.upgrade(), style) {
            c.change(Change::PillStyle(style.clone()));
        }
    });
    let w = controller.downgrade();
    data.on_retry(move || {
        if let Some(c) = w.upgrade() {
            c.start();
        }
    });
}
