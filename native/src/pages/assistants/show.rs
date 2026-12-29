//! The Assistants page's model onto Slint (`ui/pages/assistants.slint`,
//! through its `AssistantsData` global) and the page's controls back to the
//! controller. Runs on the interface thread; the controller's changes
//! arrive from its engine thread and are drawn through the event loop.
//! Disconnect and Everything ask through the frame's dialog (the window's
//! [`PageShell`]). No key and no setup text passes through here.

use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::engine::What;
use super::fixtures::{FixtureAssistants, Scene};
use super::model::{
    AssistantsModel, LEVELS, Purpose, disconnect_confirm, everything_confirm, shorten,
};
use super::setup::Kind;
use super::{AssistantsController, WeakAssistants};
use crate::pages::history::show::PageShell;
use crate::ui::{AssistantsData, AssistantsItem, AssistantsLine, ScribeWindow};
use scribe_core::assistants::Level;
use scribe_core::events::CoreEvent;

/// Brings a list to `rows`. A row that is still in its place keeps its
/// element, and with it the focus and an open drop-down.
fn sync<T: Clone + PartialEq + 'static>(
    list: &ModelRc<T>,
    rows: Vec<T>,
    same: impl Fn(&T, &T) -> bool,
) -> Option<ModelRc<T>> {
    let Some(model) = list.as_any().downcast_ref::<VecModel<T>>() else {
        return Some(ModelRc::new(VecModel::from(rows)));
    };
    let kept = model.row_count() == rows.len()
        && rows
            .iter()
            .zip(model.iter())
            .all(|(new, old)| same(new, &old));
    if !kept {
        model.set_vec(rows);
        return None;
    }
    for (i, row) in rows.into_iter().enumerate() {
        if model.row_data(i).as_ref() != Some(&row) {
            model.set_row_data(i, row);
        }
    }
    None
}

fn text(value: Option<&str>) -> SharedString {
    value.unwrap_or_default().into()
}

/// Draws `model`.
pub fn show(ui: &ScribeWindow, model: &AssistantsModel) {
    let data = ui.global::<AssistantsData>();
    data.set_loaded(model.listed.is_some());
    let rows = model
        .rows()
        .into_iter()
        .map(|row| AssistantsItem {
            id: row.id.into(),
            name: row.name.into(),
            connected: row.connected,
            status: row.status.into(),
            dictations: row.dictations as i32,
            notes: row.notes as i32,
            busy: row.busy,
        })
        .collect();
    if let Some(list) = sync(&data.get_assistants(), rows, |a, b| a.id == b.id) {
        data.set_assistants(list);
    }
    let lines = model
        .activity()
        .into_iter()
        .map(|line| AssistantsLine {
            // SQLite's row number: past `i32` only after two billion lines.
            id: i32::try_from(line.id).unwrap_or(-1),
            day: line.day.into(),
            time: line.time.into(),
            text: line.text.into(),
            title: line.title.into(),
            note_id: line.note_id.into(),
            review: line.review,
            undoing: line.undoing,
            result: line.result.into(),
        })
        .collect();
    if let Some(list) = sync(&data.get_activity(), lines, |a, b| a.id == b.id) {
        data.set_activity(list);
    }
    let listed = model.listed.as_ref();
    data.set_more(listed.is_some_and(|listed| listed.more));
    data.set_unreachable(listed.is_some_and(|listed| listed.unreachable));
    data.set_error(text(model.error.as_deref()));
    data.set_notice(text(model.notice.as_deref()));

    let Some(dialog) = &model.dialog else {
        data.set_dialog_open(false);
        data.set_dialog_finished(false);
        data.set_dialog_error("".into());
        return;
    };
    let finished = dialog.made.is_some() && (dialog.copied || dialog.error.is_some());
    data.set_dialog_new_key(dialog.purpose != Purpose::Add);
    data.set_dialog_title(
        match (&dialog.purpose, finished) {
            (_, true) => format!("Connect {}", shorten(dialog.name.trim(), 30)),
            (Purpose::Add, false) => "Add an assistant".into(),
            (Purpose::NewKey { .. }, false) => "Make a new key?".into(),
        }
        .into(),
    );
    let kind = Kind::ALL.iter().position(|kind| *kind == dialog.kind);
    data.set_dialog_kind(kind.unwrap_or(0) as i32);
    data.set_dialog_name(dialog.name.as_str().into());
    data.set_dialog_ready(!dialog.name.trim().is_empty());
    data.set_dialog_busy(dialog.busy);
    data.set_dialog_error(text(dialog.error.as_deref()));
    data.set_dialog_copied(dialog.kind.copied().into());
    data.set_dialog_connected(model.dialog_connected());
    data.set_dialog_finished(finished);
    data.set_dialog_open(true);
}

/// The page closed: nothing of it stays behind.
pub fn clear(ui: &ScribeWindow) {
    let data = ui.global::<AssistantsData>();
    data.set_assistants(ModelRc::default());
    data.set_activity(ModelRc::default());
    data.set_dialog_name("".into());
    show(ui, &AssistantsModel::default());
}

