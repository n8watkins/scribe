//! What happens to the PC while all-day listening is open: it is locked,
//! somebody else signs in, it sleeps, Windows has another default microphone.
//!
//! **Threads.** The PC tells on a thread of its own, never the shell's.
//! - **Sleep** is done right there: Windows gives a program about two seconds
//!   and then sleeps, ready or not. Closing the microphone needs nothing that
//!   an order, a dictation or the database could be holding.
//! - **The screen** too, which holds nobody up. It pauses nothing by itself:
//!   the engine asks whether anybody is still there.
//! - Everything else is for "ambient-pc". It brings the engine to how the PC
//!   is *now*, however much happened since it last looked. It is not
//!   "ambient-orders", so that locking never waits for what the user asked
//!   before.
//!
//! What the user turned off stays off through all of this: the engine keeps
//! that apart from being away and from sleep.

use std::{
    mem,
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crossbeam_channel::unbounded;
use scribe_ambient::{Away, CallApp, Running};

use super::lock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) enum PcEvent {
    Locked,
    Unlocked,
    /// Another user is at the PC, or a remote connection ended.
    UserLeft,
    UserBack,
    /// The PC sleeps as soon as this was told.
    Sleeps,
    Woke,
    ScreenOff,
    ScreenOn,
    NewDefaultMicrophone,
}

pub(crate) type Tell = Arc<dyn Fn(PcEvent) + Send + Sync>;

/// The PC, or a made-up one in the tests.
pub(crate) trait Pc: Send + Sync {
    fn is_locked(&self) -> bool;

    /// How long ago a key was pressed or the mouse moved. `None` when nobody
    /// can say.
    fn last_input(&self) -> Option<Duration>;

    /// Tells what happens until the answer is dropped, and first whether the
    /// PC is locked. It lets go of `tell` then.
    fn watch(&self, tell: Tell) -> Result<Box<dyn Send>, String>;

    /// Which process the app of a call is. `app` is a name of
    /// [`super::calls::Microphones`]. It must not wait for anything.
    fn call_app(&self, _app: &str) -> CallApp {
        CallApp::Unknown
    }
}

/// macOS and Linux, which have no all-day listening.
#[cfg(not(windows))]
pub(crate) struct ThisPc;

#[cfg(not(windows))]
impl Pc for ThisPc {
    fn is_locked(&self) -> bool {
        false
    }

    fn last_input(&self) -> Option<Duration> {
        None
    }

    fn watch(&self, _: Tell) -> Result<Box<dyn Send>, String> {
        Ok(Box::new(()))
    }
}

#[derive(Default)]
struct State {
    locked: bool,
    user_left: bool,
    /// Not done yet: the PC woke, and Windows has another default microphone.
    woke: bool,
    new_microphone: bool,
}

impl State {
    fn away(&self) -> Option<Away> {
        (self.locked || self.user_left).then_some(Away::Locked)
    }

    fn note(&mut self, event: PcEvent) {
        match event {
            PcEvent::Locked => self.locked = true,
            PcEvent::Unlocked => self.locked = false,
            PcEvent::UserLeft => self.user_left = true,
            PcEvent::UserBack => self.user_left = false,
            PcEvent::Sleeps => self.woke = false,
            PcEvent::Woke => self.woke = true,
            PcEvent::NewDefaultMicrophone => self.new_microphone = true,
            // The engine is told of it at once.
            PcEvent::ScreenOff | PcEvent::ScreenOn => {}
        }
    }
}

/// The engine follows the PC until this is dropped.
pub(super) struct Following {
    watch: Option<Box<dyn Send>>,
    thread: Option<JoinHandle<()>>,
}

/// `away` is what the engine was opened with. `follows_default` says whether
/// Settings leaves the choice of the microphone to Windows.
pub(super) fn follow(
    pc: &dyn Pc,
    engine: &Arc<Running>,
    away: Option<Away>,
    follows_default: impl Fn() -> bool + Send + 'static,
) -> Result<Following, String> {
    let state = Arc::new(Mutex::new(State {
        locked: away.is_some(),
        ..State::default()
    }));
    let (changed, changes) = unbounded();
    let thread = {
        let (engine, state) = (Arc::clone(engine), Arc::clone(&state));
        let mut told = away;
        thread::Builder::new()
            .name("ambient-pc".into())
            .spawn(move || {
                for () in changes {
                    catch_up(&engine, &state, &mut told, &follows_default);
                }
            })
            .map_err(|error| error.to_string())?
    };
    let engine = Arc::clone(engine);
    let tell = Arc::new(move |event| {
        log::info!("All-day listening is told of the PC: {event:?}");
        lock(&state).note(event);
        match event {
            PcEvent::Sleeps => {
                let from = Instant::now();
                match engine.sleep() {
                    Ok(()) => log::info!("Ready for sleep after {} ms", from.elapsed().as_millis()),
                    Err(error) => log::error!("The PC sleeps, and {error}"),
                }
            }
            PcEvent::ScreenOff | PcEvent::ScreenOn => engine.screen(event == PcEvent::ScreenOff),
            _ => {}
        }
        let _ = changed.send(());
    });
    // On an error `tell` is gone, and the thread ends with it.
    let watch = pc.watch(tell)?;
    Ok(Following {
        watch: Some(watch),
        thread: Some(thread),
    })
}

fn catch_up(
    engine: &Running,
    state: &Mutex<State>,
    told: &mut Option<Away>,
    follows_default: impl Fn() -> bool,
) {
    let (away, new_microphone) = {
        let mut state = lock(state);
        (state.away(), mem::take(&mut state.new_microphone))
    };
    if away != *told {
        *told = away;
        if let Err(error) = engine.set_away(away) {
            log::error!("All-day listening can't follow the PC: {error}");
        }
    }
    if new_microphone && follows_default() {
        if let Err(error) = engine.device_changed() {
            log::error!("All-day listening can't change its microphone: {error}");
        }
    }
    // With the state held, a PC that goes to sleep again right now waits for
    // the microphone to open, and closes it. One that was locked meanwhile
    // is told of first: that comes round next.
    let mut state = lock(state);
    if state.away() == *told && mem::take(&mut state.woke) {
        if let Err(error) = engine.wake() {
            log::error!("All-day listening can't go on after sleep: {error}");
        }
    }
}

impl Drop for Following {
    fn drop(&mut self) {
        self.watch = None;
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                log::error!("What follows the PC for all-day listening had panicked");
            }
        }
    }
}
