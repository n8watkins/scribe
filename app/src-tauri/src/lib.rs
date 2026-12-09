//! The desktop shell: builds the Tauri app (plugins, windows, tray, commands,
//! run loop) on Scribe's engine, crates/scribe-core. The engine's modules are
//! re-exported here under their old `app_lib::` paths.

pub mod commands;
pub mod engine_shutdown;
pub mod instance_guard;
pub mod pill_window;
pub mod tauri_host;
pub mod tray;
pub mod update_fallback;
pub mod window_size;

#[cfg(feature = "e2e-audio")]
pub use scribe_core::test_audio;
pub use scribe_core::{
    app_state, audio, autostart, backend, child_guard, data_hygiene, db, diagnostics, dictation,
    dictation_state, dictation_worker, error, export, file_transcribe, filler, github_backup,
    github_oauth, gpu, hotkeys, import, incremental, model_manager, models, note_analysis,
    note_sync, output, parakeet, platform, process_info, prompt_budget, release_notes,
    remote_command, replacements_file, selection_transform, self_test, session_model, settings,
    settings_store, sounds, speech_engine, state_server, stats, status_file, sync_history,
    text_replace, transcript, updates, whisper, whisper_server,
};

pub use scribe_core::{core::Core, events, host, paths};

use backend::BackendState;
use db::Database;
use tauri::Manager;

/// Carry forward a pre-rebrand install's data after the LocalDictate->Scribe
/// rename.
///
/// Tauri derives the per-app data directory from the bundle identifier
/// (`%APPDATA%\<identifier>\`). Renaming the identifier from
/// `com.natkins.localdictate` to `com.natkins.scribe` therefore points the app
/// at a brand-new, empty directory and would strand the user's existing
/// SQLite DB, recorded clips, and downloaded Whisper models in the old folder.
/// This helper copies that data across on first run.
///
/// Best-effort by design: any failure is logged and swallowed so a migration
/// hiccup can never block app startup.
fn migrate_pre_rebrand_data(app: &tauri::AppHandle, new_data_dir: &std::path::Path) {
    // Derive the old identifier from the current one. If they match, this build
    // wasn't renamed (or is the old flavor) and there's nothing to migrate.
    let Some(old_data_dir) = pre_rebrand_data_dir(app, new_data_dir) else {
        return;
    };
    if !old_data_dir.is_dir() {
        return;
    }

    // Idempotency is gated on a completion marker written ONLY after a full,
    // successful migration — not merely on the new DB existing. If migration is
    // interrupted after the DB lands but before clips/models copy, guarding on
    // the DB alone would skip those forever; the marker lets the next launch
    // resume the (skip-existing) clips/models copy instead.
    let marker = new_data_dir.join(".rebrand-migrated");
    if marker.exists() {
        return;
    }

    log::info!(
        "Migrating pre-rebrand data from {} to {}",
        old_data_dir.display(),
        new_data_dir.display()
    );

    let new_db = new_data_dir.join("scribe.sqlite3");
    // Track whether every step succeeded; the marker is only written if so, so
    // an incomplete migration retries on the next launch.
    let mut complete = true;

    // Copy the DB only when the destination has none yet. Stage to a temp file
    // and atomically rename into place, so a crash or failed copy can never
    // leave a truncated scribe.sqlite3 that the app would then try to open.
    if !new_db.exists() {
        let old_db = old_data_dir.join("localdictate.sqlite3");
        if old_db.is_file() {
            let staging = new_data_dir.join("scribe.sqlite3.migrating");
            let _ = std::fs::remove_file(&staging);
            match std::fs::copy(&old_db, &staging) {
                Ok(_) => {
                    // Sidecars first (SQLite recovers if they're stale), then
                    // the main DB is renamed in last as the atomic commit point.
                    for (old_name, new_name) in [
                        ("localdictate.sqlite3-wal", "scribe.sqlite3-wal"),
                        ("localdictate.sqlite3-shm", "scribe.sqlite3-shm"),
                    ] {
                        let src = old_data_dir.join(old_name);
                        if src.exists() {
                            let _ = std::fs::copy(&src, new_data_dir.join(new_name));
                        }
                    }
                    if let Err(error) = std::fs::rename(&staging, &new_db) {
                        log::warn!("Could not finalize migrated database: {}", error);
                        let _ = std::fs::remove_file(&staging);
                        complete = false;
                    }
                }
                Err(error) => {
                    log::warn!(
                        "Could not copy database during rebrand migration: {}",
                        error
                    );
                    let _ = std::fs::remove_file(&staging);
                    complete = false;
                }
            }
        }
    }

    // Clips and models: resumable (skip-existing), so re-running after an
    // interrupted migration just fills in whatever is missing.
    for subdir in ["clips", "models"] {
        let src = old_data_dir.join(subdir);
        if src.is_dir() {
            if let Err(error) = copy_dir_skip_existing(&src, &new_data_dir.join(subdir)) {
                log::warn!(
                    "Could not copy {} directory during rebrand migration: {}",
                    subdir,
                    error
                );
                complete = false;
            }
        }
    }

    if complete {
        let _ = std::fs::write(&marker, b"migrated\n");
        log::info!("Pre-rebrand data migration complete");
    } else {
        log::warn!("Rebrand migration incomplete; it will retry on the next launch");
    }
}

/// The pre-rename data folder (`com.natkins.localdictate`, or `.dev` for the
/// Dev flavor) next to the current one, or None when this build was never
/// renamed.
fn pre_rebrand_data_dir(
    app: &tauri::AppHandle,
    new_data_dir: &std::path::Path,
) -> Option<std::path::PathBuf> {
    let old_identifier = app.config().identifier.replace(".scribe", ".localdictate");
    if old_identifier == app.config().identifier {
        return None;
    }
    // The data dir lives directly under %APPDATA%; the old install used the
    // same parent with the old identifier as the folder name.
    Some(new_data_dir.parent()?.join(old_identifier))
}

/// Recursively copy `from` into `to`, creating `to` (and subdirectories) as
/// needed and skipping any destination file that already exists. std-only.
fn copy_dir_skip_existing(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let src = entry.path();
        let dst = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_skip_existing(&src, &dst)?;
        } else if !dst.exists() {
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

/// Routes panics into the app log in addition to the default stderr behavior.
///
/// Several subsystems run on spawned threads (the audio worker, the timeout
/// thread, the hotkey chord/toggle watchers, and the GitHub note-sync
/// worker). A panic on one of those threads is only observed where a `join()`
/// exists; everywhere else it dies silently with nothing in the log file,
/// which makes field diagnosis from a user's logs nearly impossible. Chaining
/// the previous hook keeps the standard stderr backtrace while also emitting an
/// `log::error!` line (which the file logger captures) with the thread name and
/// panic location.
fn install_panic_logger() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|location| {
                format!(
                    "{}:{}:{}",
                    location.file(),
                    location.line(),
                    location.column()
                )
            })
            .unwrap_or_else(|| "unknown location".to_string());
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("<non-string panic payload>");
        let thread = std::thread::current();
        let thread_name = thread.name().unwrap_or("<unnamed>");
        log::error!(
            "PANIC on thread '{}' at {}: {}",
            thread_name,
            location,
            message
        );
        previous(info);
    }));
}

/// Tells every webview which OS it runs on (`window.__SCRIBE_PLATFORM__`:
/// "windows", "macos" or "linux") before any page script runs, so the UI can
/// word platform-specific copy without an async round trip or a flash of the
/// Windows wording.
fn platform_script<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("scribe-platform")
        .js_init_script(format!(
            "window.__SCRIBE_PLATFORM__ = {:?};",
            std::env::consts::OS
        ))
        .build()
}

