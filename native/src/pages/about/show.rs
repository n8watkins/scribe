//! The About page's model onto Slint (`ui/pages/about.slint`, through its
//! `AboutData` global) and the page's buttons back to the controller. Runs
//! on the interface thread; the controller's changes arrive from its engine
//! thread and are drawn through the event loop.
//!
//! The release notes are turned into the update screens' lines by
//! `update_view` itself (its parsing, and its own conversion for Slint
//! through [`update_view::note_model`]), so the notes here are drawn
//! exactly as the "What's new" card's. They are built fresh, not through
//! the screens' kept notes, and [`unbind`] lets them go when the page
//! closes.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use slint::{ComponentHandle, ModelRc, VecModel};

use super::AboutController;
use super::model::{AboutModel, CopyState, Release, Tab, release_date};
use crate::nav::Page;
use crate::ui::{AboutData, AboutRelease, AboutTarget, DiagnosticsState, ScribeWindow};
use crate::update_ui::NoteLine;
use crate::update_view;

/// The page a button opens.
pub fn page_of(target: AboutTarget) -> Page {
    match target {
        AboutTarget::General => Page::General,
        AboutTarget::Models => Page::ModelsLanguage,
        AboutTarget::Microphone => Page::Microphone,
        AboutTarget::Hotkeys => Page::Hotkeys,
    }
}

/// A release's notes as the update screens draw them.
fn note_lines(notes: &str) -> ModelRc<NoteLine> {
    update_view::note_model(&update_view::parse_notes(notes))
}

