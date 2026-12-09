//! Scribe's native shell (Stage 1a of `docs/NATIVE-PHASE2.md`'s Phase 3):
//! the real engine under a Slint window, with no Tauri and no web view.
//! See `native/README.md` for what it does and does not do yet.

// No console window in release builds, as the Tauri app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use scribe_core::{autostart, host::Host, remote_command::RemoteCommand, updates};
use scribe_desktop::{
    instance::{self, Acquired, SecondLaunch},
    logging::{self, LogConfig, LogGuard},
    session::{self, SessionEnd},
};
use scribe_native::{
    args::{self, Args},
    data_folder::{self, EXIT_REFUSED, Folders},
    engine,
    host::{APP_VERSION, NativeHost, WindowPort, built_flavor, sign_in_for_this_copy},
    instance_identifier, pill_window,
    proof::ProofScreen,
    shutdown::EngineShutdown,
    state::ShellState,
    window::{self, MainWindow},
};

/// The exit code after a panic on the UI thread.
const EXIT_PANIC: i32 = 101;

/// The host, for what reaches the shell from outside the event loop: a
/// second launch (on the guard's thread) and the end of the Windows session.
static HOST: OnceLock<Arc<NativeHost>> = OnceLock::new();

fn main() {
    let mut args = args::parse(std::env::args_os());
    if args.data_dir.is_none() {
        args.data_dir = std::env::var_os(args::DATA_DIR_ENV);
    }
    // Before anything is written, the log included: the folder must be this
    // copy's own (`data_folder`).
    let folders =
        match data_folder::choose(args.data_dir.as_deref(), data_folder::installed_folders()) {
            Ok(folders) => folders,
            Err(refusal) => {
                eprintln!("scribe-native: {refusal}");
                // A release build has no console on Windows, so somebody who
                // started the exe by hand is told in a message box (which
                // writes nothing). Never when nobody is there to close it.
                #[cfg(windows)]
                if args.may_show_dialog(|name| std::env::var_os(name)) {
                    let mut text = refusal.to_string();
                    if let Some(first) = text.get_mut(0..1) {
                        first.make_ascii_uppercase();
                    }
                    scribe_native::win::warn_box("Scribe (native shell)", &format!("{text}."));
                }
                std::process::exit(EXIT_REFUSED);
            }
        };
    let flavor = built_flavor();
    let paths = folders.paths();
    let log = start_logging(&paths, flavor.product_name());
    install_panic_logger();

    let single_copy = match instance::acquire(
        &instance_identifier(flavor, folders.root()),
        handle_second_launch,
    ) {
        Acquired::First(guard) => guard,
        Acquired::Forwarded => {
            log::info!("This data folder's copy is already running; handed this launch to it");
            return;
        }
        Acquired::ForwardFailed(reason) => {
            log::error!("A copy is already running, but this launch did not reach it: {reason}");
            drop(log);
            std::process::exit(1);
        }
    };

    let code = run(&args, &folders, paths);
    drop(single_copy);
    log::info!("The native shell exited ({code})");
    drop(log);
    std::process::exit(code);
}

/// What this copy shows.
enum Screen {
    /// The main window (Stage 3).
    Main(MainWindow),
    /// The Stage 1c proof screen (`--proof-screen`).
    Proofs(ProofScreen),
}

