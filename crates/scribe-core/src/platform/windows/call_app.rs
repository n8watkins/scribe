//! Finds the process of the app a call is in, so that its sound can be
//! captured, and notices when the app has closed. The rule is in
//! `ambient/calls/process.rs`; here Windows is asked.
//!
//! An app is named as the list of who has the microphone names it
//! (`mic_users.rs`): a program by its path, a Store app by its package.
//!
//! Only names, paths and start times of processes are read, and nothing of it
//! is logged: which apps run is nobody's business but the user's.
//!
//! **Two copies of one app** have the same name in that list. Which of them
//! has the microphone open is in the audio sessions of the microphones. No
//! microphone is opened for that. The question goes to another program,
//! Windows' audio service, so it is asked on a thread of its own and not
//! waited for long.

use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::Duration,
};

use scribe_ambient::CallApp;
use windows::{
    core::{Interface, Owned, PWSTR},
    Win32::{
        Foundation::{ERROR_INVALID_PARAMETER, FILETIME, HANDLE, STILL_ACTIVE},
        Media::Audio::{
            eCapture, AudioSessionStateActive, IAudioSessionControl, IAudioSessionControl2,
            IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
            DEVICE_STATE_ACTIVE,
        },
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
            },
            RemoteDesktop::ProcessIdToSessionId,
            Threading::{
                GetCurrentProcessId, GetExitCodeProcess, GetProcessTimes, OpenProcess,
                QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    },
};

use super::mic_users::{in_the_list, package_family, processes};
use crate::ambient::calls::{
    is_packaged,
    process::{Facts, Found, Look},
};

/// Longest wait for the audio service, about which copy of an app hears the
/// microphone.
const PATIENCE: Duration = Duration::from_millis(100);
/// Windows' longest path, with the 0 at its end.
const LONGEST_PATH: usize = 32_768;

/// The app of the call, from one question to the next.
#[derive(Default)]
pub(super) struct CallApps {
    found: Found,
    hearing: Hearing,
}

impl CallApps {
    pub fn call_app(&mut self, app: &str) -> CallApp {
        ask(&mut self.found, app, || {
            self.hearing.ask(hear_a_microphone, PATIENCE)
        })
    }
}

fn ask(found: &mut Found, app: &str, microphone: impl FnOnce() -> Vec<u32>) -> CallApp {
    let Some(listed) = processes() else {
        return CallApp::Unknown;
    };
    // SAFETY: asks for a number.
    let session = session(unsafe { GetCurrentProcessId() });
    let packaged = is_packaged(app);
    let mut path = vec![0; LONGEST_PATH];
    let look = |pid| look_at(pid, packaged, session, &mut path);
    found.call_app(app, &listed, look, microphone)
}

/// `path` is room for one.
fn look_at(pid: u32, packaged: bool, own_session: Option<u32>, path: &mut [u16]) -> Look {
    // SAFETY: a new handle, which is closed at the end.
    let process = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(process) => unsafe { Owned::new(process) },
        // What Windows says of a number that nobody has.
        Err(error) if error.code() == ERROR_INVALID_PARAMETER.to_hresult() => return Look::Ended,
        Err(_) => return Look::Refused,
    };
    let app = match packaged {
        true => package_family(*process),
        false => path_of(*process, path).map(|path| Some(in_the_list(&path))),
    };
    let since = started(*process);
    // Last, so that all of the above was read while it ran.
    let mut code = 0;
    // SAFETY: writes one number.
    let exited = unsafe { GetExitCodeProcess(*process, &mut code) };
    if exited.is_ok() && code != STILL_ACTIVE.0 as u32 {
        return Look::Ended;
    }
    let (Ok(app), Ok(since)) = (app, since) else {
        return Look::Refused;
    };
    // Only of those that may be the app does it matter whose they are.
    let is_ours = app.is_none() || session(pid).is_none_or(|session| Some(session) == own_session);
    Look::Runs(Facts {
        app,
        since,
        is_ours,
    })
}

fn path_of(process: HANDLE, room: &mut [u16]) -> windows::core::Result<String> {
    let mut length = room.len() as u32;
    let to = PWSTR(room.as_mut_ptr());
    // SAFETY: Windows writes no more than `length`, and says how much.
    unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, to, &mut length)? };
    Ok(String::from_utf16_lossy(&room[..length as usize]))
}

