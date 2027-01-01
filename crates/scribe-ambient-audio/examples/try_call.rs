//! Tries on a real PC what recording a call hears: the sound of one app and
//! the microphone, for 20 seconds, with the code Scribe records calls with.
//!
//! **It saves no sound and prints no words.** What it prints is numbers: how
//! loud each side was in every second, what was not heard, and errors.
//! The voice detector and the speech engine are not in it.
//!
//! On Windows, during a call or while the app plays something:
//!
//! `try_call.exe discord`
//!
//! Or from the source: `cargo run -p scribe-ambient-audio --example try_call
//! -- discord`. The workflow "Call trial" builds it. It asks before it opens
//! anything.

use std::{
    env, io,
    path::Path,
    process::ExitCode,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use scribe_ambient_audio::{
    call_sound::{CallSound, Captures},
    microphone::{default_device, Microphone},
    Agreed, Call, Clock, Disk, DiskFile, Event, Gap, InputError, Reason, Rules, Scorer, Side,
    Sides, State, SystemClock, Track, RATE, WINDOW,
};
use uuid::Uuid;

const SECONDS: usize = 20;

/// Quieter than this is written as silence. The quietest step of 16-bit sound
/// is at -90.
const SILENCE: f64 = -90.0;

/// What one side heard, second by second.
#[derive(Default, Clone)]
struct Heard {
    seconds: [Second; SECONDS],
    gaps: Vec<Gap>,
    /// Every time it began to hear or stopped doing so.
    states: Vec<String>,
}

#[derive(Default, Clone, Copy)]
struct Second {
    samples: usize,
    squares: f64,
    loudest: f32,
}

impl Second {
    fn add(&mut self, sound: &[f32]) {
        self.samples += sound.len();
        for sample in sound {
            self.squares += f64::from(*sample) * f64::from(*sample);
            self.loudest = self.loudest.max(sample.abs());
        }
    }

    /// Its level and its loudest moment in decibels; 0 is as loud as sound
    /// can get.
    fn levels(&self) -> String {
        if self.samples == 0 {
            return "nothing came".to_string();
        }
        let level = decibels((self.squares / self.samples as f64).sqrt());
        if level < SILENCE {
            return "silence".to_string();
        }
        let loudest = decibels(f64::from(self.loudest));
        format!("{level:.1} ({loudest:.1})")
    }
}

fn decibels(level: f64) -> f64 {
    20.0 * level.max(1e-9).log10()
}

/// Both sides, in the order of [`Track::BOTH`].
type Sheet = Arc<Mutex<[Heard; 2]>>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// In the place of the voice detector: it measures what it is given, and
/// never finds a voice, so that no phrase begins.
struct Meter {
    sheet: Sheet,
    track: Track,
    started: Instant,
}

impl Scorer for Meter {
    fn score(&mut self, window: &[f32; WINDOW]) -> f32 {
        let second = self.started.elapsed().as_secs() as usize;
        let heard = &mut lock(&self.sheet)[self.track as usize];
        if let Some(second) = heard.seconds.get_mut(second) {
            second.add(window);
        }
        0.0
    }

    fn reset(&mut self) {}
}

/// Nothing can be saved, whatever else goes wrong.
struct NoDisk;

impl Disk for NoDisk {
    fn create(&self, _: &Path) -> io::Result<Box<dyn DiskFile>> {
        Err(io::Error::other("this trial saves nothing"))
    }

    fn remove(&self, _: &Path) -> io::Result<()> {
        Ok(())
    }

    fn free(&self) -> Option<u64> {
        None
    }
}

/// What the recording code has to say of errors.
struct Errors;

impl log::Log for Errors {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            println!("  {}: {}", record.level(), record.args());
        }
    }

    fn flush(&self) {}
}

/// A process, as far as it is needed to find an app.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Process {
    id: u32,
    parent: u32,
    file: String,
}

/// The processes with this name that no other one of that name started.
/// Windows captures such a one with all below it.
fn first_of(app: &str, all: &[Process]) -> Vec<u32> {
    let wanted = app.to_lowercase();
    let wanted = wanted.strip_suffix(".exe").unwrap_or(&wanted);
    let is_it = |process: &&Process| {
        let file = process.file.to_lowercase();
        file.strip_suffix(".exe").unwrap_or(&file) == wanted
    };
    let its: Vec<&Process> = all.iter().filter(is_it).collect();
    let started_by_it = |one: &Process| {
        let parent = its.iter().find(|other| other.id == one.parent);
        parent.is_some_and(|parent| parent.id != one.id)
    };
    let first = its.iter().filter(|one| !started_by_it(one));
    first.map(|one| one.id).collect()
}

