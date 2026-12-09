//! The Microphone page's model onto Slint (`ui/pages/microphone.slint`,
//! through its `MicrophoneData` global) and the controls back to the
//! controller. Runs on the interface thread; the controller's changes
//! arrive from its engine thread and are drawn through the event loop.
//!
//! The waveform eases once a frame (today's `requestAnimationFrame` loop)
//! only while it moves: a level from the engine or the end of a recording
//! starts the frames, and they stop once every bar rests.

use std::cell::RefCell;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::MicrophoneController;
use super::engine::{Change, Field, Switch};
use super::model::{Badge, MicrophoneModel, field_blocked, readable_ms, switch_blocked};
use crate::ui::{MicSwitch, MicrophoneData, ScribeWindow};

pub fn switch_of(switch: MicSwitch) -> Switch {
    match switch {
        MicSwitch::SilenceTrim => Switch::SilenceTrim,
        MicSwitch::AutoStop => Switch::AutoStop,
        MicSwitch::Live => Switch::Live,
        MicSwitch::SplitOnPause => Switch::SplitOnPause,
    }
}

fn strings(items: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        items
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    ))
}

/// Draws `model`, all but the waveform's bars.
pub fn show(ui: &ScribeWindow, model: &MicrophoneModel) {
    let data = ui.global::<MicrophoneData>();
    let s = &model.settings;
    data.set_badge(model.badge().text().into());
    data.set_badge_tone(match model.badge() {
        Badge::Ready => 0,
        Badge::Scanning => 1,
        Badge::NeedsAttention => 2,
    });
    data.set_name(model.shown_name().into());
    data.set_fallback(model.fallback().unwrap_or_default().into());
    data.set_list_error(model.mics_error.as_deref().unwrap_or_default().into());
    data.set_level(model.meter());
    data.set_options(strings(model.options()));
    data.set_option_ids(strings(model.option_ids()));
    data.set_current(model.current() as i32);
    data.set_record_label(
        if model.testing {
            "Testing..."
        } else {
            "Record test"
        }
        .into(),
    );
    data.set_record_enabled(model.can_record());
    data.set_play_label(
        if model.playing {
            "Playing..."
        } else {
            "Play test"
        }
        .into(),
    );
    data.set_play_enabled(model.can_play());
    data.set_clip_error(model.clip_error.as_deref().unwrap_or_default().into());
    data.set_silence_trim(s.silence_trim);
    data.set_auto_stop(s.auto_stop);
    data.set_live(s.live);
    data.set_split_on_pause(s.split_on_pause);
    data.set_split_blocked(
        switch_blocked(Switch::SplitOnPause, s)
            .unwrap_or_default()
            .into(),
    );
    data.set_drafts(strings(model.drafts.iter().cloned()));
    data.set_readable(strings(
        model
            .drafts
            .iter()
            .map(|d| readable_ms(d.parse::<f64>().unwrap_or(0.0))),
    ));
    data.set_blocked(strings(
        Field::ALL.map(|f| field_blocked(f, s).unwrap_or_default().to_string()),
    ));
    data.set_field_enabled(ModelRc::new(VecModel::from(
        Field::ALL
            .map(|f| !model.saving && field_blocked(f, s).is_none())
            .to_vec(),
    )));
    data.set_saving(model.saving);
    data.set_error(model.error.as_deref().unwrap_or_default().into());
}

/// Draws the waveform's bars (their `scaleY`).
pub fn show_bars(ui: &ScribeWindow, scales: &[f32]) {
    ui.global::<MicrophoneData>()
        .set_bars(ModelRc::new(VecModel::from(scales.to_vec())));
}

thread_local! {
    /// The waveform's frames while it moves.
    static FRAMES: RefCell<Option<slint::Timer>> = const { RefCell::new(None) };
}

/// Starts the waveform's frames, if they are not running.
fn animate(ui: &ScribeWindow, controller: &MicrophoneController) {
    let running = FRAMES.with(|frames| frames.borrow().as_ref().is_some_and(|t| t.running()));
    if running {
        return;
    }
    let weak_ui = ui.as_weak();
    let weak = controller.downgrade();
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(16),
        move || {
            let (Some(ui), Some(page)) = (weak_ui.upgrade(), weak.upgrade()) else {
                FRAMES.with(|frames| {
                    if let Some(timer) = frames.borrow().as_ref() {
                        timer.stop();
                    }
                });
                return;
            };
            let (scales, moving) = page.tick();
            show_bars(&ui, &scales);
            if !moving {
                FRAMES.with(|frames| {
                    if let Some(timer) = frames.borrow().as_ref() {
                        timer.stop();
                    }
                });
            }
        },
    );
    FRAMES.with(|frames| *frames.borrow_mut() = Some(timer));
}

/// Stops the waveform's frames (the page closed). The window detaches the
/// controller too ([`MicrophoneController::detach`]).
pub fn unbind() {
    FRAMES.with(|frames| frames.borrow_mut().take());
}

/// Wires the open page to `controller`: what it shows follows the model,
/// and its controls reach the controller.
pub fn bind(ui: &ScribeWindow, controller: &MicrophoneController) {
    show(ui, &controller.model());
    show_bars(ui, &controller.model().bars.scales());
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
    let weak_ui = ui.as_weak();
    let weak = controller.downgrade();
    controller.on_level(move || {
        let weak = weak.clone();
        let _ = weak_ui.upgrade_in_event_loop(move |ui| {
            if let Some(controller) = weak.upgrade() {
                ui.global::<MicrophoneData>().set_level(controller.meter());
            }
        });
    });
    let weak_ui = ui.as_weak();
    let weak = controller.downgrade();
    controller.on_move(move || {
        let weak = weak.clone();
        let _ = weak_ui.upgrade_in_event_loop(move |ui| {
            if let Some(controller) = weak.upgrade() {
                animate(&ui, &controller);
            }
        });
    });
    let data = ui.global::<MicrophoneData>();
    // A fresh page shows "Advanced timing" closed, as today's mounts.
    data.set_advanced(false);
    let w = controller.downgrade();
    data.on_flipped(move |switch, on| {
        if let Some(c) = w.upgrade() {
            c.set(Change::Switch(switch_of(switch), on));
        }
    });
    let w = controller.downgrade();
    data.on_chosen(move |id| {
        if let Some(c) = w.upgrade() {
            c.choose(&id);
        }
    });
    let w = controller.downgrade();
    data.on_record(move || {
        if let Some(c) = w.upgrade() {
            c.record();
        }
    });
    let w = controller.downgrade();
    data.on_play(move || {
        if let Some(c) = w.upgrade() {
            c.play();
        }
    });
    let w = controller.downgrade();
    data.on_retry(move || {
        if let Some(c) = w.upgrade() {
            c.refresh();
        }
    });
    let w = controller.downgrade();
    data.on_rescan(move || {
        if let Some(c) = w.upgrade() {
            c.load_microphones();
        }
    });
    let w = controller.downgrade();
    data.on_edited(move |index, text| match (w.upgrade(), field_at(index)) {
        (Some(c), Some(field)) => c.edit(field, &text).into(),
        _ => text,
    });
    let w = controller.downgrade();
    data.on_committed(move |index| {
        if let (Some(c), Some(field)) = (w.upgrade(), field_at(index)) {
            c.commit(field);
        }
    });
    animate(ui, controller);
}

fn field_at(index: i32) -> Option<Field> {
    usize::try_from(index)
        .ok()
        .and_then(|i| Field::ALL.get(i).copied())
}
