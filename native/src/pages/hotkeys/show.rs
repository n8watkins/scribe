//! The Hotkeys page's model onto Slint (`ui/pages/hotkeys.slint`, through
//! its `HotkeysData` global) and the controls back to the controller. Runs
//! on the interface thread; the controller's changes arrive from its engine
//! thread and are drawn through the event loop. What the user does is drawn
//! at once, before the next key arrives, so a recording never misses one.
//!
//! Slint's key events carry only the text a key types, which depends on the
//! keyboard layout (AZERTY's 1 key types "&"). Today's page names a key by
//! its place (`KeyboardEvent.code`), so the window's own events
//! ([`observe`], called from the window's winit event hook before Slint
//! sees the event) keep the place of the key being pressed, as winit's
//! `PhysicalKey` names it (the W3C code names), and [`key_name`] prefers it.
//! The same hook ends a recording on a pointer press anywhere but the
//! recording button.

use std::cell::{Cell, RefCell};
use std::time::Duration;

use scribe_core::{hotkeys::HotkeyAction, settings::TriggerEdge};
use slint::platform::Key;
use slint::winit_030::winit::{
    event::{ElementState, WindowEvent},
    keyboard::PhysicalKey,
};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::model::{
    HOLD_NOTE, HotkeysModel, KeyName, Keystroke, Modifier, VOICE_HINT, VOICE_KEY, VOICE_KEY_NAME,
    VOICE_LABEL, label, name_of_code, name_of_text,
};
use super::{HotkeysController, WeakHotkeys};
use crate::ui::{HotkeyRow, HotkeysData, ScribeWindow};

/// What the page shows while the status is read.
pub const PENDING: &str = "Loading hotkey registration status...";

thread_local! {
    /// The place of the key whose press the window is handling (winit's
    /// `PhysicalKey`, as a W3C code name), until the next release.
    static PRESSED_CODE: RefCell<Option<String>> = const { RefCell::new(None) };
    /// A row's button took the pointer press being handled.
    static BIND_PRESSED: Cell<bool> = const { Cell::new(false) };
    /// The open page, for the window's pointer watch.
    static OPEN: RefCell<Option<(WeakHotkeys, slint::Weak<ScribeWindow>)>> =
        const { RefCell::new(None) };
}

/// The W3C code name winit gives a key's place (`KeyA`, `Digit1`,
/// `Numpad1`, `Backquote`, `IntlBackslash`), or none for a key it cannot
/// place.
pub fn code_of(key: &PhysicalKey) -> Option<String> {
    match key {
        PhysicalKey::Code(code) => Some(format!("{code:?}")),
        PhysicalKey::Unidentified(_) => None,
    }
}

/// Sets the place of the key being pressed, as the window's hook does
/// (tests, which have no winit window, call it before sending the key).
pub fn set_pressed_code(code: Option<&str>) {
    PRESSED_CODE.with(|c| *c.borrow_mut() = code.map(str::to_string));
}

/// Whether a row of the open page records keys (the window then leaves
/// every key to it, Ctrl+K too).
pub fn recording() -> bool {
    OPEN.with(|open| {
        open.borrow()
            .as_ref()
            .and_then(|(page, _)| page.upgrade())
            .is_some_and(|page| page.model().capturing().is_some())
    })
}

/// What the page takes from the window's events, before Slint sees them:
/// the place of each key pressed, and a pointer press, which ends a
/// recording unless a row's button takes it.
pub fn observe(event: &WindowEvent) {
    match event {
        WindowEvent::KeyboardInput { event, .. } => {
            let code = (event.state == ElementState::Pressed)
                .then(|| code_of(&event.physical_key))
                .flatten();
            set_pressed_code(code.as_deref());
        }
        WindowEvent::MouseInput {
            state: ElementState::Pressed,
            ..
        } if recording() => {
            BIND_PRESSED.with(|b| b.set(false));
            // After Slint has handed the press to what is under it.
            slint::Timer::single_shot(Duration::ZERO, || {
                if !BIND_PRESSED.with(Cell::get) {
                    end_recording();
                }
            });
        }
        _ => {}
    }
}

