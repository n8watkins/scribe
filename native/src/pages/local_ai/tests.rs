use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use scribe_core::{error::CommandError, events::CoreEvent, settings::AppSettings};

use super::engine::{LocalAiEngine, LocalAiSettings, Patch, Probe};
use super::fixtures::{
    DOWN_ERROR, FixtureLocalAi, MODELS, Server, app_settings, describe, redact_address,
};
use super::model::{Field, LocalAiModel, Test, format_hotkey};
use super::{Kept, LocalAiController};

/// Waits for `ready`, at most 10 seconds.
fn until(what: &str, ready: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn opened(engine: &Arc<FixtureLocalAi>) -> LocalAiController {
    let page = LocalAiController::new(engine.clone());
    page.start();
    page.wait_idle();
    page
}

#[test]
fn every_patch_names_a_stored_setting() {
    // The engine rejects a key that is not a setting, so each must merge
    // and land where the page reads it back.
    let patches = [
        Patch::Enabled(true),
        Patch::Endpoint("http://localhost:11434/v1".into()),
        Patch::Model("llama3".into()),
        Patch::Prompt("Say it shorter.".into()),
    ];
    let mut settings = AppSettings::default();
    for patch in &patches {
        settings = scribe_core::settings_store::merge_patch(&settings, &patch.to_map())
            .unwrap_or_else(|e| panic!("{}: {}", patch.key(), e.message));
    }
    let read = LocalAiSettings::from_settings(&settings);
    let mut expected = LocalAiSettings::default();
    for patch in &patches {
        patch.apply(&mut expected);
    }
    assert_eq!(read, expected);
}

#[test]
fn hotkeys_are_written_as_todays() {
    assert_eq!(format_hotkey("Ctrl+Alt+R"), "Ctrl + Alt + R");
    assert_eq!(format_hotkey("Ctrl+Backquote"), "Ctrl + ~ (tilde)");
    let model = LocalAiModel {
        settings: LocalAiSettings::from_settings(&app_settings(true)),
        ..LocalAiModel::default()
    };
    assert_eq!(
        model.transform_line(),
        "Rewrite highlighted text in any app with Ctrl + Alt + R."
    );
    assert!(
        model
            .transform_intro()
            .starts_with("Highlight text in any app, press Ctrl + Alt + R and say the change.")
    );
}

#[test]
fn a_flip_shows_at_once_and_the_switch_waits_while_any_save_runs() {
    let mut model = LocalAiModel::default();
    assert!(!model.settings.enabled);
    let save = model.flip(true).expect("a save");
    assert!(model.settings.enabled);
    assert_eq!(model.saving, 1);
    // A second flip while it saves does nothing (today's switch is
    // disabled), and so does one while a field's save runs.
    assert!(model.flip(false).is_none());
    model.saved(&save, Ok(model.settings.clone()));
    assert_eq!(model.saving, 0);
    model.edit(Field::Model, "llama3");
    let field = model.leave(Field::Model).expect("the model saves");
    assert!(model.flip(false).is_none());
    model.saved(&field, Ok(model.settings.clone()));
    // The same value again asks nothing.
    assert!(model.flip(true).is_none());
}

#[test]
fn a_field_saves_when_it_loses_the_focus_and_only_when_it_changed() {
    let mut model = LocalAiModel::default();
    assert!(model.leave(Field::Endpoint).is_none(), "nothing typed");
    model.edit(Field::Endpoint, "http://localhost:11434/v1");
    assert_eq!(model.unsaved().len(), 1);
    let save = model.leave(Field::Endpoint).expect("a save");
    assert_eq!(
        save.patch,
        Patch::Endpoint("http://localhost:11434/v1".into())
    );
    assert_eq!(
        save.before,
        Patch::Endpoint("http://127.0.0.1:1234/v1".into())
    );
    assert!(model.unsaved().is_empty());
    // Typing in another field while the save runs: its answer keeps it.
    model.edit(Field::Prompt, "half typed");
    let stored = model.settings.clone();
    model.saved(&save, Ok(stored));
    assert_eq!(model.prompt, "half typed");
    assert_eq!(model.unsaved(), vec![Patch::Prompt("half typed".into())]);
}

#[test]
fn a_refused_save_puts_the_value_back_in_its_field_and_says_why() {
    let mut model = LocalAiModel::default();
    model.edit(Field::Endpoint, "localhost:1234");
    let save = model.leave(Field::Endpoint).unwrap();
    model.saved(
        &save,
        Err(CommandError::invalid_settings(
            "notesAnalysisEndpoint must be an http(s) URL when notes analysis is enabled.",
        )),
    );
    assert_eq!(model.settings.endpoint, "http://127.0.0.1:1234/v1");
    assert_eq!(model.endpoint, "http://127.0.0.1:1234/v1", "the field too");
    assert_eq!(
        model.error.as_deref(),
        Some("notesAnalysisEndpoint must be an http(s) URL when notes analysis is enabled.")
    );
    // Refresh keeps it; the next save clears it.
    model.follow(LocalAiSettings::default());
    assert!(model.error.is_some());
    model.flip(true).unwrap();
    assert!(model.error.is_none());
}

#[test]
fn another_windows_change_moves_a_field_only_when_its_value_changed() {
    let mut model = LocalAiModel::default();
    model.edit(Field::Model, "typing");
    let mut elsewhere = model.settings.clone();
    elsewhere.prompt = "From another window.".into();
    model.follow(elsewhere);
    assert_eq!(model.prompt, "From another window.");
    assert_eq!(model.model, "typing", "an unchanged value keeps the typing");
}

#[test]
fn the_connection_card_says_todays_words() {
    let mut model = LocalAiModel {
        settings: LocalAiSettings::from_settings(&app_settings(true)),
        ..LocalAiModel::default()
    };
    assert_eq!(
        model.models_hint(),
        "Available models (set to \"gemma-3-4b-it\"):"
    );
    let endpoint = model.start_test().expect("a test");
    assert_eq!(endpoint, "http://127.0.0.1:1234/v1", "the stored address");
    assert!(model.start_test().is_none(), "one test at a time");
    model.tested(Probe {
        reachable: true,
        endpoint: endpoint.clone(),
        models: MODELS.iter().map(|m| m.to_string()).collect(),
        error: None,
    });
    assert_eq!(
        model.model_pills(),
        vec![
            ("gemma-3-4b-it".to_string(), true),
            ("qwen2.5-7b-instruct".to_string(), false)
        ]
    );
    model.settings.model = "  ".into();
    assert_eq!(
        model.models_hint(),
        "Available models (an empty Model field uses the loaded one):"
    );
    // Nothing answered: the probed address, else the stored one, else words.
    model.tested(Probe {
        reachable: false,
        endpoint: String::new(),
        models: Vec::new(),
        error: Some("No server endpoint is set.".into()),
    });
    assert_eq!(model.down_endpoint(), "http://127.0.0.1:1234/v1");
    model.settings.endpoint.clear();
    assert_eq!(model.down_endpoint(), "the configured endpoint");
}

#[test]
fn the_fixture_keeps_prompts_and_instructions_out_of_its_journal() {
    assert_eq!(
        describe(&Patch::Prompt("Secret plans.".into())),
        "patch notesAnalysisPrompt (13 characters)"
    );
    let engine = FixtureLocalAi::new(None);
    engine.transform("make it rhyme").unwrap();
    assert!(engine.calls().contains(
        &"transform (13 characters) at http://127.0.0.1:1234 (24 characters)".to_string()
    ));
    assert!(!engine.calls().iter().any(|c| c.contains("rhyme")));
}

#[test]
fn the_fixture_journals_an_address_by_its_scheme_and_host_only() {
    let address = "https://ada:hunter2@llm.example:8443/v1?key=sk-invented";
    let line = describe(&Patch::Endpoint(address.into()));
    assert_eq!(
        line,
        "patch notesAnalysisEndpoint https://llm.example:8443 (55 characters)"
    );
    assert_eq!(redact_address("localhost:1234"), "(14 characters)");
    let engine = FixtureLocalAi::new(None);
    engine.status(address);
    for secret in ["ada", "hunter2", "sk-invented", "/v1"] {
        assert!(
            !engine.calls().iter().any(|c| c.contains(secret)),
            "{secret} in {:?}",
            engine.calls()
        );
    }
}

#[test]
fn the_fixture_refuses_a_transform_while_local_ai_is_off() {
    let engine = FixtureLocalAi::new(None);
    engine.set_scene(&super::fixtures::scene("off").unwrap());
    let error = engine.transform("shorter").unwrap_err();
    assert_eq!(error.code, "local_ai_off");
    assert_eq!(
        error.message,
        "Turn on Local AI in Settings to use Transform selection."
    );
}

#[test]
fn a_transform_runs_after_the_saves_asked_for_before_it() {
    // The address is left (its save queued) and the button pressed at
    // once: the transform reads the stored settings, so it must not start
    // before that save is stored.
    let engine = Arc::new(FixtureLocalAi::new(None));
    let page = opened(&engine);
    engine.hold_saves();
    page.edit(Field::Endpoint, "http://localhost:11434/v1");
    page.leave(Field::Endpoint);
    page.instruction_typed("shorter");
    page.transform();
    // While the save waits, the transform must not start. A transform that
    // does not come cannot be waited for, so this gives it 300 ms to show:
    // a transform that ran first is journaled in microseconds.
    let deadline = Instant::now() + Duration::from_millis(300);
    while Instant::now() < deadline {
        assert!(
            !engine.calls().iter().any(|c| c.starts_with("transform")),
            "the transform started before the save was stored"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    engine.release_saves();
    page.wait_idle();
    let transform = engine
        .calls()
        .into_iter()
        .find(|c| c.starts_with("transform"))
        .expect("a transform");
    assert_eq!(
        transform,
        "transform (7 characters) at http://localhost:11434 (25 characters)"
    );
}

#[test]
fn the_controller_saves_through_the_engine_and_follows_its_events() {
    let engine = Arc::new(FixtureLocalAi::new(None));
    let page = opened(&engine);
    assert_eq!(page.model().settings, engine.stored());

    page.edit(Field::Model, "qwen2.5-7b-instruct");
    page.leave(Field::Model);
    page.wait_idle();
    assert_eq!(engine.stored().model, "qwen2.5-7b-instruct");

    // The engine's own rule refuses a bad address while Local AI is on, in
    // today's words, and the field goes back.
    page.edit(Field::Endpoint, "localhost:1234");
    page.leave(Field::Endpoint);
    page.wait_idle();
    let model = page.model();
    assert_eq!(model.endpoint, "http://127.0.0.1:1234/v1");
    assert_eq!(
        model.error.as_deref(),
        Some("notesAnalysisEndpoint must be an http(s) URL when notes analysis is enabled.")
    );

    // Off, any address is kept, as today's (it is checked when Local AI is
    // turned on again).
    page.flip(false);
    page.edit(Field::Endpoint, "localhost:1234");
    page.leave(Field::Endpoint);
    page.wait_idle();
    assert_eq!(engine.stored().endpoint, "localhost:1234");
    page.flip(true);
    page.wait_idle();
    assert!(!page.model().settings.enabled, "turning on is refused");
    assert!(page.model().error.is_some());

    let settings = AppSettings {
        notes_analysis_prompt: "From another window.".into(),
        ..app_settings(true)
    };
    page.on_event(&CoreEvent::SettingsChanged(settings));
    assert_eq!(page.model().prompt, "From another window.");
}

#[test]
fn saves_queued_when_the_page_closes_still_reach_the_engine() {
    let engine = Arc::new(FixtureLocalAi::new(None));
    let page = opened(&engine);
    // Queued, and the page dropped at once, before their turn.
    page.edit(Field::Model, "one");
    page.leave(Field::Model);
    page.edit(Field::Prompt, "Two.");
    page.leave(Field::Prompt);
    page.edit(Field::Endpoint, "http://localhost:11434/v1");
    // Typed, never left: saved when the page closes.
    page.close();
    drop(page);
    until("every save", || {
        let stored = engine.stored();
        stored.model == "one"
            && stored.prompt == "Two."
            && stored.endpoint == "http://localhost:11434/v1"
    });
}

#[test]
fn a_save_refused_after_the_page_closed_shows_when_it_opens_again() {
    let engine = Arc::new(FixtureLocalAi::new(None));
    let kept = Kept::new();
    let page = LocalAiController::keeping(engine.clone(), &kept);
    page.start();
    page.wait_idle();
    page.edit(Field::Endpoint, "nonsense");
    page.close();
    drop(page);
    until("the refusal", || kept.left.lock().unwrap().is_some());
    let page = LocalAiController::keeping(engine.clone(), &kept);
    page.start();
    page.wait_idle();
    assert_eq!(
        page.model().error.as_deref(),
        Some("notesAnalysisEndpoint must be an http(s) URL when notes analysis is enabled.")
    );
    assert_eq!(page.model().endpoint, "http://127.0.0.1:1234/v1");
}

#[test]
fn test_connection_reports_each_kind_of_server() {
    let engine = Arc::new(FixtureLocalAi::new(None));
    let page = opened(&engine);
    for (server, reachable, models, error) in [
        (Server::Models, true, 2, None),
        (Server::NoModels, true, 0, None),
        (Server::Down, false, 0, Some(DOWN_ERROR.to_string())),
        (
            Server::Nonsense,
            false,
            0,
            Some(
                "The server at http://127.0.0.1:1234/v1 did not return an OpenAI-compatible model list."
                    .to_string(),
            ),
        ),
    ] {
        engine.set_server(server);
        page.test();
        page.wait_idle();
        let Test::Done(probe) = page.model().test else {
            panic!("{server:?}: no answer");
        };
        assert_eq!(probe.reachable, reachable, "{server:?}");
        assert_eq!(probe.models.len(), models, "{server:?}");
        assert_eq!(probe.error, error, "{server:?}");
    }
    assert!(
        engine
            .calls()
            .contains(&"status http://127.0.0.1:1234 (24 characters)".to_string())
    );
}

#[test]
fn a_slow_server_holds_up_neither_the_saves_nor_the_page() {
    let engine = Arc::new(FixtureLocalAi::new(None));
    let page = opened(&engine);
    engine.hold();
    page.test();
    page.instruction_typed("shorter");
    page.transform();
    assert_eq!(page.model().test, Test::Checking);
    assert!(page.model().transforming);
    // A second press of either does nothing while it runs.
    page.test();
    page.transform();
    // A save runs while both wait.
    page.edit(Field::Model, "llama3");
    page.leave(Field::Model);
    page.wait_saves();
    assert_eq!(engine.stored().model, "llama3");
    assert_eq!(page.model().test, Test::Checking, "still waiting");
    engine.release();
    page.wait_idle();
    assert!(matches!(page.model().test, Test::Done(_)));
    assert!(!page.model().transforming);
    let count = |prefix: &str| {
        engine
            .calls()
            .iter()
            .filter(|c| c.starts_with(prefix))
            .count()
    };
    assert_eq!(count("status"), 1);
    assert_eq!(count("transform"), 1);
}

#[test]
fn leaving_the_page_drops_a_slow_answer() {
    let engine = Arc::new(FixtureLocalAi::new(None));
    let page = opened(&engine);
    let drawn = Arc::new(AtomicUsize::new(0));
    let counted = drawn.clone();
    page.on_change(move || {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    engine.hold();
    page.test();
    let before = drawn.load(Ordering::SeqCst);
    let running = page.inner.aside.clone();
    let weak = page.downgrade();
    drop(page);
    assert!(weak.upgrade().is_none(), "the page is gone at once");
    engine.release();
    until("the probe's thread ended", || {
        running.load(Ordering::SeqCst) == 0
    });
    assert!(engine.calls().iter().any(|c| c.starts_with("status")));
    assert_eq!(
        drawn.load(Ordering::SeqCst),
        before,
        "the answer was drawn on a page that was gone"
    );
}

#[test]
fn every_opening_shares_the_windows_one_settings_thread() {
    // A save queued as one page closes runs before the next page reads the
    // settings: one thread, in order.
    let engine = Arc::new(FixtureLocalAi::new(None));
    let kept = Kept::new();
    let page = LocalAiController::keeping(engine.clone(), &kept);
    page.start();
    page.wait_idle();
    engine.hold_saves();
    page.edit(Field::Model, "llama3");
    page.close();
    drop(page);
    let page = LocalAiController::keeping(engine.clone(), &kept);
    page.start();
    // The new page's read waits behind the save: as with the transform
    // above, it gets 300 ms to show that it does not.
    let reads = || engine.calls().iter().filter(|c| *c == "settings").count();
    let deadline = Instant::now() + Duration::from_millis(300);
    while Instant::now() < deadline {
        assert_eq!(reads(), 1, "the new page read before the save was stored");
        std::thread::sleep(Duration::from_millis(5));
    }
    engine.release_saves();
    page.wait_idle();
    assert_eq!(reads(), 2);
    assert_eq!(page.model().settings.model, "llama3");
}

#[test]
fn transform_selection_sends_the_trimmed_instruction_and_says_why_it_failed() {
    let engine = Arc::new(FixtureLocalAi::new(None));
    let page = opened(&engine);
    page.instruction_typed("   ");
    assert!(!page.model().can_transform());
    page.transform();
    page.wait_idle();
    assert!(!engine.calls().iter().any(|c| c.starts_with("transform")));

    page.instruction_typed("  fix the grammar ");
    page.transform();
    page.wait_idle();
    assert!(
        engine
            .calls()
            .iter()
            .any(|c| c.starts_with("transform (15 characters)"))
    );
    assert_eq!(page.model().transform_error, None);
    // The instruction stays, as today's.
    assert_eq!(page.model().instruction, "  fix the grammar ");

    engine.fail_transform(
        "No text was selected. Highlight some text in the other app first, then transform it.",
    );
    page.transform();
    page.wait_idle();
    assert_eq!(
        page.model().transform_error.as_deref(),
        Some(
            "No text was selected. Highlight some text in the other app first, then transform it."
        )
    );
    // The next run clears it.
    page.transform();
    assert_eq!(page.model().transform_error, None);
    page.wait_idle();
}

impl LocalAiController {
    fn instruction_typed(&self, text: &str) {
        self.edit_instruction(text);
    }
}

#[test]
fn the_fixture_answers_like_the_engine_for_an_empty_address() {
    let engine = FixtureLocalAi::new(None);
    let probe = engine.status("  ");
    assert!(!probe.reachable);
    assert_eq!(probe.error.as_deref(), Some("No server endpoint is set."));
    let probe = engine.status("http://127.0.0.1:1234/v1/");
    assert_eq!(probe.endpoint, "http://127.0.0.1:1234/v1");
}
