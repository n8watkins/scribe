//! The General page's model onto Slint (`ui/pages/general.slint`, through
//! its `GeneralData` global) and the switches back to the controller. Runs
//! on the interface thread; the controller's changes arrive from its engine
//! thread and are drawn through the event loop. The "Updates" card is drawn
//! from the update screens' state by the window (`update_view::show_in_frame`).

use slint::ComponentHandle;

use super::GeneralController;
use super::engine::Switch;
use super::model::GeneralModel;
use crate::ui::{GeneralData, GeneralSwitch, ScribeWindow};

pub fn switch_of(switch: GeneralSwitch) -> Switch {
    match switch {
        GeneralSwitch::LaunchAtStartup => Switch::LaunchAtStartup,
        GeneralSwitch::MinimizeToTray => Switch::MinimizeToTray,
        GeneralSwitch::OpenHides => Switch::OpenHides,
        GeneralSwitch::Notifications => Switch::Notifications,
        GeneralSwitch::Sounds => Switch::Sounds,
        GeneralSwitch::Developer => Switch::Developer,
    }
}

/// Draws `model`.
pub fn show(ui: &ScribeWindow, model: &GeneralModel) {
    let data = ui.global::<GeneralData>();
    let s = &model.settings;
    data.set_launch_at_startup(s.launch_at_startup);
    data.set_minimize_to_tray(s.minimize_to_tray);
    data.set_open_hides(s.open_hides);
    data.set_notifications(s.notifications);
    data.set_sounds(s.sounds);
    data.set_developer(s.developer);
    data.set_saving(model.saving);
    data.set_error(model.error.as_deref().unwrap_or_default().into());
}

/// Wires the open page to `controller`: what it shows follows the model,
/// and its switches and Refresh reach the controller.
pub fn bind(ui: &ScribeWindow, controller: &GeneralController) {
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
    let data = ui.global::<GeneralData>();
    let w = controller.downgrade();
    data.on_flipped(move |switch, on| {
        if let Some(c) = w.upgrade() {
            c.flip(switch_of(switch), on);
        }
    });
    let w = controller.downgrade();
    data.on_retry(move || {
        if let Some(c) = w.upgrade() {
            c.start();
        }
    });
}