/// Everything between the single-copy guard and the process's end: the
/// window, the engine, the event loop on this, the main thread (the engine
/// tells the main thread by its name, `docs/CORE-SPLIT.md`), and the exit
/// path, which always stops the engine.
fn run(args: &Args, folders: &Folders, paths: scribe_core::paths::Paths) -> i32 {
    let flavor = built_flavor();
    if let Err(error) = window::select_backend() {
        log::error!("The window system could not start: {error}");
        return 1;
    }
    let state = Arc::new(ShellState::new());
    // The main window, or with `--proof-screen` the Stage 1c proof screen;
    // either exists only while it is open.
    let screen = if args.proof_screen {
        Screen::Proofs(ProofScreen::new(folders.root()))
    } else {
        Screen::Main(MainWindow::new(
            flavor.is_dev(),
            state.clone(),
            args.frame_proof.then(|| folders.root().to_path_buf()),
        ))
    };
    let port: Box<dyn WindowPort> = match &screen {
        Screen::Main(window) => Box::new(window.port()),
        Screen::Proofs(proofs) => Box::new(proofs.port()),
    };
    // The sign-in entry is this copy's to keep only when it is the
    // installed Scribe run plainly (no data folder of its own, no proof);
    // any other copy gets a refused one.
    let host = match NativeHost::new(paths, flavor, state, port, args.hotkeys) {
        Ok(host) => Arc::new(host.with_sign_in(sign_in_for_this_copy(flavor, args))),
        Err(error) => {
            log::error!("The host could not start: {error}");
            return 1;
        }
    };
    let _ = HOST.set(host.clone());
    if let Screen::Main(window) = &screen {
        window.attach(host.cell().clone());
    }

    let core = match engine::start(host.clone()) {
        Ok(core) => core,
        Err(error) => {
            log::error!("The engine could not start. {error}");
            return 1;
        }
    };
    let shutdown = EngineShutdown::new({
        let core = core.clone();
        move || core.shutdown()
    });

    // Stage 2: the floating pill and the tray, on the real engine.
    pill_window::start_on(&core, host.cell().clone(), host.state());
    #[cfg(windows)]
    if let Err(error) = scribe_native::tray::start(&host) {
        log::error!("The tray icon could not be added: {error}");
    }
    let surfaces = Surfaces;

    // Closing the main window hides it to the tray and destroys it; with
    // "Minimize to tray" off it ends the shell, as today. Closing the proof
    // screen destroys its window and nothing else.
    if let Screen::Main(window) = &screen {
        window.refresh_settings();
        // The update screens in the window's frame (Stage 5's screens).
        window.start_updates(core.clone());
        let host = host.clone();
        window.on_quit(move || host.exit(0));
    }
    // An installer closing the app (Restart Manager) ends it through the
    // usual exit, which stops the engine; a sign-out ends the process itself.
    if !session::watch_end(|end| {
        match end {
            SessionEnd::Session => log::info!("The Windows session ends"),
            SessionEnd::CloseApp => {
                log::info!("Windows asks the shell to close (Restart Manager); exiting");
                if let Some(host) = HOST.get() {
                    host.exit(0);
                }
            }
        }
        log::logger().flush();
    }) && cfg!(windows)
    {
        log::warn!("The end of the Windows session cannot be watched");
    }

    // Started by a sign-in entry: wait out of sight, as the Tauri app does.
    // (Only the installed copy writes that entry, `host::sign_in_for_this_copy`.)
    if autostart::launched_at_sign_in(&args.rest) {
        log::info!("Started at sign-in; the window stays hidden");
    } else if let Err(error) = match &screen {
        Screen::Main(window) => window.open_without_focus(),
        Screen::Proofs(proofs) => proofs.open(),
    } {
        log::error!("The window could not be shown: {error}");
        shutdown.run("the window could not be shown");
        return 1;
    }

    // For checks that start the shell with nobody at the keyboard.
    let exit_timer = slint::Timer::default();
    if let Some(after) = args.exit_after_ms {
        let host = host.clone();
        exit_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(after),
            move || {
                log::info!("Exiting after {after} ms, as asked on the command line");
                host.exit(0);
            },
        );
    }

    log::info!(
        "{} {} started (native shell, software renderer, data folder {})",
        flavor.display_name(),
        APP_VERSION,
        folders.root().display()
    );

    let mut code = loop {
        // A panic on this thread (a bug in the shell) unwinds out of the
        // event loop to here, and the engine is still stopped below.
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
            slint::run_event_loop_until_quit,
        ));
        match ran {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                log::error!("The event loop ended with an error: {error}");
                break 1;
            }
            Err(_) => {
                log::error!("The UI thread panicked; stopping the engine");
                break EXIT_PANIC;
            }
        }
        let asked = host.exit_code();
        // An exit for an update's setup waits while a dictation runs; the
        // engine asks again once it has ended (`updates::exit_requested`).
        if updates::exit_requested(&core, asked) {
            host.clear_exit();
            continue;
        }
        break asked.unwrap_or(0);
    };
    drop(exit_timer);
    drop(surfaces);

    let pending = core.updates().take_pending_install();
    shutdown.run(if pending.is_some() {
        "an update asked the shell to exit"
    } else {
        "the shell is quitting"
    });
    if pending.is_some() {
        // Unreachable while `engine::start` never starts the updater; kept
        // so a later stage cannot hand a setup to a shell that drops it
        // without a trace.
        log::error!(
            "An update's setup was pending; the native shell installs none before the switch"
        );
        if code == 0 {
            code = 1;
        }
    }
    code
}

/// The pill and the tray icon, ended when `run` returns on any path. The
/// process ends with `exit`, which runs no thread-local destructor, so the
/// tray icon is taken out here, or Windows would keep a dead one.
struct Surfaces;

impl Drop for Surfaces {
    fn drop(&mut self) {
        pill_window::stop();
        #[cfg(windows)]
        scribe_native::tray::stop();
    }
}

/// What the running copy does when a later copy starts with the same data
/// folder: a remote command (`toggle` and friends) runs on the engine, a
/// sign-in launch stays out of sight, anything else brings the window
/// forward. A launch that arrives before the engine runs is dropped with a
/// log line.
fn handle_second_launch(launch: SecondLaunch) {
    let Some(host) = HOST.get() else {
        log::warn!("The shell is still starting; ignored a second launch");
        return;
    };
    let rest = args::parse(launch.args.into_iter().map(Into::into)).rest;
    if let Some(command) = RemoteCommand::parse(&rest) {
        match host.cell().get() {
            Some(core) => command.run(&core),
            None => log::warn!("The shell is still starting; ignored {command:?}"),
        }
        return;
    }
    if autostart::launched_at_sign_in(&rest) {
        log::info!("Sign-in launch while already running; staying out of sight");
        return;
    }
    log::info!("Second launch; bringing the window forward");
    if let Err(error) = host.bring_forward() {
        log::warn!("The window could not be brought forward. {}", error.message);
    }
}

/// Starts the log (`scribe_desktop::logging`, the Tauri app's own) in this
/// copy's log folder, in a file named after the product. A log file that
/// cannot be opened leaves the log on stdout instead of stopping the shell.
fn start_logging(paths: &scribe_core::paths::Paths, product_name: &str) -> Option<LogGuard> {
    let mut config = LogConfig::new(paths.log_dir(), product_name);
    config
        .levels
        .push(("scribe_native".into(), log::LevelFilter::Debug));
    match logging::init(config.clone()) {
        Ok(guard) => Some(guard),
        Err(error) => {
            let guard = logging::init(config.without_file()).ok();
            log::error!("The shell is logging to stdout only. {error}");
            guard
        }
    }
}

/// Sends every panic to the log with its thread and place, then on to the
/// standard hook (the Tauri shell's `install_panic_logger`).
fn install_panic_logger() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown location".to_string());
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("<non-string panic payload>");
        let thread = std::thread::current();
        log::error!(
            "PANIC on thread '{}' at {}: {}",
            thread.name().unwrap_or("<unnamed>"),
            location,
            message
        );
        previous(info);
    }));
}
