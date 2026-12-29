//! A fixture engine for the Assistants page's proofs and tests: assistants
//! and activity kept in memory, all of it invented, and nothing added,
//! deleted, opened or copied for real. A proof run (`--frame-proof`) gets it
//! instead of the real engine; every command it hears is written, one per
//! line, to its journal (`assistants-calls.txt` in the data folder). A key
//! is never written there, as it is never logged.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use chrono::{DateTime, NaiveDate, TimeDelta, TimeZone, Utc};
use scribe_core::assistants::{Action, Activity, Assistant, Level};
use scribe_core::error::CommandError;

use super::engine::{AssistantsEngine, Line, Listed, Undone, What};
use super::setup::Kind;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the page starts with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scene {
    /// No assistant and no activity.
    #[default]
    Empty,
    /// One that is connected, with a few lines of activity.
    One,
    /// The design's picture and more: connected, waiting and never used.
    Many,
    /// Names as long as Scribe takes them, and more activity than shows at
    /// once.
    Long,
}

impl Scene {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "empty" => Scene::Empty,
            "one" => Scene::One,
            "many" => Scene::Many,
            "long" => Scene::Long,
            _ => return None,
        })
    }
}

/// The fixture's clock: 2:21 PM on December 28, 2026, eight hours behind
/// UTC.
pub fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 28, 22, 21, 0)
        .single()
        .expect("a time")
}

fn ago(minutes: i64) -> DateTime<Utc> {
    now() - TimeDelta::minutes(minutes)
}

const HOUR: i64 = 60;
const DAY: i64 = 24 * HOUR;

fn day(month: u32, day: u32) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(2026, month, day)
}

fn assistant(id: &str, name: &str, dictations: Level, notes: Level) -> Assistant {
    Assistant {
        id: id.into(),
        name: name.into(),
        dictations,
        notes,
        created_at: ago(9 * DAY),
        first_seen_at: None,
        last_used_at: None,
        disconnected_at: None,
    }
}

fn seen(mut assistant: Assistant, last_used: Option<i64>) -> Assistant {
    assistant.first_seen_at = Some(assistant.created_at);
    assistant.last_used_at = last_used.map(ago);
    assistant
}

/// A line `minutes` old, by the assistant called `name`.
fn line(id: i64, name: &str, minutes: i64, action: Action, entries: u32) -> Line {
    Line {
        activity: Activity {
            id,
            assistant_id: "claude".into(),
            assistant_name: name.into(),
            at: ago(minutes),
            action,
            entries,
            oldest_day: None,
            note_id: None,
        },
        title: None,
    }
}

fn read(mut line: Line, oldest: Option<NaiveDate>) -> Line {
    line.activity.oldest_day = oldest;
    line
}

fn note(mut line: Line, title: Option<&str>) -> Line {
    line.activity.note_id = Some(format!("note-{}", line.activity.id));
    line.title = title.map(Into::into);
    line
}

fn assistants(scene: Scene) -> Vec<Assistant> {
    let claude = seen(
        assistant("claude", "Claude Code", Level::Today, Level::Today),
        Some(2),
    );
    match scene {
        Scene::Empty => Vec::new(),
        Scene::One => vec![claude],
        Scene::Many => vec![
            claude,
            assistant("codex", "Codex", Level::Today, Level::Today),
            seen(
                assistant("desktop", "Claude Desktop", Level::Everything, Level::Off),
                Some(DAY),
            ),
            seen(
                assistant("wsl", "Claude Code in WSL", Level::Off, Level::Today),
                None,
            ),
        ],
        Scene::Long => vec![
            seen(
                assistant(
                    "claude",
                    "Claude Code on the workshop laptop for the garden plans",
                    Level::Everything,
                    Level::Everything,
                ),
                Some(5 * DAY),
            ),
            assistant(
                "waiting",
                "Codex in the second terminal, only for release notes",
                Level::Today,
                Level::Off,
            ),
        ],
    }
}

