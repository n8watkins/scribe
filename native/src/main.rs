//! Scribe's native shell (Stage 1a of `docs/NATIVE-PHASE2.md`'s Phase 3):
//! the real engine under a Slint window, with no Tauri and no web view.
//! See `native/README.md` for what it does and does not do yet.

// No console window in release builds, as the Tauri app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use scribe_core::{
    autostart, before_native, diagnostics, host::Host, paths::Paths, rebrand::LogPaths,
    remote_command::RemoteCommand, self_test, updates,
};
use scribe_desktop::{
    instance::{self, Acquired, LaunchGate, SecondLaunch},
    logging::{self, LogConfig, LogGuard},
    start::{BeforeStart, START, SafeModeToasts, SafeModeUpdates, SafeModeUpdatesByFileName},
};
use scribe_native::{
    args::{self, Args},
    data_folder::{self, EXIT_REFUSED, Folders},
    engine,
    host::{APP_VERSION, NativeHost, WindowPort, built_flavor, sign_in_for_this_copy},
    mark_window, pill_window,
    proof::ProofScreen,
    question_window,
    shutdown::{AfterStop, EngineShutdown, QuitWait, RunEnd, after_engine_stopped, quit_wait},
    start_failure,
    state::ShellState,
    this_copy::{EnvDataDir, ThisCopy},
    tray_menu,
    window::{self, MainWindow},
};

/// The system allocator, counting the bytes it holds for the memory proofs
/// (`scribe_native::heap`).
#[global_allocator]
static ALLOCATOR: scribe_native::heap::Counting = scribe_native::heap::Counting;

/// The exit code after a panic on the UI thread.
const EXIT_PANIC: i32 = 101;

/// The host, for what reaches the shell from outside the event loop: a
/// second launch (on the guard's thread) and the end of the Windows session.
static HOST: OnceLock<Arc<NativeHost>> = OnceLock::new();

/// Launches from a later copy that arrive while the shell is still starting
/// wait here and are acted on once the engine runs and the window exists, as
/// in the Tauri shell (`scribe_desktop::instance::LaunchGate`): the guard
/// answers long before either exists.
static SECOND_LAUNCHES: LaunchGate<SecondLaunch> = LaunchGate::new();

/// Set when the end of the Windows session (a sign-out, a shutdown, a
/// Restart Manager close) asked the shell to exit: the quit then waits for
/// no page's work (`shutdown::quit_wait`).
static SESSION_ENDING: AtomicBool = AtomicBool::new(false);

