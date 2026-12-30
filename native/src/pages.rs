//! The main window's pages (Stage 4 of `docs/NATIVE-PHASE3.md`). Each page
//! is a module of its own here, `pages/<page>.rs`, with what it asks of the
//! engine (a trait, the real engine's answers and a fixture engine for the
//! proofs), what it shows (a model with no toolkit in it), and how that is
//! drawn (`show.rs`, onto the page's global in `ui/pages/<page>.slint`).
//! The window (`window.rs`) builds a page's controller when the page opens
//! and drops it when the page or the window closes.

pub mod about;
pub mod appearance;
pub mod assistants;
pub mod developer;
pub mod dictation_page;
pub mod general;
pub mod github_backup;
pub mod history;
pub mod home;
pub mod hotkeys;
pub mod local_ai;
pub mod microphone;
pub mod models;
pub mod settings_sync;
pub mod stats;
pub mod transcribe;
pub mod words;
pub mod your_data;

use crate::nav::Page;
use crate::ui::PageKind;

/// What the frame draws for a page. Every page is built but the Timeline,
/// whose place in `ui/pages/host.slint` is still empty (`nav::unfinished`).
pub fn kind(page: Page) -> PageKind {
    match page {
        Page::Home => PageKind::Home,
        Page::History => PageKind::History,
        Page::Timeline => PageKind::Timeline,
        Page::General => PageKind::General,
        Page::About => PageKind::About,
        Page::Words => PageKind::Words,
        Page::Appearance => PageKind::Appearance,
        Page::GitHubBackup => PageKind::GithubBackup,
        Page::Assistants => PageKind::Assistants,
        Page::TranscribeFile => PageKind::Transcribe,
        Page::Hotkeys => PageKind::Hotkeys,
        Page::Dictation => PageKind::Dictation,
        Page::ModelsLanguage => PageKind::Models,
        Page::YourData => PageKind::YourData,
        Page::Microphone => PageKind::Microphone,
        Page::Developer => PageKind::Developer,
        Page::LocalAi => PageKind::LocalAi,
        Page::Stats => PageKind::Stats,
    }
}