/// A release's notes as plain text, one block a line, for a screen reader.
fn plain_text(notes: &str) -> String {
    update_view::parse_notes(notes)
        .iter()
        .map(|note| match note {
            update_view::Note::Heading(text)
            | update_view::Note::Paragraph(text)
            | update_view::Note::Bullet(text) => update_view::strip_inline(text),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn release(model: &AboutModel, release: &Release) -> AboutRelease {
    AboutRelease {
        version: release.version.as_str().into(),
        date: release
            .date
            .as_deref()
            .map(release_date)
            .unwrap_or_default()
            .into(),
        installed: model.installed(release),
        notes: note_lines(&release.notes),
        text: plain_text(&release.notes).into(),
    }
}

/// Draws `model`, the release list included.
pub fn show(ui: &ScribeWindow, model: &AboutModel) {
    show_releases(ui, model);
    show_state(ui, model);
}

/// How many releases' rows [`ReleaseRows`] keeps built: more than a
/// window shows at once at any size.
const ROWS_KEPT: usize = 16;

/// The release list for Slint, each release's notes (its lines, words and
/// characters) built only when the list asks for its row, which the list
/// does only for the rows in view. Building every release at once cost
/// about 18 MB over App details on Windows (run 48436929232), much of it
/// still held after the page closed. The rows built last are kept, so a
/// row asked for again is the same row.
struct ReleaseRows {
    releases: Vec<Release>,
    model: AboutModel,
    built: std::cell::RefCell<std::collections::VecDeque<(usize, AboutRelease)>>,
}

/// Every release of `model`, its rows built as they come into view.
fn release_rows(model: &AboutModel) -> ReleaseRows {
    ReleaseRows {
        releases: model.releases.clone(),
        model: AboutModel {
            releases: Vec::new(),
            ..model.clone()
        },
        built: Default::default(),
    }
}

impl slint::Model for ReleaseRows {
    type Data = AboutRelease;

    fn row_count(&self) -> usize {
        self.releases.len()
    }

    fn row_data(&self, row: usize) -> Option<AboutRelease> {
        let mut built = self.built.borrow_mut();
        if let Some((_, found)) = built.iter().find(|(at, _)| *at == row) {
            return Some(found.clone());
        }
        let made = release(&self.model, self.releases.get(row)?);
        if built.len() == ROWS_KEPT {
            built.pop_front();
        }
        built.push_back((row, made.clone()));
        Some(made)
    }

    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &()
    }
}

fn show_releases(ui: &ScribeWindow, model: &AboutModel) {
    ui.global::<AboutData>()
        .set_releases(ModelRc::new(release_rows(model)));
}

/// Everything but the release list.
fn show_state(ui: &ScribeWindow, model: &AboutModel) {
    let data = ui.global::<AboutData>();
    data.set_tab(model.tab.index() as i32);
    data.set_version(model.version_text().into());
    data.set_diagnostics(match model.copy {
        CopyState::Idle => DiagnosticsState::Idle,
        CopyState::Copying => DiagnosticsState::Copying,
        CopyState::Copied => DiagnosticsState::Copied,
    });
    data.set_diagnostics_error(model.error.as_deref().unwrap_or_default().into());
}

/// The page closed, or Release notes was left for another tab: the release
/// list (its rows' lines, words and characters) is let go, not kept by the
/// window until it is shown again.
pub fn unbind(ui: &ScribeWindow) {
    ui.global::<AboutData>()
        .set_releases(ModelRc::new(VecModel::<AboutRelease>::default()));
}

/// Wires the open page to `controller`: what it shows follows the model
/// (the release list only on Release notes, and only when it changed), its
/// tabs and buttons reach the
/// controller, and its page buttons `navigate`.
pub fn bind(ui: &ScribeWindow, controller: &AboutController, navigate: Rc<dyn Fn(Page)>) {
    // The round of the release list on screen. The list (every release's
    // lines, words and characters) is built once Release notes is shown,
    // not for the other tabs, which never draw it.
    let shown = Arc::new(AtomicU64::new(u64::MAX));
    let draw = |ui: &ScribeWindow, model: &AboutModel, shown: &AtomicU64| {
        if model.tab != Tab::Releases {
            // Another tab: the list's rows go with it.
            if shown.swap(u64::MAX, Ordering::SeqCst) != u64::MAX {
                unbind(ui);
            }
        } else if shown.swap(model.releases_round, Ordering::SeqCst) != model.releases_round {
            show_releases(ui, model);
        }
        show_state(ui, model);
    };
    draw(ui, &controller.model(), &shown);
    let weak_ui = ui.as_weak();
    let weak = controller.downgrade();
    let hook_shown = shown.clone();
    // The hook runs on the engine thread (or the interface thread, for a
    // tab); what it draws goes through the event loop.
    controller.on_change(move || {
        let weak = weak.clone();
        let shown = hook_shown.clone();
        let _ = weak_ui.upgrade_in_event_loop(move |ui| {
            if let Some(controller) = weak.upgrade() {
                draw(&ui, &controller.model(), &shown);
            }
        });
    });
    let data = ui.global::<AboutData>();
    let w = controller.downgrade();
    let tab_ui = ui.as_weak();
    // A tab draws at once, so Release notes never shows a frame without
    // its list.
    data.on_tab_changed(move |index| {
        if let (Some(c), Some(tab)) = (w.upgrade(), Tab::from_index(index as usize)) {
            c.set_tab(tab);
            if let Some(ui) = tab_ui.upgrade() {
                draw(&ui, &c.model(), &shown);
            }
        }
    });
    let w = controller.downgrade();
    data.on_copy_diagnostics(move || {
        if let Some(c) = w.upgrade() {
            c.copy_diagnostics();
        }
    });
    let w = controller.downgrade();
    data.on_open_releases(move || {
        if let Some(c) = w.upgrade() {
            c.open_releases();
        }
    });
    let w = controller.downgrade();
    data.on_open_slint(move || {
        if let Some(c) = w.upgrade() {
            c.open_slint();
        }
    });
    data.on_open_page(move |target| navigate(page_of(target)));
}

#[cfg(test)]
mod tests {
    use slint::Model as _;

    use super::{ROWS_KEPT, release_rows};
    use crate::pages::about::engine::BUNDLED_CHANGELOG;
    use crate::pages::about::model::AboutModel;

    #[test]
    fn release_rows_are_built_only_when_asked_and_a_few_are_kept() {
        let mut model = AboutModel::default();
        model.loaded("0.8.0".into(), BUNDLED_CHANGELOG);
        let rows = release_rows(&model);
        assert_eq!(rows.row_count(), model.releases.len());
        assert!(rows.row_count() > ROWS_KEPT, "the test needs a long list");
        assert!(rows.built.borrow().is_empty(), "nothing built before asked");

        let first = rows.row_data(0).unwrap();
        assert_eq!(first.version.as_str(), model.releases[0].version);
        // Asked again, the same row (its notes are the same model).
        assert!(rows.row_data(0).unwrap().notes == first.notes);
        assert_eq!(rows.built.borrow().len(), 1);

        for row in 0..rows.row_count() {
            rows.row_data(row).unwrap();
        }
        assert_eq!(rows.built.borrow().len(), ROWS_KEPT);
        assert!(rows.row_data(rows.row_count()).is_none());
    }
}
