//! The Appearance page's model onto Slint (`ui/pages/appearance.slint`,
//! through its `AppearanceData` global) and the controls back to the
//! controller. Runs on the interface thread; the controller's changes
//! arrive from its engine thread and are drawn through the event loop.
//!
//! The window's palette is not drawn from here: a theme picked is saved,
//! and the window follows the engine's `SettingsChanged` (`window.rs`).

use slint::{Color, ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::AppearanceController;
use super::engine::{CustomColor, PillColor};
use super::model::{
    AppearanceModel, CUSTOM_DESCRIPTION, CUSTOM_KEY, CUSTOM_NAME, Field, THEMES, WINDOW_PRESETS,
    WindowJob, custom_swatches, size_hint,
};
use crate::ui::{AppearanceData, AppearanceField, AppearancePreset, AppearanceTheme, ScribeWindow};

pub fn field_of(field: AppearanceField) -> Field {
    match field {
        AppearanceField::Background => Field::Custom(CustomColor::Background),
        AppearanceField::Surface => Field::Custom(CustomColor::Surface),
        AppearanceField::Accent => Field::Custom(CustomColor::Accent),
        AppearanceField::Text => Field::Custom(CustomColor::Text),
        AppearanceField::Muted => Field::Custom(CustomColor::TextMuted),
        AppearanceField::PillNormal => Field::Pill(PillColor::Normal),
        AppearanceField::PillNote => Field::Pill(PillColor::Note),
        AppearanceField::PillBackground => Field::Pill(PillColor::Background),
    }
}

/// A stored color as Slint draws it; one that is no color is black, as
/// today's `parseHex` reads it.
fn color(hex: &str) -> Color {
    let (r, g, b) = crate::pill::hex_rgb(hex).unwrap_or((0, 0, 0));
    Color::from_rgb_u8(r, g, b)
}

/// A swatch picked from a color field's palette, as today's color input
/// gives it: `#rrggbb` in lower case.
pub fn hex_of(color: Color) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        color.red(),
        color.green(),
        color.blue()
    )
}

fn swatches(colors: &[impl AsRef<str>]) -> ModelRc<Color> {
    ModelRc::new(VecModel::from(
        colors.iter().map(|c| color(c.as_ref())).collect::<Vec<_>>(),
    ))
}

/// The theme cards, in today's order, Custom last.
pub fn themes(model: &AppearanceModel) -> Vec<AppearanceTheme> {
    let active = model.active();
    let mut cards: Vec<AppearanceTheme> = THEMES
        .iter()
        .map(|t| AppearanceTheme {
            key: t.key.into(),
            name: t.name.into(),
            description: t.description.into(),
            swatches: swatches(&t.swatches),
            active: t.key == active,
            enabled: model.card_enabled(t.key),
        })
        .collect();
    cards.push(AppearanceTheme {
        key: CUSTOM_KEY.into(),
        name: CUSTOM_NAME.into(),
        description: CUSTOM_DESCRIPTION.into(),
        swatches: swatches(&custom_swatches(&model.settings.custom)),
        active: CUSTOM_KEY == active,
        enabled: model.card_enabled(CUSTOM_KEY),
    });
    cards
}

/// Puts `rows` in `current` in place when it has as many (so a card keeps
/// its element, and the focus, across a change), else a new model.
fn update<T: Clone + PartialEq + 'static>(
    current: ModelRc<T>,
    rows: Vec<T>,
    set: impl FnOnce(ModelRc<T>),
) {
    if let Some(model) = current.as_any().downcast_ref::<VecModel<T>>()
        && model.row_count() == rows.len()
    {
        for (i, row) in rows.into_iter().enumerate() {
            if model.row_data(i).as_ref() != Some(&row) {
                model.set_row_data(i, row);
            }
        }
        return;
    }
    set(ModelRc::new(VecModel::from(rows)));
}

