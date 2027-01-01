//! The Listening page's model onto Slint (`ui/pages/listening.slint`, through
//! its `ListeningData` global) and the page's controls back to the
//! controller. Runs on the interface thread; the controller's changes arrive
//! from its engine threads and are drawn through the event loop.

use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::ListeningController;
use super::engine::{Change, RoomState};
use super::model::{
    ListeningModel, delete_confirm, history_choice, history_row, keep_days, keep_row, key_cap,
};
use crate::pages::history::show::PageShell;
use crate::ui::{ListeningData, ScribeWindow};

/// A list set again closes nothing and loses nothing, but it draws the
/// drop-down once more: only a new one is set.
fn new_list(old: &ModelRc<SharedString>, new: &[String]) -> Option<ModelRc<SharedString>> {
    let same = old.row_count() == new.len() && old.iter().zip(new).all(|(old, new)| old == *new);
    (!same).then(|| {
        let rows: Vec<SharedString> = new.iter().map(Into::into).collect();
        ModelRc::new(VecModel::from(rows))
    })
}

pub fn show(ui: &ScribeWindow, model: &ListeningModel) {
    let data = ui.global::<ListeningData>();
    data.set_ready(model.ready());
    data.set_on(model.on());
    data.set_on_text(model.switch_text().into());
    data.set_note(model.note().into());
    data.set_starts(model.settings.starts_with_scribe);
    let (names, ids): (Vec<String>, Vec<String>) = model.mic_rows().into_iter().unzip();
    if let Some(ids) = new_list(&data.get_mic_ids(), &ids) {
        data.set_mic_ids(ids);
    }
    if let Some(names) = new_list(&data.get_mics(), &names) {
        data.set_mics(names);
    }
    data.set_mic(i32::try_from(model.mic_row()).unwrap_or(0));
    data.set_mic_note(model.mic_note().into());
    data.set_away(i32::from(!model.settings.asks_when_away));
    data.set_shows_mark(model.settings.shows_mark);
    data.set_open_sound(model.settings.open_sound);
    data.set_saves_audio(model.settings.saves_audio);
    data.set_keep(keep_row(model.settings.keep_days));
    data.set_history(history_row(model.settings.history_deletes));
    data.set_has_calls(model.has_calls());
    data.set_asks_about_calls(model.settings.asks_about_calls);
    data.set_calls_note(model.calls_note().into());
    data.set_deleting(model.deleting);
    data.set_error(model.error.as_deref().unwrap_or_default().into());
    data.set_key(key_cap(&model.settings.key).into());

    let Some(setup) = &model.setup else {
        // Nothing of what was heard or chosen stays behind.
        data.set_step(0);
        data.set_heard("".into());
        data.set_agreed(false);
        data.set_finishing(false);
        data.set_level(0.0);
        return;
    };
    data.set_agreed(setup.everyone_agrees);
    data.set_setup_saves_audio(setup.saves_audio);
    data.set_setup_keep(keep_row(setup.keep_days));
    data.set_room_text(setup.room_text().into());
    data.set_heard(setup.heard().into());
    data.set_room_problem(setup.room_problem().into());
    // The room test said it already.
    let said = matches!(setup.room, RoomState::NoModel(_));
    data.set_speech_note(if said { "" } else { model.speech_note() }.into());
    data.set_finishing(setup.finishing);
    data.set_setup_error(setup.error.as_deref().unwrap_or_default().into());
    data.set_step(setup.step.number());
}

/// Wires the open page to `controller`: what it shows follows the model, and
/// its controls reach the controller.
pub fn bind(ui: &ScribeWindow, controller: &ListeningController, shell: Rc<dyn PageShell>) {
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

    let data = ui.global::<ListeningData>();
    // A callback without a value, straight to the controller.
    let act = |run: fn(&ListeningController)| {
        let weak = controller.downgrade();
        move || {
            if let Some(controller) = weak.upgrade() {
                run(&controller);
            }
        }
    };
    data.on_retry(act(ListeningController::retry));
    data.on_look(act(ListeningController::look));
    data.on_try_calls_again(act(ListeningController::try_calls_again));
    data.on_open_encryption(act(ListeningController::open_drive_encryption));
    data.on_next(act(ListeningController::next_step));
    data.on_back(act(ListeningController::step_back));
    data.on_leave(act(ListeningController::leave_setup));
    data.on_again(act(|page| {
        page.start_room_test();
    }));
    data.on_finish(act(ListeningController::finish_setup));

    let on = |run: fn(&ListeningController, bool)| {
        let weak = controller.downgrade();
        move |on: bool| {
            if let Some(controller) = weak.upgrade() {
                run(&controller, on);
            }
        }
    };
    data.on_turn(on(ListeningController::turn));
    data.on_set_starts(on(|page, on| page.set(Change::StartsWithScribe(on))));
    data.on_set_shows_mark(on(|page, on| page.set(Change::ShowsMark(on))));
    data.on_set_open_sound(on(|page, on| page.set(Change::OpenSound(on))));
    data.on_set_asks_about_calls(on(|page, on| page.set(Change::AsksAboutCalls(on))));
    data.on_agree(on(ListeningController::agree));
    data.on_setup_save_audio(on(ListeningController::setup_saves_audio));

    let row = |run: fn(&ListeningController, i32)| {
        let weak = controller.downgrade();
        move |row: i32| {
            if let Some(controller) = weak.upgrade() {
                run(&controller, row);
            }
        }
    };
    data.on_set_away(row(|page, row| page.set(Change::AsksWhenAway(row == 0))));
    data.on_set_history(row(|page, row| {
        page.set(Change::HistoryDeletes(history_choice(row)));
    }));
    data.on_setup_set_keep(row(|page, row| page.setup_keeps(keep_days(row))));

    let weak = controller.downgrade();
    data.on_choose_mic(move |id| {
        if let Some(controller) = weak.upgrade() {
            controller.choose_mic(&id);
        }
    });
    let weak = controller.downgrade();
    data.on_look_at_room(move || {
        weak.upgrade()
            .map_or(0.0, |controller| controller.look_at_room())
    });

    // One that erases what was kept asks first; until that is confirmed the
    // control shows what is stored.
    let weak = controller.downgrade();
    let asker = shell.clone();
    let erasing = Rc::new(move |change: Change| {
        let Some(controller) = weak.upgrade() else {
            return;
        };
        let Some(confirm) = controller.asks_first(&change) else {
            controller.set(change);
            return;
        };
        controller.redraw();
        let weak = weak.clone();
        asker.confirm(
            confirm,
            true,
            Box::new(move |done| match weak.upgrade() {
                Some(controller) => controller.set_confirmed(change, done),
                None => done(),
            }),
        );
    });
    let ask = erasing.clone();
    data.on_set_saves_audio(move |on| ask(Change::SavesAudio(on)));
    data.on_set_keep(move |row| erasing(Change::KeepDays(keep_days(row))));

    let weak = controller.downgrade();
    data.on_delete_all(move || {
        let weak = weak.clone();
        shell.confirm(
            delete_confirm(),
            true,
            Box::new(move |done| match weak.upgrade() {
                Some(controller) => controller.delete_everything(done),
                None => done(),
            }),
        );
    });
}

/// The page closed: the window keeps nothing of the setup and of what was
/// heard in the room test.
pub fn clear(ui: &ScribeWindow) {
    show(ui, &ListeningModel::default());
}
