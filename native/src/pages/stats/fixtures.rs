//! A fixture engine for the Stats page's proofs, pictures and tests, and
//! the days behind Home's map in its fixtures: every number and name
//! invented and the same on every run, nothing read or stored for real. A
//! proof run (`--frame-proof`) gets it instead of the real engine; every
//! command it hears is written, one per line, to its journal
//! (`stats-calls.txt` in the data folder).

use std::collections::{BTreeMap, HashMap};
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use chrono::{Datelike, Duration, NaiveDate, Weekday};
use scribe_core::error::CommandError;
use scribe_core::hotkey_uses::{HotkeyUse, HotkeyUseCount, HotkeyUses};
use scribe_core::usage_stats::{DayTotal, Kind, UsageStats};

use super::engine::StatsEngine;
use super::model::Read;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The scenes a proof or a picture can ask for (`stats scene <name>`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scene {
    /// The approved picture: a year of dictations.
    #[default]
    Year,
    /// More than the map's year.
    Years,
    /// The totals of the days before Scribe counted came from History, so
    /// they have no apps and no replacements.
    Before,
    /// The first two days.
    Start,
    /// Nothing dictated yet.
    New,
    /// Turned off, with the year from before.
    Off,
    /// Turned off, and nothing kept.
    OffEmpty,
    /// Names as long as they come.
    Long,
}

impl Scene {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "year" => Scene::Year,
            "years" => Scene::Years,
            "before" => Scene::Before,
            "start" => Scene::Start,
            "new" => Scene::New,
            "off" => Scene::Off,
            "off-empty" => Scene::OffEmpty,
            "long" => Scene::Long,
            _ => return None,
        })
    }
}

/// The fixture's day: Tuesday, December 29, 2026.
pub fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 29).expect("a day")
}

/// Numbers that look like chance and are the same on every run and every
/// machine (a linear congruential generator).
struct Dice(u64);

impl Dice {
    /// From 0 up to 1.
    fn next(&mut self) -> f64 {
        self.0 = (self.0 * 1_103_515_245 + 12_345) % 2_147_483_648;
        self.0 as f64 / 2_147_483_648.0
    }

    /// An index, each as likely as its share of `weights`.
    fn pick(&mut self, weights: &[u32]) -> usize {
        let mut left = self.next() * f64::from(weights.iter().sum::<u32>());
        for (index, weight) in weights.iter().enumerate() {
            left -= f64::from(*weight);
            if left < 0.0 {
                return index;
            }
        }
        weights.len() - 1
    }
}

const HOURS: [u32; 24] = [
    2, 1, 0, 0, 0, 0, 1, 3, 9, 16, 21, 24, 13, 18, 26, 30, 23, 17, 12, 14, 19, 22, 15, 7,
];
const APPS: [(&str, &str, u32); 9] = [
    ("windowsterminal.exe", "Terminal", 41),
    ("chrome.exe", "Chrome", 23),
    ("code.exe", "VS Code", 14),
    ("discord.exe", "Discord", 9),
    ("slack.exe", "Slack", 6),
    ("winword.exe", "Word", 4),
    ("obsidian.exe", "Obsidian", 1),
    ("notepad.exe", "Notepad", 1),
    ("olk.exe", "Outlook", 1),
];
const SENT: [(&str, u32); 4] = [("text", 78), ("audio", 11), ("note", 8), ("transform", 3)];
const MODELS: [(&str, &str, u32); 2] = [
    ("small.en-q5_1", "Small English Q5_1", 9),
    ("base.en-q5_1", "Base English Q5_1", 1),
];
/// The page asks only that a rule's key is the one it was counted under.
const RULES: [(&str, &str, u32); 7] = [
    ("nate builds", "n8builds", 58),
    ("cloud code", "Claude Code", 35),
    ("super base", "Supabase", 16),
    ("next js", "Next.js", 10),
    ("type script", "TypeScript", 6),
    ("get hub", "GitHub", 3),
    ("um", "", 1),
];

