//! The Microphone page (Stage 4 of `docs/NATIVE-PHASE3.md`): today's
//! `MicrophonePage` (`app/src/views/pages.tsx`), that is `MicrophoneView`
//! (`app/src/views/Audio.tsx`): the "Input" card (the device a recording
//! uses, the fallback note, the waveform and level meter, the microphone
//! choice, Record test and Play test) beside the "Recording" card (three
//! switches and "Advanced timing"), on the real engine.
//!
//! - `engine`: what the page asks of the engine, the trait and the real one.
//! - `model`: what the page shows and how a change is saved, as today's.
//! - `fixtures`: a fixture engine for the proofs; no real settings, devices
//!   or microphone.
//! - `show`: the model handed to Slint (`ui/pages/microphone.slint`) and the
//!   controls wired back.
//!
//! [`MicrophoneController`] holds the model and runs the engine's reads and
//! saves on one thread of its own, in order, so the interface never waits
//! on the engine; a test clip records (1.6 s) and starts to play on a
//! thread of its own, so it never holds up a save. A save queued when the
//! page closes is still made. The window builds one when the
//! page opens and drops it when the page or the window closes. The test
//! clip plays through the shell's clip player (History's,
//! `pages::history::player`), on the engine's sound library.

pub mod engine;
pub mod fixtures;
pub mod model;
pub mod show;
#[cfg(test)]
mod tests;

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak, mpsc};
use std::time::Duration;

use scribe_core::app_state::AppStatus;
use scribe_core::events::CoreEvent;

use crate::pages::history::player::ClipPlayer;
use engine::{Change, Field, MicSettings, MicrophoneEngine};
use model::{MicrophoneModel, Save, TEST_CLIP_MS, error_text, is_microphone_off};

type Hook = Arc<dyn Fn() + Send + Sync>;
type Job = Box<dyn FnOnce() + Send>;

struct Inner {
    engine: Arc<dyn MicrophoneEngine>,
    player: Arc<dyn ClipPlayer>,
    model: Mutex<MicrophoneModel>,
    changed: Mutex<Option<Hook>>,
    /// Called (on any thread) when a level arrives or the bars must ease
    /// back: the interface starts its animation.
    moved: Mutex<Option<Hook>>,
    jobs: Mutex<mpsc::Sender<Job>>,
    /// Test clips recording or starting to play, each on a thread of its
    /// own so that the 1.6 s of a test never holds up a save.
    side: Arc<(Mutex<usize>, Condvar)>,
}

/// The page's state and the engine behind it. Clones share one state.
#[derive(Clone)]
pub struct MicrophoneController {
    inner: Arc<Inner>,
}

/// See [`MicrophoneController::downgrade`].
#[derive(Clone)]
pub struct WeakMicrophone(Weak<Inner>);

