//! The Models and language page's model onto Slint
//! (`ui/pages/models.slint`, through its `ModelsData` global) and the
//! controls back to the controller. Runs on the interface thread; the
//! controller's changes arrive from its threads and are drawn through the
//! event loop. Deleting a model asks first, in today's words, in the
//! window's dialog (the History page's [`PageShell`]).

use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::ModelsController;
use super::engine::Change;
use super::model::{
    self, DELETE_LABEL, Filter, ModelsModel, More, Pill, View, delete_message, language_code,
    language_options, unload_options,
};
use crate::pages::history::model::Confirm;
use crate::pages::history::show::PageShell;
use crate::ui::{ModelsData, ModelsMore, ModelsPill, ModelsRow, ModelsSupport, ScribeWindow};

fn pill(kind: Pill) -> ModelsPill {
    match kind {
        Pill::Ready => ModelsPill::Ready,
        Pill::Pending => ModelsPill::Pending,
        Pill::Error => ModelsPill::Error,
        Pill::Selected => ModelsPill::Selected,
        Pill::Preserve => ModelsPill::Preserve,
    }
}

fn strings(items: Vec<String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        items
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    ))
}

/// A description with "More": its words, split where the paragraph may
/// wrap, for the kit's `FlowText`.
fn more(more: &More) -> ModelsMore {
    ModelsMore {
        text: more.text.as_str().into(),
        split: strings(more.text.split(' ').map(str::to_owned).collect()),
        more: more.more.as_str().into(),
    }
}

fn row(row: &model::Row) -> ModelsRow {
    let (pill_text, pill_kind) = row
        .pill
        .clone()
        .map_or((String::new(), ModelsPill::Pending), |(text, kind)| {
            (text, pill(kind))
        });
    ModelsRow {
        id: row.id.as_str().into(),
        name: row.name.as_str().into(),
        recommended: row.recommended,
        accuracy: i32::from(row.accuracy),
        speed: i32::from(row.speed),
        support: ModelRc::new(VecModel::from(
            row.support
                .iter()
                .map(|(text, on)| ModelsSupport {
                    text: text.as_str().into(),
                    on: *on,
                })
                .collect::<Vec<_>>(),
        )),
        sub: row.sub.as_str().into(),
        credit: row.credit.as_str().into(),
        license: row.license.as_str().into(),
        downloading: row.downloading,
        progress: row.progress,
        selected: row.selected,
        can_select: row.can_select,
        pill: pill_text.into(),
        pill_kind,
        show_download: row.show_download,
        download_label: row.download_label.as_str().into(),
        show_retry: row.show_retry,
        show_cancel: row.show_cancel,
        show_delete: row.show_delete,
        busy: row.busy,
    }
}

/// Whether two rows' support lists say the same.
fn same_support(old: &ModelRc<ModelsSupport>, new: &ModelRc<ModelsSupport>) -> bool {
    old.row_count() == new.row_count() && old.iter().zip(new.iter()).all(|(a, b)| a == b)
}

/// Brings the catalog's rows to `rows` in place: a row that did not change
/// is left alone and one that did is replaced where it is, so the element
/// that has the keyboard focus (a row's Cancel during a download's
/// progress) stays. Only a different list of models (the filter, a
/// refresh that adds one) rebuilds the rows.
fn sync_rows(ui: &ScribeWindow, rows: Vec<ModelsRow>) {
    let data = ui.global::<ModelsData>();
    let current = data.get_rows();
    let Some(model) = current.as_any().downcast_ref::<VecModel<ModelsRow>>() else {
        data.set_rows(ModelRc::new(VecModel::from(rows)));
        return;
    };
    let same_ids = model.row_count() == rows.len()
        && rows
            .iter()
            .enumerate()
            .all(|(i, r)| model.row_data(i).is_some_and(|old| old.id == r.id));
    if !same_ids {
        model.set_vec(rows);
        return;
    }
    for (i, mut r) in rows.into_iter().enumerate() {
        let Some(old) = model.row_data(i) else {
            continue;
        };
        // The support list is a model (compared by identity): keep the old
        // one when it says the same.
        if same_support(&old.support, &r.support) {
            r.support = old.support.clone();
        }
        if old != r {
            model.set_row_data(i, r);
        }
    }
}