type Sums = BTreeMap<(NaiveDate, Kind, String), u64>;

/// Dictations on the days from `first` to today: most weekdays, about half
/// of the weekends, more as time goes on, and each of the last six days
/// after one without. Only the kinds in `wanted`: the engine reads no others
/// for Home either, and the memory proofs measure what the fixture holds.
fn sums(first: NaiveDate, wanted: fn(Kind) -> bool) -> Sums {
    let mut sums = Sums::new();
    let mut dice = Dice(7);
    let all = (today() - first).num_days().max(1) as f64;
    for day in first.iter_days().take_while(|day| *day <= today()) {
        let left = (today() - day).num_days();
        let weekend = matches!(day.weekday(), Weekday::Sat | Weekday::Sun);
        let rests = dice.next() < if weekend { 0.45 } else { 0.12 };
        if left == 6 || (rests && left > 6) {
            continue;
        }
        let habit = 0.45 + 0.55 * (1.0 - left as f64 / all);
        let count = 1 + (dice.next() * dice.next() * 42.0 * habit) as u32;
        let speed = 138.0 + dice.next() * 22.0;
        let mut longest = 0;
        let mut add = |kind: Kind, name: &str, amount: u64| {
            if wanted(kind) {
                *sums.entry((day, kind, name.to_string())).or_default() += amount;
            }
        };
        for _ in 0..count {
            let words = 12 + (dice.next() * dice.next() * 190.0) as u64;
            let spoken = (words as f64 * 60_000.0 / speed) as u64;
            longest = longest.max(spoken);
            add(Kind::Dictations, "", 1);
            add(Kind::Words, "", words);
            add(Kind::SpokenMs, "", spoken);
            add(Kind::Hour, &dice.pick(&HOURS).to_string(), 1);
            add(Kind::Model, MODELS[dice.pick(&MODELS.map(|m| m.2))].0, 1);
            let sent = SENT[dice.pick(&SENT.map(|s| s.1))].0;
            add(Kind::Sent, sent, 1);
            if sent != "note" {
                add(Kind::App, APPS[dice.pick(&APPS.map(|a| a.2))].0, 1);
            }
            if dice.next() < 0.12 {
                let rule = RULES[dice.pick(&RULES.map(|r| r.2))].0;
                add(Kind::Replacement, rule, 1);
            }
        }
        add(Kind::LongestMs, "", longest);
    }
    sums
}

fn totals(sums: Sums) -> Vec<DayTotal> {
    sums.into_iter()
        .map(|((day, kind, name), amount)| DayTotal {
            day,
            kind,
            name,
            amount,
        })
        .collect()
}

fn a_year_ago() -> NaiveDate {
    today() - Duration::days(364)
}

/// The year's words, dictations and time a day, for Home's map.
pub fn year_of_days() -> Vec<DayTotal> {
    totals(sums(a_year_ago(), |kind| {
        matches!(kind, Kind::Words | Kind::Dictations | Kind::SpokenMs)
    }))
}

fn names<'a>(pairs: impl Iterator<Item = (&'a str, &'a str)>) -> HashMap<String, String> {
    pairs.map(|(id, name)| (id.into(), name.into())).collect()
}

