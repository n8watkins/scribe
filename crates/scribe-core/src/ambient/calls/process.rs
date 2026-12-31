//! Which process a call's app is, for the capture of its sound, and whether it
//! has closed ([`Found::call_app`]). The rule alone: what Windows says comes
//! from `platform/windows/call_app.rs`, so this needs no Windows to be tested.
//!
//! An app is many processes with one name. The one wanted is the first: the
//! one all its others come from, because Windows captures a process with all
//! below it.
//!
//! **Closed ends the recording**, so it is said only of an app that was seen
//! running, when certainly none of its processes is left. Everything else that
//! is not known is [`CallApp::Unknown`]: then the call ends when the app lets
//! go of the microphone.

use std::collections::{BTreeSet, HashMap, HashSet};

use scribe_ambient::CallApp;

use super::is_packaged;

/// What Windows tells of every process, also of one it doesn't let Scribe
/// look at.
#[derive(Debug, Clone)]
pub(crate) struct Listed {
    pub pid: u32,
    /// Who started it. That one may have ended, and another may have its
    /// number by now.
    pub parent: u32,
    /// The name of its file, without the folder.
    pub file: String,
    /// Without threads it had ended already, and somebody still holds on to
    /// it.
    pub has_threads: bool,
}

/// What a closer look at a process says.
#[derive(Debug, Clone)]
pub(crate) enum Look {
    Runs(Facts),
    /// It has ended.
    Ended,
    /// Windows doesn't let Scribe look.
    Refused,
}

#[derive(Debug, Clone)]
pub(crate) struct Facts {
    /// Its app, as the list of who has the microphone names it. `None` for a
    /// program when a Store app is looked for.
    pub app: Option<String>,
    /// When it started, in Windows' own time.
    pub since: u64,
    /// It belongs to the user at this PC, not to another who is signed in too.
    pub is_ours: bool,
}

/// Whether a program's file has this name. It may still be another program,
/// or the same with its path written in another way.
pub(crate) fn is_file_of(app: &str, file: &str) -> bool {
    let end = format!("#{}", file.to_lowercase());
    app.to_lowercase().ends_with(&end)
}

/// The app asked about last, and what was seen of it.
#[derive(Debug, Default)]
pub(crate) struct Found {
    app: String,
    /// The files its processes had. Empty: it was never seen running.
    files: HashSet<String>,
    /// The answer before, with its start.
    process: Option<(u32, u64)>,
}

impl Found {
    /// `app` is a name of the list of who has the microphone, `listed` all
    /// processes of the PC. `microphone` says which processes hear one right
    /// now, as far as that can be known; it is asked only when there is more
    /// than one copy of the app.
    pub fn call_app(
        &mut self,
        app: &str,
        listed: &[Listed],
        look: impl FnMut(u32) -> Look,
        microphone: impl FnOnce() -> Vec<u32>,
    ) -> CallApp {
        // Somebody has the microphone, and nobody knows who.
        if app.is_empty() {
            return CallApp::Unknown;
        }
        if self.app != app {
            *self = Self {
                app: app.into(),
                ..Self::default()
            };
        }
        let mut tree = Tree {
            listed: listed.iter().map(|one| (one.pid, one)).collect(),
            look,
            seen: HashMap::new(),
            own: HashSet::new(),
            unsure: HashSet::new(),
        };
        let namesake = self.sort(listed, &mut tree);

        let own: Vec<u32> = tree.own.iter().copied().collect();
        let first = own.iter().filter_map(|pid| tree.first(*pid).ok()?);
        let mut first: BTreeSet<(u64, u32)> = first.collect();
        if first.is_empty() {
            let gone = own.is_empty() && tree.unsure.is_empty() && !namesake;
            return match gone && !self.files.is_empty() {
                true => CallApp::Closed,
                false => CallApp::Unknown,
            };
        }

        // Two copies of the app, or one that Scribe may not look at beside
        // one that it may.
        let unsure: Vec<u32> = tree.unsure.iter().copied().collect();
        let apart = |pid: &u32| !matches!(tree.first(*pid), Ok(Some(_)));
        if first.len() > 1 || unsure.iter().any(apart) {
            let mut hear = BTreeSet::new();
            let mut may_hear = false;
            for pid in microphone() {
                match tree.first(pid) {
                    Ok(Some(copy)) => {
                        hear.insert(copy);
                    }
                    Ok(None) => may_hear |= tree.unsure.contains(&pid),
                    Err(Unsure) => may_hear = true,
                }
            }
            if !hear.is_empty() {
                first = hear;
            } else if may_hear {
                return CallApp::Unknown;
            }
        }
        // The one from before, and else the oldest, so that a copy that is
        // started later changes nothing.
        let before = self.process.map(|(pid, since)| (since, pid));
        let before = before.filter(|before| first.contains(before));
        let Some((since, pid)) = before.or_else(|| first.first().copied()) else {
            return CallApp::Unknown;
        };
        self.process = Some((pid, since));
        CallApp::Running(pid)
    }