/// The state the commands read with `tauri::State<'_, Core>`, which panics
/// when the state is not managed yet: the `Core`, the only state setup
/// manages. Names are for the startup error only.
fn missing_command_state(app: &tauri::App) -> Vec<&'static str> {
    let mut missing = Vec::new();
    if app.try_state::<Core>().is_none() {
        missing.push("Core");
    }
    missing
}

/// Builds the windows declared in tauri.conf.json.
///
/// Tauri builds config windows marked `create` (the default) before it runs
/// the setup closure, so their webviews load and invoke commands while setup
/// is still opening the database; any command that reads the backend state
/// then panicked with "state() called before manage()". The config marks every
/// window `"create": false` and setup calls this last, once all state is
/// managed, so no command can ever run ahead of the state it needs.
fn create_config_windows(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let missing = missing_command_state(app);
    if !missing.is_empty() {
        return Err(format!(
            "windows created before their state was managed: {}",
            missing.join(", ")
        )
        .into());
    }
    // Started by the sign-in entry: Scribe waits in the tray, window hidden.
    let at_sign_in = autostart::launched_at_sign_in(&std::env::args().collect::<Vec<_>>());
    for window_config in app.config().app.windows.iter().filter(|w| !w.create) {
        if app.get_webview_window(&window_config.label).is_none() {
            let mut builder =
                tauri::WebviewWindowBuilder::from_config(app.handle(), window_config)?;
            if at_sign_in && window_config.label == "main" {
                builder = builder.visible(false);
            }
            if window_config.label == "pill" {
                builder = pill_window::configure(builder);
            }
            builder.build()?;
        }
    }
    Ok(())
}

/// The engine's shutdown, set by setup once the Core exists and run by the
/// run loop on a normal quit. Kept out of Tauri's state, where only the Core
/// lives; the other exits reach it through Tauri's cleanup
/// (engine_shutdown::shut_down_on_cleanup).
static ENGINE_SHUTDOWN: std::sync::OnceLock<engine_shutdown::EngineShutdown> =
    std::sync::OnceLock::new();

/// The app handle, filled first thing in setup, for the second-launch
/// handler, which runs on the guard's thread.
static APP_HANDLE: std::sync::OnceLock<tauri::AppHandle> = std::sync::OnceLock::new();

/// Launches from a later copy that arrive while Scribe is still starting wait
/// here and are acted on once setup is done and the windows exist, instead of
/// being dropped: the guard answers from the start of `run()`, long before
/// the `Core` or the windows do.
static SECOND_LAUNCHES: instance_guard::LaunchGate<scribe_desktop::instance::SecondLaunch> =
    instance_guard::LaunchGate::new();

/// What the running copy does when a later copy starts
/// (`scribe_desktop::instance`, replacing the single-instance plugin's
/// callback): held until setup is done, then a remote command runs on the
/// `Core`, a sign-in launch stays in the tray, anything else brings the main
/// window forward.
fn handle_second_launch(launch: scribe_desktop::instance::SecondLaunch) {
    if let Some(launch) = SECOND_LAUNCHES.arrive(launch) {
        process_second_launch(launch);
    }
}

fn process_second_launch(launch: scribe_desktop::instance::SecondLaunch) {
    let args = launch.args;
    // The handler only runs once setup is done (see SECOND_LAUNCHES), so the
    // app handle and the Core exist; the checks stay as a guard.
    let Some(app) = APP_HANDLE.get() else {
        log::warn!("Scribe is still starting; ignored a second launch");
        return;
    };
    // `Scribe toggle` and friends, bound in the desktop's keyboard
    // settings where Scribe can't register hotkeys (Wayland without
    // the GlobalShortcuts portal).
    if let Some(command) = remote_command::RemoteCommand::parse(&args) {
        let Some(core) = app.try_state::<Core>() else {
            log::warn!("Scribe is still starting; ignored {:?}", command);
            return;
        };
        command.run(&core);
        return;
    }
    // The sign-in entry firing while Scribe already runs (started by
    // hand during sign-in) must not pop the window open.
    if autostart::launched_at_sign_in(&args) {
        log::info!("Sign-in launch while already running; staying in the tray");
        return;
    }
    let Some(window) = app.get_webview_window("main") else {
        log::warn!("Second instance launch detected, but there is no main window to focus");
        return;
    };
    log::info!("Second instance launch detected; focusing the main window");
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
}

/// A press or release of a global hotkey (`scribe_desktop::hotkeys`,
/// replacing the global-shortcut plugin's handler), on the hotkey service's
/// delivery thread. Setup manages the Core before it registers a hotkey;
/// this guards the engine work a key press starts if that order ever changes.
fn handle_hotkey(
    shortcut: scribe_desktop::hotkeys::HotKey,
    event: scribe_desktop::hotkeys::GlobalHotKeyEvent,
) {
    let Some(core) = APP_HANDLE.get().and_then(|app| app.try_state::<Core>()) else {
        log::warn!("Scribe is still starting; ignored a hotkey");
        return;
    };
    hotkeys::handle_shortcut(&core, &shortcut, event);
}

/// Starts Scribe's log (`scribe_desktop::logging`) where `tauri-plugin-log`
/// wrote it: the app's log folder (Tauri's `app_log_dir()`, the engine's
/// `Paths::log_dir()`), in a file named after the product (`Scribe.log`,
/// `Scribe Dev.log`). A log file that cannot be opened leaves the log on
/// stdout, with the reason as its first line, instead of stopping Scribe.
fn start_logging<R: tauri::Runtime>(
    context: &tauri::Context<R>,
) -> Option<scribe_desktop::logging::LogGuard> {
    use scribe_desktop::logging::{self, LogConfig};

    let product_name = &context.package_info().name;
    let config = match paths::Paths::resolve(&context.config().identifier, product_name) {
        Ok(paths) => LogConfig::new(paths.log_dir(), product_name.clone()),
        Err(error) => {
            let guard = logging::init(LogConfig::stdout_only()).ok();
            log::error!("Scribe has no log file: {}", error);
            diagnostics::record_logging_failure(&error);
            return guard;
        }
    };
    match logging::init(config.clone()) {
        Ok(guard) => Some(guard),
        Err(error) => {
            let guard = logging::init(config.without_file()).ok();
            log::error!("Scribe is logging to stdout only. {}", error);
            // "Copy diagnostics" says so, rather than showing the previous
            // session's log as this one's.
            diagnostics::record_logging_failure(&error);
            guard
        }
    }
}

