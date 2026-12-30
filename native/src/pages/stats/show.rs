//! The Stats page's model onto Slint (`ui/pages/stats.slint`, through its
//! `StatsData` global) and its controls, the range in the top bar included,
//! back to the controller. Runs on the interface thread; the controller's
//! changes arrive from its engine thread and are drawn through the event
//! loop. The heat map's days are Home's too ([`heat_days`]).

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::StatsController;
use super::fixtures::{FixtureStats, Scene};
use super::model::{Bar, HeatMap, Numbers, Range, Row, StatsModel, View, squares};
use crate::ui::{
    HeatLabel, HeatSquares, ScribeWindow, SegmentOption, StatsBar, StatsData, StatsLine,
    StatsState, StatsTile,
};
use scribe_core::app_state::{AppStateSnapshot, AppStatus};
use scribe_core::events::CoreEvent;

/// Brings the list the page draws to `rows` in place: a row keeps its
/// element, and one that did not change is not drawn again.
pub fn sync<T: Clone + PartialEq + 'static>(
    current: ModelRc<T>,
    rows: Vec<T>,
    set: impl FnOnce(ModelRc<T>),
) {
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

/// Lets the window's maps ask for their squares: before a page with one
/// shows its days.
pub fn draw_heat_maps(ui: &ScribeWindow) {
    ui.global::<HeatSquares>()
        .on_outline(|shades, shade, pitch, side, dot| {
            let shade = u8::try_from(shade).unwrap_or_default();
            squares(&shades, shade, pitch, side, dot).into()
        });
}

pub fn heat_days(map: &HeatMap) -> Vec<SharedString> {
    map.cells
        .iter()
        .map(|cell| cell.text.as_str().into())
        .collect()
}

pub fn heat_labels(map: &HeatMap) -> Vec<HeatLabel> {
    map.months
        .iter()
        .map(|month| HeatLabel {
            week: month.week as i32,
            name: month.name.as_str().into(),
        })
        .collect()
}

fn bars(bars: &[Bar]) -> Vec<StatsBar> {
    bars.iter()
        .map(|bar| StatsBar {
            label: bar.label.as_str().into(),
            length: bar.length,
            percent: bar.percent.as_str().into(),
            rest: bar.rest,
        })
        .collect()
}

fn lines(rows: &[Row]) -> Vec<StatsLine> {
    rows.iter()
        .map(|row| StatsLine {
            label: row.label.as_str().into(),
            to: SharedString::default(),
            value: row.value.as_str().into(),
        })
        .collect()
}

fn show_numbers(data: &StatsData, numbers: &Numbers) {
    let tiles = numbers.tiles.iter().map(|tile| StatsTile {
        label: tile.label.into(),
        value: tile.value.as_str().into(),
        unit: tile.unit.as_str().into(),
    });
    sync(data.get_tiles(), tiles.collect(), |m| data.set_tiles(m));
    data.set_weeks(numbers.map.weeks as i32);
    sync(data.get_days(), heat_days(&numbers.map), |m| {
        data.set_days(m);
    });
    data.set_shades(numbers.map.shades().into());
    sync(data.get_months(), heat_labels(&numbers.map), |m| {
        data.set_months(m);
    });
    data.set_map_hint(numbers.map_hint.into());
    sync(data.get_apps(), bars(&numbers.apps), |m| data.set_apps(m));
    data.set_apps_empty(numbers.apps_empty.into());
    sync(data.get_sent(), bars(&numbers.sent), |m| data.set_sent(m));
    sync(data.get_counts(), lines(&numbers.counts), |m| {
        data.set_counts(m);
    });
    sync(data.get_hours(), numbers.hours.clone(), |m| {
        data.set_hours(m);
    });
    data.set_busiest(numbers.busiest.map_or(-1, |hour| hour as i32));
    data.set_busiest_text(numbers.busiest_text.as_str().into());
    let fixes = numbers.fixes.iter().map(|fix| StatsLine {
        label: fix.from.as_str().into(),
        // A rule that takes a word out has nothing after "to".
        to: if fix.to.is_empty() {
            "nothing".into()
        } else {
            fix.to.as_str().into()
        },
        value: fix.times.as_str().into(),
    });
    sync(data.get_fixes(), fixes.collect(), |m| data.set_fixes(m));
    data.set_fixes_empty(numbers.fixes_empty.into());
    data.set_from(numbers.from.as_str().into());
    sync(data.get_records(), lines(&numbers.records), |m| {
        data.set_records(m);
    });
}

/// Draws `model`.
pub fn show(ui: &ScribeWindow, model: &StatsModel) {
    let data = ui.global::<StatsData>();
    let range = Range::ALL.iter().position(|range| *range == model.range);
    data.set_range(range.unwrap_or_default() as i32);
    data.set_turning_on(model.turning_on);
    data.set_error(model.error.as_deref().unwrap_or_default().into());
    let state = match model.view() {
        None => StatsState::Loading,
        Some(View::Off) => StatsState::Off,
        Some(View::New) => StatsState::New,
        Some(View::Numbers { off, numbers }) => {
            data.set_off(off);
            show_numbers(&data, &numbers);
            StatsState::Numbers
        }
    };
    data.set_state(state);
}

/// The page closed: the window keeps nothing of what it showed.
pub fn clear(ui: &ScribeWindow) {
    let data = ui.global::<StatsData>();
    show(ui, &StatsModel::default());
    data.set_tiles(ModelRc::default());
    data.set_days(ModelRc::default());
    data.set_shades(SharedString::default());
    data.set_months(ModelRc::default());
    data.set_apps(ModelRc::default());
    data.set_sent(ModelRc::default());
    data.set_counts(ModelRc::default());
    data.set_hours(ModelRc::default());
    data.set_fixes(ModelRc::default());
    data.set_records(ModelRc::default());
}

/// Wires the open page to `controller`: what it shows follows the model,
/// and its controls reach the controller.
pub fn bind(ui: &ScribeWindow, controller: &StatsController) {
    draw_heat_maps(ui);
    let data = ui.global::<StatsData>();
    let ranges: Vec<SegmentOption> = Range::ALL
        .iter()
        .map(|range| SegmentOption {
            label: range.label().into(),
            value: range.label().into(),
        })
        .collect();
    data.set_ranges(ModelRc::new(VecModel::from(ranges)));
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
    data.on_choose(move |index| {
        let range = usize::try_from(index).ok().and_then(|i| Range::ALL.get(i));
        if let (Some(c), Some(range)) = (w.upgrade(), range) {
            c.choose(*range);
        }
    });
    let w = controller.downgrade();
    data.on_turn_on(move || {
        if let Some(c) = w.upgrade() {
            c.turn_on();
        }
    });
    let w = controller.downgrade();
    data.on_retry(move || {
        if let Some(c) = w.upgrade() {
            c.retry();
        }
    });
}

/// A proof run's request for the page (`stats <request>` in the window's
/// request file), on its fixture engine:
///
/// - `scene year|years|before|start|new|off|off-empty|long`: what is kept;
/// - `fail <message>`: the engine's next command fails.
///
/// An open page then hears that a dictation ended, as the engine tells it.
pub fn proof_request(fixture: &FixtureStats, page: Option<&StatsController>, words: &[&str]) {
    match words {
        ["scene", name] => match Scene::named(name) {
            Some(scene) => fixture.set_scene(scene),
            None => log::warn!("Proof run: no Stats scene {name}"),
        },
        ["fail", message @ ..] => fixture.fail_next(&message.join(" ")),
        _ => log::warn!("Proof run: no such Stats request: {}", words.join(" ")),
    }
    if let Some(page) = page {
        page.on_event(&CoreEvent::AppState(AppStateSnapshot {
            status: AppStatus::Idle,
            error: None,
            updated_at: chrono::Utc::now(),
        }));
    }
}
