//! The Transcribe a file page's model onto Slint (`ui/pages/transcribe.slint`,
//! through its `TranscribeData` global) and the controls back to the
//! controller. Runs on the interface thread; the controller's changes
//! arrive from its engine threads and are drawn through the event loop.

use slint::ComponentHandle;

use super::TranscribeController;
use super::model::{TranscribeModel, readable_ms};
use crate::ui::{ScribeWindow, TranscribeData};

/// Draws `model`.
pub fn show(ui: &ScribeWindow, model: &TranscribeModel) {
    let data = ui.global::<TranscribeData>();
    // The field sets its own text as the user types; writing the same text
    // back would move nothing, but a different one only comes from here.
    if data.get_path().as_str() != model.path {
        data.set_path(model.path.as_str().into());
    }
    data.set_busy(model.busy);
    data.set_can_start(model.can_start());
    data.set_error(model.error.as_deref().unwrap_or_default().into());
    data.set_has_result(model.result.is_some());
    match &model.result {
        Some(result) => {
            data.set_result(result.text.as_str().into());
            data.set_took(readable_ms(result.latency_ms).into());
        }
        None => {
            data.set_result("".into());
            data.set_took("".into());
        }
    }
    data.set_copied(model.copied);
    data.set_saving(model.saving);
    data.set_saved_path(model.saved_path.as_deref().unwrap_or_default().into());
}

/// Wires the open page to `controller`: what it shows follows the model,
/// and its field and buttons reach the controller. The window keeps the
/// controller, so the callbacks hold it.
pub fn bind(ui: &ScribeWindow, controller: &TranscribeController) {
    show(ui, &controller.model());
    let weak_ui = ui.as_weak();
    // Weak: the controller holds this hook.
    let weak = controller.downgrade();
    controller.on_change(move || {
        let weak = weak.clone();
        let _ = weak_ui.upgrade_in_event_loop(move |ui| {
            if let Some(c) = weak.upgrade() {
                show(&ui, &c.model());
            }
        });
    });
    let data = ui.global::<TranscribeData>();
    let c = controller.clone();
    data.on_edited(move |text| c.edit(&text));
    let c = controller.clone();
    data.on_start(move || c.start());
    let c = controller.clone();
    data.on_copy(move || c.copy());
    let c = controller.clone();
    data.on_save(move || c.save());
}