fn main() {
    let mut args = args::parse(std::env::args_os());
    // A proof run's memory reports say where the heap's bytes are
    // (`heap::detail`); the app itself pays nothing for it.
    if args.frame_proof {
        scribe_native::heap::track_detail();
    }
    let flavor = built_flavor();
    // Which copy this is, decided once (`this_copy`): the installed Scribe
    // (the exe an installer put in place, run plainly), or a test copy. The
    // environment's data folder names a test copy's folder, never the
    // installed exe's.
    let (copy, env_data_dir) =
        ThisCopy::with_environment(&mut args, std::env::var_os(args::DATA_DIR_ENV), || {
            cfg!(windows) && scribe_core::autostart::is_installed_copy(flavor)
        });
    // Before anything is written, the log included: the installed copy runs
    // in the installed Scribe's folders, any other in a folder of its own
    // (`data_folder`).
    let folders = match data_folder::for_copy(
        copy,
        flavor,
        args.data_dir.as_deref(),
        data_folder::installed_folders,
    ) {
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
                scribe_native::win::warn_box("Scribe", &format!("{text}."));
            }
            std::process::exit(EXIT_REFUSED);
        }
    };
    let paths = folders.paths();
    let log = start_logging(&paths, flavor.product_name());
    install_panic_logger();
    if env_data_dir == EnvDataDir::IgnoredForTheInstalledCopy {
        log::warn!(
            "{} is set but ignored: this is the installed Scribe, which only --data-dir on the command line makes a test copy",
            args::DATA_DIR_ENV
        );
    }

    // The installed copy shares the Tauri app's guard, so the two never run
    // at once on the user's data; a test copy has its data folder's own.
    let single_copy = match instance::acquire(
        &copy.single_copy_name(flavor, folders.root()),
        handle_second_launch,
    ) {
        Acquired::First(guard) => guard,
        Acquired::Forwarded => {
            log::info!("Scribe is already running; handed this launch to it");
            return;
        }
        Acquired::ForwardFailed(reason) => {
            log::error!("A copy is already running, but this launch did not reach it: {reason}");
            drop(log);
            std::process::exit(1);
        }
    };

    // Right after the single-copy guard (a launch that only hands its
    // command line to the running copy never counts) and before anything is
    // built, as in the Tauri shell.
    count_start_and_run_safe_mode(&args, copy, &paths);
    // Test builds only (`test-updates`): the update test job makes a start
    // crash here to test safe mode (`updates::test_fail_start`).
    if updates::test_fail_start(APP_VERSION, START.failed_before()) {
        log::error!("Test: this start crashes on purpose during setup");
        log::logger().flush();
        std::process::exit(EXIT_PANIC);
    }

    // The installed copy's first start on data the Tauri app wrote backs up
    // the database and the replacements, once, before the engine opens
    // anything; a later start removes that backup when its time has come.
    // Never stops the start (`scribe_core::before_native`).
    if copy.is_installed() {
        before_native::at_start_with_retries(paths.data_dir(), APP_VERSION, SystemTime::now());
    }

    let after = run(&args, copy, &folders, paths);
    // Released before a restart, so the copy started next is the first one.
    drop(single_copy);
    let code = match after {
        AfterStop::Exit(code) => code,
        AfterStop::Restart => start_again(),
    };
    log::info!("The native shell exited ({code})");
    drop(log);
    std::process::exit(code);
}

/// The start guard and safe mode (the Tauri shell's
/// `count_start_and_run_safe_mode`; `scribe_desktop::start`), Windows only,
/// where Scribe installs updates itself: this start is counted until it is
/// healthy, in this copy's cache folder, and the end of the Windows session
/// is watched from here on. After two starts in a row that never got there,
/// this one installs a newer version and exits for its setup: always in the
/// installed copy, as the Tauri app does, and in a test copy only with
/// `--updates`, so a test copy never runs a real setup over the installed
/// Scribe unasked.
fn count_start_and_run_safe_mode(args: &Args, copy: ThisCopy, paths: &Paths) {
    if !cfg!(windows) {
        return;
    }
    let cache_dir = paths.cache_dir();
    let failed_before = START.begin_in(cache_dir);
    // A Restart Manager close ends the shell through the usual exit, which
    // stops the engine; before the host exists nothing runs to stop.
    if !START.watch_session_end(|| match HOST.get() {
        Some(host) => {
            // Windows (or an installer, through the Restart Manager) ends
            // the process soon: the quit goes straight to the engine.
            SESSION_ENDING.store(true, Ordering::SeqCst);
            host.exit(0)
        }
        None => {
            log::logger().flush();
            std::process::exit(0);
        }
    }) {
        log::warn!("The end of the Windows session cannot be watched");
    }
    if !copy.updates(args) {
        if failed_before >= updates::SAFE_MODE_AFTER {
            log::warn!("Safe mode: off in this copy (start it with --updates); starting normally");
        }
        return;
    }
    let flavor = built_flavor();
    // Its log names the setup by file name only (no path, no parameters).
    let updater = SafeModeUpdatesByFileName(SafeModeUpdates {
        flavor,
        app_version: APP_VERSION,
        cache_dir,
    });
    // This copy's sender, as `NativeHost::notification_sender` (Scribe's in
    // the installed copy): the host does not exist yet.
    let toasts = SafeModeToasts {
        sender: copy.notification_sender(flavor),
        name: flavor.display_name(),
    };
    if START.run_safe_mode(&updater, &toasts) == BeforeStart::ExitForSetup {
        // Nothing else runs yet: exit at once, so the copy the setup starts
        // finds the single-copy guard free.
        log::logger().flush();
        std::process::exit(0);
    }
}