/// The start guard and safe mode (`docs/NATIVE-PHASE2.md`, step 7, item 5),
/// right after the single-copy guard and before Tauri builds anything: this
/// start is counted until it is healthy (`scribe_desktop::start`), and after
/// two starts in a row that never got there, this one installs a newer
/// version, even with automatic installs off, and exits for its setup.
/// Windows only, where Scribe installs updates itself.
fn count_start_and_run_safe_mode<R: tauri::Runtime>(context: &tauri::Context<R>) {
    use scribe_desktop::start::START;

    if !cfg!(windows) {
        return;
    }
    let identifier = &context.config().identifier;
    let cache_dir = match paths::Paths::resolve(identifier, &context.package_info().name) {
        Ok(paths) => paths.cache_dir().to_path_buf(),
        Err(error) => {
            log::warn!("The start counter has no folder ({error}); safe mode is off");
            return;
        }
    };
    let failed_before = START.begin(cache_dir.join(updates::START_COUNT_FILE));
    // A sign-out, restart or shut down ends Scribe on purpose, however soon
    // after the start; the watch records that and never delays it. A close
    // the Restart Manager asks for (an installer replacing files) must also
    // end Scribe, promptly: through the usual exit, which stops the engine.
    if !scribe_desktop::session::watch_end(|end| {
        START.ended_on_purpose();
        match end {
            scribe_desktop::session::SessionEnd::Session => {
                log::info!("The Windows session ends; Scribe is ended on purpose");
            }
            scribe_desktop::session::SessionEnd::CloseApp => {
                log::info!("Windows asks Scribe to close (Restart Manager); exiting");
                match APP_HANDLE.get() {
                    Some(app) => app.exit(0),
                    // Still starting: nothing to stop yet.
                    None => {
                        log::logger().flush();
                        std::process::exit(0);
                    }
                }
            }
        }
        log::logger().flush();
    }) {
        log::warn!("The end of the Windows session cannot be watched");
    }
    let flavor = host::Flavor::from_identifier(identifier);
    let version = context.package_info().version.to_string();
    let sender = scribe_desktop::notify::Sender::for_this_app(identifier);
    let name = flavor.display_name();
    // Nothing is on screen during the check (at most a minute): say why.
    let install = updates::run_safe_mode(flavor, &version, &cache_dir, failed_before, || {
        let _ = scribe_desktop::notify::show(
            &sender,
            &format!("{name} is looking for a fix"),
            &format!(
                "{name} didn't start the last {failed_before} times. It's checking for a newer version first."
            ),
        );
    });
    let Some(install) = install else {
        return;
    };
    // Sent (or given up on) before this process exits for the setup.
    scribe_desktop::notify::show_and_wait(
        &sender,
        &format!("{name} is updating to fix a problem"),
        &format!(
            "{name} is installing version {}. It starts again when that's done.",
            install.version()
        ),
        std::time::Duration::from_secs(3),
    );
    match updates::start_safe_mode_install(&cache_dir, &version, install) {
        Ok(()) => {
            START.handed_to_installer();
            // Nothing else runs yet: exit at once, so the copy the setup
            // starts finds the single-copy guard free.
            log::logger().flush();
            std::process::exit(0);
        }
        Err(error) => {
            log::warn!("Safe mode: the setup did not start ({error}); starting normally")
        }
    }
}