#[cfg(windows)]
fn processes() -> Result<Vec<Process>, String> {
    use windows::{
        core::Owned,
        Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        },
    };

    let failed = |error: windows::core::Error| error.to_string();
    // SAFETY: a new handle, which is closed at the end.
    let list = unsafe {
        let list = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map_err(failed)?;
        Owned::new(list)
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = Vec::new();
    // SAFETY: `entry` says how large it is, and Windows fills it.
    let mut more = unsafe { Process32FirstW(*list, &mut entry) };
    while more.is_ok() {
        let end = entry.szExeFile.iter().position(|unit| *unit == 0);
        let name = &entry.szExeFile[..end.unwrap_or(entry.szExeFile.len())];
        found.push(Process {
            id: entry.th32ProcessID,
            parent: entry.th32ParentProcessID,
            file: String::from_utf16_lossy(name),
        });
        // SAFETY: as above.
        more = unsafe { Process32NextW(*list, &mut entry) };
    }
    Ok(found)
}

#[cfg(not(windows))]
fn processes() -> Result<Vec<Process>, String> {
    Err("the sound of an app can only be captured on Windows".to_string())
}

/// The process to capture: a number is taken as it is.
fn find(app: &str) -> Result<u32, String> {
    if let Ok(id) = app.parse() {
        return Ok(id);
    }
    match first_of(app, &processes()?)[..] {
        [] => Err(format!("no program named \"{app}\" is running")),
        [id] => Ok(id),
        ref several => Err(format!(
            "\"{app}\" runs more than once. Give one of these numbers instead: {several:?}"
        )),
    }
}

/// Only a yes opens anything.
fn everyone_agrees() -> bool {
    println!("It listens to your microphone and that app for {SECONDS} seconds.");
    println!("It saves nothing. Has everyone on the call agreed? Type yes and press Enter:");
    let mut answer = String::new();
    let read = io::stdin().read_line(&mut answer);
    read.is_ok() && answer.trim().eq_ignore_ascii_case("yes")
}

fn main() -> ExitCode {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let [app] = &arguments[..] else {
        println!("Usage: try_call <the app's name, such as discord, or its process number>");
        return ExitCode::from(2);
    };
    let process = match find(app) {
        Ok(process) => process,
        Err(why) => {
            println!("It can't be tried: {why}.");
            return ExitCode::FAILURE;
        }
    };
    if !everyone_agrees() {
        println!("Nothing was opened.");
        return ExitCode::SUCCESS;
    }
    match listen(process) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            println!("It could not listen: {error}");
            ExitCode::FAILURE
        }
    }
}

fn listen(process: u32) -> Result<(), Box<dyn std::error::Error>> {
    log::set_logger(&Errors).map_err(|error| error.to_string())?;
    log::set_max_level(log::LevelFilter::Warn);
    let sheet = Sheet::default();
    let started = Instant::now();
    let meter = |track| {
        Box::new(Meter {
            sheet: Arc::clone(&sheet),
            track,
            started,
        })
    };
    let ways: Arc<Mutex<Vec<Captures>>> = Arc::default();
    let told = Arc::clone(&ways);
    let app_sound = CallSound::new(
        move || Ok::<_, InputError>(process),
        move |way| lock(&told).push(way),
    );
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::default());
    let disk: Arc<dyn Disk> = Arc::new(NoDisk);
    let sides = Sides::new(
        Agreed::everyone(clock.now().time),
        Path::new("nothing-is-saved-here"),
        Uuid::new_v4(),
        [
            Side {
                input: Box::new(Microphone::new(default_device, || None)),
                scorer: meter(Track::Me),
            },
            Side {
                input: Box::new(app_sound),
                scorer: meter(Track::Them),
            },
        ],
        &Rules::default(),
        &disk,
        &clock,
    );
    let hears = Arc::clone(&sheet);
    let call = Call::spawn(sides, move |track, event| {
        note(&mut lock(&hears)[track as usize], event);
    })?;
    call.start()?;
    println!("\nLevels in decibels, the loudest moment in brackets. 0 is the loudest there is.");
    println!("{:>6}  {:<18}the app", "second", "you");
    for second in 0..SECONDS {
        // A little later, for what is still on its way.
        let end = Duration::from_secs(second as u64 + 1) + Duration::from_millis(50);
        thread::sleep(end.saturating_sub(started.elapsed()));
        let [me, them] = [Track::Me, Track::Them]
            .map(|track| lock(&sheet)[track as usize].seconds[second].levels());
        println!("{:>6}  {me:<18}{them}", second + 1);
    }
    call.stop(Reason::Off)?;
    drop(call);

    println!("\nHow the app was captured: {}", way(&lock(&ways)));
    for (track, name) in [(Track::Me, "You"), (Track::Them, "The app")] {
        println!("{name}: {}", summary(&lock(&sheet)[track as usize]));
    }
    println!("Nothing was saved.");
    Ok(())
}

