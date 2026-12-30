//! Scribe's engine: recording, transcription, output, storage, sync and the
//! interfaces other tools read. The engine has no dependency on Tauri. The
//! desktop shell (app/src-tauri) builds the Tauri app, its windows and tray on
//! top of it and re-exports these modules under their old `app_lib::` paths.
//!
//! The engine reaches the windows, the tray and the operating system only
//! through the [`host::Host`] its shell hands to [`core::Core`], and reports
//! what happens through the events the host receives.

pub mod ai_address;
pub mod ambient;
pub mod app_state;
pub mod assistants;
pub mod audio;
pub mod autostart;
pub mod backend;
pub mod before_native;
pub mod child_guard;
pub mod core;
pub mod data_hygiene;
pub mod day_file;
pub mod db;
mod deleted_text;
pub mod diagnostics;
pub mod dictation;
pub mod dictation_state;
pub mod dictation_worker;
pub mod engine_log;
pub mod error;
pub mod events;
pub mod export;
pub mod file_transcribe;
pub mod filler;
pub mod github_backup;
pub mod github_oauth;
pub mod gpu;
pub mod host;
pub mod hotkey_uses;
pub mod hotkeys;
pub mod import;
pub mod incremental;
#[cfg(any(windows, test))]
mod key_watch;
pub mod letter_keys;
pub mod local_day;
pub mod mic_check;
pub mod model_manager;
pub mod models;
mod next_dictation;
pub mod note_analysis;
pub mod note_file;
pub mod note_sync;
pub mod nothing_heard;
pub mod output;
pub mod parakeet;
pub mod paths;
pub mod platform;
pub mod process_info;
pub mod prompt_budget;
pub mod rebrand;
pub(crate) mod recording_file;
pub mod release_notes;
pub mod remote_command;
pub mod replacements_file;
pub mod selection_transform;
pub mod self_test;
pub mod send_voice;
pub mod session_model;
pub mod settings;
pub mod settings_store;
pub mod sounds;
pub mod speech_engine;
pub mod state_server;
pub mod stats;
pub mod status_file;
pub mod storage;
pub mod sync_history;
#[cfg(any(test, feature = "e2e-audio"))]
pub mod test_audio;
#[cfg(test)]
mod test_heap;
#[cfg(test)]
mod test_http;
#[cfg(test)]
mod test_log;
#[cfg(test)]
mod test_room;
#[cfg(all(test, unix))]
mod test_script;
/// The test binary counts its allocations, for the recording memory proof.
#[cfg(test)]
#[global_allocator]
static TEST_HEAP: test_heap::Counting = test_heap::Counting;
pub mod text_replace;
pub mod transcript;
pub mod updates;
pub mod usage_stats;
pub mod voice;
pub mod voice_files;
pub mod whisper;
pub mod whisper_server;