fn started(process: HANDLE) -> windows::core::Result<u64> {
    let mut start = FILETIME::default();
    let [mut end, mut kernel, mut user] = [FILETIME::default(); 3];
    // SAFETY: writes four times.
    unsafe { GetProcessTimes(process, &mut start, &mut end, &mut kernel, &mut user)? };
    Ok(u64::from(start.dwHighDateTime) << 32 | u64::from(start.dwLowDateTime))
}

/// Of the users who are signed in at once, each has one.
fn session(pid: u32) -> Option<u32> {
    let mut session = 0;
    // SAFETY: writes one number.
    unsafe { ProcessIdToSessionId(pid, &mut session) }.ok()?;
    Some(session)
}

/// Asks which processes hear a microphone, one question at a time.
#[derive(Default)]
struct Hearing {
    /// A question that took too long. Its answer is of no use any more.
    late: Option<Receiver<Vec<u32>>>,
}

impl Hearing {
    /// None when the answer isn't there in time.
    fn ask(
        &mut self,
        hear: impl FnOnce() -> Vec<u32> + Send + 'static,
        patience: Duration,
    ) -> Vec<u32> {
        if let Some(late) = &self.late {
            if late.try_recv() == Err(TryRecvError::Empty) {
                return Vec::new();
            }
        }
        let (tell, answer) = mpsc::channel();
        let thread = thread::Builder::new().name("ambient-copies".into());
        if thread.spawn(move || tell.send(hear())).is_err() {
            return Vec::new();
        }
        let heard = answer.recv_timeout(patience);
        self.late = (heard == Err(mpsc::RecvTimeoutError::Timeout)).then_some(answer);
        heard.unwrap_or_default()
    }
}

/// The processes that have a microphone of this PC open, on a thread that has
/// used no COM.
fn hear_a_microphone() -> Vec<u32> {
    // SAFETY: balanced below, after everything that uses it is gone.
    if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
        return Vec::new();
    }
    let pids = microphones().map(|microphones| {
        let of_each = microphones.iter().filter_map(|one| hear(one).ok());
        of_each.flatten().collect()
    });
    // SAFETY: once for the one above. The interfaces are gone.
    unsafe { CoUninitialize() };
    pids.unwrap_or_default()
}

fn microphones() -> windows::core::Result<Vec<IMMDevice>> {
    // SAFETY: COM runs on this thread.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let devices = devices.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
        (0..devices.GetCount()?)
            .map(|at| devices.Item(at))
            .collect()
    }
}

fn hear(microphone: &IMMDevice) -> windows::core::Result<Vec<u32>> {
    // SAFETY: COM runs on this thread.
    unsafe {
        let manager: IAudioSessionManager2 = microphone.Activate(CLSCTX_ALL, None)?;
        let sessions = manager.GetSessionEnumerator()?;
        // One that can't be read says nothing about the others.
        let hears = |at| hears(&sessions.GetSession(at).ok()?).ok()?;
        Ok((0..sessions.GetCount()?).filter_map(hears).collect())
    }
}

