//! The About page's model onto Slint (`ui/pages/about.slint`, through its
//! `AboutData` global) and the page's buttons back to the controller. Runs
//! on the interface thread; the controller's changes arrive from its engine
//! thread and are drawn through the event loop.
//!
//! The release notes are turned into the update screens' lines by
//! `update_view` itself (its parsing, and its own conversion for Slint
//! through [`update_view::overlay_state`]), so the notes here are drawn
//! exactly as the "What's new" card's.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use slint::{ComponentHandle, ModelRc, VecModel};

use super::AboutController;
use super::model::{AboutModel, CopyState, Release, Tab, release_date};
use crate::nav::Page;
use crate::ui::{AboutData, AboutRelease, AboutTarget, DiagnosticsState, ScribeWindow};
use crate::update_ui::NoteLine;
use crate::update_view::{self, OverlayView, Phase};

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
    let view = OverlayView {
        phase: Phase::Preparing,
        title: String::new(),
        detail: String::new(),
        progress: 0.0,
        indeterminate: false,
        notes_title: String::new(),
        notes: update_view::parse_notes(notes),
        hint: String::new(),
    };
    update_view::overlay_state(&view).notes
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

fn show_releases(ui: &ScribeWindow, model: &AboutModel) {
    let releases: Vec<AboutRelease> = model.releases.iter().map(|r| release(model, r)).collect();
    ui.global::<AboutData>()
        .set_releases(ModelRc::new(VecModel::from(releases)));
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

/// Wires the open page to `controller`: what it shows follows the model
/// (the release list only when it changed), its tabs and buttons reach the
/// controller, and its page buttons `navigate`.
pub fn bind(ui: &ScribeWindow, controller: &AboutController, navigate: Rc<dyn Fn(Page)>) {
    // The round of the release list on screen.
    let shown = Arc::new(AtomicU64::new(u64::MAX));
    let draw = move |ui: &ScribeWindow, model: &AboutModel, shown: &AtomicU64| {
        if shown.swap(model.releases_round, Ordering::SeqCst) != model.releases_round {
            show_releases(ui, model);
        }
        show_state(ui, model);
    };
    draw(ui, &controller.model(), &shown);
    let weak_ui = ui.as_weak();
    let weak = controller.downgrade();
    // The hook runs on the engine thread (or the interface thread, for a
    // tab); what it draws goes through the event loop.
    controller.on_change(move || {
        let weak = weak.clone();
        let shown = shown.clone();
        let _ = weak_ui.upgrade_in_event_loop(move |ui| {
            if let Some(controller) = weak.upgrade() {
                draw(&ui, &controller.model(), &shown);
            }
        });
    });
    let data = ui.global::<AboutData>();
    let w = controller.downgrade();
    data.on_tab_changed(move |index| {
        if let (Some(c), Some(tab)) = (w.upgrade(), Tab::from_index(index as usize)) {
            c.set_tab(tab);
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
    // The page goes once the key or the click that asked for it is handled,
    // not from inside the handler of an element it takes away. On Windows,
    // after Enter or Space on a Setup button had opened its page, Tab on the
    // next About stayed on the tab bar (runs 48197068257, 48208640016; not
    // seen headless); this is the guard tried against it (docs/PARITY.md).
    data.on_open_page(move |target| {
        let navigate = navigate.clone();
        let page = page_of(target);
        slint::Timer::single_shot(std::time::Duration::ZERO, move || navigate(page));
    });
}
