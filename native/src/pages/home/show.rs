//! The Home page's model onto Slint (`ui/pages/home.slint`, through its
//! `HomeData` global) and its controls back to the controller. Runs on the
//! interface thread; the controller's changes arrive from its threads and
//! are drawn through the event loop. A card or cell that opens another page
//! goes through the shell's navigation, after the click is handled (the
//! page that is left is dropped, its elements with it).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::engine::Fix;
use super::model::{Busy, Dot, HalfYear, HomeModel, Tone};
use super::{HomeController, WeakHome};
use crate::nav::Page;
use crate::pages::stats::show::{draw_heat_maps, heat_days, heat_labels};
use crate::ui::{
    HeatLabel, HomeBusy, HomeCard, HomeCell, HomeData, HomeDot, HomeHeat, HomeHotkey, HomeStat,
    HomeTarget, HomeTone, ScribeWindow,
};

pub fn target_of(page: Page) -> HomeTarget {
    match page {
        Page::Microphone => HomeTarget::Microphone,
        Page::ModelsLanguage => HomeTarget::Models,
        Page::Words => HomeTarget::Words,
        Page::Hotkeys => HomeTarget::Hotkeys,
        Page::Stats => HomeTarget::Stats,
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
        HomeTarget::Stats => Page::Stats,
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

/// Brings the list in `current` to `rows` in place, so every row whose key
/// stays keeps its element (and the keyboard focus inside it): a changed
/// row is set, a row that went is removed, a new one inserted. A list that
/// is not the page's own model yet (before [`bind`]) gets a new one.
fn sync<T, K>(
    current: ModelRc<T>,
    rows: Vec<T>,
    key: impl Fn(&T) -> K,
    set: impl FnOnce(ModelRc<T>),
) where
    T: Clone + PartialEq + 'static,
    K: PartialEq,
{
    let Some(model) = current.as_any().downcast_ref::<VecModel<T>>() else {
        set(ModelRc::new(VecModel::from(rows)));
        return;
    };
    let keys: Vec<K> = rows.iter().map(&key).collect();
    for i in (0..model.row_count()).rev() {
        if model
            .row_data(i)
            .is_none_or(|old| !keys.contains(&key(&old)))
        {
            model.remove(i);
        }
    }
    let len = rows.len();
    for (i, (row, k)) in rows.into_iter().zip(keys).enumerate() {
        match model.row_data(i) {
            Some(old) if key(&old) == k => {
                if old != row {
                    model.set_row_data(i, row);
                }
            }
            _ => {
                // A row that moved up takes its new place.
                let later = (i + 1..model.row_count())
                    .find(|&j| model.row_data(j).is_some_and(|old| key(&old) == k));
                if let Some(j) = later {
                    model.remove(j);
                }
                model.insert(i, row);
            }
        }
    }
    while model.row_count() > len {
        model.remove(model.row_count() - 1);
    }
}

/// The last transcript's meta line has four places, some empty.
const META_PLACES: usize = 4;

/// [`sync`] for a list kept by place: each row is set where it is.
fn sync_places<T>(current: ModelRc<T>, rows: Vec<T>, set: impl FnOnce(ModelRc<T>))
where
    T: Clone + PartialEq + 'static,
{
    let Some(model) = current.as_any().downcast_ref::<VecModel<T>>() else {
        set(ModelRc::new(VecModel::from(rows)));
        return;
    };
    if model.row_count() != rows.len() {
        model.set_vec(rows);
        return;
    }
    for (i, row) in rows.into_iter().enumerate() {
        if model.row_data(i).as_ref() != Some(&row) {
            model.set_row_data(i, row);
        }
    }
}

/// Draws `model`.
pub fn show(ui: &ScribeWindow, model: &HomeModel) {
    let data = ui.global::<HomeData>();
    data.set_ready(model.loaded);
    let banner = model.banner();
    data.set_banner(banner.is_some());
    if let Some(banner) = banner {
        data.set_banner_title(banner.title.into());
        data.set_banner_detail(banner.detail.into());
        data.set_banner_button(banner.button.into());
    }
    sync(
        data.get_cards(),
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
        |c| c.label.clone(),
        |m| data.set_cards(m),
    );
    sync(
        data.get_cells(),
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
        |c| c.key.clone(),
        |m| data.set_cells(m),
    );
    sync(
        data.get_stats(),
        model
            .stats()
            .into_iter()
            .map(|s| HomeStat {
                label: s.label.into(),
                number: s.number.into(),
                unit: s.unit.into(),
            })
            .collect(),
        |s| s.label.clone(),
        |m| data.set_stats(m),
    );
    show_half_year(&data, model);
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
    meta.resize(META_PLACES, SharedString::default());
    sync_places(data.get_meta(), meta, |m| data.set_meta(m));
    data.set_busy(match model.busy {
        None => HomeBusy::None,
        Some(Busy::Paste) => HomeBusy::Paste,
        Some(Busy::Copy) => HomeBusy::Copy,
        Some(Busy::Clear) => HomeBusy::Clear,
    });
    data.set_saving(model.saving);
    let hotkeys = model.hotkey_rows();
    let under_at = hotkeys.iter().position(|h| h.under);
    data.set_hotkey_under_at(under_at.map_or(-1, |at| at as i32));
    sync(
        data.get_hotkeys(),
        hotkeys
            .into_iter()
            .map(|h| HomeHotkey {
                label: h.label.into(),
                keys: h.keys.into(),
                failed: h.failed,
                tip: h.tip.into(),
                under: h.under,
            })
            .collect(),
        |h| h.label.clone(),
        |m| data.set_hotkeys(m),
    );
    data.set_hotkey_note(model.hotkey_note().into());
    data.set_hotkey_note_warns(model.hotkey_note_warns());
    data.set_error(model.error.as_deref().unwrap_or_default().into());
}

/// The map of the last six months. It is worked out anew only with the
/// dashboard, so the many changes in between (each word of a dictation) go
/// past its 200 days.
fn show_half_year(data: &HomeData, model: &HomeModel) {
    data.set_heat(match &model.half_year {
        None => HomeHeat::None,
        Some(_) if !model.settings.keep_usage_stats => HomeHeat::Off,
        Some(_) => HomeHeat::Map,
    });
    let Some(half_year) = &model.half_year else {
        return;
    };
    let drawn = DRAWN.with(|drawn| drawn.borrow_mut().replace(half_year.clone()));
    if drawn.is_some_and(|drawn| Arc::ptr_eq(&drawn, half_year)) {
        return;
    }
    data.set_heat_weeks(half_year.map.weeks as i32);
    sync_places(data.get_heat_days(), heat_days(&half_year.map), |m| {
        data.set_heat_days(m);
    });
    data.set_heat_shades(half_year.map.shades().into());
    sync_places(data.get_heat_months(), heat_labels(&half_year.map), |m| {
        data.set_heat_months(m);
    });
    data.set_heat_note(half_year.note.as_str().into());
}

thread_local! {
    /// The last six months the page's lists hold (interface thread only).
    static DRAWN: RefCell<Option<Arc<HalfYear>>> = const { RefCell::new(None) };
    /// The controller the window shows now (interface thread only). A page
    /// that was closed can still answer (a held Insert, a queued save); it
    /// must not draw over the one that replaced it.
    static SHOWN: RefCell<Option<WeakHome>> = const { RefCell::new(None) };
}

fn shown(controller: &HomeController) -> bool {
    SHOWN.with(|shown| {
        shown
            .borrow()
            .as_ref()
            .is_some_and(|current| current.is(controller))
    })
}

/// The window stopped showing the page: no controller draws until the next
/// [`bind`], and nothing of the page is kept.
pub fn unbind() {
    SHOWN.with(|shown| shown.borrow_mut().take());
    DRAWN.with(|drawn| drawn.borrow_mut().take());
}

/// Wires the open page to `controller`: what it shows follows the model
/// while it is the page the window shows, its controls reach the
/// controller, and its cards open pages through `navigate` once the click
/// is over.
pub fn bind(ui: &ScribeWindow, controller: &HomeController, navigate: Rc<dyn Fn(Page)>) {
    SHOWN.with(|shown| *shown.borrow_mut() = Some(controller.downgrade()));
    draw_heat_maps(ui);
    // The page's own lists, which every change updates in place.
    let data = ui.global::<HomeData>();
    data.set_cards(ModelRc::new(VecModel::<HomeCard>::default()));
    data.set_cells(ModelRc::new(VecModel::<HomeCell>::default()));
    data.set_stats(ModelRc::new(VecModel::<HomeStat>::default()));
    data.set_meta(ModelRc::new(VecModel::<SharedString>::default()));
    data.set_hotkeys(ModelRc::new(VecModel::<HomeHotkey>::default()));
    data.set_heat_days(ModelRc::new(VecModel::<SharedString>::default()));
    data.set_heat_months(ModelRc::new(VecModel::<HeatLabel>::default()));
    DRAWN.with(|drawn| drawn.borrow_mut().take());
    show(ui, &controller.model());
    let weak_ui = ui.as_weak();
    let weak = controller.downgrade();
    controller.on_change(move || {
        let weak = weak.clone();
        let _ = weak_ui.upgrade_in_event_loop(move |ui| {
            if let Some(controller) = weak.upgrade()
                && shown(&controller)
            {
                show(&ui, &controller.model());
            }
        });
    });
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
    data.on_stats_on(move || {
        if let Some(c) = w.upgrade() {
            c.fix(Fix::StatsOn);
        }
    });
    let w = controller.downgrade();
    data.on_retry(move || {
        if let Some(c) = w.upgrade() {
            c.refresh();
        }
    });
}
