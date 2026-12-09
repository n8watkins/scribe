//! The Hotkeys page's model onto Slint (`ui/pages/hotkeys.slint`, through
//! its `HotkeysData` global) and the controls back to the controller. Runs
//! on the interface thread; the controller's changes arrive from its engine
//! thread and are drawn through the event loop. What the user does is drawn
//! at once, before the next key arrives, so a recording never misses one.

use scribe_core::{hotkeys::HotkeyAction, settings::TriggerEdge};
use slint::platform::Key;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::HotkeysController;
use super::model::{HOLD_NOTE, HotkeysModel, KeyName, Keystroke, Modifier, name_of_text};
use crate::ui::{HotkeyRow, HotkeysData, ScribeWindow};

/// What the page shows while the status is read.
pub const PENDING: &str = "Loading hotkey registration status...";

/// A key as Slint reports it, named for the engine: the named keys by
/// their W3C code names, the rest from their text (`name_of_text`).
pub fn key_name(text: &str) -> KeyName {
    let is = |key: Key| text == SharedString::from(key).as_str();
    if is(Key::Control) || is(Key::ControlR) {
        return KeyName::Modifier(Modifier::Ctrl);
    }
    if is(Key::Shift) || is(Key::ShiftR) {
        return KeyName::Modifier(Modifier::Shift);
    }
    if is(Key::Alt) || is(Key::AltGr) {
        return KeyName::Modifier(Modifier::Alt);
    }
    if is(Key::Meta) || is(Key::MetaR) {
        return KeyName::Modifier(Modifier::Super);
    }
    if is(Key::Escape) {
        return KeyName::Escape;
    }
    let named = [
        (Key::Return, "Enter"),
        (Key::Tab, "Tab"),
        (Key::Backtab, "Tab"),
        (Key::Backspace, "Backspace"),
        (Key::Delete, "Delete"),
        (Key::Insert, "Insert"),
        (Key::Home, "Home"),
        (Key::End, "End"),
        (Key::PageUp, "PageUp"),
        (Key::PageDown, "PageDown"),
        (Key::UpArrow, "ArrowUp"),
        (Key::DownArrow, "ArrowDown"),
        (Key::LeftArrow, "ArrowLeft"),
        (Key::RightArrow, "ArrowRight"),
        (Key::F1, "F1"),
        (Key::F2, "F2"),
        (Key::F3, "F3"),
        (Key::F4, "F4"),
        (Key::F5, "F5"),
        (Key::F6, "F6"),
        (Key::F7, "F7"),
        (Key::F8, "F8"),
        (Key::F9, "F9"),
        (Key::F10, "F10"),
        (Key::F11, "F11"),
        (Key::F12, "F12"),
        (Key::F13, "F13"),
        (Key::F14, "F14"),
        (Key::F15, "F15"),
        (Key::F16, "F16"),
        (Key::F17, "F17"),
        (Key::F18, "F18"),
        (Key::F19, "F19"),
        (Key::F20, "F20"),
        (Key::F21, "F21"),
        (Key::F22, "F22"),
        (Key::F23, "F23"),
        (Key::F24, "F24"),
    ];
    for (key, name) in named {
        if is(key) {
            return KeyName::Key(name.into());
        }
    }
    name_of_text(text)
}

fn row(view: &super::model::RowView) -> HotkeyRow {
    HotkeyRow {
        label: view.label.into(),
        line: view.line.as_str().into(),
        line_error: view.line_is_error,
        failed: view.failed,
        has_trigger: view.trigger.is_some(),
        trigger: i32::from(view.trigger == Some(TriggerEdge::Release)),
        triggers_enabled: view.triggers_enabled,
        bind_text: view.bind_text.as_str().into(),
        bind_name: view.bind_name.as_str().into(),
        bind_enabled: view.bind_enabled,
        capturing: view.capturing,
        bind_hint: view.bind_hint.into(),
    }
}

/// Draws `model`. The rows are changed in place when there are as many, so
/// a row keeps its elements, and the focus, across a change.
pub fn show(ui: &ScribeWindow, model: &HotkeysModel) {
    let data = ui.global::<HotkeysData>();
    let rows: Vec<HotkeyRow> = model.rows().iter().map(row).collect();
    let current = data.get_rows();
    match current.as_any().downcast_ref::<VecModel<HotkeyRow>>() {
        Some(list) if list.row_count() == rows.len() => {
            for (i, r) in rows.into_iter().enumerate() {
                if list.row_data(i).as_ref() != Some(&r) {
                    list.set_row_data(i, r);
                }
            }
        }
        _ => data.set_rows(ModelRc::new(VecModel::from(rows))),
    }
    data.set_pending(model.pending());
    data.set_pending_text(PENDING.into());
    data.set_error(model.status_error.as_deref().unwrap_or_default().into());
    data.set_reset_enabled(model.reset_enabled());
    data.set_refresh_enabled(model.refresh_enabled());
    data.set_note(if model.hold_note() { HOLD_NOTE } else { "" }.into());
}

/// The action of the row at `index`.
fn action_at(controller: &HotkeysController, index: i32) -> Option<HotkeyAction> {
    let rows = controller.model().rows();
    rows.get(usize::try_from(index).ok()?).map(|r| r.action)
}

/// Wires the open page to `controller`: what it shows follows the model,
/// and its controls reach the controller.
pub fn bind(ui: &ScribeWindow, controller: &HotkeysController) {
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
    let data = ui.global::<HotkeysData>();

    // Each control's action is drawn at once (see the module's note).
    let (w, u) = (controller.downgrade(), ui.as_weak());
    data.on_reset(move || {
        if let (Some(c), Some(ui)) = (w.upgrade(), u.upgrade()) {
            c.reset();
            show(&ui, &c.model());
        }
    });
    let (w, u) = (controller.downgrade(), ui.as_weak());
    data.on_refresh(move || {
        if let (Some(c), Some(ui)) = (w.upgrade(), u.upgrade()) {
            c.refresh();
            show(&ui, &c.model());
        }
    });
    let (w, u) = (controller.downgrade(), ui.as_weak());
    data.on_press_bind(move |index| {
        if let (Some(c), Some(ui)) = (w.upgrade(), u.upgrade())
            && let Some(action) = action_at(&c, index)
        {
            c.press_bind(action);
            show(&ui, &c.model());
        }
    });
    let (w, u) = (controller.downgrade(), ui.as_weak());
    data.on_cancel_capture(move || {
        if let (Some(c), Some(ui)) = (w.upgrade(), u.upgrade()) {
            c.cancel_capture();
            show(&ui, &c.model());
        }
    });
    let (w, u) = (controller.downgrade(), ui.as_weak());
    data.on_trigger_chosen(move |index, edge| {
        if let (Some(c), Some(ui)) = (w.upgrade(), u.upgrade())
            && let Some(action) = action_at(&c, index)
        {
            let edge = if edge == 1 {
                TriggerEdge::Release
            } else {
                TriggerEdge::Press
            };
            c.set_trigger(action, edge);
            show(&ui, &c.model());
        }
    });
    let (w, u) = (controller.downgrade(), ui.as_weak());
    data.on_capture_key(move |text, pressed, repeat, ctrl, shift, alt, meta| {
        if let (Some(c), Some(ui)) = (w.upgrade(), u.upgrade()) {
            let stroke = Keystroke {
                key: key_name(&text),
                pressed,
                repeat,
                ctrl,
                shift,
                alt,
                meta,
            };
            c.key(&stroke);
            show(&ui, &c.model());
        }
    });
}
