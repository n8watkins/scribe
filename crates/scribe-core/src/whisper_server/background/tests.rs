//! A phrase and a dictation that want the speech engine at the same time. The
//! engines are stand-ins: a server and a program that take as long as the
//! test says.

use std::{net::TcpListener, sync::mpsc, thread};

use super::*;
use crate::{app_state::AppEvent, db::Database, host::RecordingHost, paths::Paths};

const TEXT: &str = "said in the room";

struct Bench {
    dir: tempfile::TempDir,
    warm: WarmTranscriber,
}

impl Bench {
    /// The settings ask for `model`, which is on disk. Nothing is loaded.
    fn new(model: &str, keep: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (data, cache) = (dir.path().join("data"), dir.path().join("cache"));
        let file = data
            .join("models")
            .join(crate::models::catalog_model(model).unwrap().filename);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, b"not a model").unwrap();
        let db = Database::in_memory().unwrap();
        let mut settings = db.get_settings().unwrap();
        settings.selected_model_id = Some(model.into());
        settings.keep_whisper_loaded = keep;
        settings.keep_parakeet_loaded = keep;
        db.save_settings(&settings).unwrap();
        let paths = Paths::from_parts(data.clone(), cache.clone(), dir.path().into(), None, None);
        let host = Arc::new(RecordingHost::new(paths, crate::host::Flavor::Stable));
        let dirs = crate::data_hygiene::DataDirs {
            data_dir: data.clone(),
            cache_dir: cache.clone(),
        };
        let warm = WarmTranscriber::build(
            Some(host),
            Some(BackendState::new(db, cache.join("recordings"), dirs)),
            data.join("engine-measurements.json"),
            false,
            Duration::from_secs(600),
        );
        lock(&warm.shared.live).selection = Some(Selection::from_settings(&settings));
        Self { dir, warm }
    }

    fn whisper(port: u16) -> Self {
        let bench = Self::new(crate::models::DEFAULT_MODEL_ID, true);
        let mut command = std::process::Command::new(if cfg!(windows) { "ping" } else { "sleep" });
        if cfg!(windows) {
            command.args(["-n", "600", "127.0.0.1"]);
        } else {
            command.arg("600");
        }
        bench.load(|config| {
            EngineProcess::Whisper(ServerProcess {
                child: command.stdout(Stdio::null()).spawn().unwrap(),
                port,
                request_path: "/secret".into(),
                config: config.clone(),
            })
        });
        bench
    }

    /// Answers each request after `seconds`.
    #[cfg(unix)]
    fn parakeet(seconds: &str) -> Self {
        let bench = Self::new(crate::models::PARAKEET_V3_ID, true);
        let program = bench.dir.path().join("sidecar");
        crate::test_script::write(
            &program,
            &format!(
                r#"echo '{{"ready":true}}'
while read request; do sleep {seconds}; echo '{{"ok":true,"text":"{TEXT}"}}'; done"#
            ),
        );
        bench.load(|config| {
            let sidecar = ParakeetProcess::launch_executable(&program, config, 1, &|_| true);
            EngineProcess::Parakeet(sidecar.unwrap())
        });
        bench
    }

    fn load(&self, process: impl FnOnce(&EngineConfig) -> EngineProcess) {
        let shared = &self.warm.shared;
        let config = desired_config(shared, &current_settings(shared).unwrap()).unwrap();
        let mut inner = lock(&self.warm.inner);
        inner
            .slot
            .ensure(&config, |config| Ok::<_, String>(process(config)))
            .unwrap();
    }

    fn file(&self) -> PathBuf {
        self.dir.path().join("phrase.wav")
    }

    fn phrase(&self) -> Result<String, NoText> {
        let text = self
            .warm
            .transcribe_in_background(&[0.1; 16_000], &self.file());
        assert!(!self.file().exists(), "the sound stayed on disk");
        text
    }

    /// Runs a phrase, and `meanwhile` once the engine works on it. Gives its
    /// text, and what `meanwhile` gave.
    fn meanwhile<T>(&self, meanwhile: impl FnOnce() -> T) -> (Result<String, NoText>, T) {
        thread::scope(|scope| {
            let phrase = scope.spawn(|| self.phrase());
            let since = Instant::now();
            while !self.warm.shared.background.working.load(Ordering::SeqCst) {
                assert!(since.elapsed() < Duration::from_secs(10), "never worked");
                thread::sleep(Duration::from_millis(1));
            }
            // The request is on its way by now.
            thread::sleep(Duration::from_millis(100));
            let got = meanwhile();
            (phrase.join().unwrap(), got)
        })
    }

    /// How long a dictation waits for the engine.
    fn dictation_waits(&self) -> Duration {
        let since = Instant::now();
        drop(self.warm.engine());
        since.elapsed()
    }

    fn is_loaded(&self) -> bool {
        lock(&self.warm.inner).slot.is_loaded()
    }

    /// Nothing dictation goes by has changed.
    fn no_trace(&self) {
        let inner = lock(&self.warm.inner);
        assert!(inner.last_used.is_none(), "it counted as use");
        assert!(inner.last_config.is_none());
        assert_eq!(inner.failures.consecutive_failures, 0);
        assert!(inner.failures.server_allowed());
    }

    /// Changes the settings without telling the engine to act on them.
    fn change(&self, change: impl FnOnce(&mut AppSettings)) {
        let backend = self.warm.shared.backend.as_ref().unwrap();
        let db = backend.db().unwrap();
        let mut settings = db.get_settings().unwrap();
        change(&mut settings);
        db.save_settings(&settings).unwrap();
        lock(&self.warm.shared.live).selection = Some(Selection::from_settings(&settings));
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.warm.shutdown();
    }
}