/// Starts this program again with the same command line, after an update's
/// setup did not start (the Tauri shell's `app.restart()`), and returns the
/// exit code for this copy.
fn start_again() -> i32 {
    let started = std::env::current_exe().and_then(|program| {
        std::process::Command::new(program)
            .args(std::env::args_os().skip(1))
            .spawn()
    });
    match started {
        Ok(_) => {
            log::info!("Started the shell again");
            0
        }
        Err(error) => {
            log::error!("The shell could not be started again: {error}");
            1
        }
    }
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
/// path, which always stops the engine. A start that fails returns code 1
/// and stays counted by the start guard.
fn run(args: &Args, copy: ThisCopy, folders: &Folders, paths: Paths) -> AfterStop {
    let flavor = built_flavor();
    // The updater acts on this computer (the launch check and its install,
    // the six-hourly check, the Updates card's Install, an update's setup at
    // exit): always in the installed copy, with the Tauri app's feeds, key
    // and settings ("Install updates automatically", "Get beta versions"),
    // and in a test copy only with `--updates`.
    let updates_on = copy.updates(args);
    // `--self-test-transcribe <audio> <result>` (the release's install
    // test): transcribe one file through the normal path, write the outcome
    // and exit, as the Tauri app does. Plain launches never take it.
    let self_test_run = args.self_test();
    if let Err(error) = window::select_backend() {
        log::error!("The window system could not start: {error}");
        say_failed_start(args, folders, &format!("The window system: {error}"));
        return AfterStop::Exit(1);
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
    // The pages still being built: only in a test copy started with
    // `--unfinished-pages`, never in the installed one.
    if let Screen::Main(window) = &screen
        && copy.unfinished_pages(args)
    {
        window.show_unfinished_pages();
    }
    let port: Box<dyn WindowPort> = match &screen {
        Screen::Main(window) => Box::new(window.port()),
        Screen::Proofs(proofs) => Box::new(proofs.port()),
    };
    // The installed copy always takes the global hotkeys (no flag; a hotkey
    // service that cannot start fails the start, as with `--hotkeys`); a
    // test copy only with `--hotkeys`. The sign-in entry is this copy's to
    // keep only when it is the installed Scribe; any other copy gets a
    // refused one.
    let host = match NativeHost::new(paths, flavor, state, port, copy.hotkeys(args)) {
        Ok(host) => Arc::new(
            host.for_copy(copy)
                .with_sign_in(sign_in_for_this_copy(flavor, copy)),
        ),
        Err(error) => {
            log::error!("The host could not start: {error}");
            say_failed_start(args, folders, &error.to_string());
            return AfterStop::Exit(1);
        }
    };
    let _ = HOST.set(host.clone());
    if let Screen::Main(window) = &screen {
        window.attach(host.cell().clone());
    }

    // The pre-rebrand migration, once, as the Tauri setup runs it: always in
    // the installed copy; in a test copy, whose clean-up would delete a
    // folder beside its own, only with `--updates`.
    let options = copy.start_options(args);
    let core = match engine::start_with(host.clone(), options) {
        Ok(core) => core,
        Err(error) => {
            log::error!("The engine could not start. {error}");
            say_failed_start(args, folders, &error.to_string());
            return AfterStop::Exit(1);
        }
    };
    let shutdown = EngineShutdown::new({
        let core = core.clone();
        move || engine::stop(&core)
    });

    // Stage 2: the floating pill and the tray, on the real engine.
    pill_window::start_on(&core, host.cell().clone(), host.state());
    // Not on the screen until all-day listening is set up.
    let clicked = {
        let host = host.clone();
        move |main| tray_menu::listening_clicked(&host, main)
    };
    mark_window::start_on(&core, host.cell().clone(), host.state(), clicked);
    // It stands by the mark, so the mark hears each event first.
    question_window::start_on(&core, host.cell().clone(), host.state());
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
        // Install downloads and runs a setup: the installed copy, or a test
        // copy with `--updates`.
        window.start_updates(core.clone(), updates_on);
        let host = host.clone();
        window.on_quit(move || host.exit(0));
    }

    // Started by a sign-in entry: wait out of sight, as the Tauri app does.
    // (Only the installed copy writes that entry, `host::sign_in_for_this_copy`.)
    // A self-test run has no use for the window either: it exits once the
    // file is transcribed.
    if autostart::launched_at_sign_in(&args.rest) {
        log::info!("Started at sign-in; the window stays hidden");
    } else if self_test_run.is_some() {
        log::info!("A self-test run; the window stays hidden");
    } else if let Err(error) = match &screen {
        Screen::Main(window) => window.open_without_focus(),
        Screen::Proofs(proofs) => proofs.open(),
    } {
        log::error!("The window could not be shown: {error}");
        shutdown.run("the window could not be shown");
        say_failed_start(args, folders, &format!("The window: {error}"));
        return AfterStop::Exit(1);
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
    // What this copy is and does, for the log and the installer proofs.
    let on_off = |on: bool| if on { "on" } else { "off" };
    log::info!(
        "This is {}: global hotkeys {}, updates {}, notifications as {}",
        match copy {
            ThisCopy::Installed => "the installed copy",
            ThisCopy::Test => "a test copy",
        },
        on_off(host.hotkeys_enabled()),
        on_off(updates_on),
        host.notification_sender().name(),
    );

    // The launch check (and install when "Install updates automatically" is
    // on), then a check every six hours, as the Tauri setup's
    // `updates::spawn`. In the installed copy always; in a test copy only
    // with `--updates`, since the install is a real setup run over the
    // installed Scribe. No plugin fallback in this shell. Not in a self-test
    // run, which exits once its file is transcribed (as the Tauri app).
    if let Some(request) = self_test_run {
        log::info!("Starting self-test run; no update check in it");
        self_test::spawn(&core, request);
    } else if updates_on {
        updates::spawn(&core);
    } else {
        log::info!("Update checks at launch are off in this copy (start it with --updates)");
    }

    // Setup is done: the start is healthy once the UI thread runs too.
    START.setup_done();
    // Launches that came in while the shell was starting are acted on now,
    // off the UI thread (a remote command may take a moment), in order; a
    // launch that arrives meanwhile queues behind them (`LaunchGate`).
    if SECOND_LAUNCHES.open() {
        log::info!("Acting on the launches that came in during startup");
        let drained = std::thread::Builder::new()
            .name("held-launches".into())
            .spawn(|| {
                while let Some(launch) = SECOND_LAUNCHES.next_held() {
                    process_second_launch(launch);
                }
            });
        if let Err(error) = drained {
            log::error!("The launches held during startup could not be acted on: {error}");
        }
    }
    // The first thing the event loop runs: the window answers (the start
    // guard's second half, where the Tauri window's page asks for the update
    // state), and an exit asked before the loop could run (a Restart Manager
    // close during the start) ends it at once.
    let first_turn = slint::Timer::default();
    {
        let host = host.clone();
        first_turn.start(slint::TimerMode::SingleShot, Duration::ZERO, move || {
            START.window_answered();
            if host.exit_code().is_some() {
                let _ = slint::quit_event_loop();
            }
        });
    }

    let end = loop {
        // A panic on this thread (a bug in the shell) unwinds out of the
        // event loop to here, and the engine is still stopped below. An exit
        // asked before the loop ever ran skips it.
        let ran = if host.exit_code().is_some() {
            Ok(Ok(()))
        } else {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                slint::run_event_loop_until_quit,
            ))
        };
        match ran {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                log::error!("The event loop ended with an error: {error}");
                break RunEnd::Failed(1);
            }
            Err(_) => {
                log::error!("The UI thread panicked; stopping the engine");
                break RunEnd::Failed(EXIT_PANIC);
            }
        }
        let asked = host.exit_code();
        // An exit for an update's setup waits while a dictation runs; the
        // engine asks again once it has ended (`updates::exit_requested`).
        if updates::exit_requested(&core, asked) {
            host.clear_exit();
            continue;
        }
        break RunEnd::Asked(asked.unwrap_or(0));
    };
    // From here on no link opens (a GitHub sign-in's page after Quit).
    host.quitting();
    drop(first_turn);
    drop(exit_timer);
    drop(surfaces);

    // The setup is taken before the engine stops and started only after
    // (the Tauri shell's `RunEvent::Exit` and `hand_off_to_setup`).
    let pending = core.updates().take_pending_install();
    // The window goes first (the pill and the tray icon went with
    // `surfaces`), so a quit looks instant and nothing on screen stops
    // answering while the engine stops. Then the pages' own work that holds
    // the engine (a GitHub backup, a disconnect, a settings save) ends, for
    // `quit_wait` at most: none at the end of the Windows session, where
    // the engine must stop before Windows or an installer ends the process.
    // Only here: closing the window to the tray waits for nothing.
    let quit_work = match &screen {
        Screen::Main(window) => Some(window.close_for_quit()),
        Screen::Proofs(proofs) => {
            proofs.close_for_quit();
            None
        }
    };
    let quit_work: Vec<&dyn QuitWait> = quit_work.iter().map(|work| work.as_ref()).collect();
    shutdown.run_after(
        &quit_work,
        quit_wait(SESSION_ENDING.load(Ordering::SeqCst)),
        if pending.is_some() {
            "an update asked the shell to exit"
        } else {
            "the shell is quitting"
        },
    );
    // The setup is logged by file name only (no path, no parameters).
    after_engine_stopped(end, pending, updates_on, &START, launch_setup)
}