/// Draws `model`.
pub fn show(ui: &ScribeWindow, model: &AppearanceModel) {
    let data = ui.global::<AppearanceData>();
    update(data.get_themes(), themes(model), |m| data.set_themes(m));
    data.set_custom_open(model.custom_active());
    data.set_error(model.error.as_deref().unwrap_or_default().into());

    for field in Field::ALL {
        let view = model.field(field);
        let value = color(field.stored(&model.settings));
        let text = SharedString::from(view.text.as_str());
        // The code beside a custom color is the stored one, never a code
        // half typed in its palette.
        let code = SharedString::from(field.stored(&model.settings));
        match field {
            Field::Custom(CustomColor::Background) => {
                data.set_background(value);
                data.set_background_hex(text);
                data.set_background_code(code);
                data.set_background_invalid(view.invalid);
            }
            Field::Custom(CustomColor::Surface) => {
                data.set_surface(value);
                data.set_surface_hex(text);
                data.set_surface_code(code);
                data.set_surface_invalid(view.invalid);
            }
            Field::Custom(CustomColor::Accent) => {
                data.set_accent(value);
                data.set_accent_hex(text);
                data.set_accent_code(code);
                data.set_accent_invalid(view.invalid);
            }
            Field::Custom(CustomColor::Text) => {
                data.set_text(value);
                data.set_text_hex(text);
                data.set_text_code(code);
                data.set_text_invalid(view.invalid);
            }
            Field::Custom(CustomColor::TextMuted) => {
                data.set_muted(value);
                data.set_muted_hex(text);
                data.set_muted_code(code);
                data.set_muted_invalid(view.invalid);
            }
            Field::Pill(PillColor::Normal) => {
                data.set_pill_normal(value);
                data.set_pill_normal_hex(text);
                data.set_pill_normal_invalid(view.invalid);
            }
            Field::Pill(PillColor::Note) => {
                data.set_pill_note(value);
                data.set_pill_note_hex(text);
                data.set_pill_note_invalid(view.invalid);
            }
            Field::Pill(PillColor::Background) => {
                data.set_pill_background(value);
                data.set_pill_background_hex(text);
                data.set_pill_background_invalid(view.invalid);
            }
        }
    }

    data.set_size_hint(size_hint(model.size).into());
    let active = model.active_preset().map(|p| p.id);
    let presets = WINDOW_PRESETS
        .iter()
        .map(|p| AppearancePreset {
            id: p.id.into(),
            label: p.label.into(),
            size: format!("{} x {}", p.width, p.height).into(),
            active: active == Some(p.id),
        })
        .collect::<Vec<_>>();
    update(data.get_presets(), presets, |m| data.set_presets(m));
    data.set_window_busy(model.window_job.is_some());
    data.set_keep_enabled(model.keep_enabled());
    data.set_keep_label(
        if model.window_job == Some(WindowJob::Current) {
            "Saving..."
        } else {
            "Keep the current size"
        }
        .into(),
    );
    data.set_window_error(model.window_error.as_deref().unwrap_or_default().into());
}

/// Wires the open page to `controller`: what it shows follows the model,
/// and its controls reach the controller. A preset resizes the window here
/// (the window is the interface thread's), then is saved.
pub fn bind(ui: &ScribeWindow, controller: &AppearanceController) {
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
    let data = ui.global::<AppearanceData>();
    let w = controller.downgrade();
    data.on_pick_theme(move |key| {
        if let Some(c) = w.upgrade() {
            c.pick_theme(&key);
        }
    });
    let w = controller.downgrade();
    data.on_color_edited(move |field, text| {
        if let Some(c) = w.upgrade() {
            c.edit(field_of(field), &text);
        }
    });
    let w = controller.downgrade();
    data.on_color_picked(move |field, picked| {
        if let Some(c) = w.upgrade() {
            c.pick_color(field_of(field), hex_of(picked));
        }
    });
    let w = controller.downgrade();
    data.on_retry(move || {
        if let Some(c) = w.upgrade() {
            c.start();
        }
    });
    let w = controller.downgrade();
    data.on_window_retry(move || {
        if let Some(c) = w.upgrade() {
            c.start();
        }
    });
    let w = controller.downgrade();
    data.on_resized(move |width, height| {
        if let Some(c) = w.upgrade() {
            c.resized((width.max(0) as u32, height.max(0) as u32));
        }
    });
    let w = controller.downgrade();
    data.on_keep_size(move || {
        if let Some(c) = w.upgrade() {
            c.keep_size();
        }
    });
    let w = controller.downgrade();
    let window = ui.as_weak();
    data.on_preset(move |id| {
        let (Some(c), Some(ui)) = (w.upgrade(), window.upgrade()) else {
            return;
        };
        if let Some(preset) = c.preset(&id) {
            // The size saved is the one the window reports after this
            // resize (`resized`), which Windows may have made smaller; if
            // none comes (it was already at that size), the size it has.
            crate::window::set_seen_size(&ui, preset.width as f32, preset.height as f32);
            let w = c.downgrade();
            slint::Timer::single_shot(RESIZE_WAIT, move || {
                if let Some(c) = w.upgrade() {
                    c.resize_settled();
                }
            });
        }
    });
    let w = controller.downgrade();
    data.on_palette(move |field| {
        if let Some(c) = w.upgrade() {
            c.palette(field_of(field));
        }
    });
}

/// How long a preset waits for its resize before it saves the size the
/// window has.
pub const RESIZE_WAIT: std::time::Duration = std::time::Duration::from_millis(400);
