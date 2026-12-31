//! Tells all-day listening which other apps have the microphone open
//! ([`Microphones`]). Only while its engine is open.
//!
//! Windows keeps a list for its own microphone symbol in the taskbar and for
//! Settings, "Recent activity": in the registry, beside the privacy switches
//! (`mic_state.rs`), with one key per app and the times it last began and
//! stopped. An end of 0 is a microphone in use. It has every app and every
//! microphone in one place, programs by their path and Store apps by their
//! package family, and the registry tells when it changes, so nothing is asked
//! again and again. (The other way, the audio sessions of every capture
//! device, has no single process for some sessions, and needs a registration
//! for each device and session that comes and goes.)
//!
//! Microsoft documents neither the values nor the 0. So it fails towards "in
//! use": a list that isn't there or can't be read is no promise that nobody
//! has the microphone.

use std::{
    fmt::Display,
    mem::size_of,
    sync::{mpsc, Arc},
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use scribe_ambient::{audio::Time, MicrophoneUser};
use windows::{
    core::{Owned, PCWSTR, PWSTR},
    Win32::{
        Foundation::{
            APPMODEL_ERROR_NO_PACKAGE, ERROR_NO_MORE_FILES, HANDLE, WAIT_EVENT, WAIT_FAILED,
            WAIT_OBJECT_0,
        },
        Storage::Packaging::Appx::GetPackageFamilyName,
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                TH32CS_SNAPPROCESS,
            },
            Registry::{
                RegNotifyChangeKeyValue, HKEY, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME,
            },
            SystemInformation::GetTickCount64,
            Threading::{
                CreateEventW, OpenProcess, SetEvent, WaitForMultipleObjects,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    },
};
use windows_registry::{Key, CURRENT_USER};

use super::{file_description, mic_state::CONSENT_STORE};
use crate::{
    ambient::calls::{
        is_packaged,
        process::{is_file_of, Listed},
        somebody, Entry, Microphones, OpenEntries, TellUsers,
    },
    process_info,
};

/// The programs in the list. Beside it are the Store apps.
const PROGRAMS: &str = "NonPackaged";
/// The list is read again after this without a change: an app that crashed may
/// leave its entry open.
const LOOK_AGAIN: Duration = Duration::from_secs(30);
/// And after this when it could not be read.
const TRY_AGAIN: Duration = Duration::from_secs(1);

/// The microphones of this PC, and who has them.
#[derive(Clone)]
pub(crate) struct TheseMicrophones {
    /// Where the list is, under HKEY_CURRENT_USER.
    list: String,
    /// This program as the list names it.
    own: Vec<String>,
}

impl Default for TheseMicrophones {
    fn default() -> Self {
        // As it was started, and as Windows says it runs.
        let started = std::env::current_exe().ok();
        let runs = process_info::identity(std::process::id()).map(|own| own.exe);
        let own = started.into_iter().chain(runs);
        Self {
            list: CONSENT_STORE.into(),
            own: own.map(|exe| in_the_list(&exe.to_string_lossy())).collect(),
        }
    }
}

impl Microphones for TheseMicrophones {
    fn users(&self) -> Result<Vec<MicrophoneUser>, String> {
        let list = CURRENT_USER.open(&self.list).map_err(no_list)?;
        self.look(&list, &mut OpenEntries::default())
    }

    fn watch(&self, tell: TellUsers) -> Result<Box<dyn Send>, String> {
        let end = Arc::new(Event::new()?);
        let (ready, answer) = mpsc::channel();
        let thread = {
            let (microphones, end) = (self.clone(), Arc::clone(&end));
            thread::Builder::new()
                .name("ambient-calls".into())
                .spawn(move || microphones.run(&tell, &end, &ready))
                .map_err(|error| error.to_string())?
        };
        let watch = Watch {
            end,
            thread: Some(thread),
        };
        answer
            .recv()
            .map_err(|_| "the thread for the microphone's users ended".to_string())??;
        Ok(Box::new(watch))
    }

    fn friendly_name(&self, app: &str) -> Option<String> {
        let program = if is_packaged(app) {
            let mut processes = processes()?.into_iter();
            let found = processes.find(|one| is_of_package(one.pid, app))?;
            process_info::identity(found.pid)?.exe
        } else {
            app.replace('#', "\\").into()
        };
        let name = file_description(&program)?.trim().to_string();
        (!name.is_empty()).then_some(name)
    }
}

/// The thread, until this is dropped.
struct Watch {
    end: Arc<Event>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.end.set();
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                log::error!("The thread for the microphone's users had panicked");
            }
        }
    }
}

