//! All-day listening in a whole engine: the real recording paths, database
//! and threads. Only the microphones, the voice detector and the speech
//! engine are made up.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::AtomicUsize,
    time::Instant,
};

use chrono::{DateTime, Utc};
use global_hotkey::{hotkey::HotKey, GlobalHotKeyEvent, HotKeyState};
use scribe_ambient::{
    audio::{call_sound::Captures, Input, InputError, OpenInput, Scorer, Sink, Time, WINDOW},
    store::{AmbientStore, SavedAs, Timeline},
    App, CallApp, MicrophoneUser, NoText, OnCaptures, Phrase, Said, Speech, Stop, Turned,
};

mod copies;
mod only_calls;
mod questions;
mod settings_page;
mod shown;
mod still_there;

use super::{
    app::Scribe,
    calls::{Microphones, TellUsers},
    pc::{PcEvent, Tell},
    room_test::RoomText,
    *,
};
use crate::{
    app_state::AppStatus,
    core::test_core::TestCore,
    dictation_worker::{submit, Intent},
    host::HostCall,
    note_sync::NoteSyncWorker,
    settings::HotkeySettings,
};

const RATE: usize = 16_000;

/// Who hears an input, and up to when it was heard; `None` while it is closed.
type Line = Option<(Sink, Instant)>;

/// A room with a microphone of its own for listening.
#[derive(Default)]
struct Room {
    /// Who hears it, and up to when it was heard.
    open: Mutex<Line>,
    /// The same for what the app of a recorded call plays.
    them: Mutex<Line>,
    /// How often the microphone was opened, a detector was loaded and a
    /// phrase was transcribed.
    opened: AtomicUsize,
    loaded: AtomicUsize,
    transcribed: AtomicUsize,
    /// The PC in it: whether it is locked, how often anybody asked to be told
    /// what happens to it, and who is told now.
    locked: AtomicBool,
    watched: AtomicUsize,
    watching: Mutex<Option<Tell>>,
    /// Since when nobody touches the PC, and for how long nobody had by then.
    /// `None`: it is in use all the time. And how often anybody asked.
    left: Mutex<Option<(Instant, Duration)>>,
    asked_for_input: AtomicUsize,
    /// What the next phrase says, if it is no words of its own.
    says: Mutex<Option<String>>,
    /// The microphone can't be opened.
    unplugged: AtomicBool,
    /// Why there is no speech model, how often one was asked for, and how
    /// often it is still not there.
    no_model: Mutex<Option<String>>,
    prepared: AtomicUsize,
    not_now: AtomicUsize,
    /// Which other apps have a microphone open, how often anybody looked, and
    /// who is told.
    apps: Mutex<Vec<MicrophoneUser>>,
    looked: AtomicUsize,
    telling: Mutex<Option<TellUsers>>,
}

struct RoomMicrophones(Arc<Room>);

struct StopTelling(Arc<Room>);

impl Drop for StopTelling {
    fn drop(&mut self) {
        *lock(&self.0.telling) = None;
    }
}

impl Microphones for RoomMicrophones {
    fn users(&self) -> Result<Vec<MicrophoneUser>, String> {
        self.0.looked.fetch_add(1, Ordering::SeqCst);
        Ok(lock(&self.0.apps).clone())
    }

    fn watch(&self, tell: TellUsers) -> Result<Box<dyn Send>, String> {
        tell(self.users()?);
        *lock(&self.0.telling) = Some(tell);
        Ok(Box::new(StopTelling(Arc::clone(&self.0))))
    }

    fn friendly_name(&self, app: &str) -> Option<String> {
        (app != "nameless").then(|| format!("The {app} app"))
    }
}

struct RoomPc(Arc<Room>);

struct Unwatch(Arc<Room>);

impl Drop for Unwatch {
    fn drop(&mut self) {
        *lock(&self.0.watching) = None;
    }
}

impl Pc for RoomPc {
    fn is_locked(&self) -> bool {
        self.0.locked.load(Ordering::SeqCst)
    }

    fn last_input(&self) -> Option<Duration> {
        self.0.asked_for_input.fetch_add(1, Ordering::SeqCst);
        let ago = lock(&self.0.left).map(|(since, before)| since.elapsed() + before);
        Some(ago.unwrap_or_default())
    }

    fn watch(&self, tell: Tell) -> Result<Box<dyn Send>, String> {
        self.0.watched.fetch_add(1, Ordering::SeqCst);
        *lock(&self.0.watching) = Some(tell);
        Ok(Box::new(Unwatch(Arc::clone(&self.0))))
    }

    fn call_app(&self, app: &str) -> CallApp {
        match app {
            "talk" => CallApp::Running(7),
            _ => CallApp::Unknown,
        }
    }
}

struct RoomMicrophone(Arc<Room>);

struct Closer(Arc<Room>, fn(&Room) -> &Mutex<Line>);

impl Drop for Closer {
    fn drop(&mut self) {
        *lock(self.1(&self.0)) = None;
    }
}

/// What the app of a recorded call plays.
struct RoomCall(Arc<Room>, OnCaptures);

impl Input for RoomCall {
    fn open(&mut self, sink: Sink) -> Result<OpenInput, InputError> {
        *lock(&self.0.them) = Some((sink, Instant::now()));
        (self.1)(Captures::App);
        Ok(OpenInput {
            rate: RATE as u32,
            stream: Box::new(Closer(Arc::clone(&self.0), |room| &room.them)),
        })
    }

    fn silence_is_real(&self) -> bool {
        true
    }
}

impl Input for RoomMicrophone {
    fn open(&mut self, sink: Sink) -> Result<OpenInput, InputError> {
        self.0.opened.fetch_add(1, Ordering::SeqCst);
        if self.0.unplugged.load(Ordering::SeqCst) {
            return Err(InputError("It is unplugged.".into()));
        }
        *lock(&self.0.open) = Some((sink, Instant::now()));
        Ok(OpenInput {
            rate: RATE as u32,
            stream: Box::new(Closer(Arc::clone(&self.0), |room| &room.open)),
        })
    }

    fn muted(&self) -> Option<bool> {
        Some(false)
    }
}

/// Loud is a voice.
struct ByLoudness;