/// A whisper-server that never answers. Says when the caller hung up.
fn silent_server() -> (u16, mpsc::Receiver<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (hung_up, told) = mpsc::channel();
    thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let mut buffer = [0; 4096];
        while matches!(stream.read(&mut buffer), Ok(read) if read > 0) {}
        let _ = hung_up.send(());
    });
    (port, told)
}

fn server() -> crate::test_http::Server {
    crate::test_http::Server::start("200 OK", |_| format!(r#"{{"text":" {TEXT}\n"}}"#))
}

#[test]
fn whisper_gets_the_phrase_as_a_dictation_would_send_it() {
    let server = server();
    let bench = Bench::whisper(server.addr.port());
    assert_eq!(bench.phrase().as_deref(), Ok(TEXT));
    let seen = server.seen();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].starts_with("POST /secret/inference HTTP/1.1\r\n"));
    for part in [
        "name=\"response_format\"",
        "name=\"file\"",
        "RIFF",
        "WAVEfmt",
    ] {
        assert!(seen[0].contains(part), "{part}");
    }
    bench.no_trace();
}

#[test]
fn a_dictation_cuts_a_whisper_phrase_off_and_keeps_the_model() {
    let (port, hung_up) = silent_server();
    let bench = Bench::whisper(port);
    let (phrase, waited) = bench.meanwhile(|| bench.dictation_waits());
    assert_eq!(phrase, Err(NoText::NotNow));
    assert!(waited < Duration::from_secs(1), "{waited:?}");
    let patience = Duration::from_secs(5);
    hung_up.recv_timeout(patience).expect("the server is told");
    assert!(bench.is_loaded());
    bench.no_trace();
}

#[test]
fn closing_ends_a_phrase_and_starts_no_other() {
    let (port, _hung_up) = silent_server();
    let bench = Bench::whisper(port);
    let since = Instant::now();
    let (phrase, ()) = bench.meanwhile(|| bench.warm.end_background());
    assert_eq!(phrase, Err(NoText::NotNow));
    assert!(since.elapsed() < Duration::from_secs(5));
    assert_eq!(bench.phrase(), Err(NoText::NotNow));
}