/// The process of a session, while it has the microphone open.
fn hears(session: &IAudioSessionControl) -> windows::core::Result<Option<u32>> {
    let session: IAudioSessionControl2 = session.cast()?;
    // SAFETY: COM runs on this thread.
    unsafe {
        match session.GetState()? == AudioSessionStateActive {
            // Of several processes it is the one that began the session.
            true => session.GetProcessId().map(Some),
            false => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        io::Write,
        os::windows::process::CommandExt,
        path::PathBuf,
        process::{Child, ChildStdin, Command, Stdio},
        time::Instant,
    };

    use windows::Win32::System::Threading::{GetCurrentThread, GetThreadTimes, CREATE_NO_WINDOW};
    use CallApp::{Closed, Running, Unknown};

    use super::*;

    /// A program of the test's own: a copy of Windows' command line, which
    /// waits for commands from the test. It has no window, and ends when the
    /// test does.
    struct Program {
        folder: tempfile::TempDir,
    }

    /// A process of it that the test started, with those that one starts.
    struct Started {
        process: Child,
        /// All of them read from it, and end when it is closed.
        commands: Option<ChildStdin>,
    }

    impl Program {
        fn new() -> Self {
            let folder = tempfile::tempdir().unwrap();
            let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
            let program = Self { folder };
            fs::copy(windows.join(r"System32\cmd.exe"), program.path()).unwrap();
            program
        }

        fn path(&self) -> PathBuf {
            // Without the short names of folders a test's folder can have.
            let folder = self.folder.path().canonicalize().unwrap();
            let folder = folder.to_string_lossy().replace(r"\\?\", "");
            PathBuf::from(folder).join("ScribeTestCall.exe")
        }

        /// As the list of who has the microphone names it.
        fn app(&self) -> String {
            self.path().to_string_lossy().replace('\\', "#")
        }

        fn start(&self) -> Started {
            let mut process = Command::new(self.path())
                .args(["/d", "/q"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW.0)
                .spawn()
                .unwrap();
            let commands = process.stdin.take();
            Started { process, commands }
        }

        /// All processes of it, those that were started first in front.
        fn running(&self) -> Vec<u32> {
            let mut path = vec![0; LONGEST_PATH];
            let app = self.app().to_lowercase();
            let mut running = Vec::new();
            for one in processes().unwrap() {
                if !one.file.eq_ignore_ascii_case("ScribeTestCall.exe") {
                    continue;
                }
                match look_at(one.pid, false, None, &mut path) {
                    Look::Runs(facts) if facts.app.as_ref() == Some(&app) => {
                        running.push((facts.since, one.pid));
                    }
                    _ => {}
                }
            }
            running.sort_unstable();
            running.into_iter().map(|(_, pid)| pid).collect()
        }

        fn until_running(&self, count: usize) -> Vec<u32> {
            let from = Instant::now();
            loop {
                let running = self.running();
                if running.len() == count {
                    return running;
                }
                let waited = from.elapsed();
                assert!(waited < Duration::from_secs(20), "{running:?}, not {count}");
                thread::sleep(Duration::from_millis(20));
            }
        }
    }

    impl Started {
        fn pid(&self) -> u32 {
            self.process.id()
        }

        /// The last process starts another of the same program.
        fn start_child(&mut self, program: &Program) -> u32 {
            let before = program.running();
            let commands = self.commands.as_mut().unwrap();
            writeln!(commands, "\"{}\" /d /q\r", program.path().display()).unwrap();
            commands.flush().unwrap();
            let running = program.until_running(before.len() + 1);
            *running.iter().find(|pid| !before.contains(pid)).unwrap()
        }

        /// Ends the one that the test started. Windows still knows of it, as
        /// this holds on to it.
        fn end_first(&mut self) {
            self.process.kill().unwrap();
            self.process.wait().unwrap();
        }
    }

    impl Drop for Started {
        fn drop(&mut self) {
            self.commands = None;
            let _ = self.process.kill();
            let _ = self.process.wait();
        }
    }

    fn nobody() -> Vec<u32> {
        Vec::new()
    }

    fn call_app(found: &mut Found, program: &Program) -> CallApp {
        ask(found, &program.app(), nobody)
    }

    /// The first answer that is one. While a process is on its way out it is
    /// not known what it leaves, and then nothing else may be said.
    fn settled(found: &mut Found, program: &Program) -> CallApp {
        let from = Instant::now();
        loop {
            let answer = call_app(found, program);
            if answer != Unknown || from.elapsed() > Duration::from_secs(20) {
                return answer;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Past the test harness, which hides what a passing test prints.
    fn say(what: &str) {
        let _ = writeln!(std::io::stderr(), "\ncall app: {what}");
    }

    #[test]
    fn it_is_the_process_the_others_come_from_until_the_app_closes() {
        let program = Program::new();
        let mut found = Found::default();
        assert_eq!(call_app(&mut found, &program), Unknown, "never seen");

        let mut app = program.start();
        let child = app.start_child(&program);
        let grandchild = app.start_child(&program);
        assert_eq!(program.running(), [app.pid(), child, grandchild]);
        assert_eq!(call_app(&mut found, &program), Running(app.pid()));
        // Whatever the letters look like.
        let shouted = program.app().to_uppercase();
        let answer = ask(&mut Found::default(), &shouted, nobody);
        assert_eq!(answer, Running(app.pid()));

        // The first ends, and what it started goes on.
        app.end_first();
        program.until_running(2);
        assert_eq!(settled(&mut found, &program), Running(child));

        // All end, and Windows still knows the first.
        app.commands = None;
        program.until_running(0);
        assert_eq!(settled(&mut found, &program), Closed);

        let again = program.start();
        program.until_running(1);
        assert_ne!(again.pid(), app.pid());
        assert_eq!(call_app(&mut found, &program), Running(again.pid()));
        drop(again);
        program.until_running(0);
        assert_eq!(settled(&mut found, &program), Closed);
    }

    #[test]
    fn of_two_copies_it_is_the_one_that_hears_the_microphone() {
        let program = Program::new();
        let mut found = Found::default();
        let first = program.start();
        program.until_running(1);
        let mut second = program.start();
        program.until_running(2);
        let child = second.start_child(&program);

        assert_eq!(call_app(&mut found, &program), Running(first.pid()));
        let heard = ask(&mut found, &program.app(), || vec![child]);
        assert_eq!(heard, Running(second.pid()));
        assert_eq!(call_app(&mut found, &program), Running(second.pid()));
        drop(second);
        program.until_running(1);
        assert_eq!(settled(&mut found, &program), Running(first.pid()));
    }

    #[test]
    fn an_app_whose_file_is_renamed_has_not_closed() {
        let program = Program::new();
        let mut found = Found::default();
        let app = program.start();
        program.until_running(1);
        assert_eq!(call_app(&mut found, &program), Running(app.pid()));
        fs::rename(program.path(), program.path().with_file_name("old.exe")).unwrap();
        assert_eq!(call_app(&mut found, &program), Running(app.pid()));
    }

    /// Every app with a package that runs here, if there are any.
    #[test]
    fn an_app_with_a_package_is_found() {
        let mut path = vec![0; LONGEST_PATH];
        let mut packages: Vec<String> = processes()
            .unwrap()
            .iter()
            .filter_map(|one| match look_at(one.pid, true, None, &mut path) {
                Look::Runs(facts) => facts.app,
                _ => None,
            })
            .collect();
        packages.sort_unstable();
        packages.dedup();
        let is_found = |package: &&String| {
            // One may end meanwhile, or belong to another user.
            let answer = ask(&mut Found::default(), package, nobody);
            assert_ne!(answer, Closed);
            answer != Unknown
        };
        let (all, found) = (packages.len(), packages.iter().filter(is_found).count());
        say(&format!(
            "{all} apps with a package run here, {found} found"
        ));
        let nothing = ask(&mut Found::default(), "Example.Nothing_x", nobody);
        assert_eq!(nothing, Unknown);
    }

    /// It is asked once a second for as long as a call lasts.
    #[test]
    fn it_takes_little_time() {
        const TIMES: u32 = 200;
        let program = Program::new();
        let app = program.start();
        program.until_running(1);
        let listed = processes().unwrap().len();
        for (what, name) in [
            ("a program", program.app()),
            ("an app with a package", "Example.Nothing_x".into()),
        ] {
            let mut found = Found::default();
            let (from, worked) = (Instant::now(), worked());
            for _ in 0..TIMES {
                ask(&mut found, &name, nobody);
            }
            let (took, worked) = (from.elapsed() / TIMES, (self::worked() - worked) / TIMES);
            say(&format!(
                "{what} among {listed} processes: {took:?} for each question, {worked:?} of it \
                 the processor's"
            ));
            assert!(took < Duration::from_millis(100), "{took:?}");
        }
        drop(app);
    }

    /// The processor time of this thread.
    fn worked() -> Duration {
        let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
        // SAFETY: writes four times.
        unsafe {
            let thread = GetCurrentThread();
            GetThreadTimes(thread, &mut start, &mut end, &mut kernel, &mut user).unwrap();
        }
        let time =
            |time: FILETIME| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
        Duration::from_nanos((time(kernel) + time(user)) * 100)
    }

    #[test]
    fn an_audio_service_that_hangs_holds_nobody_up() {
        const LONG: Duration = Duration::from_secs(20);
        let mut hearing = Hearing::default();
        assert_eq!(hearing.ask(|| vec![7], LONG), [7]);
        let (goes_on, hangs) = mpsc::channel::<()>();
        let hang = move || {
            let _ = hangs.recv();
            vec![7]
        };
        assert!(hearing.ask(hang, Duration::from_millis(1)).is_empty());
        let from = Instant::now();
        assert!(hearing.ask(|| vec![8], LONG).is_empty(), "one at a time");
        assert!(from.elapsed() < LONG, "and nobody waits for it again");
        drop(goes_on);
        // The late answer is dropped.
        let heard = loop {
            let heard = hearing.ask(|| vec![8], LONG);
            if !heard.is_empty() || from.elapsed() > LONG {
                break heard;
            }
            thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(heard, [8]);
    }

    /// Only on GitHub's machines: it opens no microphone, but asks about them.
    #[test]
    fn windows_says_who_hears_a_microphone() {
        if std::env::var("GITHUB_ACTIONS").is_ok_and(|on| on == "true") {
            let from = Instant::now();
            let heard = thread::spawn(hear_a_microphone).join().unwrap();
            let took = from.elapsed();
            say(&format!(
                "{} hear a microphone, said in {took:?}",
                heard.len()
            ));
        }
    }
}