impl TheseMicrophones {
    fn run(&self, tell: &TellUsers, end: &Event, ready: &mpsc::Sender<Result<(), String>>) {
        let changed = match Event::new() {
            Ok(changed) => changed,
            Err(error) => {
                let _ = ready.send(Err(error));
                return;
            }
        };
        let mut entries = OpenEntries::default();
        // With a list, Windows has been asked to tell of its next change.
        let mut list: Option<Key> = None;
        let mut is_first = true;
        let mut failed = false;
        loop {
            let users = match &list {
                Some(list) => self.look(list, &mut entries),
                None => self.open(&changed).and_then(|opened| {
                    let users = self.look(&opened, &mut entries);
                    list = Some(opened);
                    users
                }),
            };
            match users {
                Ok(users) => {
                    if failed {
                        log::info!("Windows says who has the microphone again");
                    }
                    failed = false;
                    tell(users);
                }
                Err(error) if is_first => {
                    let _ = ready.send(Err(error));
                    return;
                }
                Err(error) => {
                    if !failed {
                        log::error!("Nobody knows who has the microphone: {error}");
                    }
                    failed = true;
                    list = None;
                    tell(vec![somebody(now())]);
                }
            }
            if is_first {
                is_first = false;
                let _ = ready.send(Ok(()));
            }
            let patience = if failed { TRY_AGAIN } else { LOOK_AGAIN };
            const END: WAIT_EVENT = WAIT_OBJECT_0;
            const CHANGED: WAIT_EVENT = WAIT_EVENT(WAIT_OBJECT_0.0 + 1);
            // SAFETY: two events that are there until this function ends.
            let woken = unsafe {
                let events = [end.handle(), changed.handle()];
                WaitForMultipleObjects(&events, false, patience.as_millis() as u32)
            };
            match woken {
                END => return,
                // Asked again before the list is read, so that no change falls
                // in between. After a mere wait the last asking still holds.
                CHANGED => {
                    let asked = list.as_ref().map(|list| tell_of_a_change(list, &changed));
                    if let Some(Err(error)) = asked {
                        log::warn!("The microphone's users are looked up anew: {error}");
                        list = None;
                    }
                }
                WAIT_FAILED => {
                    log::error!("Nobody tells who has the microphone any more");
                    tell(vec![somebody(now())]);
                    return;
                }
                _ => {}
            }
        }
    }

    fn open(&self, changed: &Event) -> Result<Key, String> {
        let list = CURRENT_USER.open(&self.list).map_err(no_list)?;
        tell_of_a_change(&list, changed)?;
        Ok(list)
    }

    fn look(&self, list: &Key, open: &mut OpenEntries) -> Result<Vec<MicrophoneUser>, String> {
        let mut entries = Vec::new();
        for app in list.keys().map_err(no_list)? {
            if !app.eq_ignore_ascii_case(PROGRAMS) {
                entries.extend(open_entry(list, app));
            }
        }
        // Not there before the first program used a microphone.
        if let Ok(programs) = list.open(PROGRAMS) {
            for app in programs.keys().map_err(no_list)? {
                if !self.own.contains(&app.to_lowercase()) {
                    entries.extend(open_entry(&programs, app));
                }
            }
        }
        let now = now().0 as u64 * 10 + TO_1970;
        // SAFETY: asks for a number.
        let pc_since = now.saturating_sub(unsafe { GetTickCount64() } * 10_000);
        let in_use = open.in_use(entries, running_since, pc_since);
        Ok(in_use.iter().map(Entry::user).collect())
    }
}

/// From 1601 to 1970, in Windows' 100 ns.
const TO_1970: u64 = 116_444_736_000_000_000;

fn now() -> Time {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    Time(since.unwrap_or_default().as_micros() as i64)
}

fn no_list(error: impl Display) -> String {
    format!("Windows' list of who uses the microphone: {error}")
}

/// A program's path as the list has it, to compare.
pub(super) fn in_the_list(path: &str) -> String {
    path.replace('\\', "#").to_lowercase()
}

/// `None` when the app is not using the microphone, or was just removed.
fn open_entry(apps: &Key, app: String) -> Option<Entry> {
    let key = apps.open(&app).ok()?;
    let since = key.get_u64("LastUsedTimeStart").ok()?;
    let is_open = key.get_u64("LastUsedTimeStop").unwrap_or(0) == 0;
    (since > 0 && is_open).then_some(Entry { app, since })
}

/// Sets `changed` at the next change anywhere in the list, once. The thread
/// that asks must stay: Windows counts its end as a change.
fn tell_of_a_change(list: &Key, changed: &Event) -> Result<(), String> {
    // SAFETY: a key open for reading, which includes this, and an event; both
    // outlive the asking, or end it.
    let asked = unsafe {
        RegNotifyChangeKeyValue(
            HKEY(list.as_raw()),
            true,
            REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET,
            changed.handle(),
            true,
        )
    };
    asked.ok().map_err(|error| error.to_string())
}

