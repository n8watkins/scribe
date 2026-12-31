//! The order of the shell's start and exit in `src/main.rs`, which no test
//! can run headless (it needs a window system and ends the process): the
//! start guard, safe mode, the session watch, the launch update check, the
//! held second launches and the setup hand-off, each where the Tauri shell
//! has it (`app/src-tauri/src/lib.rs`, pinned there the same way). What each
//! step does is tested where it lives: `scribe_desktop::start` (the guard,
//! safe mode and the session watch, with fakes), `scribe_desktop::instance`
//! (the launch gate) and `scribe_native::shutdown` (the exit path).
//!
//! These are string pins, not behavior tests: they read `main.rs` as text
//! and check that each step's line is there, once, in order. They catch a
//! step moved, dropped or duplicated, not a step that is wrong, and a
//! harmless rewording of a pinned line fails them until the pin is updated.

const MAIN: &str = include_str!("../src/main.rs");

/// The body of `fn <name>(`, up to the next top-level `fn`.
fn body(name: &str) -> &'static str {
    let start = MAIN
        .find(&format!("fn {name}("))
        .unwrap_or_else(|| panic!("main.rs has no fn {name}"));
    let rest = &MAIN[start + 3..];
    let end = rest.find("\nfn ").map_or(MAIN.len(), |at| start + 3 + at);
    &MAIN[start..end]
}

/// Asserts each step is in `source`, once, in this order.
fn in_order(source: &str, what: &str, steps: &[&str]) {
    let mut previous = 0;
    for step in steps {
        let at = source
            .find(step)
            .unwrap_or_else(|| panic!("{what} no longer has `{step}`"));
        assert_eq!(
            source.matches(step).count(),
            1,
            "`{step}` appears twice in {what}"
        );
        assert!(at >= previous, "`{step}` runs out of order in {what}");
        previous = at;
    }
}

#[test]
fn the_start_is_counted_right_after_the_single_copy_guard() {
    in_order(
        body("main"),
        "main",
        &[
            "ThisCopy::with_environment(&mut args, std::env::var_os(args::DATA_DIR_ENV)",
            "data_folder::for_copy(",
            "start_logging(",
            "EnvDataDir::IgnoredForTheInstalledCopy",
            "instance::acquire(",
            "&copy.single_copy_name(flavor, folders.root())",
            "Acquired::Forwarded",
            "count_start_and_run_safe_mode(&args, copy, &paths);",
            "updates::test_fail_start(",
            "before_native::at_start_with_retries(paths.data_dir(), APP_VERSION, SystemTime::now());",
            "run(&args, copy, &folders, paths)",
            "drop(single_copy);",
            "AfterStop::Restart => start_again()",
        ],
    );
}

#[test]
fn safe_mode_acts_only_when_updates_are_on() {
    let count = body("count_start_and_run_safe_mode");
    in_order(
        count,
        "count_start_and_run_safe_mode",
        &[
            "if !cfg!(windows)",
            "START.begin_in(",
            // Watched from the start: a Restart Manager close before the
            // host exists ends the process, after it through the host,
            // marked first so that quit waits for no page's work.
            "START.watch_session_end(",
            "Some(host) => {",
            "SESSION_ENDING.store(true, Ordering::SeqCst);",
            "host.exit(0)",
            "if !copy.updates(args) {",
            "SafeModeUpdatesByFileName(SafeModeUpdates {",
            "START.run_safe_mode(",
            "BeforeStart::ExitForSetup",
        ],
    );
    // The process ends at once after a Restart Manager close with no host
    // yet, and after safe mode started a setup.
    let setup = count.find("BeforeStart::ExitForSetup").unwrap();
    assert!(count[setup..].contains("std::process::exit(0);"));
    assert_eq!(count.matches("std::process::exit(0);").count(), 2);
    // Safe mode's setup is logged by file name only.
    assert!(!count.contains("let updater = SafeModeUpdates {"));
    // The session is watched in one place only.
    assert!(!MAIN.contains("session::watch_end("));
}