/// Says in a message box why Scribe did not start, what to do and where the
/// data is (`start_failure`): a release build has no console, so the log
/// alone would leave the person with nothing on screen. Never when nobody
/// is there to close the box (`Args::may_show_dialog`), nor in a self-test
/// run. Waits until it is closed.
fn say_failed_start(args: &Args, folders: &Folders, error: &str) {
    if !args.may_show_dialog(|name| std::env::var_os(name)) || args.self_test().is_some() {
        return;
    }
    // The box can stay open for long: what is logged so far is on the disk.
    log::logger().flush();
    let paths = folders.paths();
    let text = start_failure::message(error, paths.data_dir(), paths.log_dir());
    #[cfg(windows)]
    scribe_native::win::warn_box(built_flavor().display_name(), &text);
    #[cfg(not(windows))]
    eprintln!("{text}");
}

/// Starts an update's setup at exit (`updates::launch_pending`), its log
/// naming the setup by file name only.
fn launch_setup(pending: updates::PendingInstall) -> Result<(), String> {
    updates::launch_pending_logged(pending, LogPaths::ByKind)
}

/// The pill, the listening mark, its question and the tray icon, ended when `run` returns
/// on any path. The process ends with `exit`, which runs no thread-local
/// destructor, so the tray icon is taken out here, or Windows would keep a
/// dead one.
struct Surfaces;