impl WeakMicrophone {
    pub fn upgrade(&self) -> Option<MicrophoneController> {
        self.0.upgrade().map(|inner| MicrophoneController { inner })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl MicrophoneController {
    pub fn new(engine: Arc<dyn MicrophoneEngine>, player: Arc<dyn ClipPlayer>) -> Self {
        let (send, receive) = mpsc::channel::<Job>();
        // The page's one engine thread; it ends when the controller goes.
        let spawned = std::thread::Builder::new()
            .name("microphone".into())
            .spawn(move || {
                for job in receive {
                    job();
                }
            });
        if let Err(error) = spawned {
            log::warn!("The Microphone page's thread could not start: {error}");
        }
        Self {
            inner: Arc::new(Inner {
                engine,
                player,
                model: Mutex::new(MicrophoneModel::default()),
                changed: Mutex::new(None),
                moved: Mutex::new(None),
                jobs: Mutex::new(send),
                side: Arc::default(),
            }),
        }
    }

    /// A handle that does not keep the page alive.
    pub fn downgrade(&self) -> WeakMicrophone {
        WeakMicrophone(Arc::downgrade(&self.inner))
    }

    /// Called (on any thread) each time what the page shows changed.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    /// Called (on any thread) when the waveform has somewhere to go.
    pub fn on_move(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.moved) = Some(Arc::new(hook));
    }

    pub fn model(&self) -> MicrophoneModel {
        lock(&self.inner.model).clone()
    }

    fn change<R>(&self, edit: impl FnOnce(&mut MicrophoneModel) -> R) -> R {
        let (result, before, after) = {
            let mut model = lock(&self.inner.model);
            let before = model.settings.selected_mic_id.clone();
            let result = edit(&mut model);
            (result, before, model.settings.selected_mic_id.clone())
        };
        let hook = lock(&self.inner.changed).clone();
        if let Some(hook) = hook {
            hook();
        }
        // Today's page reads the devices again whenever the saved one
        // changes (`useEffect` on `settings.selectedMicId`).
        if before != after {
            self.load_microphones();
        }
        result
    }

    fn moved(&self) {
        let hook = lock(&self.inner.moved).clone();
        if let Some(hook) = hook {
            hook();
        }
    }

    /// Runs `job` on the page's engine thread, after what was asked before;
    /// a job still queued when the page closes does nothing (reads only:
    /// saves go through [`Self::send`]).
    fn run(&self, job: impl FnOnce(&MicrophoneController) + Send + 'static) {
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        self.send(Box::new(move || {
            if let Some(inner) = weak.upgrade() {
                job(&MicrophoneController { inner });
            }
        }));
    }

    /// Queues `job` on the page's engine thread. The thread runs what is
    /// queued even after the page closed.
    fn send(&self, job: Job) {
        if lock(&self.inner.jobs).send(job).is_err() {
            log::warn!("The Microphone page's thread is gone; an action was dropped");
        }
    }

    /// Runs `job` on a thread of its own (a test clip recording or
    /// starting to play); it keeps the page's state alive until it ends.
    fn side(&self, name: &str, job: impl FnOnce(&MicrophoneController) + Send + 'static) {
        let this = self.clone();
        let side = self.inner.side.clone();
        *lock(&side.0) += 1;
        let ended = side.clone();
        let spawned = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                job(&this);
                *lock(&ended.0) -= 1;
                ended.1.notify_all();
            });
        if let Err(error) = spawned {
            log::warn!("The Microphone page's {name} thread could not start: {error}");
            *lock(&side.0) -= 1;
        }
    }

    /// Waits until every job asked for so far has run, the test clips'
    /// threads included (tests and proofs).
    pub fn wait_idle(&self) {
        let end = std::time::Instant::now() + Duration::from_secs(20);
        let side = self.inner.side.clone();
        let mut busy = lock(&side.0);
        while *busy > 0 {
            let left = end.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                break;
            }
            busy = side
                .1
                .wait_timeout(busy, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        drop(busy);
        let (done, wait) = mpsc::channel::<()>();
        self.run(move |_| {
            let _ = done.send(());
        });
        let _ = wait.recv_timeout(Duration::from_secs(20));
    }

    /// The page opened: the stored settings and the devices.
    pub fn start(&self) {
        self.refresh();
        self.load_microphones();
    }

    /// Refresh on the error line: the stored settings again.
    pub fn refresh(&self) {
        self.run(|this| match this.inner.engine.settings() {
            Ok(settings) => this.change(|m| m.follow(settings)),
            Err(error) => {
                log::warn!(
                    "The Microphone page could not read the settings: {}",
                    error.message
                );
                this.change(|m| m.error = Some(error_text(&error)));
            }
        });
    }

    /// Reads the devices (`loadMicrophones`), also Refresh on the Input
    /// card's error line.
    pub fn load_microphones(&self) {
        self.run(|this| {
            this.change(|m| {
                m.mics_loading = true;
                m.mics_error = None;
            });
            let answer = this.inner.engine.microphones();
            this.change(|m| {
                match answer {
                    Ok(list) => m.mics = list,
                    Err(error) => {
                        log::warn!("The microphones could not be listed: {}", error.message);
                        m.mics_error = Some(error_text(&error));
                    }
                }
                m.mics_loading = false;
            });
        });
    }

    fn save(&self, save: Option<Save>) {
        let Some(save) = save else {
            // Nothing to save; the controls show the model again.
            self.change(|_| ());
            return;
        };
        // The engine is held here, not only the page: a save the page
        // already shows is made even when the page closes before it runs.
        let engine = self.inner.engine.clone();
        let weak = self.downgrade();
        self.send(Box::new(move || {
            let answer = engine.save(&save.change);
            if let Err(error) = &answer {
                log::warn!("Could not change {}. {}", save.change.key(), error.message);
            }
            if let Some(this) = weak.upgrade() {
                this.change(|m| m.saved(&save, answer));
            }
        }));
    }

    /// The user changed a setting (the microphone, a switch).
    pub fn set(&self, change: Change) {
        let save = self.change(|m| m.change(change));
        self.save(save);
    }

    /// The user chose option `index` of the microphone drop-down.
    pub fn choose(&self, index: usize) {
        let Some(id) = self.model().option_id(index) else {
            return;
        };
        self.set(Change::Mic(id));
    }

    /// A millisecond field's text as typed: digits only.
    pub fn edit(&self, field: Field, text: &str) -> String {
        self.change(|m| m.edit(field, text))
    }

    /// A millisecond field lost the focus or took Enter.
    pub fn commit(&self, field: Field) {
        let save = self.change(|m| m.commit(field));
        if save.is_some() {
            self.save(save);
        }
    }

    /// Record test: a 1.6 s clip from the microphone, then the devices and
    /// the settings again (`actions.refresh`). An off microphone was
    /// already announced by the engine (its cue and notification), so the
    /// page says nothing more for it.
    pub fn record(&self) {
        let start = self.change(|m| {
            if !m.can_record() {
                return false;
            }
            m.testing = true;
            m.mics_error = None;
            m.clip_error = None;
            true
        });
        if !start {
            return;
        }
        self.side("microphone-test", |this| {
            let answer = this.inner.engine.record_test(TEST_CLIP_MS);
            match answer {
                Ok(()) => {
                    this.change(|m| m.has_clip = true);
                    // In order on this thread, as today's awaits them.
                    this.change(|m| {
                        m.mics_loading = true;
                        m.mics_error = None;
                    });
                    let list = this.inner.engine.microphones();
                    this.change(|m| {
                        match list {
                            Ok(list) => m.mics = list,
                            Err(error) => m.mics_error = Some(error_text(&error)),
                        }
                        m.mics_loading = false;
                    });
                    if let Ok(settings) = this.inner.engine.settings() {
                        this.change(|m| m.follow(settings));
                    }
                }
                Err(error) => {
                    log::warn!("The test clip was not recorded: {}", error.message);
                    if !is_microphone_off(&error) {
                        this.change(|m| m.mics_error = Some(error_text(&error)));
                    }
                }
            }
            this.change(|m| m.testing = false);
        });
    }

    /// Play test: the last test clip, through the shell's clip player.
    pub fn play(&self) {
        let start = self.change(|m| {
            if !m.can_play() {
                return false;
            }
            m.playing = true;
            m.clip_error = None;
            true
        });
        if !start {
            return;
        }
        self.side("microphone-play", |this| {
            let played = this.inner.engine.test_clip().map_err(|e| error_text(&e));
            let played = played.and_then(|wav| {
                let weak = this.downgrade();
                this.inner.player.play(
                    wav,
                    Box::new(move || {
                        if let Some(page) = weak.upgrade() {
                            page.change(|m| m.playing = false);
                        }
                    }),
                )
            });
            if let Err(message) = played {
                log::warn!("The test clip did not play: {message}");
                this.change(|m| {
                    m.clip_error = Some(message);
                    m.playing = false;
                });
            }
        });
    }

    /// One frame of the waveform: the bars' scales, and whether they still
    /// move.
    pub fn tick(&self) -> ([f32; crate::wave::BAR_COUNT], bool) {
        let mut model = lock(&self.inner.model);
        let scales = model.bars.tick();
        (scales, !model.bars.settled())
    }

    /// The engine's events while the page is open: the stored settings
    /// changed, the microphone's level, the dictation state, a recording
    /// error.
    pub fn on_event(&self, event: &CoreEvent) {
        match event {
            CoreEvent::SettingsChanged(settings) => {
                let settings = MicSettings::from_settings(settings);
                self.change(|m| m.follow(settings));
            }
            CoreEvent::AudioLevel(level) => {
                self.change(|m| m.set_level(level.level, level.rms));
                self.moved();
            }
            CoreEvent::AppState(snapshot) if snapshot.status != AppStatus::Recording => {
                self.change(|m| m.rest());
                self.moved();
            }
            CoreEvent::RecordingError(error) => {
                let message = error.message.clone();
                self.change(|m| m.mics_error = Some(message));
            }
            _ => {}
        }
    }
}