#[test]
fn the_run_ends_setup_then_opens_the_gate_then_answers() {
    let run = body("run");
    in_order(
        run,
        "run",
        &[
            "let updates_on = copy.updates(args);",
            "let self_test_run = args.self_test();",
            "&& copy.unfinished_pages(args)",
            "window.show_unfinished_pages();",
            "NativeHost::new(paths, flavor, state, port, copy.hotkeys(args))",
            "host.for_copy(copy)",
            "sign_in_for_this_copy(flavor, copy)",
            "let _ = HOST.set(",
            "let options = copy.start_options(args);",
            "engine::start_with(host.clone(), options)",
            "EngineShutdown::new(",
            "pill_window::start_on(",
            "mark_window::start_on(",
            "question_window::start_on(",
            "window.start_updates(core.clone(), updates_on);",
            // A self-test run (the release's install test) keeps the window
            // hidden, and starts after the engine, in place of the launch
            // update check.
            "} else if self_test_run.is_some() {",
            "open_without_focus()",
            "if let Some(request) = self_test_run {",
            "self_test::spawn(&core, request);",
            "} else if updates_on {",
            "updates::spawn(&core);",
            "START.setup_done();",
            "SECOND_LAUNCHES.open()",
            "SECOND_LAUNCHES.next_held()",
            "START.window_answered();",
            "run_event_loop_until_quit",
            "updates::exit_requested(&core, asked)",
            // No link opens from here on, and the pill and the tray icon go.
            "host.quitting();",
            "drop(surfaces);",
            "take_pending_install()",
            // The window goes off the screen, then the pages' work that
            // holds the engine is waited for (on a quit only; none at the
            // end of the Windows session), then the engine stops.
            "Screen::Main(window) => Some(window.close_for_quit()),",
            "proofs.close_for_quit();",
            // One line each: a Windows checkout ends lines with CRLF.
            "shutdown.run_after(",
            "&quit_work,",
            "quit_wait(SESSION_ENDING.load(Ordering::SeqCst)),",
            "after_engine_stopped(end, pending, updates_on, &START, launch_setup)",
        ],
    );
    // The flag alone never shows an unfinished page: which copy this is
    // decides (`ThisCopy::unfinished_pages`).
    assert!(!MAIN.contains("args.unfinished_pages"));
    // The setup is logged by file name only.
    assert!(
        body("launch_setup").contains("updates::launch_pending_logged(pending, LogPaths::ByKind)")
    );
    assert!(!MAIN.contains("updates::launch_pending)"));
    // The launch check is the only `updates::spawn`, and it is inside the
    // `--updates` branch.
    let spawned = run.find("updates::spawn(&core);").unwrap();
    let branch = run.find("if updates_on {").unwrap();
    assert!(run[branch..spawned].lines().count() <= 2);
    // No plugin fallback in this shell.
    assert!(!MAIN.contains("set_fallback("));
}

/// Every way `run` gives up on starting says so in a message box: a release
/// build has no console, so the log alone would leave the person with
/// nothing. Not when nobody is there to close it.
#[test]
fn a_start_that_fails_is_said() {
    let run = body("run");
    let failures = run.matches("return AfterStop::Exit(1);").count();
    assert_eq!(
        failures, 4,
        "the window system, the host, the engine, the window"
    );
    assert_eq!(run.matches("say_failed_start(args, ").count(), failures);
    in_order(
        body("say_failed_start"),
        "say_failed_start",
        &[
            "args.may_show_dialog(",
            "args.self_test().is_some()",
            "start_failure::message(",
            "scribe_native::win::warn_box(",
        ],
    );
}

#[test]
fn a_second_launch_waits_at_the_gate() {
    in_order(
        body("handle_second_launch"),
        "handle_second_launch",
        &[
            "SECOND_LAUNCHES.arrive(launch)",
            "process_second_launch(launch)",
        ],
    );
}

#[test]
fn a_log_that_cannot_be_opened_is_recorded_for_diagnostics() {
    in_order(
        body("start_logging"),
        "start_logging",
        &[
            "logging::init(config.clone())",
            "logging::init(config.without_file())",
            "diagnostics::record_logging_failure(&error);",
        ],
    );
}