/// A proof run's request for the page (`assistants <request>` in the
/// window's request file), on its fixture engine and through the same
/// callbacks the page's controls call:
///
/// - `scene empty|one|many|long`: what is connected and was done;
/// - `hello <name>`: that assistant starts for the first time;
/// - `unreachable on|off`: another program holds the pipe's name;
/// - `backed-up on|off`: whether GitHub has the saved notes;
/// - `fail <message>`: the engine's next command fails;
/// - `fail-copies on|off`: whether the clipboard can be used;
/// - `add`: Add assistant, as a click does.
///
/// An open page then hears that something changed, as the engine tells it.
pub fn proof_request(
    ui: Option<&ScribeWindow>,
    fixture: &FixtureAssistants,
    page: Option<&AssistantsController>,
    words: &[&str],
) {
    match words {
        ["scene", name] => match Scene::named(name) {
            Some(scene) => fixture.set_scene(scene),
            None => log::warn!("Proof run: no Assistants scene {name}"),
        },
        ["hello", name @ ..] => fixture.hello(&name.join(" ")),
        ["unreachable", on] => fixture.set_unreachable(*on == "on"),
        ["backed-up", on] => fixture.set_backed_up(*on == "on"),
        ["fail", message @ ..] => fixture.fail_next(&message.join(" ")),
        ["fail-copies", on] => fixture.fail_copies(*on == "on"),
        ["add"] => {
            if let Some(ui) = ui {
                ui.global::<AssistantsData>().invoke_add();
            }
        }
        _ => log::warn!("Proof run: no such Assistants request: {}", words.join(" ")),
    }
    if let Some(page) = page {
        page.on_event(&CoreEvent::AssistantsChanged);
    }
}

fn kind_at(index: i32) -> Option<Kind> {
    Kind::ALL.get(usize::try_from(index).ok()?).copied()
}

fn level_at(index: i32) -> Option<Level> {
    LEVELS.get(usize::try_from(index).ok()?).copied()
}

/// Wires the open page to `controller`: what it shows follows the model,
/// and its controls reach the controller (and the frame's dialog, through
/// `shell`).
pub fn bind(ui: &ScribeWindow, controller: &AssistantsController, shell: Rc<dyn PageShell>) {
    let data = ui.global::<AssistantsData>();
    let kinds: Vec<SharedString> = Kind::ALL.iter().map(|kind| kind.label().into()).collect();
    data.set_kinds(ModelRc::new(VecModel::from(kinds)));
    data.set_assistants(ModelRc::new(VecModel::default()));
    data.set_activity(ModelRc::new(VecModel::default()));
    show(ui, &controller.model());
    let weak_ui = ui.as_weak();
    let weak = controller.downgrade();
    controller.on_change(move || {
        let weak = weak.clone();
        let _ = weak_ui.upgrade_in_event_loop(move |ui| {
            if let Some(controller) = weak.upgrade() {
                let model = controller.model();
                show(&ui, &model);
                if model.ask.is_some() {
                    ui.global::<AssistantsData>().invoke_ask_everything();
                }
            }
        });
    });

    // A callback without a value, straight to the controller.
    let act = |run: fn(&AssistantsController)| {
        let weak = controller.downgrade();
        move || {
            if let Some(controller) = weak.upgrade() {
                run(&controller);
            }
        }
    };
    data.on_retry(act(AssistantsController::retry));
    data.on_add(act(AssistantsController::open_add));
    data.on_show_more(act(AssistantsController::show_more));
    data.on_make(act(AssistantsController::make));
    data.on_copy_again(act(AssistantsController::copy_again));
    data.on_close_dialog(act(AssistantsController::close_dialog));

    let w = controller.downgrade();
    data.on_new_key(move |id| {
        if let Some(c) = w.upgrade() {
            c.open_new_key(&id);
        }
    });
    let w = controller.downgrade();
    data.on_kind_chosen(move |index| {
        if let (Some(c), Some(kind)) = (w.upgrade(), kind_at(index)) {
            c.choose_kind(kind);
        }
    });
    let w = controller.downgrade();
    data.on_name_edited(move |name| {
        if let Some(c) = w.upgrade() {
            c.type_name(&name);
        }
    });
    let w = controller.downgrade();
    data.on_open_note(move |note| {
        if let Some(c) = w.upgrade() {
            c.open_note(&note);
        }
    });
    let w = controller.downgrade();
    data.on_undo(move |line| {
        if let Some(c) = w.upgrade() {
            c.undo(line.into());
        }
    });
    data.on_dictations_chosen(choose_level(ui, controller.downgrade(), What::Dictations));
    data.on_notes_chosen(choose_level(ui, controller.downgrade(), What::Notes));

    let w = controller.downgrade();
    let everything_shell = shell.clone();
    data.on_ask_everything(move || {
        let Some(c) = w.upgrade() else {
            return;
        };
        let Some(ask) = c.take_ask() else {
            return;
        };
        let w = w.clone();
        everything_shell.confirm(
            everything_confirm(&ask, c.model().today()),
            false,
            Box::new(move |done| {
                if let Some(c) = w.upgrade() {
                    c.set_level(&ask.id, ask.what, Level::Everything);
                }
                done();
            }),
        );
    });
    let w = controller.downgrade();
    data.on_disconnect(move |id| {
        let Some(name) = w
            .upgrade()
            .and_then(|c| c.model().assistant(&id).map(|a| a.name.clone()))
        else {
            return;
        };
        let w = w.clone();
        shell.confirm(
            disconnect_confirm(&name),
            true,
            Box::new(move |done| match w.upgrade() {
                Some(c) => c.disconnect(&id, done),
                None => done(),
            }),
        );
    });
}

/// A level's choice. The page is drawn before the drop-down looks again, so
/// it goes straight to what is stored now.
fn choose_level(
    ui: &ScribeWindow,
    page: WeakAssistants,
    what: What,
) -> impl Fn(SharedString, i32) + 'static {
    let ui = ui.as_weak();
    move |id, index| {
        let (Some(c), Some(level)) = (page.upgrade(), level_at(index)) else {
            return;
        };
        c.choose_level(&id, what, level);
        if let Some(ui) = ui.upgrade() {
            show(&ui, &c.model());
        }
    }
}