/// When the oldest process of the app started, as [`OpenEntries::in_use`]
/// wants it.
fn running_since(entry: &Entry) -> Option<u64> {
    // Who can't be seen may be there.
    let Some(processes) = processes() else {
        return Some(0);
    };
    let is_of_app = |one: &Listed| match entry.is_packaged() {
        true => is_of_package(one.pid, &entry.app),
        // By its file alone: a path can be written in more than one way.
        false => is_file_of(&entry.app, &one.file),
    };
    let own = processes.into_iter().filter(is_of_app);
    own.map(|one| process_info::identity(one.pid).map_or(0, |own| own.start_time))
        .min()
}

/// Every process, or `None`: a list that ends early could leave one out.
pub(super) fn processes() -> Option<Vec<Listed>> {
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut processes = Vec::new();
    // SAFETY: Windows fills in a structure that says its own size; the
    // snapshot is closed at the end.
    unsafe {
        let snapshot = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?);
        let mut next = Process32FirstW(*snapshot, &mut entry);
        while next.is_ok() {
            let length = entry.szExeFile.iter().position(|unit| *unit == 0);
            let name = &entry.szExeFile[..length.unwrap_or(entry.szExeFile.len())];
            processes.push(Listed {
                pid: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                file: String::from_utf16_lossy(name),
                has_threads: entry.cntThreads > 0,
            });
            next = Process32NextW(*snapshot, &mut entry);
        }
        let end = next.err().map(|error| error.code());
        (end == Some(ERROR_NO_MORE_FILES.to_hresult())).then_some(processes)
    }
}

fn is_of_package(pid: u32, family: &str) -> bool {
    // SAFETY: a new handle, which is closed at the end.
    let process = unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        Owned::new(process)
    };
    let own = package_family(*process).ok().flatten();
    own.is_some_and(|own| own.eq_ignore_ascii_case(family))
}

/// The package a process is of, as the list names it. `None` for a program.
pub(super) fn package_family(process: HANDLE) -> windows::core::Result<Option<String>> {
    // A family name has at most 64 characters.
    let mut name = [0u16; 128];
    let mut length = name.len() as u32;
    // SAFETY: Windows writes no more than `length`, and says how much with the
    // 0 at the end.
    let answer = unsafe { GetPackageFamilyName(process, &mut length, PWSTR(name.as_mut_ptr())) };
    if answer == APPMODEL_ERROR_NO_PACKAGE {
        return Ok(None);
    }
    answer.ok()?;
    let name = &name[..(length as usize).saturating_sub(1).min(name.len())];
    Ok(Some(String::from_utf16_lossy(name)))
}

/// Lets one waiting thread go on, and is then unset again.
struct Event(Owned<HANDLE>);

// SAFETY: a handle of an event may be used by any thread.
unsafe impl Send for Event {}
// SAFETY: as above, by several at once.
unsafe impl Sync for Event {}

impl Event {
    fn new() -> Result<Self, String> {
        // SAFETY: a new event of this program, which nothing else closes.
        let event = unsafe {
            CreateEventW(None, false, false, PCWSTR::null()).map(|event| Self(Owned::new(event)))
        };
        event.map_err(|error| error.to_string())
    }

    fn handle(&self) -> HANDLE {
        *self.0
    }

    fn set(&self) {
        // SAFETY: the event is there as long as this is.
        if let Err(error) = unsafe { SetEvent(self.handle()) } {
            log::error!("A thread can't be ended: {error}");
        }
    }
}

/// A list of the test's own, in the registry of the user who runs it.
#[cfg(test)]
pub(crate) struct TestList {
    list: String,
}

#[cfg(test)]
impl TestList {
    pub fn new() -> Self {
        let list = format!(r"Software\ScribeTest-{}", uuid::Uuid::new_v4());
        CURRENT_USER.create(format!(r"{list}\{PROGRAMS}")).unwrap();
        Self { list }
    }

    /// The test program is another app here, unless it is `own`.
    pub fn microphones(&self, own: &[&str]) -> TheseMicrophones {
        TheseMicrophones {
            list: self.list.clone(),
            own: own.iter().map(|path| in_the_list(path)).collect(),
        }
    }

    /// As Windows writes it: the end first is 0, and then a time.
    pub fn write(&self, app: &str, start: u64, stop: u64) {
        let app = match is_packaged(app) {
            true => format!(r"{}\{app}", self.list),
            false => format!(r"{}\{PROGRAMS}\{app}", self.list),
        };
        let key = CURRENT_USER.create(app).unwrap();
        key.set_u64("LastUsedTimeStart", start).unwrap();
        key.set_u64("LastUsedTimeStop", stop).unwrap();
    }