    /// Finds the app's processes, and those that may be. Whether there is
    /// also a program with the same file name in another folder: that may be
    /// the app, with its path written in another way.
    fn sort<L: FnMut(u32) -> Look>(&mut self, listed: &[Listed], tree: &mut Tree<'_, L>) -> bool {
        let packaged = is_packaged(&self.app);
        let name = self.app.to_lowercase();
        let mut namesake = false;
        let mut unsure = Vec::new();
        for one in listed {
            // Number 0 is what Windows does when it does nothing.
            if one.pid == 0 || !(packaged || is_file_of(&self.app, &one.file)) {
                continue;
            }
            match tree.look(one.pid) {
                Look::Runs(facts) if !facts.is_ours => {}
                Look::Runs(facts) => {
                    // The path changes when a running program's file is
                    // renamed, as browsers do for an update.
                    let is_known = self.process == Some((one.pid, facts.since));
                    if is_known || facts.app.is_some_and(|app| app.to_lowercase() == name) {
                        tree.own.insert(one.pid);
                        self.files.insert(one.file.to_lowercase());
                    } else {
                        namesake |= !packaged;
                    }
                }
                Look::Ended if !one.has_threads => {}
                // It ended after the list was made, and may have started
                // another before that.
                Look::Ended | Look::Refused => unsure.push(one),
            }
        }
        // Of a Store app only its package is known, which a refused process
        // doesn't tell. There are always some: they are Windows' own.
        unsure.retain(|one| !packaged || self.files.contains(&one.file.to_lowercase()));
        tree.unsure = unsure.iter().map(|one| one.pid).collect();
        namesake
    }
}

/// What a process comes from may be of the app, and can't be looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Unsure;

/// The PC's processes, and who started whom.
struct Tree<'a, L> {
    listed: HashMap<u32, &'a Listed>,
    look: L,
    seen: HashMap<u32, Look>,
    /// Those of the app.
    own: HashSet<u32>,
    /// Those that may be of the app.
    unsure: HashSet<u32>,
}