/// Draws `view`.
pub fn show(ui: &ScribeWindow, view: &View) {
    let data = ui.global::<ModelsData>();
    data.set_save_error(view.save_error.as_str().into());
    data.set_error(view.error.as_str().into());
    data.set_refreshing(view.refreshing);
    match &view.suggestion {
        Some(s) => {
            data.set_suggestion(true);
            data.set_suggestion_text(s.text.as_str().into());
            data.set_suggestion_accept(s.accept.as_str().into());
            data.set_suggestion_keep(s.keep.as_str().into());
            data.set_suggestion_enabled(s.enabled);
        }
        None => data.set_suggestion(false),
    }
    data.set_dictating(view.dictating);
    data.set_active_name(view.active_name.as_str().into());
    data.set_engine_line(view.engine_line.as_str().into());
    data.set_storage(view.storage.as_str().into());
    data.set_storage_count(view.storage_count.as_str().into());
    match &view.keep {
        Some(keep) => {
            data.set_keep_shown(true);
            data.set_keep_on(keep.on);
            data.set_keep_enabled(keep.enabled);
            data.set_keep_caveat(more(&More {
                text: keep.caveat.clone(),
                more: keep.more.clone(),
            }));
        }
        None => data.set_keep_shown(false),
    }
    data.set_unload_shown(view.unload.is_some());
    data.set_unload_index(view.unload.unwrap_or(0) as i32);
    data.set_saving(view.saving);
    data.set_catalog_open(view.catalog_open);
    data.set_catalog_meta(view.catalog_meta.as_str().into());
    data.set_loading(view.loading);
    data.set_empty(view.empty.as_str().into());
    data.set_show_filter(view.show_filter);
    data.set_filter_index(view.filter as i32);
    sync_rows(ui, view.rows.iter().map(row).collect());
    data.set_parakeet(view.parakeet);
    data.set_language_index(view.language as i32);
    data.set_translate(view.translate);
    data.set_multilingual_notice(view.multilingual_notice);
    data.set_gpu_badge(view.gpu_badge.0.as_str().into());
    data.set_gpu_badge_kind(pill(view.gpu_badge.1));
    data.set_gpu_on(view.gpu_on);
    data.set_gpu_line(view.gpu_line.as_str().into());
    data.set_gpu_devices(strings(view.gpu_devices.clone()));
    data.set_gpu_device(view.gpu_device as i32);
}

/// The delete dialog for `id`, in today's words (`ConfirmDialog` in
/// `views/Models.tsx`, `deleteModelMessage`).
pub fn delete_confirm(model: &ModelsModel, id: &str) -> Option<Confirm> {
    let info = model.model(id)?;
    Some(Confirm {
        title: format!("Delete {}?", info.name),
        message: delete_message(info, model.settings.selected_model_id.as_deref()),
        confirm: DELETE_LABEL.into(),
    })
}

/// Lets go of what the page showed once it closes: the catalog's rows (each
/// with its strings and support list), the lists and the longer words, so
/// a closed page keeps nothing but the data global's empty defaults.
pub fn unbind(ui: &ScribeWindow) {
    let data = ui.global::<ModelsData>();
    data.set_rows(ModelRc::default());
    data.set_language_options(ModelRc::default());
    data.set_unload_options(ModelRc::default());
    data.set_gpu_devices(ModelRc::default());
    data.set_language_text(ModelsMore::default());
    data.set_translate_text(ModelsMore::default());
    data.set_gpu_text(ModelsMore::default());
    data.set_parakeet_text(ModelsMore::default());
    data.set_catalog_open(false);
}