    /// The program that runs the test, as the list names it.
    pub fn this_program() -> String {
        let exe = std::env::current_exe().unwrap();
        exe.to_string_lossy().replace('\\', "#")
    }

    pub fn now() -> u64 {
        now().0 as u64 * 10 + TO_1970
    }
}

#[cfg(test)]
impl Drop for TestList {
    fn drop(&mut self) {
        let _ = CURRENT_USER.remove_tree(&self.list);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::Receiver;

    const PATIENCE: Duration = Duration::from_secs(10);

    fn watch(microphones: &TheseMicrophones) -> (Box<dyn Send>, Receiver<Vec<MicrophoneUser>>) {
        let (told, users) = mpsc::channel();
        let watch = microphones.watch(Arc::new(move |users| {
            let _ = told.send(users);
        }));
        (watch.unwrap(), users)
    }

    /// Two values are written for one change, so there may be more than one
    /// word of it.
    fn until(users: &Receiver<Vec<MicrophoneUser>>, apps: &[&str]) -> Vec<MicrophoneUser> {
        loop {
            let users = users.recv_timeout(PATIENCE).expect("Windows tells");
            if users.iter().map(|user| user.app.as_str()).eq(apps.to_vec()) {
                return users;
            }
        }
    }

    #[test]
    fn windows_tells_when_an_app_opens_and_closes_the_microphone() {
        let list = TestList::new();
        let program = TestList::this_program();
        let gone = r"C:#Nowhere#NotRunning.exe";
        list.write(gone, TestList::now(), 0);
        let microphones = list.microphones(&[]);
        assert_eq!(microphones.users(), Ok(Vec::new()), "a crash left it open");

        let (watch, users) = watch(&microphones);
        until(&users, &[]);
        let start = TestList::now();
        list.write(&program, start, 0);
        let told = until(&users, &[&program]);
        assert_eq!(told[0].since, Time(((start - TO_1970) / 10) as i64));
        assert!(!told[0].name.contains('#') && !told[0].name.ends_with(".exe"));
        assert_eq!(microphones.users().unwrap(), told);

        // An app from the Store, beside the program, without a process.
        let store_app = "Example.TalkApp_8wekyb3d8bbwe";
        list.write(store_app, TestList::now(), 0);
        until(&users, &[store_app, &program]);
        list.write(&program, start, TestList::now());
        until(&users, &[store_app]);
        list.write(store_app, start, TestList::now());
        until(&users, &[]);

        drop(watch);
        // A second word of the last change may still be in line. After it the
        // thread is gone, and with it who could tell more.
        assert!(users.try_iter().all(|users| users.is_empty()));
        assert_eq!(users.try_recv(), Err(mpsc::TryRecvError::Disconnected));
    }

    #[test]
    fn this_program_is_no_other_app() {
        let list = TestList::new();
        let program = TestList::this_program();
        list.write(&program, TestList::now(), 0);
        let own = program.replace('#', "\\").to_uppercase();
        assert_eq!(list.microphones(&[&own]).users(), Ok(Vec::new()));
        assert_eq!(list.microphones(&[]).users().unwrap().len(), 1);
        let real = TheseMicrophones::default();
        assert!(real.own.contains(&program.to_lowercase()), "{:?}", real.own);
    }

    /// Without the list it does not listen; when the list goes later, somebody
    /// has the microphone until it is back.
    #[test]
    fn a_list_that_is_not_there_is_no_silence() {
        let list = TestList::new();
        let microphones = list.microphones(&[]);
        let (_watch, users) = watch(&microphones);
        until(&users, &[]);
        CURRENT_USER.remove_tree(&list.list).unwrap();
        assert_eq!(until(&users, &[""])[0].name, "another app");
        assert!(microphones.users().is_err());
        assert!(microphones.watch(Arc::new(|_| {})).is_err());
        CURRENT_USER.create(&list.list).unwrap();
        until(&users, &[]);
    }

    #[test]
    fn programs_have_the_name_windows_shows() {
        let microphones = TheseMicrophones::default();
        let windows = std::env::var("SystemRoot").unwrap();
        let explorer = format!(r"{windows}\explorer.exe").replace('\\', "#");
        let name = microphones.friendly_name(&explorer).unwrap();
        assert!(name.contains("Explorer"), "{name}");
        assert_eq!(microphones.friendly_name("C:#nothing#here.exe"), None);
        assert_eq!(microphones.friendly_name("Example.Nothing_x"), None);
    }
}