/// The shell's last act for a native update, after the engine has stopped:
/// starts the setup the engine verified (`updates::launch_pending`) and
/// exits at once, as the plugin does, so the copy the setup starts finds
/// the single-copy guard free. If the setup does not start, Scribe starts
/// again in place: it never stays stopped with no setup running.
fn hand_off_to_setup(app: &tauri::AppHandle, pending: updates::PendingInstall) {
    use scribe_desktop::start::START;

    match updates::launch_pending(pending) {
        Ok(()) => {
            START.handed_to_installer();
            // Releases the single-copy guard (the engine is already
            // stopped), then leaves without Tauri's slower teardown.
            app.cleanup_before_exit();
            log::logger().flush();
            std::process::exit(0);
        }
        Err(error) => {
            log::error!(
                "Update install (native): the setup did not start ({error}); starting Scribe again"
            );
            START.ended_on_purpose();
            log::logger().flush();
            app.restart();
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Built first, before the builder, for the identifier and product name
    // the log is named after; the same values `TauriHost::new` checks.
    let context = tauri::generate_context!();
    // The log starts before anything else, so even a panic during startup
    // reaches the file. Kept for the life of the process.
    let _log = start_logging(&context);
    install_panic_logger();
    // The single-copy guard (`scribe_desktop::instance`) runs before Tauri
    // builds anything: a later copy hands its command line to the running one
    // and returns here without opening a window. Setup hands the guard to
    // Tauri, so the exit clean-up (which a restart after an update runs before
    // it starts the new copy) releases it.
    let single_copy =
        match scribe_desktop::instance::acquire(&context.config().identifier, handle_second_launch)
        {
            scribe_desktop::instance::Acquired::First(guard) => guard,
            scribe_desktop::instance::Acquired::Forwarded => {
                log::info!("Scribe is already running; handed this launch to it");
                return;
            }
            scribe_desktop::instance::Acquired::ForwardFailed(reason) => {
                // Not a success: a `Scribe toggle` key binding must not be
                // told it worked, and no second copy starts beside a first
                // one that cannot be reached.
                log::error!(
                    "Scribe is already running, but this launch did not reach it: {reason}"
                );
                drop(_log);
                std::process::exit(1);
            }
        };
    count_start_and_run_safe_mode(&context);
    tauri::Builder::default()
        // Only the stable build's fallback for the native updater
        // (update_fallback.rs); the webview has no updater of its own.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(platform_script())
        .setup(move |app| {
            // Test builds only: the update test job makes a start crash here
            // to test safe mode (updates::test_fail_start).
            if updates::test_fail_start(
                &app.package_info().version.to_string(),
                scribe_desktop::start::START.failed_before(),
            ) {
                log::error!("Test: this start crashes on purpose during setup");
                log::logger().flush();
                std::process::exit(101);
            }
            // Tauri ends the process without running destructors, so the
            // single-copy guard is freed by its exit clean-up instead.
            instance_guard::hold_until_cleanup(app.handle(), single_copy);
            // From here the second-launch handler can reach the app.
            let _ = APP_HANDLE.set(app.handle().clone());
            // The engine resolves its folders without Tauri; they must be the
            // ones Tauri resolves (checked in debug builds and in a test).
            // Checked in every build, so a real install's layout (the Windows
            // end-to-end job runs a release build) shows any disagreement in
            // the log; Tauri's folders stay the ones in use.
            let paths = tauri_host::resolve_paths(app)?;
            let mismatches = tauri_host::paths_mismatches(app, &paths);
            for mismatch in &mismatches {
                log::error!("The engine's folder differs from Tauri's: {}", mismatch);
            }
            debug_assert_eq!(
                mismatches,
                Vec::<String>::new(),
                "the engine's folders differ from Tauri's"
            );
            // The global hotkey service (`scribe_desktop::hotkeys`, replacing
            // the global-shortcut plugin), which the host registers through.
            // It holds no key until `hotkeys::setup` below. On macOS its
            // manager lives on this, the main thread, reached through Tauri.
            let main_thread = app.handle().clone();
            let hotkey_service =
                scribe_desktop::hotkeys::HotkeyService::start(handle_hotkey, move |task| {
                    main_thread
                        .run_on_main_thread(task)
                        .map_err(|error| error.to_string())
                })?;
            // Before anything can run engine code that touches the tray or a
            // window, an event or a folder.
            let host: std::sync::Arc<dyn host::Host> = std::sync::Arc::new(
                tauri_host::TauriHost::new(app.handle().clone(), paths, hotkey_service),
            );
            let app_data_dir = app.path().app_data_dir()?;
            let audio_temp_dir = app.path().app_cache_dir()?.join("recordings");
            std::fs::create_dir_all(&app_data_dir)?;
            std::fs::create_dir_all(&audio_temp_dir)?;
            // Carry forward data from the pre-rebrand identifier so existing
            // users keep their DB/clips/models after the LocalDictate->Scribe
            // rename. Best-effort; never blocks startup.
            migrate_pre_rebrand_data(app.handle(), &app_data_dir);
            let db = Database::open(app_data_dir.join("scribe.sqlite3"))?;
            let mut settings = db.get_settings()?;
            let mut settings_migrated = false;
            // One-time migration: replace the old default hotkeys (which
            // collide with Windows shortcuts like Ctrl+Win+Space) with the
            // current defaults on installs that never customized them.
            if settings.hotkeys.migrate_legacy_defaults() {
                log::info!("Migrated legacy default hotkeys to the current defaults");
                settings_migrated = true;
            }
            // One-time migration of changed shipped defaults (e.g. the
            // default output mode moving from SaveOnly to AutoPaste).
            if settings.migrate_defaults() {
                log::info!(
                    "Migrated settings defaults to version {} (output mode now {:?})",
                    settings.defaults_version,
                    settings.output_mode
                );
                settings_migrated = true;
            }
            // The Scribe Dev flavor seeds non-conflicting hotkey defaults the
            // first time it runs, so it can run alongside stable Scribe without
            // fighting over the same global binds. Only untouched (still
            // production) binds are remapped; the flag makes this one-shot so a
            // later "Load my production defaults" sticks.
            if host.flavor().is_dev() && !settings.dev_hotkeys_seeded {
                if settings.hotkeys == crate::settings::HotkeySettings::default() {
                    settings.hotkeys = crate::settings::HotkeySettings::dev_defaults();
                    log::info!("Seeded Scribe Dev hotkey defaults");
                }
                // A test build starts only when asked: never at sign-in by
                // default, and never on the Windows test runners.
                settings.launch_at_startup = false;
                settings.dev_hotkeys_seeded = true;
                settings_migrated = true;
            }
            if settings_migrated {
                db.save_settings(&settings)?;
            }
            log::info!(
                "Settings loaded (defaults version {}, output mode {:?}, model {:?})",
                settings.defaults_version,
                settings.output_mode,
                settings.selected_model_id
            );
            db.enforce_history_retention(settings.history_retention_days)?;
            db.enforce_notes_retention(settings.notes_retention_days)?;
            // Bring the sign-in entry and "Launch at startup" into step: repair
            // an entry an older install left pointing at a missing program,
            // write a missing one, and follow the switch in Windows' Startup
            // apps list when the user changed it there (see autostart.rs).
            if let Some(value) =
                autostart::reconcile_at_launch(host.as_ref(), settings.launch_at_startup)
            {
                settings.launch_at_startup = value;
                db.save_settings(&settings)?;
            }
            let dirs = data_hygiene::DataDirs {
                data_dir: app_data_dir.clone(),
                cache_dir: app.path().app_cache_dir()?,
            };
            // Each part of the engine is built here and handed to the parts
            // that need it directly; only the Core, which holds them all, is
            // managed (below).
            let backend = BackendState::new(db, audio_temp_dir, dirs);
            // The kept "Nothing heard" recording is swept here, before any
            // command or dictation can read or keep one: on the clean-up
            // thread it could remove a recording this run just kept.
            data_hygiene::sweep_nothing_heard(&backend);
            // Folder cleanup (pre-rename paths, orphaned clips, stale temp
            // files) touches the disk, so it runs off the startup path.
            {
                let cleanup_backend = backend.clone();
                let pre_rebrand_dir = pre_rebrand_data_dir(app.handle(), &app_data_dir);
                let migration_complete = app_data_dir.join(".rebrand-migrated").exists();
                std::thread::Builder::new()
                    .name("data-cleanup".into())
                    .spawn(move || {
                        data_hygiene::run_startup_maintenance(
                            &cleanup_backend,
                            pre_rebrand_dir,
                            migration_complete,
                        )
                    })?;
            }
            // Stop any speech engine an earlier Scribe left running (a crash
            // or a forced kill on a system without a kernel-level guard).
            let stale =
                child_guard::init(app.path().app_cache_dir()?.join("speech-processes.json"));
            if stale > 0 {
                log::warn!(
                    "Stopped {} speech engine process(es) left by an earlier run",
                    stale
                );
            }
            let warm_transcriber = whisper_server::WarmTranscriber::new(
                host.clone(),
                backend.clone(),
                speech_engine::measurements_path(&app_data_dir),
            );
            // Offer Scribe's live dictation state to external tools over an
            // in-process loopback HTTP+SSE server. Additive and best-effort: a
            // bind failure must never block the app, so log and carry on.
            let dictation_server = match state_server::start(host.clone()) {
                Ok(server) => {
                    log::info!("Dictation-state interface on {}", server.base_url());
                    Some(server)
                }
                Err(error) => {
                    log::warn!("Could not start dictation-state server: {}", error);
                    None
                }
            };
            // The workers start before the Core exists (the Core holds them),
            // so they find it through this cell, filled right after
            // `Core::new` below; until then their work waits in order.
            let cell = scribe_core::core::CoreCell::new();
            // Background worker that debounces note saves into GitHub auto-syncs.
            let note_sync = note_sync::NoteSyncWorker::spawn(cell.clone());
            // Every dictation action (hotkeys, tray, pill, dashboard) runs on
            // this one worker thread, so it must exist before any of them.
            let dictation_worker = dictation_worker::DictationWorker::spawn_on(cell.clone())?;
            // Replacements live in replacements.txt in the data folder; the
            // first run moves the list kept in settings there. A watcher,
            // started once the Core exists, picks up edits made in any editor.
            let replacements = std::sync::Arc::new(replacements_file::ReplacementStore::open(
                app_data_dir.join(replacements_file::FILE_NAME),
                &settings.text_replacements,
            ));
            // The hotkey runtime exists (empty) before any hotkey is
            // registered; hotkeys::setup fills it in below.
            let hotkey_runtime = hotkeys::HotkeyRuntimeState::default();
            // The engine as one handle, holding the parts built above. It is
            // managed before anything that can start engine work from
            // outside (a hotkey, a remote command from a second launch, the
            // tray, a window), so that work always finds it.
            let core = Core::new(
                host.clone(),
                scribe_core::core::CoreParts {
                    backend,
                    warm_transcriber,
                    dictation_server,
                    note_sync,
                    dictation_worker,
                    hotkey_runtime,
                    replacements,
                },
            );
            cell.fill(&core);
            {
                // The watcher thread never ends, so it holds the host and the
                // cell, never a Core or a worker handle, which would keep
                // the engine's threads alive after the Core.
                let watch_host = host.clone();
                let watch_cell = cell.clone();
                core.replacements().watch(move |info| {
                    log::info!(
                        "Reloaded replacements.txt: {} replacements, {} lines skipped",
                        info.rows.len(),
                        info.skipped_lines.len()
                    );
                    watch_host.emit(events::CoreEvent::ReplacementsChanged(info.clone()));
                    // Back the edited file up with the notes, when backup is on.
                    if let Some(core) = watch_cell.get() {
                        replacements_file::notify_backup(&core);
                    }
                });
            }
            app.manage(core.clone());
            // The engine shuts down on a normal quit and before a native
            // update's setup starts (RunEvent::Exit, below), and on the exits
            // that skip it: the plugin's install (the fallback) and Tauri's
            // restart paths, which only run Tauri's cleanup (see
            // engine_shutdown.rs).
            let shutdown = engine_shutdown::EngineShutdown::new({
                let core = core.clone();
                move || core.shutdown()
            });
            engine_shutdown::shut_down_on_cleanup(app.handle(), shutdown.clone());
            if ENGINE_SHUTDOWN.set(shutdown).is_err() {
                log::error!("The engine's shutdown was set up twice");
            }
            // The Wayland portals need Scribe's app id and a place to keep
            // the permission they grant, before the hotkeys start.
            #[cfg(target_os = "linux")]
            platform::init(app_data_dir.clone(), &app.config().identifier);
            hotkeys::setup(&core, &settings.hotkeys, settings.notes_analysis_enabled)?;
            tray::setup(app.handle(), &settings)?;
            // Only now, with every piece of state managed, may a webview
            // exist and invoke commands (see create_config_windows).
            create_config_windows(app)?;
            // Open at the saved size (or the default), shrunk to fit the screen.
            if let Some(window) = app.get_webview_window("main") {
                window_size::restore(&window, &settings);
            }
            // The dev flavor must be tellable from stable at a glance: the
            // window title (and taskbar entry) carries the flavored name.
            if core.flavor().is_dev() {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.set_title("Scribe Dev");
                }
            }
            #[cfg(windows)]
            if let Some(window) = app.get_webview_window("main") {
                style_native_titlebar(&window);
            }

            // Builds made for the end-to-end tests can record a WAV file in
            // place of the microphone (see test_audio for the gates).
            #[cfg(feature = "e2e-audio")]
            test_audio::activate(host.as_ref());

            // Seed the on-disk status file with the startup (Idle) state so a
            // second app (T-Hub) always has a file to read, even before the
            // first dictation.
            status_file::publish_idle(host.as_ref());

            // `--self-test-transcribe <audio> <result>` (the release smoke
            // test) transcribes one file through the normal path, writes the
            // outcome and exits. Plain launches never take this branch.
            if let Some(request) = self_test::parse_args(std::env::args()) {
                log::info!("Starting self-test run");
                self_test::spawn(&core, request);
            }

            // Load the speech model now when "Keep the speech model loaded" is
            // on, so the first dictation is instant; publish its status.
            core.warm_transcriber().sync_with_settings(&settings);

            // The native updater installs on Windows; the stable build falls
            // back to the plugin when the native path fails before a setup
            // starts. Scribe Dev has none, so Dev proves the native path.
            if cfg!(windows) && !core.flavor().is_dev() {
                core.updates().set_fallback(std::sync::Arc::new(
                    update_fallback::TauriPluginFallback::new(app.handle().clone()),
                ));
            }
            // The launch check (and install), then a check every six hours.
            // Not in a self-test run, which exits at once.
            if self_test::parse_args(std::env::args()).is_none() {
                updates::spawn(&core);
            }

            log::info!("Scribe setup complete");
            // Healthy once the main window answers too (the start guard).
            scribe_desktop::start::START.setup_done();
            // Launches that came in while Scribe was starting are acted on
            // now, off the setup thread (a remote command may take a moment).
            if SECOND_LAUNCHES.open() {
                log::info!("Acting on the launches that came in during startup");
                // One thread drains them in order; a launch that arrives
                // meanwhile queues behind them (see LaunchGate).
                std::thread::spawn(|| {
                    while let Some(launch) = SECOND_LAUNCHES.next_held() {
                        process_second_launch(launch);
                    }
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Wayland hides which app is in front; Scribe still knows when
            // one of its own windows is, so a paste never lands in Scribe.
            #[cfg(target_os = "linux")]
            if let tauri::WindowEvent::Focused(focused) = event {
                platform::note_window_focus(window.label(), *focused);
            }
            if window.label() != "main" {
                return;
            }

            // Coming back to Scribe after switching it in Windows' Startup
            // apps list shows the new value in Settings and the tray.
            if let tauri::WindowEvent::Focused(true) = event {
                let core = cfg!(windows)
                    .then(|| window.app_handle().try_state::<Core>())
                    .flatten()
                    .map(|core| core.inner().clone());
                if let Some(core) = core {
                    let _ = std::thread::Builder::new()
                        .name("launch-at-startup".into())
                        .spawn(move || {
                            if let Err(error) = settings_store::sync_launch_at_startup(&core) {
                                log::warn!(
                                    "Could not follow Windows' Startup apps switch. {}",
                                    error.message
                                );
                            }
                        });
                }
            }

            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let minimize_to_tray = window
                    .app_handle()
                    .try_state::<Core>()
                    .and_then(|core| {
                        core.backend()
                            .db()
                            .ok()
                            .and_then(|db| db.get_settings().ok())
                            .map(|settings| settings.minimize_to_tray)
                    })
                    .unwrap_or(true);

                if minimize_to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            // status
            commands::status::get_app_state,
            // audio
            commands::audio::list_microphones,
            commands::audio::start_recording,
            commands::audio::stop_dictation,
            commands::audio::cancel_recording,
            commands::audio::record_test_clip,
            commands::audio::get_test_clip_audio,
            commands::audio::transcribe_file,
            commands::audio::save_text_file,
            commands::audio::paste_last_transcript,
            commands::audio::nothing_heard_recording,
            commands::audio::transcribe_nothing_heard,
            // output
            commands::output::get_paste_permission,
            commands::output::request_paste_permission,
            commands::output::copy_last_transcript,
            commands::output::paste_transcript,
            commands::output::copy_transcript,
            commands::output::transform_selection,
            // models
            commands::models::open_models_folder,
            commands::models::list_models,
            commands::models::download_model,
            commands::models::cancel_model_download,
            commands::models::retry_model_download,
            commands::models::delete_model,
            commands::models::select_model,
            commands::models::get_engine_status,
            commands::models::probe_gpu_devices,
            // hotkeys
            commands::hotkeys::get_hotkey_status,
            commands::hotkeys::bind_portal_shortcuts,
            commands::hotkeys::configure_portal_shortcuts,
            commands::hotkeys::rebind_hotkey,
            commands::hotkeys::set_hotkey_trigger,
            commands::hotkeys::reset_hotkeys_to_defaults,
            commands::hotkeys::load_production_hotkey_defaults,
            // data
            commands::data::get_settings,
            commands::data::patch_settings,
            commands::data::get_last_transcript,
            commands::data::clear_last_transcript,
            commands::data::list_recent_transcripts,
            commands::data::search_transcripts,
            commands::data::get_transcript,
            commands::data::update_transcript,
            commands::data::delete_transcript,
            commands::data::clear_transcript_history,
            commands::data::clear_notes,
            commands::data::combine_transcripts,
            commands::data::save_combined_transcript,
            commands::data::open_transcript_externally,
            commands::data::get_transcript_audio,
            commands::data::get_basic_stats,
            commands::data::refresh_basic_stats,
            commands::data::open_data_folder,
            commands::data::get_data_dir,
            commands::data::pick_data_dir,
            commands::data::open_logs_folder,
            commands::data::get_logs_dir,
            commands::data::open_failed_recordings_folder,
            commands::data::get_failed_recordings_dir,
            commands::data::export_transcripts,
            commands::data::preview_transcript_import,
            commands::data::restore_transcript_import,
            commands::data::get_replacements,
            commands::data::add_replacements,
            commands::data::remove_replacement,
            commands::data::open_replacements_file,
            commands::data::whats_new_pending,
            commands::data::dismiss_whats_new,
            commands::data::collect_diagnostics,
            // sync
            commands::sync::analyze_note,
            commands::sync::llm_status,
            commands::sync::github_status,
            commands::sync::github_device_start,
            commands::sync::github_device_poll,
            commands::sync::github_device_cancel,
            commands::sync::github_disconnect,
            commands::sync::github_sync_now,
            commands::sync::github_sync_activity,
            // system
            commands::system::notify,
            commands::system::open_link,
            // shell
            commands::shell::open_dashboard,
            commands::shell::set_pill_visible,
            commands::shell::save_window_size,
            commands::shell::update_state,
            commands::shell::update_check,
            commands::shell::update_install,
            commands::shell::open_release_page
        ])
        .build(context)
        .expect("error while running tauri application")
        .run(|app, event| match event {
            // An exit the engine asked for to start an update's setup waits
            // if a dictation started meanwhile: the engine asks again once
            // it has ended (updates.rs, "Updates wait until the current
            // dictation ends").
            tauri::RunEvent::ExitRequested { api, code, .. } => {
                if let Some(core) = app.try_state::<Core>() {
                    if updates::exit_requested(&core, code) {
                        api.prevent_exit();
                    }
                }
            }
            // A normal quit shuts the engine down here, so no speech engine
            // process survives it. Tauri's cleanup right after finds it done.
            // An exit for an update's setup does the same, then starts it.
            tauri::RunEvent::Exit => {
                let pending = app
                    .try_state::<Core>()
                    .and_then(|core| core.updates().take_pending_install());
                // The status file, the dictation-state server and the speech
                // engine, in that order (see Core::shutdown). A setup that
                // fails never gets here: Tauri panics with "Failed to setup
                // app" instead, so the shutdown is always set up by now.
                match ENGINE_SHUTDOWN.get() {
                    Some(shutdown) => {
                        shutdown.run(match &pending {
                            Some(_) => "Scribe is installing an update",
                            None => "Scribe is quitting",
                        });
                    }
                    None => log::warn!("Scribe exited before its engine was set up"),
                }
                match pending {
                    Some(pending) => hand_off_to_setup(app, pending),
                    None => scribe_desktop::start::START.ended_on_purpose(),
                }
            }
            _ => {}
        });
}

/// Colors the native Windows title bar to match the app background so the
/// window top blends into the dashboard instead of sitting as a gray strip.
#[cfg(windows)]
fn style_native_titlebar(window: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    };

    let Ok(handle) = window.hwnd() else {
        return;
    };
    let hwnd = HWND(handle.0);

    // App background #070b14 as COLORREF (0x00BBGGRR).
    let caption_color: u32 = 0x0014_0B07;
    let dark_mode: i32 = 1;
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_mode as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            &caption_color as *const _ as *const _,
            std::mem::size_of::<u32>() as u32,
        );
    }
}

#[cfg(test)]
mod install_identity_tests {
    /// An existing install updates in place only while the app identifier
    /// (data folder), product name (install folder, uninstall entry, MSI
    /// upgrade code) and binary name stay the same. The sign-in entry is
    /// named after the product too.
    #[test]
    fn the_install_identity_is_stable() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(config["identifier"], "com.natkins.scribe");
        assert_eq!(config["productName"], "Scribe");
        assert_eq!(config["mainBinaryName"], "Scribe");
    }

    /// The engine reports its own CARGO_PKG_VERSION in its HTTP user agents
    /// (everything else, the update check included, reads the app's version
    /// from the host), so it must carry the app's.
    #[test]
    fn the_engine_carries_the_app_version() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(config["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(
            include_str!("../../../crates/scribe-core/Cargo.toml")
                .lines()
                .find_map(|line| line.strip_prefix("version = "))
                .map(|version| version.trim_matches('"')),
            Some(env!("CARGO_PKG_VERSION"))
        );
    }

    /// The installer records the install folder under
    /// `HKCU\Software\<publisher>\Scribe`, and Windows shows the publisher as
    /// the exe's company and the installer's publisher. The running app writes
    /// the same key (`autostart::PUBLISHER`) and the installer hooks read
    /// and clear the old one, so all three must agree.
    #[test]
    fn the_publisher_matches_the_install_folder_key() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(config["bundle"]["publisher"], "n8builds.dev");
        assert_eq!(config["bundle"]["publisher"], crate::autostart::PUBLISHER);
        let hooks = include_str!("../installer-hooks.nsh");
        let old = format!(
            "!define SCRIBE_OLD_MANUFACTURER \"{}\"",
            crate::autostart::PREVIOUS_PUBLISHER
        );
        assert!(
            hooks.contains(&old),
            "installer hook must clear the old publisher key"
        );
    }

    /// A speech engine left running from the install folder locks its exe
    /// and the ggml DLLs, so the installer stops each one Scribe ships
    /// before it copies files (.github/scripts/installer-upgrade.ps1,
    /// scenario E, runs it).
    #[test]
    fn the_installer_stops_every_speech_engine() {
        let hooks = include_str!("../installer-hooks.nsh");
        let preinstall = &hooks[hooks.find("!macro NSIS_HOOK_PREINSTALL").unwrap()..];
        for engine in [
            "whisper-server.exe",
            crate::parakeet::SIDECAR_EXECUTABLE,
            "whisper-cli.exe",
        ] {
            assert!(
                preinstall.contains(&format!("'{engine}'")),
                "the installer does not stop {engine}"
            );
        }
    }
}

