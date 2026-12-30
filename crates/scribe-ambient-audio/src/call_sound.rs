//! What the other people in a PC call say: the sound of the call app.
//!
//! Windows can hand out what one program plays, with the programs that one
//! started ("process loopback"). It is taken before it reaches an output
//! device, so a headset, another output or the volume make no difference.
//!
//! **Which Windows has it.** Microsoft names build 20348 as the first one:
//! <https://learn.microsoft.com/en-us/windows/win32/api/audioclientactivationparams/ns-audioclientactivationparams-audioclient_process_loopback_params>.
//! Every Windows 11 is newer (it begins at 22000), and Windows 10 as sold
//! ends before it (19045). Nothing here compares build numbers: it asks, and
//! where Windows says no it takes everything the default output plays. That
//! works on every Windows that Scribe runs on:
//! <https://learn.microsoft.com/en-us/windows/win32/coreaudio/loopback-recording>.
//!
//! **A call in a browser** is played by one of its child processes. Windows
//! is asked for the browser with all of them, so other tabs are in it too.
//!
//! While nothing plays, Windows may deliver nothing. [`crate::Filler`] puts
//! silence there.

use crate::input::{Input, InputError, OpenInput, Sink};

#[cfg(windows)]
mod windows;

/// What is really captured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Captures {
    /// One program, and those it started.
    App,
    /// Everything the PC plays on its default output: more than the call.
    /// The user has to be told.
    Everything,
}

/// What Windows is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Target {
    /// The process, with all below it.
    app: u32,
    /// Take everything when the app alone can't be had.
    or_everything: bool,
}

type App = Box<dyn FnMut() -> Result<u32, InputError> + Send>;
type Told = Box<dyn FnMut(Captures) + Send>;
type Opened = Result<(Captures, Box<dyn Send>), InputError>;

/// Samples a second that Windows is asked for; it converts by itself.
const RATE: u32 = 48_000;

/// The sound of the call app, as an [`Input`].
pub struct CallSound {
    app: App,
    told: Told,
    /// [`open`], or a test's own.
    system: fn(Target, Sink) -> Opened,
    /// It was one app before, so it never becomes everything: that is more
    /// than anyone agreed to.
    only_app: bool,
}

impl CallSound {
    /// `app` names the call app's process each time the sound is opened: the
    /// one all its others come from. An error means that it isn't running.
    /// `told` hears what is captured, each time it is opened.
    pub fn new(
        app: impl FnMut() -> Result<u32, InputError> + Send + 'static,
        told: impl FnMut(Captures) + Send + 'static,
    ) -> Self {
        Self {
            app: Box::new(app),
            told: Box::new(told),
            system: open,
            only_app: false,
        }
    }
}

impl Input for CallSound {
    fn open(&mut self, sink: Sink) -> Result<OpenInput, InputError> {
        let target = Target {
            app: (self.app)()?,
            or_everything: !self.only_app,
        };
        let (captures, stream) = (self.system)(target, sink)?;
        self.only_app |= captures == Captures::App;
        (self.told)(captures);
        Ok(OpenInput { rate: RATE, stream })
    }

    fn silence_is_real(&self) -> bool {
        true
    }
}

#[cfg(windows)]
fn open(target: Target, sink: Sink) -> Opened {
    let (captures, capture) = windows::Capture::start(target, sink)?;
    Ok((captures, Box::new(capture)))
}

#[cfg(not(windows))]
fn open(_: Target, _: Sink) -> Opened {
    Err(InputError(
        "the sound of a call can only be captured on Windows".to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::{input::sink, SystemClock};

    /// A Windows on which process 1 can be captured, 2 only with everything
    /// else, and 3 is gone.
    fn made_up(target: Target, _: Sink) -> Opened {
        match (target.app, target.or_everything) {
            (1, _) => Ok((Captures::App, Box::new(()))),
            (2, true) => Ok((Captures::Everything, Box::new(()))),
            _ => Err(InputError("no".into())),
        }
    }

    /// Opens the sound of these processes, one after another.
    fn tried(apps: &'static [u32]) -> (Vec<bool>, Vec<Captures>) {
        let told = Arc::new(Mutex::new(Vec::new()));
        let hears = Arc::clone(&told);
        let mut next = apps.iter();
        let mut sound = CallSound::new(
            move || Ok(*next.next().unwrap()),
            move |captures| hears.lock().unwrap().push(captures),
        );
        sound.system = made_up;
        let opened = apps.iter().map(|_| {
            let (sink, _source) = sink(Arc::new(SystemClock::default()));
            sound.open(sink).is_ok()
        });
        let opened = opened.collect();
        let told = told.lock().unwrap().clone();
        (opened, told)
    }

    #[test]
    fn it_tells_what_it_captures_and_never_widens() {
        use Captures::{App, Everything};
        assert_eq!(tried(&[2, 2]), (vec![true, true], vec![Everything; 2]));
        assert_eq!(tried(&[1, 2, 1]), (vec![true, false, true], vec![App; 2]));
        assert_eq!(tried(&[3]), (vec![false], vec![]));
    }

    #[test]
    fn an_app_that_is_not_running_opens_nothing() {
        let gone = || Err(InputError("the call app isn't running".into()));
        let mut sound = CallSound::new(gone, |_| panic!("nothing is captured"));
        sound.system = |_, _| panic!("nothing is asked for");
        let (sink, _source) = sink(Arc::new(SystemClock::default()));
        assert!(sound.open(sink).is_err());
    }
}