impl Scorer for ByLoudness {
    fn score(&mut self, window: &[f32; WINDOW]) -> f32 {
        let loud = window.iter().any(|sample| sample.abs() > 0.05);
        if loud {
            0.9
        } else {
            0.05
        }
    }

    fn reset(&mut self) {}
}

/// Every phrase has words of its own, to be found on the disk.
fn words(before: usize) -> String {
    format!("said in the room as number {before}.")
}

struct RoomSpeech(Arc<Room>);

impl Speech for RoomSpeech {
    fn transcribe(&self, _: &Phrase<'_>, stop: &Stop) -> Result<Said, NoText> {
        if stop.asked() {
            return Err(NoText::NotNow);
        }
        let before = self.0.transcribed.fetch_add(1, Ordering::SeqCst);
        let says = lock(&self.0.says).take();
        Ok(Said::Text(says.unwrap_or_else(|| words(before))))
    }

    fn step_aside(&self) {}
}

impl RoomText for RoomSpeech {
    fn blocker(&self) -> Option<String> {
        lock(&self.0.no_model).clone()
    }

    fn prepare(&self) {
        self.0.prepared.fetch_add(1, Ordering::SeqCst);
    }

    fn text(&self, sentence: &scribe_ambient::audio::Sentence) -> Result<Said, NoText> {
        assert!(!self.0.is_open(), "the microphone is still open");
        // Only this one thread counts it down.
        let not_now = self.0.not_now.load(Ordering::SeqCst);
        if not_now > 0 {
            self.0.not_now.store(not_now - 1, Ordering::SeqCst);
            return Err(NoText::NotNow);
        }
        self.transcribe(
            &Phrase {
                samples: &sentence.samples,
                voice: sentence.voice,
            },
            &Stop::default(),
        )
    }
}

impl Room {
    fn devices(self: &Arc<Self>) -> Devices {
        let (microphone, detector) = (Arc::clone(self), Arc::clone(self));
        let them = Arc::clone(self);
        Devices {
            microphone: Arc::new(move || Box::new(RoomMicrophone(Arc::clone(&microphone)))),
            call_sound: Some(Arc::new(move |told| {
                Box::new(RoomCall(Arc::clone(&them), told))
            })),
            load_voice_detector: Arc::new(move || {
                detector.loaded.fetch_add(1, Ordering::SeqCst);
                Ok(Box::new(|| Box::new(ByLoudness)))
            }),
            speech: Arc::new(RoomSpeech(Arc::clone(self))),
            room_text: Arc::new(RoomSpeech(Arc::clone(self))),
            pc: Arc::new(RoomPc(Arc::clone(self))),
            microphones: Arc::new(RoomMicrophones(Arc::clone(self))),
        }
    }

    /// Another app opens the microphone, and that is told.
    fn app_opens(&self, app: &str) {
        self.app_opened(app, Duration::ZERO);
    }

    /// It opened it that long ago.
    fn app_opened(&self, app: &str, ago: Duration) {
        lock(&self.apps).push(MicrophoneUser {
            app: app.into(),
            name: app.into(),
            since: Time(Utc::now().timestamp_micros() - ago.as_micros() as i64),
        });
        self.tell_users();
    }

    fn app_closes(&self, app: &str) {
        lock(&self.apps).retain(|user| user.app != app);
        self.tell_users();
    }

    fn tell_users(&self) {
        let (tell, users) = (lock(&self.telling).clone(), lock(&self.apps).clone());
        if let Some(tell) = tell {
            tell(users);
        }
    }

    /// The PC tells of it, and goes on when that is done.
    fn tell(&self, event: PcEvent) {
        let tell = lock(&self.watching).clone();
        tell.expect("somebody is told")(event);
    }

    fn opened(&self) -> usize {
        self.opened.load(Ordering::SeqCst)
    }

    fn is_open(&self) -> bool {
        lock(&self.open).is_some()
    }

    /// Sound in the room, as long as it takes. It was quiet since the last.
    /// Nobody on a call says anything.
    fn sounds(&self, loud: bool, seconds: f64) {
        self.both_sound([loud, false], seconds);
    }

    /// Sound in the room, and from the app of a recorded call.
    fn both_sound(&self, loud: [bool; 2], seconds: f64) {
        let are_heard = |loud: [bool; 2]| {
            self.is_heard(loud[0]);
            Self::up_to_now(&self.them, loud[1]);
        };
        are_heard([false; 2]);
        let over = Instant::now() + Duration::from_secs_f64(seconds);
        while Instant::now() < over {
            thread::sleep(Duration::from_millis(10));
            are_heard(loud);
        }
    }

    fn is_heard(&self, loud: bool) {
        Self::up_to_now(&self.open, loud);
    }

    /// Everything up to now, however long a sleep took: a microphone that
    /// falls behind the clock has lost sound, and that ends a phrase.
    fn up_to_now(line: &Mutex<Line>, loud: bool) {
        const PIECE: Duration = Duration::from_millis(10);
        let level = if loud { 0.3 } else { 0.001 };
        let now = Instant::now();
        loop {
            let (sink, until) = match &mut *lock(line) {
                Some((sink, until)) if *until + PIECE <= now => {
                    *until += PIECE;
                    (sink.clone(), *until)
                }
                _ => return,
            };
            let sound = (0..RATE / 100).map(|at| if at % 2 == 0 { level } else { -level });
            sink.sound(sound.collect(), until.elapsed());
        }
    }
}

struct Bench {
    test: TestCore,
    room: Arc<Room>,
}