impl Drop for Surfaces {
    fn drop(&mut self) {
        pill_window::stop();
        question_window::stop();
        mark_window::stop();
        #[cfg(windows)]
        scribe_native::tray::stop();
    }
}

/// What the running copy does when a later copy starts with the same data
/// folder: a remote command (`toggle` and friends) runs on the engine, a
/// sign-in launch stays out of sight, anything else brings the window
/// forward. A launch that arrives before the engine runs and the window
/// exists waits in [`SECOND_LAUNCHES`] until they do.
fn handle_second_launch(launch: SecondLaunch) {
    if let Some(launch) = SECOND_LAUNCHES.arrive(launch) {
        process_second_launch(launch);
    }
}

fn process_second_launch(launch: SecondLaunch) {
    // Only reached once the engine runs (see SECOND_LAUNCHES); the checks
    // stay as a guard.
    let Some(host) = HOST.get() else {
        log::warn!("The shell is still starting; ignored a second launch");
        return;
    };
    let rest = args::parse(launch.args.into_iter().map(Into::into)).rest;
    #[cfg(feature = "e2e-audio")]
    if let Some(shown) = scribe_native::proof::made_up_listening(&rest) {
        host.state()
            .apply(&scribe_core::events::CoreEvent::Listening(shown));
        return;
    }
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
            // "Copy diagnostics" says so, rather than showing the previous
            // session's log as this one's (as in the Tauri shell).
            diagnostics::record_logging_failure(&error);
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
        let message = logging::panic_text(info.payload());
        let thread = std::thread::current();
        log::error!(
            "PANIC on the thread '{}' at {}: {}",
            thread.name().unwrap_or("<unnamed>"),
            location,
            message
        );
        previous(info);
    }));
}
