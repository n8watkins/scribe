//! The Home page's model onto Slint (`ui/pages/home.slint`, through its
//! `HomeData` global) and its controls back to the controller. Runs on the
//! interface thread; the controller's changes arrive from its threads and
//! are drawn through the event loop. A card or cell that opens another page
//! goes through the shell's navigation, after the click is handled (the
//! page that is left is dropped, its elements with it).

use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::HomeController;
use super::model::{Busy, Dot, HomeModel, Tone};
use crate::nav::Page;
use crate::ui::{
    HomeBusy, HomeCard, HomeCell, HomeData, HomeDot, HomeHotkey, HomeStat, HomeTarget, HomeTone,
    ScribeWindow,
};

pub fn target_of(page: Page) -> HomeTarget {
    match page {
        Page::Microphone => HomeTarget::Microphone,
        Page::ModelsLanguage => HomeTarget::Models,
        Page::Words => HomeTarget::Words,
        Page::Hotkeys => HomeTarget::Hotkeys,
        _ => HomeTarget::Dictation,
    }
}

pub fn page_of(target: HomeTarget) -> Page {
    match target {
        HomeTarget::Dictation => Page::Dictation,
        HomeTarget::Microphone => Page::Microphone,
        HomeTarget::Models => Page::ModelsLanguage,
        HomeTarget::Words => Page::Words,
        HomeTarget::Hotkeys => Page::Hotkeys,
    }
}

fn dot(dot: Dot) -> HomeDot {
    match dot {
        Dot::None => HomeDot::None,
        Dot::Neutral => HomeDot::Neutral,
        Dot::Success => HomeDot::Success,
        Dot::Warning => HomeDot::Warning,
    }
}

fn tone(tone: Tone) -> HomeTone {
    match tone {
        Tone::Plain => HomeTone::Plain,
        Tone::Warn => HomeTone::Warn,
        Tone::Muted => HomeTone::Muted,
    }
}

fn list<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

/// Draws `model`.
pub fn show(ui: &ScribeWindow, model: &HomeModel) {
    let data = ui.global::<HomeData>();
    data.set_ready(model.loaded);
    data.set_banner(model.loaded && !model.model_ready());
    data.set_cards(list(
        model
            .cards()
            .into_iter()
            .map(|c| HomeCard {
                label: c.label.into(),
                caps: c.label.to_uppercase().into(),
                value: c.value.into(),
                detail: c.detail.into(),
                dot: dot(c.dot),
                quiet: c.quiet.into(),
                action: c.action.into(),
                target: target_of(c.target.unwrap_or(Page::Dictation)),
            })
            .collect(),
    ));
    data.set_cells(list(
        model
            .cells()
            .into_iter()
            .map(|c| HomeCell {
                key: c.key.into(),
                label: c.label.into(),
                value: c.value.into(),
                tone: tone(c.tone),
                title: c.title.into(),
                fix: c.fix.map(|(words, _)| words).unwrap_or_default().into(),
                target: target_of(c.target),
            })
            .collect(),
    ));
    data.set_stats(list(
        model
            .stats()
            .into_iter()
            .map(|s| HomeStat {
                label: s.label.into(),
                number: s.number.into(),
                unit: s.unit.into(),
            })
            .collect(),
    ));
    data.set_live(model.dictating());
    data.set_live_text(model.live.as_deref().unwrap_or_default().into());
    data.set_has_last(model.last.is_some());
    data.set_last_heading(model.last_heading().into());
    data.set_badge(model.clipboard_label().into());
    data.set_last_text(
        model
            .last
            .as_ref()
            .map(|t| t.text.as_str())
            .unwrap_or_default()
            .into(),
    );
    let mut meta: Vec<SharedString> = model.meta().into_iter().map(Into::into).collect();
    meta.resize(4, SharedString::default());
    data.set_meta(list(meta));
    data.set_busy(match model.busy {
        None => HomeBusy::None,
        Some(Busy::Paste) => HomeBusy::Paste,
        Some(Busy::Copy) => HomeBusy::Copy,
        Some(Busy::Clear) => HomeBusy::Clear,
    });
    data.set_saving(model.saving);
    data.set_hotkeys(list(
        model
            .hotkey_rows()
            .into_iter()
            .map(|h| HomeHotkey {
                label: h.label.into(),
                keys: h.keys.into(),
                failed: h.failed,
                tip: h.tip.into(),
            })
            .collect(),
    ));
    data.set_hotkey_note(model.hotkey_note().into());
    data.set_error(model.error.as_deref().unwrap_or_default().into());
}

/// Wires the open page to `controller`: what it shows follows the model,
/// its controls reach the controller, and its cards open pages through
/// `navigate` once the click is over.
pub fn bind(ui: &ScribeWindow, controller: &HomeController, navigate: Rc<dyn Fn(Page)>) {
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
    let data = ui.global::<HomeData>();
    data.on_open(move |target| {
        let navigate = navigate.clone();
        let page = page_of(target);
        slint::Timer::single_shot(Duration::ZERO, move || navigate(page));
    });
    let w = controller.downgrade();
    data.on_paste(move || {
        if let Some(c) = w.upgrade() {
            c.paste();
        }
    });
    let w = controller.downgrade();
    data.on_copy(move || {
        if let Some(c) = w.upgrade() {
            c.copy();
        }
    });
    let w = controller.downgrade();
    data.on_clear(move || {
        if let Some(c) = w.upgrade() {
            c.clear();
        }
    });
    let w = controller.downgrade();
    data.on_keep_microphone(move || {
        if let Some(c) = w.upgrade() {
            c.keep_microphone();
        }
    });
    let w = controller.downgrade();
    data.on_fix(move |key| {
        if let Some(c) = w.upgrade() {
            c.fix_cell(&key);
        }
    });
    let w = controller.downgrade();
    data.on_retry(move || {
        if let Some(c) = w.upgrade() {
            c.refresh();
        }
    });
}