#[cfg(test)]
mod command_list_tests {
    /// Every command the windows invoke, by the name they invoke it with, as
    /// registered on main before the commands moved into
    /// src/commands/<domain>.rs. The windows call commands by name, so the
    /// registered set must stay exactly this.
    const COMMANDS: [&str; 86] = [
        "add_replacements",
        "analyze_note",
        "bind_portal_shortcuts",
        "cancel_model_download",
        "cancel_recording",
        "clear_last_transcript",
        "clear_notes",
        "clear_transcript_history",
        "collect_diagnostics",
        "combine_transcripts",
        "configure_portal_shortcuts",
        "copy_last_transcript",
        "copy_transcript",
        "delete_model",
        "delete_transcript",
        "dismiss_whats_new",
        "download_model",
        "export_transcripts",
        "get_app_state",
        "get_basic_stats",
        "get_data_dir",
        "get_engine_status",
        "get_failed_recordings_dir",
        "get_hotkey_status",
        "get_last_transcript",
        "get_logs_dir",
        "get_paste_permission",
        "get_replacements",
        "get_settings",
        "get_test_clip_audio",
        "get_transcript",
        "get_transcript_audio",
        "github_device_cancel",
        "github_device_poll",
        "github_device_start",
        "github_disconnect",
        "github_status",
        "github_sync_activity",
        "github_sync_now",
        "list_microphones",
        "list_models",
        "list_recent_transcripts",
        "llm_status",
        "load_production_hotkey_defaults",
        "nothing_heard_recording",
        "notify",
        "open_dashboard",
        "open_data_folder",
        "open_failed_recordings_folder",
        "open_link",
        "open_logs_folder",
        "open_models_folder",
        "open_release_page",
        "open_replacements_file",
        "open_transcript_externally",
        "paste_last_transcript",
        "paste_transcript",
        "patch_settings",
        "pick_data_dir",
        "preview_transcript_import",
        "probe_gpu_devices",
        "rebind_hotkey",
        "record_test_clip",
        "refresh_basic_stats",
        "remove_replacement",
        "request_paste_permission",
        "reset_hotkeys_to_defaults",
        "restore_transcript_import",
        "retry_model_download",
        "save_combined_transcript",
        "save_text_file",
        "save_window_size",
        "search_transcripts",
        "select_model",
        "set_hotkey_trigger",
        "set_pill_visible",
        "start_recording",
        "stop_dictation",
        "transcribe_file",
        "transcribe_nothing_heard",
        "transform_selection",
        "update_check",
        "update_install",
        "update_state",
        "update_transcript",
        "whats_new_pending",
    ];

