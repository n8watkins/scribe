//! Which other apps have the microphone open while all-day listening is: each
//! is a call until the user says that everyone on it agreed. The engine
//! decides what follows from it (`scribe_ambient`, `questions.rs`); here it is
//! told.
//!
//! **Threads.** The PC tells on a thread of its own ("ambient-calls"), and the
//! microphone is closed right there, before anything else: not behind an order,
//! a dictation or a program's file that has to be read for its name.
//!
//! **Unknown is a call.** A PC that can't say who has the microphone does not
//! listen at all, and one that can't say it any more has "another app" that
//! does, until it can.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use scribe_ambient::{audio::Time, MicrophoneUser, Running};

use super::{lock, watch::Look};

#[cfg(any(windows, test))]
pub(crate) mod process;

/// Every other app that has the microphone open, whenever that may have
/// changed.
pub(crate) type TellUsers = Arc<dyn Fn(Vec<MicrophoneUser>) + Send + Sync>;

/// Who uses the PC's microphones, or made-up ones in the tests. Scribe itself
/// is never named.
pub(crate) trait Microphones: Send + Sync {
    fn users(&self) -> Result<Vec<MicrophoneUser>, String>;

    /// Tells until the answer is dropped, and first how it is now, before this
    /// returns. It lets go of `tell` then.
    fn watch(&self, tell: TellUsers) -> Result<Box<dyn Send>, String>;

    /// What `app` calls itself. May read a file, unlike the two above, which
    /// give a short name.
    fn friendly_name(&self, app: &str) -> Option<String>;
}

/// macOS and Linux, which have no all-day listening.
#[cfg(not(windows))]
pub(crate) struct TheseMicrophones;

#[cfg(not(windows))]
impl Microphones for TheseMicrophones {
    fn users(&self) -> Result<Vec<MicrophoneUser>, String> {
        Ok(Vec::new())
    }

    fn watch(&self, _: TellUsers) -> Result<Box<dyn Send>, String> {
        Ok(Box::new(()))
    }

    fn friendly_name(&self, _: &str) -> Option<String> {
        None
    }
}

/// The engine is told until the answer is dropped.
pub(super) fn follow(
    microphones: &Arc<dyn Microphones>,
    engine: &Arc<Running>,
    look: Look,
) -> Result<Box<dyn Send>, String> {
    let engine = Arc::clone(engine);
    let named = Arc::clone(microphones);
    let names: Mutex<HashMap<String, Option<String>>> = Mutex::default();
    let last = Mutex::new(0);
    microphones.watch(Arc::new(move |mut users| {
        let mut names = lock(&names);
        let mut unnamed = Vec::new();
        for user in &mut users {
            match names.get(&user.app) {
                Some(Some(name)) => user.name.clone_from(name),
                Some(None) => {}
                None => unnamed.push(user.app.clone()),
            }
        }
        // Which apps they are is nobody's business but the user's.
        if std::mem::replace(&mut *lock(&last), users.len()) != users.len() {
            log::info!("Other apps that have the microphone: {}", users.len());
        }
        tell(&engine, &users);
        look.microphone_users(&users);
        if unnamed.is_empty() {
            return;
        }
        for app in unnamed {
            let name = named.friendly_name(&app);
            if let Some(name) = &name {
                let same = users.iter_mut().filter(|user| user.app == app);
                same.for_each(|user| user.name.clone_from(name));
            }
            names.insert(app, name);
        }
        tell(&engine, &users);
        look.microphone_users(&users);
    }))
}

fn tell(engine: &Running, users: &[MicrophoneUser]) {
    if let Err(error) = engine.microphone_users(users) {
        log::error!("All-day listening can't follow who has the microphone: {error}");
    }
}

/// One app in Windows' list of who used the microphone, last since `since` and
/// not until any time: in use, or its end was never written down.
///
/// The list names a program by its path with `#` for `\`, and an app from the
/// Store by its package family. The rest of this file is about that list; it
/// is here because it needs no Windows to be tested.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Entry {
    pub app: String,
    /// In Windows' own time, 100 ns since 1601.
    pub since: u64,
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
impl Entry {
    pub fn is_packaged(&self) -> bool {
        is_packaged(&self.app)
    }

    pub fn user(&self) -> MicrophoneUser {
        /// From 1601 to 1970, in microseconds.
        const TO_1970: i64 = 11_644_473_600_000_000;
        MicrophoneUser {
            app: self.app.clone(),
            name: short_name(&self.app),
            since: Time((self.since / 10) as i64 - TO_1970),
        }
    }
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) fn is_packaged(app: &str) -> bool {
    !app.contains('#')
}

/// `Discord` of `C:#Users#me#Discord.exe`, `WindowsSoundRecorder` of
/// `Microsoft.WindowsSoundRecorder_8wekyb3d8bbwe`.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn short_name(app: &str) -> String {
    let name = if is_packaged(app) {
        let name = app.split('_').next().unwrap_or(app);
        name.rsplit('.').next().unwrap_or(name)
    } else {
        let file = app.rsplit('#').next().unwrap_or(app);
        let end = file.len().saturating_sub(4);
        match file.get(end..) {
            Some(ending) if ending.eq_ignore_ascii_case(".exe") => &file[..end],
            _ => file,
        }
    };
    name.to_string()
}

/// Tells which entries are of now. Windows leaves one open for good when it
/// went down, or the app did, before the end was written: a PC may have one of
/// years ago. As a call it would never end.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
#[derive(Default)]
pub(crate) struct OpenEntries {
    /// Of the last look. `None` before the first.
    known: Option<HashMap<Entry, Known>>,
}

