//! The GitHub backup page's model onto Slint
//! (`ui/pages/github_backup.slint`, through its `GitHubBackupData` global)
//! and the page's controls back to the controller. Runs on the interface
//! thread; the controller's changes arrive from its threads and are drawn
//! through the event loop.

use slint::ComponentHandle;

use super::fixtures::{Account, FixtureGitHubBackup};
use super::model::{GitHubBackupModel, Readiness};
use super::{GitHubBackupController, WeakGitHubBackup};
use crate::ui::{GitHubBackupData, GitHubReadiness, ScribeWindow};

/// Draws `model`.
pub fn show(ui: &ScribeWindow, model: &GitHubBackupModel) {
    let data = ui.global::<GitHubBackupData>();
    data.set_connected(model.connected());
    data.set_unconfigured(model.unconfigured());
    data.set_busy(model.busy);
    match &model.sign_in {
        Some(sign_in) => {
            data.set_user_code(sign_in.user_code.as_str().into());
            data.set_verification_uri(sign_in.verification_uri.as_str().into());
            data.set_signing_in(true);
        }
        None => {
            data.set_signing_in(false);
            data.set_user_code("".into());
            data.set_verification_uri("".into());
        }
    }
    data.set_account(model.account().into());
    data.set_repo(model.settings.repo.as_str().into());
    data.set_notes(model.settings.notes);
    data.set_all_transcripts(model.settings.all_transcripts);
    data.set_repo_valid(model.repo_valid());
    data.set_backup_selected(model.backup_selected());
    data.set_can_sync(model.can_sync());
    data.set_controls_wait(model.controls_wait());
    data.set_readiness(match model.readiness() {
        Readiness::Ready => GitHubReadiness::Ready,
        Readiness::InvalidRepo => GitHubReadiness::InvalidRepo,
        Readiness::NothingSelected => GitHubReadiness::NothingSelected,
        Readiness::NotConnected => GitHubReadiness::NotConnected,
    });
    data.set_coverage(model.coverage().into());
    data.set_activity(model.activity_text().into());
    data.set_activity_failed(model.activity_failed());
    data.set_activity_error(model.activity_error().unwrap_or_default().into());
    data.set_notice(model.notice.as_deref().unwrap_or_default().into());
    data.set_error(model.error.as_deref().unwrap_or_default().into());
    data.set_save_error(model.save_error.as_deref().unwrap_or_default().into());
}

/// A proof run's request for the page (`github-backup <request>` in the
/// window's request file), on its fixture engine and, for the actions,
/// through the same callbacks the page's controls call. Send a scene's
/// account before opening the page: the page reads it when it opens.
///
/// - `account connected|disconnected|unconfigured`: the stored connection,
///   settings and last attempt;
/// - `fail <message>`: the engine's next command fails;
/// - `last-failed`: the last automatic backup failed (its error shows);
/// - `nothing-selected`: both backups off;
/// - `authorize`, `deny <message>`: what the user does on GitHub's page;
/// - `hold-sync on|off`: "Sync now" waits while on;
/// - `connect`, `cancel`, `disconnect`, `sync`: the buttons, as a click.
pub fn proof_request(ui: Option<&ScribeWindow>, fixture: &FixtureGitHubBackup, words: &[&str]) {
    let data = ui.map(|ui| ui.global::<GitHubBackupData>());
    match (words, data) {
        (["account", account], _) => fixture.set_account(match *account {
            "disconnected" => Account::Disconnected,
            "unconfigured" => Account::Unconfigured,
            _ => Account::Connected,
        }),
        (["fail", message @ ..], _) => fixture.fail_next(&message.join(" ")),
        (["last-failed"], _) => fixture.set_activity(Some(super::fixtures::failed_backup())),
        (["nothing-selected"], _) => {
            let mut settings = fixture.stored();
            settings.notes = false;
            settings.all_transcripts = false;
            fixture.set_settings(settings);
        }
        (["authorize"], _) => fixture.authorize(),
        (["deny", message @ ..], _) => fixture.deny(&message.join(" ")),
        (["hold-sync", on], _) => fixture.hold_sync(*on == "on"),
        (["connect"], Some(data)) => data.invoke_connect(),
        (["cancel"], Some(data)) => data.invoke_cancel_sign_in(),
        (["disconnect"], Some(data)) => data.invoke_disconnect(),
        (["sync"], Some(data)) => data.invoke_sync_now(),
        _ => log::warn!(
            "Proof run: no such GitHub backup request: {}",
            words.join(" ")
        ),
    }
}

fn with(weak: &WeakGitHubBackup) -> Option<GitHubBackupController> {
    weak.upgrade()
}

/// Wires the open page to `controller`: what it shows follows the model,
/// and its controls reach the controller.
pub fn bind(ui: &ScribeWindow, controller: &GitHubBackupController) {
    show(ui, &controller.model());
    let weak_ui = ui.as_weak();
    let weak = controller.downgrade();
    controller.on_change(move || {
        let weak = weak.clone();
        let _ = weak_ui.upgrade_in_event_loop(move |ui| {
            // A page closed (and maybe reopened) since: its model is not
            // what the window shows any more, and an emptied page stays
            // empty.
            if let Some(controller) = weak.upgrade().filter(|c| c.is_current()) {
                show(&ui, &controller.model());
            }
        });
    });
    let data = ui.global::<GitHubBackupData>();

    let w = controller.downgrade();
    data.on_connect(move || {
        if let Some(c) = with(&w) {
            c.connect();
        }
    });
    let w = controller.downgrade();
    data.on_cancel_sign_in(move || {
        if let Some(c) = with(&w) {
            c.cancel_sign_in();
        }
    });
    let w = controller.downgrade();
    data.on_disconnect(move || {
        if let Some(c) = with(&w) {
            c.disconnect();
        }
    });
    let w = controller.downgrade();
    data.on_repo_left(move |draft| {
        if let Some(c) = with(&w) {
            c.repo_left(&draft);
        }
    });
    let w = controller.downgrade();
    data.on_notes_changed(move |on| {
        if let Some(c) = with(&w) {
            c.set_notes(on);
        }
    });
    let w = controller.downgrade();
    data.on_all_transcripts_changed(move |on| {
        if let Some(c) = with(&w) {
            c.set_all_transcripts(on);
        }
    });
    let w = controller.downgrade();
    data.on_sync_now(move || {
        if let Some(c) = with(&w) {
            c.sync_now();
        }
    });
    let w = controller.downgrade();
    data.on_retry(move || {
        if let Some(c) = with(&w) {
            c.refresh();
        }
    });
}

/// Empties what the page showed (the window calls it when the page
/// closes): the sign-in code and the account leave the window's memory.
pub fn clear(ui: &ScribeWindow) {
    show(ui, &GitHubBackupModel::default());
    // A page opened later never takes the focus a closed one had.
    ui.global::<GitHubBackupData>().set_card_focus(false);
}