impl<L: FnMut(u32) -> Look> Tree<'_, L> {
    /// Each is looked at once.
    fn look(&mut self, pid: u32) -> Look {
        let look = &mut self.look;
        self.seen.entry(pid).or_insert_with(|| look(pid)).clone()
    }

    /// The first process of the app that this one comes from, or is itself,
    /// with its start before its number. Other programs may be in between.
    fn first(&mut self, pid: u32) -> Result<Option<(u64, u32)>, Unsure> {
        let mut first = None;
        let mut child_since = u64::MAX;
        let mut at = pid;
        for _ in 0..self.listed.len() {
            let Some(one) = self.listed.get(&at).copied() else {
                break;
            };
            match self.look(at) {
                // Whoever started later than its child has only the number of
                // the one that started it.
                Look::Runs(facts) if facts.since <= child_since => {
                    if self.own.contains(&at) {
                        first = Some((facts.since, at));
                    }
                    child_since = facts.since;
                }
                Look::Runs(_) => break,
                _ if at == pid => {}
                _ if self.unsure.contains(&at) => return Err(Unsure),
                _ => break,
            }
            if one.parent == at {
                break;
            }
            at = one.parent;
        }
        Ok(first)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use CallApp::{Closed, Running, Unknown};

    const CHROME: &str = "C:#Program Files#Google#Chrome#Application#chrome.exe";
    const STORE_APP: &str = "Example.TalkApp_8wekyb3d8bbwe";
    const DESKTOP: u32 = 10;

    /// A made-up PC with a desktop that programs are started from.
    #[derive(Clone)]
    struct Pc {
        processes: Vec<(Listed, Look)>,
        hear: Vec<u32>,
    }

    fn runs(app: Option<&str>, since: u64) -> Look {
        Look::Runs(Facts {
            app: app.map(Into::into),
            since,
            is_ours: true,
        })
    }

    impl Pc {
        fn new() -> Self {
            let pc = Self {
                processes: Vec::new(),
                hear: Vec::new(),
            };
            pc.with(0, 0, "[System Process]", Look::Refused)
                .with(4, 0, "System", Look::Refused)
                .with(5, 4, "svchost.exe", Look::Refused)
                .with(DESKTOP, 9, "explorer.exe", runs(None, 100))
        }

        fn with(mut self, pid: u32, parent: u32, file: &str, look: Look) -> Self {
            let listed = Listed {
                pid,
                parent,
                file: file.into(),
                has_threads: true,
            };
            self.processes.push((listed, look));
            self
        }

        fn chrome(self, pid: u32, parent: u32, since: u64) -> Self {
            self.with(pid, parent, "chrome.exe", runs(Some(CHROME), since))
        }

        fn without(mut self, pid: u32) -> Self {
            self.processes.retain(|(listed, _)| listed.pid != pid);
            self
        }

        /// These have a microphone open.
        fn heard_by(mut self, pids: &[u32]) -> Self {
            self.hear = pids.to_vec();
            self
        }

        fn ask(&self, found: &mut Found, app: &str) -> CallApp {
            let ask = |processes: &[(Listed, Look)], found: &mut Found| {
                let listed: Vec<_> = processes.iter().map(|one| one.0.clone()).collect();
                let look = |pid| {
                    let one = processes.iter().find(|one| one.0.pid == pid);
                    one.expect("only what is listed is looked at").1.clone()
                };
                found.call_app(app, &listed, look, || self.hear.clone())
            };
            // Windows gives them in no order that counts.
            let mut backwards = self.processes.clone();
            backwards.reverse();
            let mut other = Found {
                app: found.app.clone(),
                files: found.files.clone(),
                process: found.process,
            };
            let answer = ask(&self.processes, found);
            assert_eq!(ask(&backwards, &mut other), answer);
            answer
        }
    }

    /// Asked for the first time.
    fn first(pc: &Pc, app: &str) -> CallApp {
        pc.ask(&mut Found::default(), app)
    }

    /// Asked after the app was seen running.
    fn later(pc: &Pc, app: &str) -> CallApp {
        let mut found = Found::default();
        let before = Pc::new().with(900, DESKTOP, "chrome.exe", runs(Some(app), 900));
        assert_eq!(before.ask(&mut found, app), Running(900));
        pc.ask(&mut found, app)
    }

    #[test]
    fn of_many_processes_it_is_the_one_all_others_come_from() {
        let browser = Pc::new()
            .chrome(24, 20, 230)
            .chrome(20, DESKTOP, 200)
            .chrome(21, 20, 201)
            .chrome(22, 20, 201)
            .chrome(23, 21, 220);
        assert_eq!(first(&browser, CHROME), Running(20));
        assert_eq!(first(&browser, &CHROME.to_uppercase()), Running(20));
        // Its sound comes from one of them.
        assert_eq!(first(&browser.heard_by(&[23]), CHROME), Running(20));
    }

    #[test]
    fn another_program_in_between_changes_nothing() {
        let pc = Pc::new()
            .chrome(20, DESKTOP, 200)
            .with(21, 20, "helper.exe", runs(None, 210))
            .chrome(22, 21, 220);
        assert_eq!(first(&pc, CHROME), Running(20));
    }

    #[test]
    fn a_parent_that_ended_is_no_parent() {
        let left = Pc::new().chrome(21, 20, 210).chrome(22, 21, 220);
        assert_eq!(first(&left, CHROME), Running(21));
        // Another program has its number now, or one of the app's own.
        let reused = left.clone().with(20, DESKTOP, "notes.exe", runs(None, 300));
        assert_eq!(first(&reused, CHROME), Running(21));
        let reused = left.chrome(20, 22, 300);
        assert_eq!(first(&reused, CHROME), Running(21));
    }

    #[test]
    fn processes_that_name_each_other_are_no_endless_loop() {
        let pc = Pc::new().chrome(20, 21, 200).chrome(21, 20, 200);
        assert!(matches!(first(&pc, CHROME), Running(20 | 21)));
        let pc = Pc::new().chrome(20, 20, 200);
        assert_eq!(first(&pc, CHROME), Running(20));
    }

    #[test]
    fn of_two_copies_it_is_the_one_with_the_microphone() {
        let two = Pc::new()
            .chrome(20, DESKTOP, 200)
            .chrome(21, 20, 210)
            .chrome(30, DESKTOP, 300)
            .chrome(31, 30, 310);
        assert_eq!(first(&two, CHROME), Running(20), "nobody knows: the oldest");
        let other_app = two.clone().heard_by(&[DESKTOP, 77]);
        assert_eq!(first(&other_app, CHROME), Running(20));

        let mut found = Found::default();
        let second = two.clone().heard_by(&[31]);
        assert_eq!(second.ask(&mut found, CHROME), Running(30));
        // It stays with that one while it is muted, and when another comes.
        assert_eq!(two.ask(&mut found, CHROME), Running(30));
        let three = two.clone().chrome(5000, DESKTOP, 150);
        assert_eq!(three.ask(&mut found, CHROME), Running(30));
        let both = two.clone().heard_by(&[21, 31]);
        assert_eq!(both.ask(&mut found, CHROME), Running(30));
        // The next call is in the other.
        let moved = two.clone().heard_by(&[21]);
        assert_eq!(moved.ask(&mut found, CHROME), Running(20));
        // One closes. The app still runs.
        let one = two.without(20).without(21);
        assert_eq!(one.ask(&mut found, CHROME), Running(30));
    }

    #[test]
    fn an_app_that_starts_again_is_another_process() {
        let mut found = Found::default();
        let pc = Pc::new().chrome(20, DESKTOP, 200);
        assert_eq!(pc.ask(&mut found, CHROME), Running(20));
        assert_eq!(Pc::new().ask(&mut found, CHROME), Closed);
        let again = Pc::new().chrome(40, DESKTOP, 400);
        assert_eq!(again.ask(&mut found, CHROME), Running(40));
        // It started itself again, and the old one is on its way out.
        let both = again.clone().chrome(50, 40, 500);
        assert_eq!(both.ask(&mut found, CHROME), Running(40));
        let new = both.without(40);
        assert_eq!(new.ask(&mut found, CHROME), Running(50));
    }

    #[test]
    fn closed_is_said_only_when_it_is_certain() {
        assert_eq!(later(&Pc::new(), CHROME), Closed);
        assert_eq!(first(&Pc::new(), CHROME), Unknown, "it was never seen");
        assert_eq!(first(&Pc::new(), ""), Unknown);
        // The app before this one says nothing about it.
        let mut found = Found::default();
        Pc::new().chrome(20, DESKTOP, 200).ask(&mut found, CHROME);
        assert_eq!(Pc::new().ask(&mut found, "C:#talk.exe"), Unknown);

        // It ended while Scribe looked, and may have started another.
        let ends = Pc::new().with(20, DESKTOP, "chrome.exe", Look::Ended);
        assert_eq!(later(&ends, CHROME), Unknown);
        // It had ended before, and somebody holds on to it.
        let mut ended = ends;
        let last = ended.processes.last_mut().unwrap();
        last.0.has_threads = false;
        assert_eq!(later(&ended, CHROME), Closed);

        // The path may be the same, written in another way.
        let elsewhere = runs(Some("D:#Chrome#chrome.exe"), 200);
        let namesake = Pc::new().with(20, DESKTOP, "chrome.exe", elsewhere);
        assert_eq!(later(&namesake, CHROME), Unknown);
        let longer = Pc::new().with(20, DESKTOP, "mychrome.exe", Look::Refused);
        assert_eq!(later(&longer, CHROME), Closed);

        // Another user who is signed in has it open too.
        let theirs = Look::Runs(Facts {
            app: Some(CHROME.into()),
            since: 200,
            is_ours: false,
        });
        let theirs = Pc::new().with(20, 8, "chrome.exe", theirs);
        assert_eq!(later(&theirs, CHROME), Closed);
        let ours_too = theirs.chrome(30, DESKTOP, 300);
        assert_eq!(first(&ours_too, CHROME), Running(30));
    }

    #[test]
    fn what_cannot_be_looked_at_is_not_known() {
        let refused = Pc::new().with(20, DESKTOP, "Chrome.exe", Look::Refused);
        assert_eq!(first(&refused, CHROME), Unknown);
        assert_eq!(later(&refused, CHROME), Unknown);
        // What it started is not the whole app.
        let child = refused.clone().chrome(21, 20, 210);
        assert_eq!(first(&child, CHROME), Unknown);

        // A copy beside it can be looked at. Which of them has the call?
        let copy = refused.chrome(30, DESKTOP, 300);
        assert_eq!(first(&copy, CHROME), Running(30));
        assert_eq!(first(&copy.clone().heard_by(&[30]), CHROME), Running(30));
        assert_eq!(first(&copy.clone().heard_by(&[20]), CHROME), Unknown);
        let its_child = copy.with(21, 20, "sound.exe", runs(None, 210));
        assert_eq!(first(&its_child.heard_by(&[21]), CHROME), Unknown);

        // One process of a copy that can be looked at.
        let inside = Pc::new()
            .chrome(20, DESKTOP, 200)
            .with(21, 20, "chrome.exe", Look::Refused)
            .heard_by(&[21]);
        assert_eq!(first(&inside, CHROME), Running(20));
    }

    #[test]
    fn a_file_that_is_renamed_while_it_runs_is_still_the_app() {
        let mut found = Found::default();
        let pc = Pc::new().chrome(20, DESKTOP, 200);
        assert_eq!(pc.ask(&mut found, CHROME), Running(20));
        let renamed = CHROME.replace("chrome.exe", "old_chrome.exe");
        let renamed = Pc::new().with(20, DESKTOP, "chrome.exe", runs(Some(&renamed), 200));
        assert_eq!(renamed.ask(&mut found, CHROME), Running(20));
    }

    /// Windows starts them itself, from a process nobody may look at.
    #[test]
    fn a_store_app_is_found_by_its_package() {
        let app = |pid, parent, file, since| (pid, parent, file, runs(Some(STORE_APP), since));
        let with = |pc: Pc, (pid, parent, file, look): (u32, u32, &str, Look)| {
            pc.with(pid, parent, file, look)
        };
        let pc = with(Pc::new(), app(20, 5, "Talk.exe", 200));
        let pc = with(pc, app(21, 20, "TalkHelper.exe", 210));
        let pc = pc.with(22, 20, "msedgewebview2.exe", runs(None, 211));
        let mut found = Found::default();
        assert_eq!(pc.ask(&mut found, &STORE_APP.to_lowercase()), Running(20));
        assert_eq!(pc.ask(&mut found, STORE_APP), Running(20));

        // Its background task is started by Windows too. The sound of the
        // call may come from a program that is not in the package.
        let task = with(pc, app(15, 5, "backgroundTaskHost.exe", 150));
        let task = task.heard_by(&[22]);
        assert_eq!(first(&task, STORE_APP), Running(20));

        // What Windows keeps to itself is always there.
        assert_eq!(Pc::new().ask(&mut found, STORE_APP), Closed);
        let refused = Pc::new().with(30, 5, "talk.exe", Look::Refused);
        assert_eq!(refused.ask(&mut found, STORE_APP), Unknown);
        let refused = Pc::new().with(30, 5, "winlogon.exe", Look::Refused);
        assert_eq!(refused.ask(&mut found, STORE_APP), Closed);
        assert_eq!(first(&Pc::new(), STORE_APP), Unknown, "it was never seen");
    }

    #[test]
    fn a_path_may_have_the_sign_that_stands_for_a_backslash() {
        let app = "C:#c##my#talk.exe";
        assert!(is_file_of(app, "my#Talk.exe") && is_file_of(app, "talk.exe"));
        assert!(!is_file_of(app, "alk.exe"));
        let pc = Pc::new().with(20, DESKTOP, "my#talk.exe", runs(Some(app), 200));
        assert_eq!(first(&pc, app), Running(20));
    }
}