/// Wires the open page to `controller`: what it shows follows the model,
/// and its controls reach the controller. `shell` asks before a delete.
pub fn bind(ui: &ScribeWindow, controller: &ModelsController, shell: Rc<dyn PageShell>) {
    let data = ui.global::<ModelsData>();
    // What never changes while the page is open.
    data.set_language_options(strings(language_options()));
    data.set_unload_options(strings(unload_options()));
    data.set_language_text(more(&model::language_more()));
    data.set_translate_text(more(&model::translate_more()));
    data.set_gpu_text(more(&model::gpu_more()));
    data.set_parakeet_text(more(&model::parakeet_more()));
    data.set_delete_label(DELETE_LABEL.into());
    show(ui, &controller.model().view());

    let weak_ui = ui.as_weak();
    let weak = controller.downgrade();
    controller.on_change(move || {
        let weak = weak.clone();
        let _ = weak_ui.upgrade_in_event_loop(move |ui| {
            if let Some(controller) = weak.upgrade() {
                show(&ui, &controller.model().view());
            }
        });
    });

    let w = controller.downgrade();
    data.on_retry_save(move || {
        if let Some(c) = w.upgrade() {
            c.start();
        }
    });
    let w = controller.downgrade();
    data.on_refresh(move || {
        if let Some(c) = w.upgrade() {
            c.refresh();
        }
    });
    let w = controller.downgrade();
    data.on_open_folder(move || {
        if let Some(c) = w.upgrade() {
            c.open_folder();
        }
    });
    let w = controller.downgrade();
    data.on_accept_suggestion(move || {
        if let Some(c) = w.upgrade() {
            c.accept_suggestion();
        }
    });
    let w = controller.downgrade();
    data.on_keep_suggestion(move || {
        if let Some(c) = w.upgrade() {
            c.dismiss_suggestion();
        }
    });
    let w = controller.downgrade();
    data.on_keep_loaded(move |on| {
        if let Some(c) = w.upgrade() {
            let parakeet = c.model().view().keep.is_some_and(|keep| keep.parakeet);
            c.set(if parakeet {
                Change::KeepParakeetLoaded(on)
            } else {
                Change::KeepWhisperLoaded(on)
            });
        }
    });
    let w = controller.downgrade();
    data.on_unload(move |index| {
        if let (Some(c), Some(minutes)) = (
            w.upgrade(),
            usize::try_from(index)
                .ok()
                .and_then(|i| scribe_core::settings::UNLOAD_MODEL_AFTER_MINUTES.get(i)),
        ) {
            c.set(Change::UnloadAfter(*minutes));
        }
    });
    let w = controller.downgrade();
    data.on_toggle_catalog(move || {
        if let Some(c) = w.upgrade() {
            c.toggle_catalog();
        }
    });
    let w = controller.downgrade();
    data.on_filter(move |index| {
        if let Some(c) = w.upgrade() {
            c.filter(Filter::from_index(usize::try_from(index).unwrap_or(0)));
        }
    });
    let w = controller.downgrade();
    data.on_download(move |id| {
        if let Some(c) = w.upgrade() {
            c.download(&id);
        }
    });
    let w = controller.downgrade();
    data.on_retry(move |id| {
        if let Some(c) = w.upgrade() {
            c.retry(&id);
        }
    });
    let w = controller.downgrade();
    data.on_cancel(move |id| {
        if let Some(c) = w.upgrade() {
            c.cancel(&id);
        }
    });
    let w = controller.downgrade();
    data.on_select(move |id| {
        if let Some(c) = w.upgrade() {
            c.select(&id);
        }
    });
    let w = controller.downgrade();
    data.on_license(move |id| {
        if let Some(c) = w.upgrade() {
            c.open_license(&id);
        }
    });
    let w = controller.downgrade();
    data.on_delete(move |id| {
        let Some(c) = w.upgrade() else {
            return;
        };
        let Some(confirm) = delete_confirm(&c.model(), &id) else {
            return;
        };
        let w = c.downgrade();
        let id = id.to_string();
        shell.confirm(
            confirm,
            true,
            Box::new(move |done| match w.upgrade() {
                Some(c) => c.delete(&id, done),
                None => done(),
            }),
        );
    });
    let w = controller.downgrade();
    data.on_language(move |index| {
        if let (Some(c), Some(code)) = (
            w.upgrade(),
            usize::try_from(index).ok().and_then(language_code),
        ) {
            c.set(Change::Language(code));
        }
    });
    let w = controller.downgrade();
    data.on_translate_to_english(move |on| {
        if let Some(c) = w.upgrade() {
            c.set(Change::Translate(on));
        }
    });
    let w = controller.downgrade();
    data.on_gpu(move |on| {
        if let Some(c) = w.upgrade() {
            c.set(Change::Gpu(on));
        }
    });
    let w = controller.downgrade();
    data.on_gpu_device_chosen(move |index| {
        let Some(c) = w.upgrade() else {
            return;
        };
        let device = if index <= 0 {
            None
        } else {
            c.model()
                .gpu
                .probe
                .and_then(|probe| probe.devices.get(index as usize - 1).map(|d| d.index))
        };
        c.set(Change::GpuDevice(device));
    });
}