    /// The paths listed in `generate_handler!`, in order.
    fn registered() -> Vec<String> {
        let source = include_str!("lib.rs");
        let start = source.find("generate_handler![").unwrap() + "generate_handler![".len();
        let end = start + source[start..].find("])").unwrap();
        source[start..end]
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with("//"))
            .map(|line| line.trim_end_matches(',').to_string())
            .collect()
    }

    #[test]
    fn every_command_keeps_its_name() {
        let registered = registered();
        let mut names: Vec<&str> = registered
            .iter()
            .map(|path| path.rsplit("::").next().unwrap())
            .collect();
        names.sort_unstable();
        let mut expected = COMMANDS.to_vec();
        expected.sort_unstable();
        assert_eq!(names, expected);
    }

    /// Each command is registered from the file of its domain
    /// (`commands::<domain>::<name>`), and each of those files exists.
    #[test]
    fn every_command_comes_from_a_domain_file() {
        let domains = [
            ("audio", include_str!("commands/audio.rs")),
            ("output", include_str!("commands/output.rs")),
            ("models", include_str!("commands/models.rs")),
            ("hotkeys", include_str!("commands/hotkeys.rs")),
            ("data", include_str!("commands/data.rs")),
            ("sync", include_str!("commands/sync.rs")),
            ("status", include_str!("commands/status.rs")),
            ("shell", include_str!("commands/shell.rs")),
            ("system", include_str!("commands/system.rs")),
        ];
        let mut defined = 0;
        for (_, source) in domains {
            defined += source.matches("#[tauri::command").count();
        }
        assert_eq!(
            defined,
            COMMANDS.len(),
            "a command is defined twice or missing"
        );
        for path in registered() {
            let parts: Vec<&str> = path.split("::").collect();
            assert_eq!(parts.len(), 3, "{path} is not commands::<domain>::<name>");
            assert_eq!(parts[0], "commands");
            let (_, source) = domains
                .iter()
                .find(|(domain, _)| *domain == parts[1])
                .unwrap_or_else(|| panic!("{path} names no domain file"));
            assert!(
                source.contains(&format!("fn {}(", parts[2])),
                "{path} is not defined in commands/{}.rs",
                parts[1]
            );
        }
    }
}