impl Bench {
    /// Dictation records from a clip, and pastes nothing.
    fn new() -> Self {
        let test = TestCore::with_real_dictation();
        let backend = test.core.backend();
        let clip = test.dir.path().join("microphone.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: RATE as u32,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&clip, spec).unwrap();
        for at in 0..RATE * 30 {
            let tone = (at as f32 * 220.0 * std::f32::consts::TAU / RATE as f32).sin() * 0.3;
            writer.write_sample((tone * 32_767.0) as i16).unwrap();
        }
        writer.finalize().unwrap();
        backend.audio().unwrap().test_clip = Some(clip);
        let model = crate::models::catalog_model(crate::models::DEFAULT_MODEL_ID).unwrap();
        let models = crate::model_manager::models_dir(test.core.host().as_ref());
        fs::create_dir_all(&models).unwrap();
        fs::write(models.join(model.filename), b"not a model").unwrap();
        *backend.test_voice_detector.lock().unwrap() = Some(Ok(Duration::from_secs(1)));
        let bench = Self {
            test,
            room: Arc::default(),
        };
        bench.change_settings(|settings| {
            settings.output_mode = crate::settings::OutputMode::SaveOnly;
            settings.incremental_transcription_enabled = false;
        });
        bench
    }

    fn core(&self) -> &Core {
        &self.test.core
    }

    fn change_settings(&self, change: impl FnOnce(&mut AppSettings)) {
        let db = self.core().backend().db().unwrap();
        let mut settings = db.get_settings().unwrap();
        change(&mut settings);
        db.save_settings(&settings).unwrap();
    }

    fn folder(&self) -> PathBuf {
        super::folder(self.core().paths())
    }

    fn status(&self) -> AppStatus {
        self.core().backend().app_state().unwrap().status().clone()
    }

    /// Starts a dictation and gives its session.
    fn start(&self, intent: Intent) -> String {
        submit(self.core(), intent);
        until("it records", || self.status() == AppStatus::Recording);
        let audio = self.core().backend().audio().unwrap();
        audio.active_session_id().unwrap().to_string()
    }

    fn end(&self, intent: Intent) {
        submit(self.core(), intent);
        until("it is done", || {
            !matches!(
                self.status(),
                AppStatus::Recording | AppStatus::Stopping | AppStatus::Transcribing
            ) && !self.core().dictation_worker().has_work()
        });
    }

    /// A dictation of `text`, meanwhile doing something.
    fn dictate(&self, intent: Intent, text: &str, meanwhile: impl FnOnce(&str)) -> String {
        let session = self.start(intent);
        self.core()
            .backend()
            .incremental()
            .insert_finished(&session, text);
        thread::sleep(Duration::from_millis(500));
        meanwhile(&session);
        self.end(Intent::Toggle);
        session
    }

    fn listen(&self) {
        self.change_settings(|settings| settings.listening_set_up = true);
        let listening = self.core().listening();
        listening.start_with(self.core(), self.room.devices());
        until("the engine is open", || listening.status().is_some());
    }

    fn timeline(&self) -> Timeline {
        read(&self.folder())
    }

    /// The text of the newest dictation in History.
    fn last_text(&self) -> String {
        let db = self.core().backend().db().unwrap();
        db.get_last_transcript().unwrap().unwrap().text
    }
}

fn read(folder: &Path) -> Timeline {
    let store = AmbientStore::open(folder).unwrap();
    let tomorrow = Utc::now() + chrono::Duration::days(1);
    store.read(DateTime::UNIX_EPOCH, tomorrow).unwrap()
}

#[track_caller]
fn until(what: &str, done: impl Fn() -> bool) {
    let patience = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < patience, "never: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// Everybody, today: a start, a dictation, a changed microphone, the key and a
/// quit leave no trace of listening. In a process of its own, so that every
/// thread there is belongs to it.
#[test]
fn without_the_setup_nothing_of_it_exists() {
    const ALONE: &str = "SCRIBE_TEST_LISTENING_ALONE";
    if std::env::var_os(ALONE).is_none() {
        let name = "ambient::tests::without_the_setup_nothing_of_it_exists";
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture", "--test-threads=1"])
            .env(ALONE, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{stderr}"
        );
        return;
    }
    let bench = Bench::new();
    let core = bench.core();
    let nothing = |when: &str| {
        assert!(!bench.folder().exists(), "{when}: a folder");
        assert!(lock(&core.listening().0).open.is_none(), "{when}: open");
        assert!(core.listening().status().is_none(), "{when}: a status");
        assert!(!core.backend().reports().listened_to(), "{when}: reports");
        let room = &bench.room;
        for count in [
            &room.opened,
            &room.loaded,
            &room.watched,
            &room.looked,
            &room.asked_for_input,
        ] {
            assert_eq!(count.load(Ordering::SeqCst), 0, "{when}: devices");
        }
        #[cfg(target_os = "linux")]
        for task in fs::read_dir("/proc/self/task").unwrap().flatten() {
            let name = fs::read_to_string(task.path().join("comm")).unwrap_or_default();
            // The test's own thread has the test's name.
            let own = name.trim_end().starts_with("ambient::");
            assert!(own || !name.contains("ambient"), "{when}: thread {name}");
        }
    };
    core.listening().start_with(core, bench.room.devices());
    nothing("after the start");
    bench.dictate(Intent::Toggle, "Turn left at the light.", |_| {
        nothing("while dictating");
    });
    assert_eq!(bench.last_text(), "Turn left at the light.");
    let patch = serde_json::json!({ "selectedMicId": "another" });
    crate::settings_store::patch_settings_now(core, patch.as_object().unwrap()).unwrap();
    core.listening().toggle();
    nothing("after a dictation, a setting and the key");

    // An app that can't record calls, whatever the setting says; then one that
    // can, and the user doesn't want it.
    let set = |patch: serde_json::Value| {
        crate::settings_store::patch_settings_now(core, patch.as_object().unwrap()).unwrap();
    };
    set(serde_json::json!({ "callsAsk": true }));
    nothing("with calls in an app that can't");
    set(serde_json::json!({ "callsAsk": false }));
    bench.test.host.record_calls();
    core.listening().start_with(core, bench.room.devices());
    bench.dictate(Intent::Toggle, "Turn right at the oak.", |_| {
        bench.room.app_opened("talk", Duration::from_secs(10));
        core.listening().someone_is_here();
        nothing("during a call nobody asks about");
    });
    set(serde_json::json!({ "selectedMicId": "a third" }));
    nothing("without calls in an app that can");
    assert_eq!(core.listening().calls(), on_calls::Calls::default());
    assert_eq!(core.listening().calls_state(), CallsState::Off);
    let events = bench.test.host.events();
    let of_it = |event: &crate::events::CoreEvent| {
        use crate::events::CoreEvent;
        matches!(event, CoreEvent::Listening(_) | CoreEvent::Calls(_))
    };
    assert!(!events.iter().any(of_it), "the shell was told something");
    core.shutdown();
    nothing("after the quit");
}

/// Every way a recording can end is reported, in order, with what became of
/// it.
#[test]
fn every_ending_is_reported_in_order() {
    let bench = Bench::new();
    let core = bench.core();
    let backend = core.backend();
    let (_, reports) = backend.reports().connect();
    let scribe = scribe(&bench);
    // What the reports since the last call say, all of them of `session`.
    let told = |session: &str| {
        let mut last = Time(0);
        let mut told = Vec::new();
        for report in reports.try_iter() {
            let (name, said) = match report {
                Report::Began { session, at } => {
                    last = at;
                    (session, "began".to_string())
                }
                Report::Ended { session, at } => {
                    assert!(at >= last, "it ended before it began");
                    (session, "ended".to_string())
                }
                Report::Settled { session } => {
                    let became = match scribe.dictation(&session) {
                        Dictated::Underway => "underway".to_string(),
                        Dictated::Gone => "gone".to_string(),
                        Dictated::Saved(saved) => {
                            assert!(saved.started_at.to_utc() <= saved.ended_at);
                            format!("{:?}: {}", saved.saved_as, saved.text)
                        }
                    };
                    (session, became)
                }
            };
            assert_eq!(name.split('@').next(), Some(session));
            told.push(said);
        }
        told
    };

    let session = bench.dictate(Intent::Toggle, "One.", |_| {});
    assert_eq!(told(&session), ["began", "ended", "Text: One."]);
    let session = bench.dictate(Intent::ToggleNote, "Two.", |_| {});
    assert_eq!(told(&session), ["began", "ended", "Note: Two."]);
    // The output step marks it; a test pastes nothing (`pasted_as_audio`).
    let session = bench.dictate(Intent::Toggle, "Three.", |session| {
        backend.reports().pasted_audio(session);
    });
    assert_eq!(told(&session), ["began", "ended", "Audio: Three."]);

    let gone = ["began", "ended", "gone"];
    let session = bench.start(Intent::Toggle);
    thread::sleep(Duration::from_millis(400));
    bench.end(Intent::Cancel);
    assert_eq!(told(&session), gone, "cancelled");

    bench.change_settings(|settings| settings.min_recording_ms = 5_000);
    let session = bench.start(Intent::Toggle);
    bench.end(Intent::Toggle);
    assert_eq!(told(&session), gone, "too short");
    bench.change_settings(|settings| settings.min_recording_ms = 300);

    // No speech engine: the transcription fails.
    let session = bench.start(Intent::Toggle);
    thread::sleep(Duration::from_millis(500));
    bench.end(Intent::Toggle);
    assert_eq!(told(&session), gone, "failed");

    // The thread that records dies, and no window is ever told of a stop.
    let stops = || {
        let events = bench.test.host.events();
        let stops = events
            .iter()
            .filter(|event| event.name() == "audio://recording-stopped");
        stops.count()
    };
    let before = stops();
    let session = bench.start(Intent::Toggle);
    backend.audio().unwrap().kill_worker();
    bench.end(Intent::Toggle);
    assert_eq!(told(&session), gone, "the worker died");
    assert_eq!(stops(), before);

    // Nothing heard, and "Transcribe anyway" later, under a session of its
    // own that was never announced. The time is that of the recording.
    *backend.test_voice_detector.lock().unwrap() = Some(Ok(Duration::ZERO));
    let from = Utc::now();
    let session = bench.dictate(Intent::Toggle, "Thank you.", |_| {});
    let to = Utc::now();
    assert_eq!(told(&session), gone, "nothing heard");
    thread::sleep(Duration::from_millis(50));
    let later = format!("{}later", crate::recording_file::COPY_PREFIX);
    backend.incremental().insert_finished(&later, "Four.");
    crate::dictation::transcribe_nothing_heard_as(core, later.clone()).unwrap();
    assert_eq!(told(&later), ["Text: Four."]);
    let Dictated::Saved(anyway) = scribe.dictation(&later) else {
        panic!("it was saved");
    };
    assert!(anyway.started_at >= from && anyway.ended_at <= to);

    // With History off there is no entry it could belong to.
    *backend.test_voice_detector.lock().unwrap() = Some(Ok(Duration::from_secs(1)));
    bench.change_settings(|settings| settings.history_enabled = false);
    let session = bench.dictate(Intent::Toggle, "Five.", |_| {});
    assert_eq!(told(&session), gone, "History is off");
    bench.change_settings(|settings| settings.history_enabled = true);

    // Testing the microphone is no dictation.
    crate::audio::record_test_clip(core, Some(400)).unwrap();
    assert!(reports.is_empty());

    // Scribe quits in the middle.
    let session = bench.start(Intent::Toggle);
    core.shutdown();
    assert_eq!(told(&session), gone, "discarded at the quit");
}

fn scribe(bench: &Bench) -> Scribe {
    let devices = bench.room.devices();
    Scribe {
        host: bench.core().host().clone(),
        backend: bench.core().backend().clone(),
        set_up: Arc::new(AtomicBool::new(true)),
        asks_about_calls: Arc::default(),
        microphone: devices.microphone,
        call_sound: devices.call_sound,
        voice_detector: Box::new(|| Box::new(ByLoudness)),
        look: watch::look(true, false).0,
        pc: devices.pc,
        keep: Arc::new(Mutex::new(app::keep(&AppSettings::default()))),
    }
}

/// The process of a call's app can be found. Calls can't be recorded yet.
#[test]
fn the_pc_says_which_process_a_call_app_is() {
    let bench = Bench::new();
    let scribe = scribe(&bench);
    assert_eq!(scribe.call_app("talk"), CallApp::Running(7));
    assert_eq!(scribe.call_app("other"), CallApp::Unknown);
    assert!(!scribe.records_calls());
    bench.core().shutdown();
}

/// After a crash nothing is left of the session but its name, and that finds
/// the dictation, if it was saved.
#[test]
fn the_name_of_a_recording_finds_it_after_a_crash() {
    let bench = Bench::new();
    let backend = bench.core().backend();
    let (_, reports) = backend.reports().connect();
    let began = || {
        let mut names = reports.try_iter().filter_map(|report| match report {
            Report::Began { session, .. } => Some(session),
            _ => None,
        });
        names.next().expect("it began")
    };
    bench.dictate(Intent::ToggleNote, "Before the crash.", |_| {});
    let saved = began();
    let _ = reports.try_iter().count();
    bench.start(Intent::Toggle);
    bench.end(Intent::Cancel);
    let lost = began();

    // Another run knows neither.
    let _reports = backend.reports().connect();
    let scribe = scribe(&bench);
    let Dictated::Saved(found) = scribe.dictation(&saved) else {
        panic!("it is in History");
    };
    assert_eq!(found.text, "Before the crash.");
    assert_eq!(found.saved_as, SavedAs::Note);
    assert!(matches!(scribe.dictation(&lost), Dictated::Gone));
    assert!(matches!(scribe.dictation("without-a-time"), Dictated::Gone));
    bench.core().shutdown();
}

/// Set up: it listens beside dictation, and what was said ends up once, as a
/// dictation or as talk, also when Scribe quits in the middle of one.
#[test]
fn it_listens_beside_dictation_and_closes_with_scribe() {
    let bench = Bench::new();
    bench.listen();
    let core = bench.core();
    let listening = core.listening();
    let (turned, answers) = unbounded();
    listening.order(move |engine| turned.send(engine.toggle().unwrap()).unwrap());
    let patience = Duration::from_secs(10);
    assert_eq!(answers.recv_timeout(patience), Ok(Turned::On));
    until("it listens", || {
        bench.room.sounds(false, 0.05);
        listening.status() == Some(Status::Listening)
    });

    // Talk, then a dictation of what the room hears too.
    bench.room.sounds(true, 1.0);
    bench.room.sounds(false, 1.5);
    until("the text of the talk", || {
        bench.room.sounds(false, 0.05);
        bench.room.transcribed.load(Ordering::SeqCst) == 1
    });
    bench.dictate(Intent::Toggle, "Dictated.", |_| {
        bench.room.sounds(true, 1.0);
    });
    until("the dictation is there", || {
        bench.room.sounds(false, 0.05);
        bench.timeline().dictations.len() == 1
    });
    let day = bench.timeline();
    assert_eq!(day.dictations[0].text, "Dictated.");
    let last = core.backend().db().unwrap().get_last_transcript().unwrap();
    assert_eq!(day.dictations[0].history_id, last.unwrap().id);
    assert_eq!(
        day.phrases.len(),
        1,
        "what was dictated is not talk as well: {day:#?}"
    );

    // One that is discarded is ordinary talk.
    let said = bench.room.transcribed.load(Ordering::SeqCst);
    bench.start(Intent::Toggle);
    bench.room.sounds(true, 1.0);
    bench.end(Intent::Cancel);
    until("the talk of the discarded one", || {
        bench.room.sounds(false, 0.05);
        bench.room.transcribed.load(Ordering::SeqCst) > said
    });
    assert_eq!(bench.timeline().dictations.len(), 1);

    // Another microphone, chosen in Settings.
    let opened = bench.room.opened.load(Ordering::SeqCst);
    let patch = serde_json::json!({ "selectedMicId": "another" });
    crate::settings_store::patch_settings_now(core, patch.as_object().unwrap()).unwrap();
    until("the microphone is opened again", || {
        bench.room.sounds(false, 0.05);
        bench.room.opened.load(Ordering::SeqCst) > opened
    });

    // Scribe quits while the user dictates.
    bench.start(Intent::Toggle);
    bench.room.sounds(true, 0.8);
    let phrases = bench.timeline().phrases.len();
    let quit = Instant::now();
    core.shutdown();
    assert!(
        quit.elapsed() < Duration::from_secs(4),
        "{:?}",
        quit.elapsed()
    );
    assert!(lock(&bench.room.open).is_none(), "the microphone is closed");
    assert!(listening.status().is_none());

    // The next start: nothing waits for a dictation that will never come.
    let folder = bench.folder();
    let Bench { test, room } = bench;
    let TestCore { core, dir, .. } = test;
    drop(core);
    let test = TestCore::with_note_sync_in(dir, NoteSyncWorker::spawn);
    let core = &test.core;
    core.listening().start_with(core, room.devices());
    until("the engine is open", || core.listening().status().is_some());
    until("the last talk is there", || {
        read(&folder).phrases.len() > phrases
    });
    assert_eq!(read(&folder).dictations.len(), 1);
    let store = AmbientStore::open(&folder).unwrap();
    assert!(store.held().unwrap().is_empty());
    core.shutdown();
}

/// Both keys, from the setup that takes them and the press Windows reports to
/// the microphone and the window, during a dictation too.
#[test]
fn the_keys_come_with_the_setup_turn_it_on_and_off_and_ask_before_they_delete() {
    let bench = Bench::new();
    let core = bench.core();
    bench.test.host.listen_all_day();
    let hotkeys = HotkeySettings {
        toggle_listening: Some("Ctrl+Alt+L".into()),
        delete_last_minutes: Some("Ctrl+Alt+Backspace".into()),
        ..HotkeySettings::default()
    };
    bench.change_settings(|settings| settings.hotkeys = hotkeys.clone());
    crate::hotkeys::setup(core, &hotkeys, false).unwrap();
    let press = |keys: &str| {
        let key: HotKey = keys.parse().unwrap();
        assert!(core.host().is_shortcut_registered(key), "{keys}");
        for state in [HotKeyState::Pressed, HotKeyState::Released] {
            let id = key.id();
            crate::hotkeys::handle_shortcut(core, &key, GlobalHotKeyEvent { id, state });
        }
    };

    let windows = || {
        let calls = bench.test.host.calls().into_iter();
        let routes = calls.filter_map(|call| match call {
            HostCall::OpenDashboard(route) => Some(route.unwrap_or_default()),
            _ => None,
        });
        routes.collect::<Vec<_>>()
    };

    // Before the setup the keys are other apps'. It takes them as it ends.
    core.listening().start_with(core, bench.room.devices());
    for keys in ["Ctrl+Alt+L", "Ctrl+Alt+Backspace"] {
        assert!(!core.host().is_shortcut_registered(keys.parse().unwrap()));
    }
    let setup = Setup {
        everyone_agrees: true,
        saves_audio: true,
        keep_days: None,
    };
    core.listening().finish_setup(core, setup).unwrap();
    until("the engine is on", || core.listening().status().is_some());
    until("the microphone is open", || bench.room.is_open());
    press("Ctrl+Alt+L");
    until("the key turned it off", || !bench.room.is_open());
    press("Ctrl+Alt+L");
    until("it listens", || {
        bench.room.sounds(false, 0.05);
        core.listening().status() == Some(Status::Listening)
    });
    bench.room.sounds(true, 1.0);
    until("the talk is there", || {
        bench.room.sounds(false, 0.05);
        bench.timeline().phrases.len() == 1
    });
    // Only the window's question can delete.
    press("Ctrl+Alt+Backspace");
    assert_eq!(windows(), [pages::DELETE_LAST_ROUTE]);
    a_moment();
    assert_eq!(bench.timeline().phrases.len(), 1);

    bench.start(Intent::Toggle);
    press("Ctrl+Alt+L");
    until("the microphone is closed", || !bench.room.is_open());
    assert_eq!(
        core.listening().status(),
        Some(Status::Paused { until: None })
    );
    assert_eq!(bench.status(), AppStatus::Recording, "dictation goes on");
    bench.end(Intent::Cancel);
    assert_eq!(windows(), [pages::DELETE_LAST_ROUTE]);

    // Taken back, it is off and both are let go of. A press that was on its
    // way opens the setup.
    let patch = serde_json::json!({ "listeningSetUp": false });
    crate::settings_store::patch_settings_now(core, patch.as_object().unwrap()).unwrap();
    for keys in ["Ctrl+Alt+L", "Ctrl+Alt+Backspace"] {
        assert!(!core.host().is_shortcut_registered(keys.parse().unwrap()));
    }
    core.listening().toggle();
    until("the setup is opened", || {
        windows() == [pages::DELETE_LAST_ROUTE, pages::SET_UP_ROUTE]
    });
    assert!(!bench.room.is_open());
    core.shutdown();
}

/// Turns it on and waits until the microphone is open.
fn turn_on(bench: &Bench) {
    bench.listen();
    bench.core().listening().toggle();
    until("the microphone is open", || bench.room.is_open());
}

/// Into the log of a run that passes too, where `println!` is kept back: how
/// long sleep has to wait is a number to watch.
fn measured(what: &str, took: Duration) {
    let mut log = std::io::stderr();
    let _ = writeln!(log, "measured: {what} after {took:?}");
    assert!(took < Duration::from_secs(1), "{what}: {took:?}");
}

/// Long enough for what must not happen to have happened.
fn a_moment() {
    thread::sleep(Duration::from_millis(400));
}

const OUT_AND_BACK: [(PcEvent, PcEvent); 3] = [
    (PcEvent::Locked, PcEvent::Unlocked),
    (PcEvent::UserLeft, PcEvent::UserBack),
    (PcEvent::Sleeps, PcEvent::Woke),
];

#[test]
fn the_lock_and_sleep_close_the_microphone_until_they_are_over() {
    let bench = Bench::new();
    turn_on(&bench);
    let (room, listening) = (&bench.room, bench.core().listening());
    for (out, back) in OUT_AND_BACK {
        room.tell(out);
        if out == PcEvent::Sleeps {
            assert!(!room.is_open(), "Windows sleeps now");
        }
        until("it is closed", || !room.is_open());
        room.tell(back);
        until("it is open again", || room.is_open());
    }

    // Woken at the lock screen, which the PC may say before or after.
    let away = Some(Status::Away(Away::Locked));
    for events in [
        [PcEvent::Sleeps, PcEvent::Locked, PcEvent::Woke],
        [PcEvent::Locked, PcEvent::Sleeps, PcEvent::Woke],
    ] {
        let opened = room.opened();
        events.into_iter().for_each(|event| room.tell(event));
        until("it is away", || listening.status() == away);
        a_moment();
        assert_eq!(room.opened(), opened, "{events:?}");
        // Another user came and went: it is still locked.
        room.tell(PcEvent::UserLeft);
        room.tell(PcEvent::UserBack);
        a_moment();
        assert_eq!(room.opened(), opened);
        room.tell(PcEvent::Unlocked);
        until("it is open again", || room.is_open());
    }

    // The screen alone pauses nothing, and somebody is at the PC.
    let opened = room.opened();
    room.tell(PcEvent::ScreenOff);
    a_moment();
    room.tell(PcEvent::ScreenOn);
    a_moment();
    assert!(room.is_open() && room.opened() == opened);
    assert_eq!(listening.question(), None);

    bench.core().shutdown();
    assert!(lock(&room.watching).is_none(), "nobody is told any more");
    assert_eq!(room.watched.load(Ordering::SeqCst), 1);
}

#[test]
fn paused_stays_paused_over_a_lock_and_sleep() {
    let bench = Bench::new();
    turn_on(&bench);
    let (room, listening) = (&bench.room, bench.core().listening());
    let paused = Some(Status::Paused { until: None });
    listening.toggle();
    until("it is paused", || listening.status() == paused);
    let opened = room.opened();
    for (out, back) in OUT_AND_BACK {
        room.tell(out);
        a_moment();
        room.tell(back);
        a_moment();
        assert_eq!(listening.status(), paused, "{back:?}");
    }
    assert_eq!(room.opened(), opened);

    // Paused with the key while it is locked: the same.
    listening.toggle();
    until("it is open", || room.is_open());
    room.tell(PcEvent::Locked);
    until("it is closed", || !room.is_open());
    listening.toggle();
    until("it is paused", || listening.status() == paused);
    let opened = room.opened();
    room.tell(PcEvent::Unlocked);
    a_moment();
    assert_eq!((listening.status(), room.opened()), (paused, opened));
    bench.core().shutdown();
}

/// What the user asked before may take long; the PC does not wait for it.
#[test]
fn sleep_and_the_lock_wait_for_no_order() {
    let bench = Bench::new();
    turn_on(&bench);
    let (room, listening) = (&bench.room, bench.core().listening());
    let (go_on, held) = unbounded::<()>();
    listening.order(move |_| {
        let _ = held.recv();
    });
    listening.toggle();
    let from = Instant::now();
    room.tell(PcEvent::Sleeps);
    let took = from.elapsed();
    assert!(!room.is_open());
    measured("ready for sleep, behind a slow order,", took);
    room.tell(PcEvent::Woke);
    until("it is open again", || room.is_open());
    room.tell(PcEvent::Locked);
    until("it is closed", || !room.is_open());
    room.tell(PcEvent::Unlocked);
    until("it is open again", || room.is_open());
    // Then the order's turn comes, and that of the key after it.
    drop(go_on);
    until("the key is done", || {
        listening.status() == Some(Status::Paused { until: None })
    });
    bench.core().shutdown();
}

/// The worst order: the key, held up by a database somebody else writes to.
/// Listening is about to be on, and the PC goes to sleep.
#[test]
fn a_key_that_hangs_opens_nothing_on_a_sleeping_pc() {
    let bench = Bench::new();
    turn_on(&bench);
    let (room, listening) = (&bench.room, bench.core().listening());
    let writer = rusqlite::Connection::open(bench.folder().join("ambient.sqlite3")).unwrap();
    let hold = || {
        writer.busy_timeout(Duration::from_secs(5)).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    };

    // On, and it can't write down what it heard: closed at once all the same.
    hold();
    thread::scope(|scope| {
        let from = Instant::now();
        scope.spawn(|| room.tell(PcEvent::Sleeps));
        until("it is closed", || !room.is_open());
        measured("closed, with the database held,", from.elapsed());
        writer.execute_batch("COMMIT").unwrap();
    });
    room.tell(PcEvent::Woke);
    until("it is open again", || room.is_open());

    listening.toggle();
    until("it is paused", || {
        listening.status() == Some(Status::Paused { until: None })
    });
    a_moment();
    let opened = room.opened();
    hold();
    listening.toggle();
    thread::sleep(Duration::from_millis(100));
    thread::scope(|scope| {
        scope.spawn(|| room.tell(PcEvent::Sleeps));
        thread::sleep(Duration::from_millis(100));
        writer.execute_batch("COMMIT").unwrap();
    });
    a_moment();
    assert_eq!(room.opened(), opened, "it sleeps");
    room.tell(PcEvent::Woke);
    until("it is open, as asked", || room.is_open());
    bench.core().shutdown();
}

/// A Scribe that can't be told of the lock does not listen at all.
#[test]
fn without_the_pcs_word_it_does_not_listen() {
    struct Silent;

    impl Pc for Silent {
        fn is_locked(&self) -> bool {
            false
        }

        fn last_input(&self) -> Option<Duration> {
            None
        }

        fn watch(&self, _: Tell) -> Result<Box<dyn Send>, String> {
            Err("no window".into())
        }
    }

    let bench = Bench::new();
    turn_on(&bench);
    let core = bench.core();
    core.shutdown();
    let opened = bench.room.opened();
    let mut devices = bench.room.devices();
    devices.pc = Arc::new(Silent);
    let core = &TestCore::with_note_sync_in(bench.test.dir, NoteSyncWorker::spawn).core;
    core.listening().start_with(core, devices);
    until("it gave up", || !core.backend().reports().listened_to());
    until("the microphone is closed", || !bench.room.is_open());
    // It was on: the engine opened it before the PC was asked.
    assert!(bench.room.opened() <= opened + 1);
    assert!(core.listening().status().is_none());
    core.shutdown();
}

/// Only when Settings leaves the choice to Windows.
#[test]
fn a_new_default_microphone_is_taken_when_it_is_the_one_in_use() {
    let bench = Bench::new();
    turn_on(&bench);
    let room = &bench.room;
    let opened = room.opened();
    room.tell(PcEvent::NewDefaultMicrophone);
    until("the new one is open", || {
        room.is_open() && room.opened() == opened + 1
    });
    let choose = |microphone: serde_json::Value| {
        let patch = serde_json::json!({ "selectedMicId": microphone });
        crate::settings_store::patch_settings_now(bench.core(), patch.as_object().unwrap())
            .unwrap();
    };
    choose("another".into());
    until("the chosen one is open", || {
        room.is_open() && room.opened() == opened + 2
    });
    room.tell(PcEvent::NewDefaultMicrophone);
    a_moment();
    assert_eq!(room.opened(), opened + 2);
    bench.core().shutdown();
}

/// Windows starts the apps again after an update, on a locked PC.
#[test]
fn a_start_on_a_locked_pc_waits_for_the_unlock() {
    let bench = Bench::new();
    bench.room.locked.store(true, Ordering::SeqCst);
    bench.listen();
    let listening = bench.core().listening();
    listening.toggle();
    until("it is away", || {
        listening.status() == Some(Status::Away(Away::Locked))
    });
    a_moment();
    assert_eq!(bench.room.opened(), 0);
    bench.room.tell(PcEvent::Unlocked);
    until("the microphone is open", || bench.room.is_open());
    bench.core().shutdown();
}

/// With the real window: Windows' own messages, sent as Windows sends them.
#[cfg(windows)]
#[test]
fn windows_messages_close_the_microphone_and_open_it_again() {
    use crate::platform::Watch;
    use windows::Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::WindowsAndMessaging::{
            SendMessageW, PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND, WM_POWERBROADCAST,
            WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
        },
    };

    struct RealPc(Arc<Mutex<isize>>);

    impl Pc for RealPc {
        fn is_locked(&self) -> bool {
            false
        }

        /// Nobody touches a runner.
        fn last_input(&self) -> Option<Duration> {
            Some(Duration::ZERO)
        }

        fn watch(&self, tell: Tell) -> Result<Box<dyn Send>, String> {
            let watch = Watch::start(tell)?;
            *lock(&self.0) = watch.window();
            Ok(Box::new(watch))
        }
    }

    let bench = Bench::new();
    let window: Arc<Mutex<isize>> = Arc::default();
    bench.change_settings(|settings| settings.listening_set_up = true);
    let mut devices = bench.room.devices();
    devices.pc = Arc::new(RealPc(Arc::clone(&window)));
    let listening = bench.core().listening();
    listening.start_with(bench.core(), devices);
    until("the engine is open", || listening.status().is_some());
    let window = *lock(&window);
    let send = |message, what: u32| {
        let window = HWND(window as *mut _);
        // SAFETY: the window is there until the shutdown below.
        unsafe { SendMessageW(window, message, WPARAM(what as usize), LPARAM(0)) };
    };
    // A runner may count as locked.
    send(WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK);
    listening.toggle();
    until("the microphone is open", || bench.room.is_open());

    let from = Instant::now();
    send(WM_POWERBROADCAST, PBT_APMSUSPEND);
    let took = from.elapsed();
    assert!(!bench.room.is_open(), "closed when Windows goes on");
    measured("Windows may sleep", took);
    send(WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC);
    send(WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK);
    until("it is open again", || bench.room.is_open());
    send(WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK);
    until("it is closed", || !bench.room.is_open());
    send(WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK);
    until("it is open again", || bench.room.is_open());
    bench.core().shutdown();
    assert!(!bench.room.is_open());
}

/// The setup can be completed while Scribe runs.
#[test]
fn completing_the_setup_opens_the_engine() {
    let bench = Bench::new();
    let core = bench.core();
    core.listening().start_with(core, bench.room.devices());
    assert!(!bench.folder().exists());
    let patch = serde_json::json!({ "listeningSetUp": true });
    crate::settings_store::patch_settings_now(core, patch.as_object().unwrap()).unwrap();
    until("the engine is open", || core.listening().status().is_some());
    assert_eq!(core.listening().status(), Some(Status::Off));
    assert_eq!(bench.room.opened.load(Ordering::SeqCst), 0, "not turned on");
    core.shutdown();
}

/// A broken engine says so once and costs dictation nothing.
#[test]
fn an_engine_that_does_not_open_leaves_dictation_alone() {
    let bench = Bench::new();
    let core = bench.core();
    bench.change_settings(|settings| settings.listening_set_up = true);
    let mut devices = bench.room.devices();
    devices.load_voice_detector = Arc::new(|| Err("no model".into()));
    core.listening().start_with(core, devices);
    until("it gave up", || !core.backend().reports().listened_to());
    core.listening().toggle();
    bench.dictate(Intent::Toggle, "Still here.", |_| {});
    assert_eq!(bench.last_text(), "Still here.");
    assert!(!bench.folder().exists());
    let calls = bench.test.host.calls();
    let notices = calls.iter().filter(|call| {
        matches!(call, crate::host::HostCall::Notify { title, .. }
            if title == "All-day listening couldn't start")
    });
    assert_eq!(notices.count(), 1);
    core.shutdown();
}

/// What keeps it from starting is known, and it can be tried again: what was
/// heard before was there all the time.
#[test]
fn listening_that_could_not_start_says_why_and_can_try_again() {
    struct NoList(Arc<Room>, Arc<AtomicBool>);

    impl Microphones for NoList {
        fn users(&self) -> Result<Vec<MicrophoneUser>, String> {
            match self.1.load(Ordering::SeqCst) {
                true => Err("no list".into()),
                false => RoomMicrophones(Arc::clone(&self.0)).users(),
            }
        }

        fn watch(&self, tell: TellUsers) -> Result<Box<dyn Send>, String> {
            RoomMicrophones(Arc::clone(&self.0)).watch(tell)
        }

        fn friendly_name(&self, _: &str) -> Option<String> {
            None
        }
    }

    let bench = Bench::new();
    let core = bench.core();
    let listening = core.listening();
    assert_eq!(listening.start_state(), StartState::NotSetUp);
    bench.listen();
    assert_eq!(listening.start_state(), StartState::Open);
    listening.turn(true);
    until("the microphone is open", || bench.room.is_open());
    bench.room.sounds(true, 1.0);
    until("it has text", || {
        bench.room.sounds(false, 0.05);
        bench.room.transcribed.load(Ordering::SeqCst) == 1
    });
    let Bench { test, room } = bench;
    test.core.shutdown();
    let TestCore { core, dir, .. } = test;
    drop(core);

    // The next start of Scribe, without the detector's file, then without
    // Windows' list.
    let test = TestCore::with_note_sync_in(dir, NoteSyncWorker::spawn);
    let core = &test.core;
    let listening = core.listening();
    let [no_detector, no_list] = [(); 2].map(|()| Arc::new(AtomicBool::new(true)));
    let mut devices = room.devices();
    devices.microphones = Arc::new(NoList(Arc::clone(&room), Arc::clone(&no_list)));
    let (load, missing) = (devices.load_voice_detector, Arc::clone(&no_detector));
    devices.load_voice_detector = Arc::new(move || match missing.load(Ordering::SeqCst) {
        true => Err("no model".into()),
        false => load(),
    });
    no_list.store(false, Ordering::SeqCst);
    listening.start_with(core, devices);
    let stops_at = |why| {
        until("it gave up", || {
            listening.start_state() == StartState::CannotStart(why)
        });
        assert!(listening.status().is_none() && listening.shown().is_none());
        assert!(!core.backend().reports().listened_to());
    };
    stops_at(CannotStart::VoiceDetector);
    no_list.store(true, Ordering::SeqCst);
    listening.try_again(core);
    stops_at(CannotStart::MicrophoneList);
    let folder = super::folder(core.paths());
    assert_eq!(read(&folder).phrases.len(), 1, "it is on the disk");

    no_list.store(false, Ordering::SeqCst);
    no_detector.store(false, Ordering::SeqCst);
    listening.try_again(core);
    until("it is open", || listening.start_state() == StartState::Open);
    // One that runs is left alone.
    let engine = Arc::as_ptr(&listening.engine().unwrap());
    listening.try_again(core);
    assert_eq!(Arc::as_ptr(&listening.engine().unwrap()), engine);
    let today = chrono::Local::now().date_naive();
    let day = listening.engine().unwrap().read_day(today).unwrap();
    assert_eq!(day.timeline.phrases.len(), 1);
    core.shutdown();
    assert_eq!(listening.start_state(), StartState::NotSetUp);
}