#[derive(Clone, Copy)]
struct Known {
    is_over: bool,
    /// A process of the app was seen.
    ran: bool,
}

/// A clock that was put right in between must not end a call.
const CLOCK_MOVED: u64 = 5 * 60 * 10_000_000;

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
impl OpenEntries {
    /// Those of `entries` that are in use. `running_since` says when the
    /// oldest process of the app started, 0 if that can't be read, and `None`
    /// when it has none; `pc_since` when Windows did.
    ///
    /// - What opened while this looked is in use, until its app is gone.
    /// - What was open at the first look is in use only if a process of the
    ///   app is as old. Of a Store app without one, whose sound may be
    ///   recorded for it by Windows, it is enough that Windows is.
    pub fn in_use(
        &mut self,
        entries: Vec<Entry>,
        running_since: impl Fn(&Entry) -> Option<u64>,
        pc_since: u64,
    ) -> Vec<Entry> {
        let is_first = self.known.is_none();
        let before = self.known.take().unwrap_or_default();
        let mut known = HashMap::new();
        let mut in_use = Vec::new();
        for entry in entries {
            let old = before.get(&entry).copied();
            if let Some(over) = old.filter(|old| old.is_over) {
                known.insert(entry, over);
                continue;
            }
            let running = running_since(&entry);
            let ran = running.is_some() || old.is_some_and(|old| old.ran);
            let latest = entry.since.saturating_add(CLOCK_MOVED);
            let is_over = match (old, running) {
                (Some(_), None) => ran,
                (None, Some(started)) if is_first => started > latest,
                (None, None) if is_first => !entry.is_packaged() || pc_since > latest,
                _ => false,
            };
            known.insert(entry.clone(), Known { is_over, ran });
            if !is_over {
                in_use.push(entry);
            }
        }
        self.known = Some(known);
        in_use
    }
}

/// Stands for whoever has the microphone when that can't be told.
#[cfg(windows)]
pub(crate) fn somebody(now: Time) -> MicrophoneUser {
    MicrophoneUser {
        app: String::new(),
        name: "another app".into(),
        since: now,
    }
}

#[cfg(test)]
mod tests {
    use std::slice::from_ref;

    use super::*;

    const MINUTE: u64 = 60 * 10_000_000;
    const PROGRAM: &str = "C:#Program Files#Talk#Talk.exe";
    const STORE_APP: &str = "Example.TalkApp_8wekyb3d8bbwe";

    fn entry(app: &str, minute: u64) -> Entry {
        Entry {
            app: app.into(),
            since: minute * MINUTE,
        }
    }

    #[test]
    fn an_entry_becomes_an_app_with_a_name_and_a_time() {
        let user = Entry {
            app: PROGRAM.into(),
            // 2026-12-28T00:00:00Z.
            since: 134_428_896_000_000_000,
        }
        .user();
        assert_eq!((user.app.as_str(), user.name.as_str()), (PROGRAM, "Talk"));
        assert_eq!(user.since.to_string(), "2026-12-28T00:00:00.000Z");
        for (app, name) in [
            (STORE_APP, "TalkApp"),
            ("C:#a#talk.EXE", "talk"),
            ("C:#a#é.x", "é.x"),
            ("Talk_x", "Talk"),
        ] {
            assert_eq!(short_name(app), name);
        }
    }

    #[test]
    fn what_was_left_open_by_a_crash_is_no_call() {
        let look = |app: &str, running: Option<u64>| {
            let running = running.map(|minute| minute * MINUTE);
            let entries = vec![entry(app, 100)];
            let in_use = OpenEntries::default().in_use(entries, |_| running, 50 * MINUTE);
            in_use.len() == 1
        };
        // At the first look. The app runs since before, or can't be read.
        assert!(look(PROGRAM, Some(90)));
        assert!(look(PROGRAM, Some(0)));
        assert!(look(PROGRAM, Some(104)), "the clock was put right");
        // It was started again since, or does not run.
        assert!(!look(PROGRAM, Some(200)));
        assert!(!look(PROGRAM, None));
        assert!(!look(STORE_APP, Some(200)));
        assert!(look(STORE_APP, None), "Windows records for it");
        let before_the_start = vec![entry(STORE_APP, 40)];
        let mut entries = OpenEntries::default();
        let in_use = entries.in_use(before_the_start, |_| None, 50 * MINUTE);
        assert!(in_use.is_empty());
    }

    #[test]
    fn what_opens_later_is_a_call_until_its_app_is_gone() {
        let mut open = OpenEntries::default();
        let old = entry(PROGRAM, 10);
        let mut look = |entries: &[&Entry], running: Option<u64>| {
            let running = running.map(|minute| minute * MINUTE);
            let entries = entries.iter().map(|entry| (*entry).clone()).collect();
            open.in_use(entries, |_| running, 0)
        };
        assert!(look(&[&old], Some(90)).is_empty());
        assert!(look(&[&old], Some(5)).is_empty(), "over is over");

        // Whatever the clock and the processes say.
        let new = entry(PROGRAM, 20);
        assert_eq!(look(&[&new], None), from_ref(&new));
        assert_eq!(look(&[&new], None), from_ref(&new));
        assert_eq!(look(&[&new], Some(90)), from_ref(&new));
        assert!(look(&[&new], None).is_empty(), "it crashed");
        assert!(look(&[&new], Some(95)).is_empty(), "and runs again");
        let again = entry(PROGRAM, 30);
        assert_eq!(look(&[&again], Some(95)), from_ref(&again));
        assert!(look(&[], Some(95)).is_empty());
    }
}