/// Three of them would turn the server off for dictation, if they counted.
#[test]
fn a_phrase_that_fails_costs_dictation_nothing_and_repeats_no_text() {
    for (status, body) in [
        ("500 Oops", r#"{"error":"my spoken words"}"#),
        ("200 OK", r#"{"text":["my spoken words"]}"#),
    ] {
        let server = crate::test_http::Server::start(status, |_| body.to_string());
        let bench = Bench::whisper(server.addr.port());
        for _ in 0..4 {
            let Err(NoText::Failed(why)) = bench.phrase() else {
                panic!("it failed");
            };
            assert!(!why.contains("spoken"), "{why}");
        }
        assert!(bench.is_loaded());
        bench.no_trace();
    }
}

#[test]
fn nothing_starts_during_a_dictation() {
    let server = server();
    let bench = Bench::whisper(server.addr.port());
    let backend = bench.warm.shared.backend.clone().unwrap();
    backend
        .app_state()
        .unwrap()
        .transition(AppEvent::StartRecording)
        .unwrap();
    assert_eq!(bench.phrase(), Err(NoText::NotNow));
    // Nor while a file is transcribed or a model loads.
    let bench = Bench::whisper(server.addr.port());
    let busy = lock(&bench.warm.inner);
    assert_eq!(bench.phrase(), Err(NoText::NotNow));
    drop(busy);
    assert!(server.seen().is_empty());
}

/// Listening never decides which model is loaded, or for how long.
#[test]
fn it_only_uses_the_model_that_is_there() {
    let bench = Bench::new(crate::models::DEFAULT_MODEL_ID, false);
    assert_eq!(bench.phrase(), Err(NoText::NotNow));
    assert!(!bench.warm.shared.prewarm_pending.load(Ordering::SeqCst));
    assert!(!bench.is_loaded());

    // Another one is loaded than the settings say now.
    let server = server();
    let bench = Bench::whisper(server.addr.port());
    // The model was asked for a moment ago. Otherwise the phrase below asks for
    // it, and that load would take the engine from the one after it.
    *lock(&bench.warm.shared.background.asked_to_load) = Some(Instant::now());
    bench.change(|settings| settings.translate_to_english = true);
    assert_eq!(bench.phrase(), Err(NoText::NotNow));
    bench.change(|settings| settings.translate_to_english = false);
    assert_eq!(bench.phrase().as_deref(), Ok(TEXT));

    // "Unload the model after" a minute: the last dictation decides.
    bench.change(|settings| settings.keep_whisper_loaded = false);
    let used = |ago: u64| Instant::now().checked_sub(Duration::from_secs(ago));
    lock(&bench.warm.inner).last_used = used(30);
    assert_eq!(bench.phrase().as_deref(), Ok(TEXT));
    lock(&bench.warm.inner).last_used = used(61);
    assert_eq!(bench.phrase(), Err(NoText::NotNow));
}

#[cfg(unix)]
#[test]
fn a_parakeet_phrase_that_is_nearly_done_may_finish() {
    let bench = Bench::parakeet("0.6");
    assert_eq!(bench.phrase().as_deref(), Ok(TEXT));
    let (phrase, waited) = bench.meanwhile(|| bench.dictation_waits());
    assert_eq!(phrase.as_deref(), Ok(TEXT));
    assert!(waited < Duration::from_secs(2), "{waited:?}");
    assert!(bench.is_loaded());
    bench.no_trace();
}

/// It can't be stopped, so it is ended once waiting for it would take longer
/// than loading the model again.
#[cfg(unix)]
#[test]
fn a_parakeet_phrase_that_takes_long_is_ended() {
    let bench = Bench::parakeet("60");
    let (phrase, waited) = bench.meanwhile(|| bench.dictation_waits());
    assert_eq!(phrase, Err(NoText::NotNow));
    let least = patience(None);
    let most = least + Duration::from_secs(2);
    assert!(waited >= least && waited < most, "{waited:?}");
    assert!(!bench.is_loaded());
    bench.no_trace();
}

#[test]
fn a_dictation_waits_as_long_as_a_load_takes_and_never_for_good() {
    assert_eq!(patience(Some(900)), Duration::from_millis(900));
    assert_eq!(patience(Some(60_000)), Duration::from_secs(10));
    assert_eq!(patience(Some(3)), Duration::from_millis(500));
}

/// How much longer a dictation of 5 seconds takes because a phrase of 25
/// seconds, the longest there is, has the engine. With real engines, which no
/// CI job has: SCRIBE_WHISPER_SERVER_BIN, SCRIBE_WHISPER_MODEL,
/// SCRIBE_PARAKEET_BIN and SCRIBE_PARAKEET_MODEL name them, and
/// SCRIBE_MEASURE_WAV a 16 kHz mono recording of 25 s or more.
#[cfg(unix)]
#[test]
#[ignore = "needs the real speech engines (see its comment)"]
fn a_dictations_wait_behind_a_phrase() {
    let given = |name: &str| PathBuf::from(std::env::var(name).expect(name));
    let sound: Vec<f32> = hound::WavReader::open(given("SCRIBE_MEASURE_WAV"))
        .unwrap()
        .samples::<i16>()
        .map(|sample| f32::from(sample.unwrap()) / 32_768.0)
        .collect();
    let (phrase, dictation) = (&sound[..25 * 16_000], &sound[..5 * 16_000]);
    let with_model = |id: &str, model: &str| {
        let bench = Bench::new(id, true);
        let file = crate::models::catalog_model(id).unwrap().filename;
        let place = bench.dir.path().join("data").join("models").join(file);
        fs::remove_file(&place).unwrap();
        std::os::unix::fs::symlink(given(model), place).unwrap();
        bench
    };

    let whisper = with_model(crate::models::DEFAULT_MODEL_ID, "SCRIBE_WHISPER_MODEL");
    whisper.load(|config| {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let path = new_request_path();
        let model = &config.model_path;
        let args = server_args(model, "en", false, port, &path, server_threads());
        let child = std::process::Command::new(given("SCRIBE_WHISPER_SERVER_BIN"))
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        while TcpStream::connect((SERVER_HOST, port)).is_err() {
            thread::sleep(Duration::from_millis(50));
        }
        thread::sleep(Duration::from_secs(1));
        EngineProcess::Whisper(ServerProcess {
            child,
            port,
            request_path: path,
            config: config.clone(),
        })
    });
    let parakeet = with_model(crate::models::PARAKEET_V3_ID, "SCRIBE_PARAKEET_MODEL");
    parakeet.load(|config| {
        let program = given("SCRIBE_PARAKEET_BIN");
        let sidecar = ParakeetProcess::launch_executable(&program, config, 8, &|_| true);
        EngineProcess::Parakeet(sidecar.unwrap())
    });

    for (name, bench) in [("Whisper", &whisper), ("Parakeet", &parakeet)] {
        let wav = wav(dictation).unwrap();
        let file = bench.dir.path().join("dictation.wav");
        fs::write(&file, &wav).unwrap();
        let shared = &bench.warm.shared;
        let settings = current_settings(shared).unwrap();
        let mut request = selected_request(shared, &settings).unwrap();
        request.wav = Some(whisper::WavBytes(Arc::new(wav)));
        let config = EngineConfig::for_request(&request);
        let dictate = || {
            let since = Instant::now();
            let mut inner = bench.warm.engine();
            let text = match inner.slot.resident_mut() {
                Some(EngineProcess::Parakeet(sidecar)) => {
                    sidecar.transcribe(&file).map(|result| result.text)
                }
                _ => bench
                    .warm
                    .transcribe_via_server(&mut inner, &config, &request),
            };
            assert!(!text.unwrap().is_empty());
            since.elapsed().as_millis() as i64
        };
        let listen = || bench.warm.transcribe_in_background(phrase, &bench.file());
        dictate();
        let since = Instant::now();
        listen().unwrap();
        println!(
            "{name}: the phrase alone {} ms",
            since.elapsed().as_millis()
        );
        let alone = (0..3).map(|_| dictate()).min().unwrap();
        println!("{name}: the dictation alone {alone} ms");
        for into in [50, 200, 400, 700, 1_000, 1_500, 2_500] {
            thread::scope(|scope| {
                let phrase = scope.spawn(listen);
                thread::sleep(Duration::from_millis(into));
                let took = dictate();
                let became = match phrase.join().unwrap() {
                    Ok(_) => "finished",
                    Err(NoText::NotNow) => "cut off",
                    Err(NoText::Failed(_)) => "FAILED",
                };
                let more = took - alone;
                println!("{name}: {into} ms into a phrase: {more} ms more ({became})");
            });
        }
    }
}