fn note(heard: &mut Heard, event: Event) {
    match event {
        // Before the start and after the end.
        Event::Gap(gap) if gap.reason != Reason::Off => heard.gaps.push(gap),
        Event::State(State::Listening) => heard.states.push("hears".to_string()),
        Event::State(State::NotHearing { reason, .. }) if reason != Reason::Off => {
            heard.states.push(format!("stopped hearing ({reason:?})"));
        }
        _ => {}
    }
}

fn way(ways: &[Captures]) -> String {
    let once = match ways.first() {
        None => return "not at all".to_string(),
        Some(Captures::App) => "this app only",
        Some(Captures::Everything) => "everything the PC plays, because Windows can't do one app",
    };
    match ways.len() {
        1 => once.to_string(),
        times => format!("{once}, and it was opened {times} times"),
    }
}

fn summary(heard: &Heard) -> String {
    let samples: usize = heard.seconds.iter().map(|second| second.samples).sum();
    let mut text = format!(
        "{:.1} of {SECONDS} seconds came, gaps: {}",
        samples as f64 / f64::from(RATE),
        heard.gaps.len()
    );
    for gap in &heard.gaps {
        let seconds = gap.end.since(gap.start).as_secs_f64();
        text += &format!("\n  {seconds:.1} s were missed ({:?})", gap.reason);
    }
    if heard.states != ["hears"] {
        let states = match heard.states.is_empty() {
            true => "it never began to hear".to_string(),
            false => heard.states.join(", "),
        };
        text += &format!("\n  {states}");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(id: u32, parent: u32, file: &str) -> Process {
        Process {
            id,
            parent,
            file: file.to_string(),
        }
    }

    #[test]
    fn an_app_is_the_process_its_others_come_from() {
        let all = [
            process(0, 0, "[System Process]"),
            process(10, 4, "explorer.exe"),
            process(22, 20, "Talk.exe"),
            process(20, 10, "Talk.exe"),
            process(21, 20, "Talk.exe"),
            process(30, 10, "TalkHelper.exe"),
            process(40, 10, "twice.exe"),
            process(41, 10, "twice.exe"),
        ];
        assert_eq!(first_of("talk", &all), [20]);
        assert_eq!(first_of("TALK.EXE", &all), [20]);
        assert_eq!(first_of("twice", &all), [40, 41]);
        assert_eq!(first_of("gone", &all), [0; 0]);
        // Its own parent, as the first one in Windows' list.
        assert_eq!(first_of("[system process]", &all), [0]);
    }

    #[test]
    fn levels_are_in_decibels() {
        let level = |sound: &[f32]| {
            let mut second = Second::default();
            second.add(sound);
            second.levels()
        };
        assert_eq!(level(&[]), "nothing came");
        assert_eq!(level(&[0.0; 100]), "silence");
        assert_eq!(level(&[1.0, -1.0]), "0.0 (0.0)");
        assert_eq!(level(&[0.1, -0.1, 0.1, -0.1]), "-20.0 (-20.0)");
    }

    #[test]
    fn what_is_printed_names_the_way_and_every_gap() {
        assert_eq!(way(&[]), "not at all");
        assert_eq!(way(&[Captures::App]), "this app only");
        assert!(way(&[Captures::Everything; 2]).ends_with("and it was opened 2 times"));

        let mut heard = Heard::default();
        assert!(summary(&heard).ends_with("it never began to hear"));
        heard.seconds[0].add(&[0.0; RATE as usize]);
        note(&mut heard, Event::State(State::Listening));
        assert_eq!(summary(&heard), "1.0 of 20 seconds came, gaps: 0");
        let at = |seconds: i64| scribe_ambient_audio::Time(seconds * 1_000_000);
        for reason in [Reason::Off, Reason::Lost] {
            let (start, end) = (at(1), at(3));
            note(&mut heard, Event::Gap(Gap { start, end, reason }));
        }
        assert_eq!(
            summary(&heard),
            "1.0 of 20 seconds came, gaps: 1\n  2.0 s were missed (Lost)"
        );
    }
}
