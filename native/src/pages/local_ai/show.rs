//! The Local AI page's model onto Slint (`ui/pages/local_ai.slint`, through
//! its `LocalAiData` global) and the controls back to the controller. Runs
//! on the interface thread; the controller's changes arrive from its
//! threads and are drawn through the event loop.

use slint::{ComponentHandle, ModelRc, VecModel};

use super::LocalAiController;
use super::model::{Field, LocalAiModel, More, Test};
use crate::ui::{LocalAiData, LocalAiField, LocalAiHead, LocalAiMore, LocalAiPill, ScribeWindow};

pub fn field_of(field: LocalAiField) -> Field {
    match field {
        LocalAiField::Endpoint => Field::Endpoint,
        LocalAiField::Model => Field::Model,
        LocalAiField::Prompt => Field::Prompt,
    }
}

pub fn more_of(more: LocalAiMore) -> More {
    match more {
        LocalAiMore::Enabled => More::Enabled,
        LocalAiMore::Address => More::Address,
    }
}

/// Draws `model`.
pub fn show(ui: &ScribeWindow, model: &LocalAiModel) {
    let data = ui.global::<LocalAiData>();
    data.set_enabled(model.settings.enabled);
    data.set_endpoint(model.endpoint.as_str().into());
    data.set_model(model.model.as_str().into());
    data.set_prompt(model.prompt.as_str().into());
    data.set_remote_warning(model.remote_warning().into());
    data.set_saving(model.saving > 0);
    data.set_error(model.error.as_deref().unwrap_or_default().into());
    data.set_more_enabled(model.more.contains(&More::Enabled));
    data.set_more_address(model.more.contains(&More::Address));

    data.set_checking(model.test == Test::Checking);
    let (head, no_models, down_error) = match &model.test {
        Test::Done(probe) if probe.reachable => {
            (LocalAiHead::Connected, probe.models.is_empty(), "")
        }
        Test::Done(probe) => (
            LocalAiHead::Down,
            false,
            probe.error.as_deref().unwrap_or_default(),
        ),
        _ => (LocalAiHead::Idle, false, ""),
    };
    data.set_head(head);
    data.set_no_models(no_models);
    data.set_down_error(down_error.into());
    data.set_down_endpoint(model.down_endpoint().into());
    data.set_models_hint(model.models_hint().into());
    let pills: Vec<LocalAiPill> = model
        .model_pills()
        .into_iter()
        .map(|(id, selected)| LocalAiPill {
            id: id.into(),
            selected,
        })
        .collect();
    data.set_pills(ModelRc::new(VecModel::from(pills)));

    data.set_hotkey(model.hotkey().into());
    data.set_transform_line(model.transform_line().into());
    data.set_transform_intro(model.transform_intro().into());
    data.set_instruction(model.instruction.as_str().into());
    data.set_can_transform(model.can_transform());
    data.set_transforming(model.transforming);
    data.set_transform_error(model.transform_error.as_deref().unwrap_or_default().into());
}

/// Wires the open page to `controller`: what it shows follows the model,
/// and its controls reach the controller.
pub fn bind(ui: &ScribeWindow, controller: &LocalAiController) {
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
    let data = ui.global::<LocalAiData>();
    macro_rules! on {
        ($set:ident, |$c:ident $(, $arg:ident)*| $body:expr) => {{
            let w = controller.downgrade();
            data.$set(move |$($arg),*| {
                if let Some($c) = w.upgrade() {
                    $body;
                }
            });
        }};
    }
    on!(on_flipped, |c, on| c.flip(on));
    on!(on_edited, |c, field, text| c.edit(field_of(field), &text));
    on!(on_left, |c, field| c.leave(field_of(field)));
    on!(on_more, |c, more| c.open_more(more_of(more)));
    on!(on_retry, |c| c.retry());
    on!(on_test, |c| c.test());
    on!(on_instruction_edited, |c, text| c.edit_instruction(&text));
    on!(on_transform, |c| c.transform());
}