fn end_recording() {
    let open = OPEN.with(|open| open.borrow().clone());
    if let Some((page, ui)) = open
        && let (Some(page), Some(ui)) = (page.upgrade(), ui.upgrade())
    {
        page.cancel_capture();
        show(&ui, &page.model());
    }
}

/// A key as Slint reports it, named for the engine: by its place (`code`,
/// from the window's hook) as today's page names it, else the named keys by
/// their W3C code names and the rest from their text (`name_of_text`, the
/// US layout's places). Modifiers and Escape are known by their text, which
/// no layout changes.
pub fn key_name(text: &str, code: Option<&str>) -> KeyName {
    let is = |key: Key| text == SharedString::from(key).as_str();
    if !is(Key::Escape)
        && ![Key::Control, Key::ControlR, Key::Shift, Key::ShiftR]
            .into_iter()
            .chain([Key::Alt, Key::AltGr, Key::Meta, Key::MetaR])
            .any(is)
        && let Some(named) = code.and_then(name_of_code)
    {
        return named;
    }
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

/// "Paste your voice" and "Take a note", under the row of the key that starts
/// the dictation: the row they follow, or none. They are drawn beside the
/// list and are not in it, so an index from the page is always an action's
/// ([`action_at`]).
fn show_fixed_rows(data: &HotkeysData, model: &HotkeysModel) {
    let toggle = model
        .rows()
        .iter()
        .position(|r| r.action == HotkeyAction::ToggleDictation)
        .and_then(|i| i32::try_from(i).ok());
    let after = |drawn: bool| toggle.filter(|_| drawn).unwrap_or(-1);
    if let Some(line) = model.voice_line {
        data.set_voice(HotkeyRow {
            label: VOICE_LABEL.into(),
            line: line.into(),
            bind_text: VOICE_KEY.into(),
            bind_name: VOICE_KEY_NAME.into(),
            bind_hint: VOICE_HINT.into(),
            ..HotkeyRow::default()
        });
    }
    data.set_voice_after(after(model.voice_line.is_some()));
    let note = model.note_row();
    if let Some(row) = &note {
        data.set_note_key(HotkeyRow {
            label: label(HotkeyAction::NoteDictation).into(),
            line: row.line.as_str().into(),
            line_error: row.line_is_error,
            failed: row.failed,
            bind_text: row.bind_text.as_str().into(),
            bind_name: row.bind_name.as_str().into(),
            bind_hint: VOICE_HINT.into(),
            ..HotkeyRow::default()
        });
    }
    data.set_note_key_after(after(note.is_some()));
}

/// Draws `model`. The rows are changed in place when there are as many, so
/// a row keeps its elements, and the focus, across a change.
pub fn show(ui: &ScribeWindow, model: &HotkeysModel) {
    let data = ui.global::<HotkeysData>();
    show_fixed_rows(&data, model);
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
    data.set_off_note(model.off_note().into());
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
    data.on_pointer_down_elsewhere(move || {
        if let (Some(c), Some(ui)) = (w.upgrade(), u.upgrade())
            && c.model().capturing().is_some()
        {
            c.cancel_capture();
            show(&ui, &c.model());
        }
    });
    data.on_bind_pointer_down(|| BIND_PRESSED.with(|b| b.set(true)));
    OPEN.with(|open| *open.borrow_mut() = Some((controller.downgrade(), ui.as_weak())));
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
            // The place of a pressed key; a release needs none (only a
            // modifier's counts, known by its text).
            let code = if pressed {
                PRESSED_CODE.with(|c| c.borrow().clone())
            } else {
                None
            };
            let stroke = Keystroke {
                key: key_name(&text, code.as_deref()),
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
