//! The Transcribe a file page's model onto Slint (`ui/pages/transcribe.slint`,
//! through its `TranscribeData` global) and the controls back to the
//! controller. Runs on the interface thread; the controller's changes
//! arrive from its engine threads and are drawn through the event loop.

use slint::ComponentHandle;

use super::fixtures::FixtureTranscribe;
use super::model::{TranscribeModel, readable_ms};
use super::{FileDrag, TranscribeController};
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
    data.set_error(model.problem().unwrap_or_default().into());
    let sign = model.drop_sign();
    if let Some(sign) = sign {
        data.set_drop_welcome(sign.welcome);
        data.set_drop_title(sign.title.into());
        data.set_drop_detail(sign.detail.into());
    }
    data.set_dragging(sign.is_some());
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

/// A proof run's request for the page (`transcribe <words>` in the window's
/// request file): `fail <code> <message>` (the fixture's next command
/// fails), `hold on|off` (its transcriptions and saves wait), and what a
/// person does, for the look's scenes: `path <text>` (typed into the
/// field), `browse`, `start`, `copy` and `save`; `drag <path>`, `drag-left`
/// and `drop <path>` are what Windows says of a dragged file.
pub fn proof_request(
    controller: Option<&TranscribeController>,
    fixture: &FixtureTranscribe,
    words: &[&str],
) {
    match (words, controller) {
        (["fail", code, message @ ..], _) => fixture.fail_next(code, &message.join(" ")),
        (["hold", on], _) => {
            if *on == "on" {
                fixture.hold();
            } else {
                fixture.release();
            }
        }
        (["path", text @ ..], Some(c)) => c.edit(&text.join(" ")),
        (["browse"], Some(c)) => c.browse(None),
        (["drag", path @ ..], Some(c)) => c.drag(FileDrag::Over(path.join(" ").into())),
        (["drag-left"], Some(c)) => c.drag(FileDrag::Left),
        (["drop", path @ ..], Some(c)) => c.drag(FileDrag::Dropped(path.join(" ").into())),
        (["start"], Some(c)) => c.start(),
        (["copy"], Some(c)) => c.copy(),
        (["save"], Some(c)) => c.save(),
        (_, None) => log::warn!("Proof run: the Transcribe a file page has not opened yet"),
        _ => log::warn!("Proof run: no such Transcribe a file request"),
    }
}

/// Wires the open page to `controller`: what it shows follows the model,
/// and its field and buttons reach the controller. The window keeps the
/// controller, so the callbacks hold it.
pub fn bind(ui: &ScribeWindow, controller: &TranscribeController) {
    // A drag the last window closed under never said that it left.
    controller.drag(FileDrag::Left);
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
    let weak_ui = ui.as_weak();
    data.on_browse(move || c.browse(weak_ui.upgrade().as_ref().and_then(window_handle)));
    let c = controller.clone();
    data.on_start(move || c.start());
    let c = controller.clone();
    data.on_copy(move || c.copy());
    let c = controller.clone();
    data.on_save(move || c.save());
}

/// The main window's handle, for the dialog it owns (Windows only).
#[cfg(windows)]
fn window_handle(ui: &ScribeWindow) -> Option<isize> {
    crate::win::hwnd_of(ui.window()).map(|hwnd| hwnd.0)
}

#[cfg(not(windows))]
fn window_handle(_ui: &ScribeWindow) -> Option<isize> {
    None
}