#[cfg(test)]
mod startup_order_tests {
    /// Tauri builds every config window marked `create` (the default) before
    /// it runs the setup closure, so the webview loads and invokes commands
    /// while setup is still opening the database. Commands that read
    /// `BackendState` then panic with "state() called before manage()". Every
    /// window must therefore be left for setup to create, after the state.
    #[test]
    fn config_windows_are_left_for_setup_to_create() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let windows = config["app"]["windows"].as_array().unwrap();
        assert!(!windows.is_empty());
        for window in windows {
            assert_eq!(
                window["create"],
                serde_json::Value::Bool(false),
                "window {} is created before setup manages the backend state",
                window["label"]
            );
        }
    }

    /// The log starts first in `run()`: before the panic hook that logs into
    /// it and before the Tauri builder, so nothing logged at startup is lost.
    /// The log plugin it replaced is gone (Phase 2 step 1): two global
    /// loggers can never both be set up.
    #[test]
    fn the_log_starts_first() {
        let source = include_str!("lib.rs");
        let start = source.find("pub fn run() {").unwrap();
        let run = &source[start..];
        let steps = [
            "let context = tauri::generate_context!();",
            "start_logging(&context)",
            "install_panic_logger();",
            "scribe_desktop::instance::acquire(",
            // Counted only by the first copy, before Tauri builds anything,
            // so safe mode runs before any window exists.
            "count_start_and_run_safe_mode(&context);",
            "tauri::Builder::default()",
            ".build(context)",
        ];
        let mut previous = 0;
        for step in steps {
            let at = run
                .find(step)
                .unwrap_or_else(|| panic!("run() no longer has `{step}`"));
            assert!(at >= previous, "`{step}` runs out of order");
            previous = at;
        }
        let plugin = concat!("tauri_plugin", "_log");
        assert!(
            !source.contains(plugin),
            "the log plugin is registered again"
        );
        assert!(
            !include_str!("../Cargo.toml").contains(concat!("tauri-plugin", "-log")),
            "the log plugin is a dependency again"
        );
    }

    /// The single-copy guard is Scribe's own (Phase 2 step 2): the plugin is
    /// neither registered nor a dependency, because two guards would each
    /// think they are the first copy.
    #[test]
    fn the_single_copy_guard_is_ours() {
        let source = include_str!("lib.rs");
        let plugin = concat!("tauri_plugin", "_single_instance");
        assert!(!source.contains(plugin), "the plugin is registered again");
        assert!(
            !include_str!("../Cargo.toml").contains(concat!("tauri-plugin", "-single-instance")),
            "the plugin is a dependency again"
        );
        let run = &source[source.find("pub fn run() {").unwrap()..];
        let acquired = run.find("scribe_desktop::instance::acquire(").unwrap();
        let forwarded = acquired + run[acquired..].find("Acquired::Forwarded").unwrap();
        let returned = forwarded + run[forwarded..].find("return;").unwrap();
        let builder = run.find("tauri::Builder::default()").unwrap();
        assert!(
            returned < builder,
            "a forwarded launch must return before Tauri builds anything"
        );
        // Setup hands the guard to Tauri's exit clean-up first (a restart
        // after an update runs the clean-up before it starts the new copy;
        // Tauri ends the process without destructors), then sets the app
        // handle, and opens the gate for held launches only at its very end.
        let setup = source.find(".setup(move |app| {").unwrap();
        let setup_end = setup + source[setup..].find(".on_window_event(").unwrap();
        let setup = &source[setup..setup_end];
        let held = setup.find("instance_guard::hold_until_cleanup(").unwrap();
        let filled = setup.find("APP_HANDLE.set(").unwrap();
        let managed = setup.find("app.manage(").unwrap();
        let windows = setup.find("create_config_windows(app)").unwrap();
        let opened = setup.find("SECOND_LAUNCHES.open()").unwrap();
        assert!(
            held < filled && filled < managed,
            "the guard and app handle come first in setup"
        );
        assert!(
            windows < opened,
            "held launches are replayed once the windows exist"
        );
        assert_eq!(setup.matches("SECOND_LAUNCHES.open()").count(), 1);
    }

    /// The sign-in entry is written by `scribe_desktop::autostart` (Phase 2
    /// step 3). The plugin it replaced is gone, so nothing else writes the
    /// same entry.
    #[test]
    fn the_sign_in_entry_has_one_writer() {
        let source = include_str!("lib.rs");
        let plugin = concat!("tauri_plugin", "_autostart");
        assert!(
            !source.contains(plugin) && !include_str!("tauri_host.rs").contains(plugin),
            "the autostart plugin is used again"
        );
        assert!(
            !include_str!("../Cargo.toml").contains(concat!("tauri-plugin", "-autostart")),
            "the autostart plugin is a dependency again"
        );
        assert!(
            include_str!("tauri_host.rs").contains("autostart::enable(&entry)"),
            "the host no longer writes the entry through scribe-desktop"
        );
    }

    /// Notifications and links go through `scribe_desktop::{notify, open}`
    /// (Phase 2 step 5): neither plugin is registered, a dependency, a
    /// capability or a webview package any more, and the host and the
    /// commands call the crate.
    #[test]
    fn notifications_and_links_are_ours() {
        // Written in pieces so this test does not find itself.
        for (crate_name, package, permission) in [
            (
                concat!("tauri", "-plugin", "-notification"),
                concat!("plugin", "-notification"),
                concat!("notification", ":"),
            ),
            (
                concat!("tauri", "-plugin", "-opener"),
                concat!("plugin", "-opener"),
                concat!("opener", ":"),
            ),
        ] {
            let ident = crate_name.replace('-', "_");
            for (file, source) in [
                ("lib.rs", include_str!("lib.rs")),
                ("tauri_host.rs", include_str!("tauri_host.rs")),
                ("commands/shell.rs", include_str!("commands/shell.rs")),
                ("commands/system.rs", include_str!("commands/system.rs")),
            ] {
                let used = source
                    .lines()
                    .filter(|line| !line.trim_start().starts_with("//"));
                assert!(
                    !used.into_iter().any(|line| line.contains(&ident)),
                    "{crate_name} is used again in {file}"
                );
            }
            assert!(
                !include_str!("../Cargo.toml").contains(crate_name),
                "{crate_name} is a dependency again"
            );
            assert!(
                !include_str!("../capabilities/default.json").contains(permission),
                "the {permission} permission is granted again"
            );
            assert!(
                !include_str!("../../package.json").contains(package),
                "@tauri-apps/{package} is a webview dependency again"
            );
        }
        let host = include_str!("tauri_host.rs");
        assert!(host.contains("scribe_desktop::notify::show("));
        assert!(host.contains("scribe_desktop::open::path("));
        assert!(host.contains("scribe_desktop::open::link("));
        assert!(include_str!("commands/shell.rs").contains("scribe_desktop::open::link("));
    }

    /// The native updater installs (Phase 2 step 7): the process plugin is
    /// gone everywhere, the updater plugin stays only as the stable build's
    /// fallback, called from Rust (update_fallback.rs), and the webview may
    /// use neither (no package, no capability).
    #[test]
    fn updates_install_natively_with_the_plugin_as_fallback() {
        // Written in pieces so this test does not find itself.
        let process = concat!("tauri_plugin", "_process");
        for (file, source) in [
            ("lib.rs", include_str!("lib.rs")),
            ("update_fallback.rs", include_str!("update_fallback.rs")),
            ("commands/shell.rs", include_str!("commands/shell.rs")),
        ] {
            assert!(
                !source.contains(process),
                "the process plugin is used in {file}"
            );
        }
        let cargo = include_str!("../Cargo.toml");
        assert!(!cargo.contains(concat!("tauri-plugin", "-process")));
        assert!(cargo.contains(concat!("tauri-plugin", "-updater")));
        let capabilities = include_str!("../capabilities/default.json");
        for permission in [concat!("updater", ":"), concat!("process", ":")] {
            assert!(
                !capabilities.contains(permission),
                "the webview is granted {permission} again"
            );
        }
        let package = include_str!("../../package.json");
        for name in [concat!("plugin", "-updater"), concat!("plugin", "-process")] {
            assert!(
                !package.contains(name),
                "@tauri-apps/{name} is a webview dependency again"
            );
        }
        // Registered once, for the fallback.
        let updater = concat!("tauri_plugin", "_updater::Builder");
        assert_eq!(include_str!("lib.rs").matches(updater).count(), 1);
    }

    /// The exit for a native update stops the engine first and only then
    /// starts the setup; a normal quit takes back an unhealthy start.
    #[test]
    fn the_exit_stops_the_engine_before_the_setup_starts() {
        let source = include_str!("lib.rs");
        let run = &source[source.find("pub fn run() {").unwrap()..];
        let exit = &run[run.find("tauri::RunEvent::Exit =>").unwrap()..];
        let taken = exit.find("take_pending_install()").unwrap();
        let stopped = exit.find("shutdown.run(").unwrap();
        let handed = exit.find("hand_off_to_setup(app, pending)").unwrap();
        assert!(taken < stopped && stopped < handed, "out of order");
        assert!(exit.contains("START.ended_on_purpose()"));
        let requested = &run[run.find("tauri::RunEvent::ExitRequested").unwrap()..];
        assert!(requested.contains("updates::exit_requested(&core, code)"));
        // The hand-off exits at once after the setup starts, and starts
        // Scribe again if it does not.
        let hand_off = &source[source.find("fn hand_off_to_setup(").unwrap()..];
        let launched = hand_off.find("updates::launch_pending(pending)").unwrap();
        let exited = hand_off.find("std::process::exit(0)").unwrap();
        let restarted = hand_off.find("app.restart()").unwrap();
        assert!(launched < exited && exited < restarted);
    }

    /// Setup creates the windows only after the last `manage()` call, so no
    /// command can run before the state it reads exists.
    #[test]
    fn setup_creates_windows_after_managing_state() {
        let source = include_str!("lib.rs");
        let start = source.find(".setup(move |app| {").unwrap();
        let end = start + source[start..].find(".on_window_event(").unwrap();
        let setup = &source[start..end];
        let last_manage = setup.rfind("app.manage(").unwrap();
        let create = setup
            .find("create_config_windows(app)")
            .expect("setup must create the config windows");
        assert!(
            create > last_manage,
            "setup creates the windows before it manages all of its state"
        );
    }

    /// The engine starts in a fixed order: the host first (the engine's
    /// tray, window and event calls go through it), then each part, handed
    /// what it needs directly (the clean-up thread its backend, the workers
    /// a cell), then the Core, which holds them all and fills the cell, the
    /// replacements watcher once the cell is filled, and the Core managed,
    /// the only state setup manages. Only then comes what can start engine
    /// work from outside: the hotkeys (a key press), the tray (a menu click)
    /// and the windows (a command). A remote command from a second launch
    /// waits for the Core too (see `handle_second_launch`). So engine
    /// code reached that way always finds the Core managed.
    #[test]
    fn setup_starts_the_engine_in_order() {
        let source = include_str!("lib.rs");
        let start = source.find(".setup(move |app| {").unwrap();
        let end = start + source[start..].find(".on_window_event(").unwrap();
        let setup = &source[start..end];
        let steps = [
            // The app handle first: the hotkey handler reaches the Core
            // through it.
            "APP_HANDLE.set(",
            // The hotkey service the host registers through, before the host.
            "HotkeyService::start(",
            "TauriHost::new(",
            "Database::open(",
            "autostart::reconcile_at_launch(",
            "BackendState::new(",
            // Before anything can read or keep a "Nothing heard" recording.
            "data_hygiene::sweep_nothing_heard(",
            "data_hygiene::run_startup_maintenance(",
            "child_guard::init(",
            "WarmTranscriber::new(",
            "state_server::start(",
            "CoreCell::new()",
            "NoteSyncWorker::spawn(cell.clone())",
            "DictationWorker::spawn_on(cell.clone())",
            "ReplacementStore::open(",
            "HotkeyRuntimeState::default()",
            "Core::new(",
            "cell.fill(&core)",
            ".watch(",
            "app.manage(core.clone())",
            // The plugin's install (the fallback) ends Scribe through
            // Tauri's cleanup only.
            "shut_down_on_cleanup(app.handle(), shutdown.clone())",
            "ENGINE_SHUTDOWN.set(shutdown)",
            "hotkeys::setup(",
            "tray::setup(",
            "create_config_windows(app)",
            "status_file::publish_idle(",
            "self_test::spawn(",
            "sync_with_settings(",
            // The fallback is registered before the launch check can need
            // it, and the start is healthy only after setup completes.
            "set_fallback(",
            "updates::spawn(&core)",
            "\"Scribe setup complete\"",
            "START.setup_done()",
        ];
        let mut previous = 0;
        for step in steps {
            let at = setup
                .find(step)
                .unwrap_or_else(|| panic!("setup no longer has `{step}`"));
            assert_eq!(setup.matches(step).count(), 1, "`{step}` appears twice");
            assert!(at > previous, "`{step}` runs out of order");
            previous = at;
        }
        // The cell is filled right after `Core::new`: nothing runs between
        // building the Core and handing it to the waiting workers.
        let built = setup.find("Core::new(").unwrap();
        // The end of the `Core::new(..);` statement (the source may have CRLF
        // line ends, on a Windows checkout).
        let built = built + setup[built..].find(");").unwrap() + ");".len();
        let filled = setup.find("cell.fill(&core)").unwrap();
        assert_eq!(
            setup[built..filled].trim(),
            "",
            "the cell must be filled right after Core::new"
        );
        // Only the Core is managed; every part is reached through it.
        assert_eq!(setup.matches("app.manage(").count(), 1);
        let handler = source.find("fn process_second_launch(").unwrap();
        let remote = handler + source[handler..].find("RemoteCommand::parse").unwrap();
        let guard = remote + source[remote..].find("command.run(&core)").unwrap();
        assert!(
            source[remote..guard].contains("try_state::<Core>()"),
            "a remote command must wait for the Core"
        );
        // The hotkey service's handler is `handle_hotkey`, and only it.
        // (Whitespace aside: a Windows checkout may have CRLF line ends.)
        let start = setup.find("HotkeyService::start(").unwrap() + "HotkeyService::start(".len();
        assert!(
            setup[start..].trim_start().starts_with("handle_hotkey,"),
            "the hotkey service must hand presses to handle_hotkey"
        );
        let shortcuts = source.find("fn handle_hotkey(").unwrap();
        let handle = shortcuts
            + source[shortcuts..]
                .find("hotkeys::handle_shortcut(&core,")
                .unwrap();
        assert!(
            source[shortcuts..handle].contains("try_state::<Core>()"),
            "a hotkey press must wait for the Core"
        );
    }
}
