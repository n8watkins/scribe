//! The Developer page's model onto Slint (`ui/pages/developer.slint`,
//! through its `DeveloperData` global) and the button back to the
//! controller. Runs on the interface thread; the controller's changes
//! arrive from its engine thread and are drawn through the event loop. The
//! window's size the page shows comes from the window itself, in Slint.

use slint::ComponentHandle;

use super::DeveloperController;
use super::model::{DeveloperModel, Notice};
use crate::ui::{DeveloperData, ScribeWindow};

/// Draws `model`.
pub fn show(ui: &ScribeWindow, model: &DeveloperModel) {
    let data = ui.global::<DeveloperData>();
    data.set_dev_flavor(model.dev_flavor);
    data.set_hotkeys_off(model.hotkeys_off);
    // The Hotkeys page's own words for a copy without global hotkeys.
    data.set_hotkeys_off_text(crate::pages::hotkeys::model::HOTKEYS_OFF.into());
    data.set_loading(model.loading);
    let (notice, error) = match &model.notice {
        None => ("", false),
        Some(Notice::Done(text)) => (text.as_str(), false),
        Some(Notice::Failed(text)) => (text.as_str(), true),
    };
    data.set_notice(notice.into());
    data.set_notice_error(error);
}

/// Wires the open page to `controller`: what it shows follows the model,
/// and its button reaches the controller.
pub fn bind(ui: &ScribeWindow, controller: &DeveloperController) {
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
    let w = controller.downgrade();
    ui.global::<DeveloperData>()
        .on_load_production_defaults(move || {
            if let Some(c) = w.upgrade() {
                c.load_production_defaults();
            }
        });
}