fn activity(scene: Scene) -> Vec<Line> {
    let claude = "Claude Code";
    let few = vec![
        note(
            line(12, claude, 1, Action::SavedNote, 1),
            Some("Site launch"),
        ),
        line(11, claude, 2, Action::Suggested, 3),
        read(line(10, claude, 7, Action::ReadDictations, 12), day(12, 28)),
    ];
    match scene {
        Scene::Empty => Vec::new(),
        Scene::One => few,
        Scene::Many => {
            let mut lines = few;
            lines.extend([
                read(
                    line(9, claude, 2 * HOUR, Action::ReadNotes, 1),
                    day(12, 28),
                ),
                read(
                    line(8, "Claude Desktop", DAY, Action::ReadDictations, 148),
                    day(11, 30),
                ),
                // Its note was deleted in History since.
                note(line(7, claude, DAY + 40, Action::SavedNote, 1), None),
                note(
                    line(6, claude, 5 * DAY, Action::SavedNote, 1),
                    Some("Questions for the paint shop"),
                ),
            ]);
            lines
        }
        Scene::Long => (0..130)
            .map(|n| {
                let id = 200 - n;
                let name = "Claude Code on the workshop laptop for the garden plans";
                let minutes = 4 + n * 97;
                match n % 3 {
                    0 => note(
                        line(id, name, minutes, Action::SavedNote, 1),
                        Some(
                            "Everything the garden needs before spring, from the new beds to the fence along the road and the shed roof",
                        ),
                    ),
                    1 => read(
                        line(id, name, minutes, Action::ReadDictations, 1240),
                        day(1, 4),
                    ),
                    _ => read(line(id, name, minutes, Action::ReadNotes, 2), day(12, 1)),
                }
            })
            .collect(),
    }
}

/// Holds callers until it is opened (an engine call that takes long).
#[derive(Default)]
struct Gate {
    held: Mutex<bool>,
    opened: Condvar,
}

impl Gate {
    fn hold(&self, on: bool) {
        *lock(&self.held) = on;
        self.opened.notify_all();
    }