/// What the engine has in `scene`.
pub fn read(scene: Scene) -> Read {
    let first = match scene {
        Scene::Years => a_year_ago() - Duration::days(400),
        Scene::Start => today() - Duration::days(1),
        _ => a_year_ago(),
    };
    let empty = matches!(scene, Scene::New | Scene::OffEmpty);
    let mut sums = if empty {
        Sums::new()
    } else {
        sums(first, |_| true)
    };
    let mut since = first;
    if scene == Scene::Before {
        since = today() - Duration::days(5);
        sums.retain(|(day, kind, _), _| {
            *day >= since || !matches!(kind, Kind::App | Kind::Replacement)
        });
    }
    let mut app_names = names(APPS.iter().map(|app| (app.0, app.1)));
    let mut models = names(MODELS.iter().map(|model| (model.0, model.1)));
    let mut rules: HashMap<String, (String, String)> = names(RULES.iter().map(|r| (r.0, r.1)))
        .into_iter()
        .map(|(from, to)| (from.clone(), (from, to)))
        .collect();
    let mut paste_again = "Ctrl+Alt+V";
    if empty {
        app_names.clear();
        rules.clear();
    }
    if scene == Scene::Long {
        app_names.insert(
            "windowsterminal.exe".into(),
            "Workshop Inventory Manager 2026 Preview".into(),
        );
        rules.insert(
            "nate builds".into(),
            (
                "the garden plans for the back of the house by the road".into(),
                "Garden Plans, Back of the House, Second Draft of the Spring".into(),
            ),
        );
        models.insert(
            "small.en-q5_1".into(),
            "Distilled Large v3 Turbo, English and German, Q8_0".into(),
        );
        paste_again = "Ctrl+Alt+Shift+PageDown";
    }
    let dictated: Vec<NaiveDate> = sums
        .keys()
        .filter(|key| key.1 == Kind::Words)
        .map(|key| key.0)
        .collect();
    let uses = |action: HotkeyUse, every: usize, uses: u32| {
        dictated
            .iter()
            .step_by(every)
            .map(move |date| HotkeyUseCount {
                date: *date,
                action,
                uses,
            })
    };
    let mut days: Vec<HotkeyUseCount> = uses(HotkeyUse::PasteLastTranscript, 7, 2)
        .chain(uses(HotkeyUse::DiscardDictation, 4, 2))
        .chain(uses(HotkeyUse::HoldToTalk, 1, 9))
        .collect();
    days.sort_by_key(|day| day.date);
    Read {
        today: today(),
        since: Some(since),
        stats: UsageStats {
            on: !matches!(scene, Scene::Off | Scene::OffEmpty),
            since: None,
            totals: totals(sums),
            app_names,
            hotkeys: HotkeyUses {
                counted_since: None,
                days,
            },
        },
        rules,
        models,
        paste_again: paste_again.into(),
    }
}

pub struct FixtureStats {
    read: Mutex<Read>,
    /// The next command, a read too, fails with this message.
    fail_next: Mutex<Option<String>>,
    calls: Mutex<Vec<String>>,
    journal: Option<PathBuf>,
}

impl FixtureStats {
    pub fn new(journal: Option<PathBuf>) -> Self {
        Self {
            read: Mutex::new(read(Scene::Year)),
            fail_next: Mutex::new(None),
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
        *lock(&self.read) = read(scene);
    }

    /// Changes what is stored, as dictating would.
    pub fn edit(&self, edit: impl FnOnce(&mut Read)) {
        edit(&mut lock(&self.read));
    }

    pub fn fail_next(&self, message: &str) {
        *lock(&self.fail_next) = Some(message.to_string());
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    fn hear(&self, call: &str) -> Result<(), CommandError> {
        lock(&self.calls).push(call.to_string());
        if let Some(path) = &self.journal {
            let file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path);
            if let Err(error) = file.and_then(|mut file| writeln!(file, "{call}")) {
                log::warn!("Fixture Stats engine: the journal could not be written: {error}");
            }
        }
        match lock(&self.fail_next).take() {
            Some(message) => Err(CommandError::new("fixture_failed", message)),
            None => Ok(()),
        }
    }
}

impl StatsEngine for FixtureStats {
    fn read(&self) -> Result<Read, CommandError> {
        self.hear("read")?;
        Ok(lock(&self.read).clone())
    }

    fn turn_on(&self) -> Result<(), CommandError> {
        self.hear("turn-on")?;
        lock(&self.read).stats.on = true;
        Ok(())
    }
}