    fn pass(&self) {
        let mut held = lock(&self.held);
        while *held {
            held = self
                .opened
                .wait(held)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

#[derive(Default)]
struct State {
    assistants: Vec<Assistant>,
    activity: Vec<Line>,
    unreachable: bool,
    /// The saved notes GitHub has.
    backed_up: bool,
    /// Nothing is stored, so no question says how far back.
    nothing_stored: bool,
    keys: u32,
}

pub struct FixtureAssistants {
    state: Mutex<State>,
    gate: Gate,
    /// The next command fails with this message.
    fail_next: Mutex<Option<String>>,
    /// Copying fails until told otherwise.
    fail_copies: Mutex<bool>,
    calls: Mutex<Vec<String>>,
    journal: Option<PathBuf>,
}

impl FixtureAssistants {
    pub fn new(journal: Option<PathBuf>) -> Self {
        Self {
            state: Mutex::new(State::default()),
            gate: Gate::default(),
            fail_next: Mutex::new(None),
            fail_copies: Mutex::new(false),
            calls: Mutex::new(Vec::new()),
            journal,
        }
    }

    pub fn showing(scene: Scene) -> Self {
        let fixture = Self::new(None);
        fixture.set_scene(scene);
        fixture
    }

    pub fn set_scene(&self, scene: Scene) {
        let mut state = lock(&self.state);
        state.assistants = assistants(scene);
        state.activity = activity(scene);
    }

    pub fn set_unreachable(&self, on: bool) {
        lock(&self.state).unreachable = on;
    }

    pub fn set_backed_up(&self, on: bool) {
        lock(&self.state).backed_up = on;
    }

    pub fn set_nothing_stored(&self, on: bool) {
        lock(&self.state).nothing_stored = on;
    }

    /// The assistant called `name` starts for the first time.
    pub fn hello(&self, name: &str) {
        for assistant in &mut lock(&self.state).assistants {
            if assistant.name == name {
                assistant.first_seen_at = Some(now());
            }
        }
    }

    /// The saved notes are deleted in History.
    pub fn delete_notes(&self) {
        for line in &mut lock(&self.state).activity {
            line.title = None;
        }
    }

    /// While true, every command but a read waits before it is recorded.
    pub fn hold_calls(&self, on: bool) {
        self.gate.hold(on);
    }

    /// The next command that is not a read fails with `message`.
    pub fn fail_next(&self, message: &str) {
        *lock(&self.fail_next) = Some(message.to_string());
    }

    pub fn fail_copies(&self, on: bool) {
        *lock(&self.fail_copies) = on;
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    pub fn assistants(&self) -> Vec<Assistant> {
        lock(&self.state).assistants.clone()
    }

    fn record(&self, call: String) -> Result<(), CommandError> {
        self.gate.pass();
        log::info!("Fixture Assistants engine: {call}");
        if let Some(path) = &self.journal {
            // One write, so that a proof never reads half a line.
            let written = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| file.write_all(format!("{call}\n").as_bytes()));
            if let Err(error) = written {
                log::warn!(
                    "The fixture Assistants engine could not write {}: {error}",
                    path.display()
                );
            }
        }
        lock(&self.calls).push(call);
        match lock(&self.fail_next).take() {
            Some(message) => Err(CommandError::new("fixture_failure", message)),
            None => Ok(()),
        }
    }

    fn next_key(state: &mut State) -> String {
        state.keys += 1;
        format!("fixture-key-{}", state.keys)
    }
}

impl AssistantsEngine for FixtureAssistants {
    fn read(&self, lines: u32) -> Result<Listed, CommandError> {
        let state = lock(&self.state);
        Ok(Listed {
            now: now(),
            assistants: state.assistants.clone(),
            activity: state
                .activity
                .iter()
                .take(lines as usize)
                .cloned()
                .collect(),
            more: state.activity.len() > lines as usize,
            unreachable: state.unreachable && !state.assistants.is_empty(),
        })
    }

    fn oldest(&self, what: What) -> Result<Option<DateTime<Utc>>, CommandError> {
        self.record(format!("oldest {what:?}").to_lowercase())?;
        if lock(&self.state).nothing_stored {
            return Ok(None);
        }
        Ok(Some(match what {
            What::Dictations => ago(28 * DAY),
            What::Notes => ago(300 * DAY),
        }))
    }

    fn can_set_up(&self, _: Kind) -> Result<(), CommandError> {
        Ok(())
    }

    fn add(&self, name: &str) -> Result<(String, String), CommandError> {
        self.record(format!("add {name}"))?;
        let mut state = lock(&self.state);
        let key = Self::next_key(&mut state);
        let id = format!("added-{}", state.keys);
        state
            .assistants
            .push(assistant(&id, name.trim(), Level::Today, Level::Today));
        Ok((id, key))
    }

    fn new_key(&self, id: &str) -> Result<String, CommandError> {
        self.record(format!("new-key {id}"))?;
        Ok(Self::next_key(&mut lock(&self.state)))
    }

    fn copy_setup(&self, kind: Kind, _: &str) -> Result<(), CommandError> {
        self.record(format!("copy-setup {}", kind.key()))?;
        if *lock(&self.fail_copies) {
            return Err(CommandError::new(
                "fixture_failure",
                "The setup could not be copied, because another program is using the clipboard. Try again.",
            ));
        }
        Ok(())
    }

    fn set_level(&self, id: &str, what: What, level: Level) -> Result<(), CommandError> {
        self.record(format!("set-level {id} {what:?} {level:?}").to_lowercase())?;
        for assistant in &mut lock(&self.state).assistants {
            if assistant.id == id {
                match what {
                    What::Dictations => assistant.dictations = level,
                    What::Notes => assistant.notes = level,
                }
            }
        }
        Ok(())
    }

    fn disconnect(&self, id: &str) -> Result<(), CommandError> {
        self.record(format!("disconnect {id}"))?;
        lock(&self.state).assistants.retain(|a| a.id != id);
        Ok(())
    }

    fn open_note(&self, id: &str) -> Result<(), CommandError> {
        self.record(format!("open-note {id}"))
    }

    fn undo_note(&self, id: &str) -> Result<Undone, CommandError> {
        self.record(format!("undo-note {id}"))?;
        let mut state = lock(&self.state);
        let backed_up = state.backed_up;
        let line = state
            .activity
            .iter_mut()
            .find(|line| line.activity.note_id.as_deref() == Some(id));
        Ok(match line.and_then(|line| line.title.take()) {
            None => Undone::AlreadyGone,
            Some(_) if backed_up => Undone::BackedUp,
            Some(_) => Undone::Removed,
        })
    }
}
