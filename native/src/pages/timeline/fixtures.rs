//! A fixture engine for the Timeline page's proofs, pictures and tests: a
//! day of talk kept in memory, all of it invented. No microphone is opened
//! and nothing real is read, deleted, copied or exported. A proof run
//! (`--frame-proof`) gets it instead of the real engine; every command it
//! hears is written, one per line, to its journal (`timeline-calls.txt` in
//! the data folder).

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use chrono::{DateTime, NaiveDate, TimeDelta, TimeZone, Utc};
use scribe_core::{
    ambient::shown::{self, Known, shown},
    error::CommandError,
};

use super::engine::{
    About, Answer, Asked, Away, CannotStart, Conversation, ConversationId, Day, Deletion,
    DeletionId, Dictation, DictationId, Disclosure, Found, HistoryCopy, Item, Moment, NoteText,
    Now, Open, Phrase, PhraseId, PhraseState, Problem, Reason, SavedAs, Silence, Source,
    StartState, Status, Stay, Stretch, StretchId, StretchKind, Time, Timeline, TimelineEngine,
    TitleBy,
};
use super::model::{clock, hours_west, of_time};
use crate::pages::history::{model::Zone, player::tone_wav};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What is on the Timeline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scene {
    /// Not set up: no engine runs.
    #[default]
    Off,
    /// Set up, and nothing was heard yet.
    Quiet,
    /// The design's day, and a day before it.
    Day,
    /// The same day with every kind of row there is, and a conversation of
    /// 300 phrases.
    Long,
}

impl Scene {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "off" => Scene::Off,
            "quiet" => Scene::Quiet,
            "day" => Scene::Day,
            "long" => Scene::Long,
            _ => return None,
        })
    }
}

/// How listening is doing, by the name a proof gives it: it listens since
/// 2:50 PM, or does something else since 3:05 PM.
pub fn now_named(name: &str) -> Option<Now> {
    let start = match name {
        "starting" => StartState::Opening,
        "no-detector" => StartState::CannotStart(CannotStart::VoiceDetector),
        "no-list" => StartState::CannotStart(CannotStart::MicrophoneList),
        _ => StartState::Open,
    };
    if start != StartState::Open {
        return Some(Now {
            start,
            key: KEY.into(),
            ..Now::default()
        });
    }
    let since = time(at(28, 15, 5, 0).to_utc());
    let (status, about) = match name {
        "listening" | "behind" => (Status::Listening, None),
        "paused" => (Status::Paused { until: None }, None),
        "paused-until" => {
            let until = time(at(28, 15, 21, 0).to_utc());
            (Status::Paused { until: Some(until) }, None)
        }
        "locked" => (Status::Away(Away::Locked), None),
        "nobody" => (Status::Away(Away::NobodyAnswered), None),
        "call-paused" => (Status::Away(Away::Call), None),
        "call" => {
            let app = "Discord".into();
            (Status::Away(Away::Call), Some(About::Call { app }))
        }
        "guest" => (Status::Away(Away::Guest), Some(About::Guest)),
        // Its question was put away.
        "guest-later" => (Status::Away(Away::Guest), None),
        "still-here" => (
            Status::Listening,
            Some(About::StillThere { by_voice: true }),
        ),
        "no-microphone" => (
            Status::Problem(Problem::NotHearing(Silence::NoMicrophone)),
            None,
        ),
        // It hung while a guest check waited.
        "stuck" => (Status::Problem(Problem::Stuck), Some(About::Guest)),
        "off" => (Status::Off, None),
        _ => return None,
    };
    let known = Known {
        status,
        asked: about.as_ref().map(|about| shown::Asked {
            number: 1,
            about,
            since,
        }),
        apps: match status {
            Status::Away(Away::Call) => &["Discord".into()],
            _ => &[],
        },
        since: Some(match status {
            Status::Listening => time(at(28, 14, 50, 0).to_utc()),
            _ => since,
        }),
        asks_when_away: false,
        just_over: None,
    };
    let zone = Zone::Fixed(hours_west(8));
    Some(Now {
        start,
        status: Some(status),
        shown: Some(shown(&known, |at| clock(of_time(at, zone)))),
        question: about.map(|about| Asked { about, since }),
        behind: if name == "behind" { 4 } else { 0 },
        key: KEY.into(),
    })
}

const KEY: &str = "Ctrl+Alt+L";

/// The fixture's clock: 3:06 PM on December 28, 2026, eight hours behind
/// UTC.
pub fn now() -> DateTime<Utc> {
    at(28, 15, 6, 0).to_utc()
}

/// A time of day in December 2026.
pub fn at(day: u32, hour: u32, minute: u32, second: u32) -> Moment {
    hours_west(8)
        .with_ymd_and_hms(2026, 12, day, hour, minute, second)
        .single()
        .expect("a time")
}

fn time(at: DateTime<Utc>) -> Time {
    Time(at.timestamp_micros())
}

/// Something said at `from`, for `seconds`.
pub fn phrase(id: i64, conversation: i64, from: Moment, seconds: i64, text: &str) -> Phrase {
    Phrase {
        id: PhraseId(id),
        uuid: format!("phrase-{id}"),
        source: Source::Room,
        state: PhraseState::Done,
        started_at: from,
        ended_at: from + TimeDelta::seconds(seconds),
        conversation: (conversation > 0).then_some(ConversationId(conversation)),
        text: Some(text.into()),
        original: Some(text.into()),
        edited: false,
        private: false,
        audio: Some(format!("phrase-{id}.opus")),
    }
}

pub fn conversation(id: i64, from: Moment, to: Moment, title: Option<&str>) -> Conversation {
    Conversation {
        id: ConversationId(id),
        started_at: from,
        ended_at: to,
        title: title.map(Into::into),
        title_by: title.map(|_| TitleBy::Hand),
        private: false,
        phrases: 0,
        waiting: 0,
    }
}

pub fn dictation(id: i64, saved_as: SavedAs, from: Moment, text: &str) -> Dictation {
    Dictation {
        id: DictationId(id),
        history_id: format!("entry-{id}"),
        saved_as,
        started_at: from,
        ended_at: from + TimeDelta::seconds(8),
        text: text.into(),
        original: Some(text.into()),
        edited: false,
        private: false,
        audio: vec![format!("dictation-{id}.opus")],
    }
}

pub fn gap(id: i64, reason: Reason, from: Moment, to: Option<Moment>) -> Stretch {
    Stretch {
        id: StretchId(id),
        kind: match reason {
            Reason::Locked | Reason::NobodyAnswered | Reason::Asleep => StretchKind::Away,
            _ => StretchKind::Gap,
        },
        reason: Some(reason),
        started_at: from,
        ended_at: to,
    }
}

/// A conversation of `texts`, 20 seconds apart from `from`, that goes on
/// until `to`.
fn talk(
    timeline: &mut Timeline,
    id: i64,
    from: Moment,
    to: Moment,
    title: Option<&str>,
    texts: &[&str],
) {
    for (n, text) in (0..).zip(texts) {
        let start = from + TimeDelta::seconds(20 * n);
        timeline
            .phrases
            .push(phrase(id * 1000 + n, id, start, 6, text));
    }
    timeline
        .conversations
        .push(conversation(id, from, to, title));
}

const GARDEN: [&str; 4] = [
    "So if the beds go along the fence, they get sun until about four.",
    "Right, and the hose already reaches that side.",
    "Hang on, the door.",
    "That sounds good. Do we have enough soil for both?",
];

const SMALL_TALK: [&str; 8] = [
    "I think two bags would do it.",
    "The store on the corner has them.",
    "We can go on Saturday then.",
    "If it doesn't rain.",
    "It never rains on a Saturday.",
    "What about the old boards behind the shed?",
    "They're still good, I checked.",
    "Then we only need the screws.",
];

fn the_day() -> Timeline {
    let mut day = Timeline::default();
    talk(
        &mut day,
        1,
        at(27, 18, 30, 0),
        at(27, 18, 52, 0),
        Some("What to cook on Friday"),
        &[
            "Shall we make the lentil soup again?",
            "Only with more garlic.",
        ],
    );
    day.stretches.push(gap(
        1,
        Reason::NotRunning,
        at(27, 23, 10, 0),
        Some(at(28, 9, 12, 0)),
    ));
    talk(
        &mut day,
        2,
        at(28, 9, 14, 0),
        at(28, 9, 52, 0),
        Some("Plans for the garage shelves"),
        &[
            "The long wall is the only one without a window.",
            "Then the shelves go there.",
        ],
    );
    day.dictations.push(dictation(
        1,
        SavedAs::Note,
        at(28, 10, 26, 0),
        "Buy wood screws and a longer level before Saturday.",
    ));
    talk(
        &mut day,
        3,
        at(28, 10, 40, 0),
        at(28, 11, 5, 0),
        None,
        &[
            "The soup needs something sour",
            "Lemon, or a little vinegar.",
        ],
    );
    day.dictations.push(dictation(
        2,
        SavedAs::Audio,
        at(28, 13, 48, 0),
        "This is how the tune goes, the second half is the good part.",
    ));
    let garden = [
        (at(28, 14, 2, 10), GARDEN[0]),
        (at(28, 14, 2, 31), GARDEN[1]),
        (at(28, 14, 3, 5), GARDEN[2]),
        (at(28, 14, 14, 22), GARDEN[3]),
    ];
    for (n, (from, text)) in (0..).zip(garden) {
        day.phrases.push(phrase(4000 + n, 4, from, 5, text));
    }
    for n in 0..60 {
        day.phrases.push(phrase(
            4004 + n,
            4,
            at(28, 14, 15, 0) + TimeDelta::seconds(15 * n),
            6,
            SMALL_TALK[n as usize % SMALL_TALK.len()],
        ));
    }
    day.conversations
        .push(conversation(4, at(28, 14, 2, 10), at(28, 14, 31, 0), None));
    day.dictations.push(dictation(
        3,
        SavedAs::Text,
        at(28, 14, 11, 0),
        "Two raised beds along the fence, tomatoes at the back and herbs in front.",
    ));
    day.stretches.push(gap(
        2,
        Reason::Locked,
        at(28, 14, 31, 0),
        Some(at(28, 14, 50, 0)),
    ));
    let party = [
        (at(28, 14, 54, 0), "Is the kettle on already?"),
        (at(28, 14, 57, 0), "I'll tell you the plan for the party."),
        (at(28, 14, 58, 10), "The cake is hidden at the neighbor's."),
        (at(28, 15, 4, 20), "And nobody says a word."),
    ];
    for (n, (from, text)) in (0..).zip(party) {
        day.phrases.push(phrase(5000 + n, 5, from, 5, text));
    }
    day.dictations.push(dictation(
        4,
        SavedAs::Text,
        at(28, 15, 1, 0),
        "Ask Sam to bring the candles.",
    ));
    day.conversations
        .push(conversation(5, at(28, 14, 54, 0), at(28, 15, 5, 40), None));
    day
}

/// Every kind of row, and more phrases than show at first.
fn the_long_day() -> Timeline {
    let mut day = the_day();
    let long = "So what I would do is put the big planks at the bottom, because they carry the \
                paint cans, and then the thin ones go on top where the boxes with the Christmas \
                lights are, and if we still have wood left after that we make the little bench \
                for beside the door.";
    day.phrases
        .retain(|p| p.conversation != Some(ConversationId(2)));
    for n in 0..300 {
        let mut said = phrase(
            2000 + n,
            2,
            at(28, 9, 14, 0) + TimeDelta::seconds(7 * n),
            6,
            SMALL_TALK[n as usize % SMALL_TALK.len()],
        );
        match n {
            1 => said.text = Some(long.into()),
            2 => said.private = true,
            3 => {
                said.edited = true;
                said.text = Some("We can go on Sunday then.".into());
            }
            4 => {
                said.state = PhraseState::Pending;
                said.text = None;
            }
            5 => {
                said.state = PhraseState::Failed;
                said.text = None;
            }
            6 => said.state = PhraseState::Filtered,
            7 => said.audio = None,
            _ => {}
        }
        day.phrases.push(said);
    }
    day.conversations[2 - 1].title = Some(
        "Plans for the garage shelves, the bench beside the door and everything else that still \
         has to be done before the winter"
            .into(),
    );
    day.conversations[3 - 1].private = true;
    day.phrases.push(phrase(
        9000,
        0,
        at(28, 11, 40, 0),
        4,
        "Outside every conversation.",
    ));
    let empty = dictation(5, SavedAs::Audio, at(28, 11, 50, 0), "");
    day.dictations.push(empty);
    let gaps = [
        (Reason::Paused, 12, 0),
        (Reason::Call, 12, 10),
        (Reason::Guest, 12, 20),
        (Reason::Unplugged, 12, 30),
        (Reason::Asleep, 12, 40),
    ];
    for (n, (reason, hour, minute)) in (10..).zip(gaps) {
        let from = at(28, hour, minute, 0);
        let to = Some(from + TimeDelta::minutes(5));
        day.stretches.push(gap(n, reason, from, to));
    }
    day.phrases.sort_by_key(|phrase| phrase.started_at);
    day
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

struct State {
    time: DateTime<Utc>,
    now: Now,
    open: Option<Open>,
    timeline: Timeline,
    /// What each delete took.
    deleted: Vec<(DeletionId, Timeline)>,
    /// The deletes that can't be undone any more.
    too_late: bool,
    /// Part of what is deleted next was sent to this assistant.
    sent_to: Option<String>,
}

pub struct FixtureTimeline {
    state: Mutex<State>,
    gate: Gate,
    /// The next command fails with this message.
    fail_next: Mutex<Option<String>>,
    calls: Mutex<Vec<String>>,
    journal: Option<PathBuf>,
}

fn names(items: &[Item]) -> String {
    let names: Vec<String> = items
        .iter()
        .map(|item| match item {
            Item::Phrase(id) => format!("p{}", id.0),
            Item::Dictation(id) => format!("d{}", id.0),
        })
        .collect();
    names.join(",")
}

impl FixtureTimeline {
    pub fn new(journal: Option<PathBuf>) -> Self {
        Self {
            state: Mutex::new(State {
                time: now(),
                now: Now::default(),
                open: None,
                timeline: Timeline::default(),
                deleted: Vec::new(),
                too_late: false,
                sent_to: None,
            }),
            gate: Gate::default(),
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
        let mut state = lock(&self.state);
        state.timeline = match scene {
            Scene::Off | Scene::Quiet => Timeline::default(),
            Scene::Day => the_day(),
            Scene::Long => the_long_day(),
        };
        state.now = match scene {
            Scene::Off => Now::default(),
            _ => now_named("listening").expect("a state"),
        };
        state.open = None;
        state.time = now();
    }

    /// How listening is doing from now on; it doesn't listen since 3:05 PM.
    pub fn set_now(&self, now: Now) {
        let mut state = lock(&self.state);
        let reason = match now.status {
            Some(Status::Paused { .. }) => Some(Reason::Paused),
            Some(Status::Away(Away::Locked)) => Some(Reason::Locked),
            Some(Status::Away(Away::NobodyAnswered)) => Some(Reason::NobodyAnswered),
            Some(Status::Away(Away::Call)) => Some(Reason::Call),
            Some(Status::Away(Away::Guest)) => Some(Reason::Guest),
            Some(Status::Problem(_)) => Some(Reason::Unplugged),
            _ => None,
        };
        state.open = reason.map(|reason| Open {
            reason,
            since: at(28, 15, 5, 0).to_utc(),
        });
        state.now = now;
    }

    /// Nobody said they were at the PC from 2:14 PM until it was locked at
    /// 2:31 PM, and there was talk.
    pub fn nobody_confirmed(&self) {
        lock(&self.state).timeline.stretches.push(Stretch {
            id: StretchId(90),
            kind: StretchKind::Unconfirmed,
            reason: None,
            started_at: at(28, 14, 14, 0),
            ended_at: Some(at(28, 14, 31, 0)),
        });
    }

    /// Whether Scribe asks "Are you still here?".
    pub fn set_asks_when_away(&self, on: bool) {
        if let Some(shown) = &mut lock(&self.state).now.shown {
            shown.asks_when_away = on;
        }
    }

    pub fn set_timeline(&self, timeline: Timeline) {
        lock(&self.state).timeline = timeline;
    }

    pub fn timeline(&self) -> Timeline {
        lock(&self.state).timeline.clone()
    }

    /// The clock goes on.
    pub fn pass(&self, seconds: i64) {
        lock(&self.state).time += TimeDelta::seconds(seconds);
    }

    /// Somebody says something now, in the last conversation.
    pub fn say(&self, text: &str) {
        let mut state = lock(&self.state);
        let id = 100_000 + state.timeline.phrases.len() as i64;
        let from = state.time.with_timezone(&hours_west(8)) - TimeDelta::seconds(3);
        let conversation = state.timeline.conversations.last_mut().map(|conversation| {
            conversation.ended_at = from + TimeDelta::seconds(3);
            conversation.id.0
        });
        let said = phrase(id, conversation.unwrap_or(0), from, 3, text);
        state.timeline.phrases.push(said);
    }

    /// Somebody dictates now, for eight seconds.
    pub fn dictate(&self, id: i64, text: &str) {
        let mut state = lock(&self.state);
        let from = state.time.with_timezone(&hours_west(8));
        state.time += TimeDelta::seconds(8);
        let said = dictation(id, SavedAs::Text, from, text);
        state.timeline.dictations.push(said);
    }

    /// Undo comes too late from now on.
    pub fn set_too_late(&self, on: bool) {
        lock(&self.state).too_late = on;
    }

    /// Part of what is deleted from now on went to `name` at 2:02 PM.
    pub fn sent_to(&self, name: &str) {
        lock(&self.state).sent_to = Some(name.into());
    }

    /// While true, every command but a read waits before it is recorded.
    pub fn hold_calls(&self, on: bool) {
        self.gate.hold(on);
    }

    /// The next command that is not a read fails with `message`.
    pub fn fail_next(&self, message: &str) {
        *lock(&self.fail_next) = Some(message.to_string());
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    fn record(&self, call: String) -> Result<(), CommandError> {
        self.gate.pass();
        if let Some(path) = &self.journal {
            let written = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| writeln!(file, "{call}"));
            if let Err(error) = written {
                log::warn!("The fixture timeline could not write its journal: {error}");
            }
        }
        lock(&self.calls).push(call);
        match lock(&self.fail_next).take() {
            Some(message) => Err(CommandError::new("fixture", message)),
            None => Ok(()),
        }
    }

    fn listen(&self, call: &str, state: &str) -> Result<(), CommandError> {
        self.record(call.into())?;
        let before = lock(&self.state).now.shown.clone();
        self.set_now(now_named(state).expect("a state"));
        self.set_asks_when_away(before.is_some_and(|shown| shown.asks_when_away));
        Ok(())
    }

    fn change_phrases(&self, items: &[Item], change: impl Fn(&mut Phrase)) {
        for phrase in &mut lock(&self.state).timeline.phrases {
            if items.contains(&Item::Phrase(phrase.id)) {
                change(phrase);
            }
        }
    }

    fn take(&self, gone: impl Fn(Item, Moment) -> bool) -> Deletion {
        let mut state = lock(&self.state);
        let mut taken = Timeline::default();
        let all = std::mem::take(&mut state.timeline.phrases);
        (taken.phrases, state.timeline.phrases) = all
            .into_iter()
            .partition(|p| gone(Item::Phrase(p.id), p.ended_at));
        let all = std::mem::take(&mut state.timeline.dictations);
        (taken.dictations, state.timeline.dictations) = all
            .into_iter()
            .partition(|d| gone(Item::Dictation(d.id), d.ended_at));
        let id = DeletionId(state.deleted.len() as i64 + 1);
        let sent = state.sent_to.take().map(|recipient| Disclosure {
            at: at(28, 14, 2, 0).to_utc(),
            recipient,
            from: at(28, 14, 0, 0).to_utc(),
            to: at(28, 14, 2, 0).to_utc(),
            phrases: 1,
            words: 12,
        });
        let deletion = Deletion {
            id,
            phrases: taken.phrases.len(),
            dictations: taken
                .dictations
                .iter()
                .map(|dictation| HistoryCopy {
                    history_id: dictation.history_id.clone(),
                    saved_as: dictation.saved_as,
                })
                .collect(),
            notes: Vec::new(),
            sent: sent.into_iter().collect(),
        };
        state.deleted.push((id, taken));
        deletion
    }
}

impl TimelineEngine for FixtureTimeline {
    fn time(&self) -> DateTime<Utc> {
        lock(&self.state).time
    }

    fn now(&self) -> Now {
        lock(&self.state).now.clone()
    }

    fn read_day(&self, day: NaiveDate) -> Result<Day, CommandError> {
        let state = lock(&self.state);
        let on = |from: Moment, to: Option<Moment>| {
            from.date_naive() <= day && to.is_none_or(|to| to.date_naive() >= day)
        };
        let all = &state.timeline;
        let timeline = Timeline {
            conversations: all
                .conversations
                .iter()
                .filter(|c| on(c.started_at, Some(c.ended_at)))
                .cloned()
                .collect(),
            phrases: all
                .phrases
                .iter()
                .filter(|p| on(p.started_at, Some(p.ended_at)))
                .cloned()
                .collect(),
            dictations: all
                .dictations
                .iter()
                .filter(|d| on(d.started_at, Some(d.ended_at)))
                .cloned()
                .collect(),
            stretches: all
                .stretches
                .iter()
                .filter(|s| on(s.started_at, s.ended_at))
                .cloned()
                .collect(),
        };
        let today = state.time.with_timezone(&hours_west(8)).date_naive();
        Ok(Day {
            timeline,
            open: state.open.filter(|_| day == today),
        })
    }

    fn search(&self, words: &str, limit: usize) -> Result<Vec<Found>, CommandError> {
        let state = lock(&self.state);
        let words = words.to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&words);
        let phrases = state.timeline.phrases.iter().filter_map(|phrase| {
            let text = phrase.text.as_ref().filter(|text| has(text))?;
            Some(Found {
                item: Item::Phrase(phrase.id),
                conversation: phrase.conversation,
                started_at: phrase.started_at,
                text: text.clone(),
                private: phrase.private,
            })
        });
        let dictations = state.timeline.dictations.iter().filter(|d| has(&d.text));
        let mut found: Vec<Found> = phrases
            .chain(dictations.map(|dictation| Found {
                item: Item::Dictation(dictation.id),
                conversation: None,
                started_at: dictation.started_at,
                text: dictation.text.clone(),
                private: dictation.private,
            }))
            .collect();
        found.sort_by_key(|found| std::cmp::Reverse(found.started_at));
        found.truncate(limit);
        Ok(found)
    }

    fn conversation_items(&self, id: ConversationId) -> Result<Vec<Item>, CommandError> {
        let state = lock(&self.state);
        let phrases = state.timeline.phrases.iter();
        Ok(phrases
            .filter(|phrase| phrase.conversation == Some(id))
            .map(|phrase| Item::Phrase(phrase.id))
            .collect())
    }

    fn pause(&self) -> Result<(), CommandError> {
        self.listen("pause", "paused")
    }

    fn pause_for(&self, length: Duration) -> Result<(), CommandError> {
        let call = format!("pause-for {}", length.as_secs() / 60);
        self.listen(&call, "paused-until")
    }

    fn resume(&self) -> Result<(), CommandError> {
        self.listen("resume", "listening")
    }

    fn guest(&self) -> Result<(), CommandError> {
        self.listen("guest", "guest")
    }

    fn answer(&self, _asked: &Asked, answer: Answer) -> Result<(), CommandError> {
        match answer {
            Answer::EveryoneSaidYes => self.listen("answer everyone-said-yes", "listening"),
            Answer::KeepListening => self.listen("answer keep-listening", "listening"),
            Answer::StayPaused => self.listen("answer stay-paused", "paused"),
            Answer::PauseForThisCall => self.listen("answer pause-for-this-call", "call-paused"),
            Answer::RecordThisCall => self.record("answer record-this-call".into()),
            Answer::StillHere => self.listen("answer still-here", "listening"),
            Answer::Stay(stay) => self.stay(stay),
        }
    }

    fn stay(&self, stay: Stay) -> Result<(), CommandError> {
        let call = match stay {
            Stay::OneHour => "stay one-hour",
            Stay::TwoHours => "stay two-hours",
            Stay::UntilLocked => "stay until-locked",
        };
        self.record(call.into())
    }

    fn delete(&self, items: &[Item]) -> Result<Option<Deletion>, CommandError> {
        self.record(format!("delete {}", names(items)))?;
        if items.is_empty() {
            return Ok(None);
        }
        Ok(Some(self.take(|item, _| items.contains(&item))))
    }

    fn delete_last(&self, length: Duration) -> Result<Option<Deletion>, CommandError> {
        self.record(format!("delete-last {}", length.as_secs()))?;
        let from = self.time() - TimeDelta::from_std(length).unwrap_or_default();
        Ok(Some(self.take(|_, ended| ended > from)))
    }

    fn undo(&self, deletion: DeletionId) -> Result<bool, CommandError> {
        self.record(format!("undo {}", deletion.0))?;
        let mut state = lock(&self.state);
        if state.too_late {
            return Ok(false);
        }
        let Some(at) = state.deleted.iter().position(|(id, _)| *id == deletion) else {
            return Ok(false);
        };
        let (_, back) = state.deleted[at].clone();
        state.timeline.phrases.extend(back.phrases);
        state.timeline.dictations.extend(back.dictations);
        state.timeline.phrases.sort_by_key(|p| p.started_at);
        state.timeline.dictations.sort_by_key(|d| d.started_at);
        Ok(true)
    }

    fn delete_in_history(&self, ids: &[String]) -> Result<(), CommandError> {
        self.record(format!("delete-in-history {}", ids.join(",")))
    }

    fn set_private(&self, items: &[Item], private: bool) -> Result<(), CommandError> {
        self.record(format!("private {} {private}", names(items)))?;
        self.change_phrases(items, |phrase| phrase.private = private);
        Ok(())
    }

    fn set_conversation_private(&self, id: ConversationId, on: bool) -> Result<(), CommandError> {
        self.record(format!("private c{} {on}", id.0))?;
        let items = self.conversation_items(id)?;
        self.change_phrases(&items, |phrase| phrase.private = on);
        for conversation in &mut lock(&self.state).timeline.conversations {
            if conversation.id == id {
                conversation.private = on;
            }
        }
        Ok(())
    }

    fn edit(&self, item: Item, text: &str) -> Result<(), CommandError> {
        self.record(format!("edit {} {text}", names(&[item])))?;
        self.change_phrases(&[item], |phrase| {
            phrase.text = Some(text.into());
            phrase.edited = true;
        });
        Ok(())
    }

    fn restore(&self, item: Item) -> Result<(), CommandError> {
        self.record(format!("restore {}", names(&[item])))?;
        self.change_phrases(&[item], |phrase| {
            phrase.text.clone_from(&phrase.original);
            phrase.edited = false;
        });
        Ok(())
    }

    fn set_title(&self, id: ConversationId, title: &str) -> Result<(), CommandError> {
        self.record(format!("title c{} {title}", id.0))?;
        for conversation in &mut lock(&self.state).timeline.conversations {
            if conversation.id == id {
                conversation.title = (!title.is_empty()).then(|| title.into());
            }
        }
        Ok(())
    }

    fn split_at(&self, phrase: PhraseId) -> Result<(), CommandError> {
        self.record(format!("split p{}", phrase.0))?;
        let mut state = lock(&self.state);
        let timeline = &mut state.timeline;
        let new = ConversationId(timeline.conversations.len() as i64 + 100);
        let Some((old, from)) = timeline
            .phrases
            .iter()
            .find(|p| p.id == phrase)
            .and_then(|p| Some((p.conversation?, p.started_at)))
        else {
            return Ok(());
        };
        for said in &mut timeline.phrases {
            if said.conversation == Some(old) && said.started_at >= from {
                said.conversation = Some(new);
            }
        }
        if let Some(at) = timeline.conversations.iter().position(|c| c.id == old) {
            let mut second = conversation(new.0, from, timeline.conversations[at].ended_at, None);
            second.private = timeline.conversations[at].private;
            timeline.conversations[at].ended_at = from;
            timeline.conversations.insert(at + 1, second);
        }
        Ok(())
    }

    fn join(&self, one: ConversationId, other: ConversationId) -> Result<(), CommandError> {
        self.record(format!("join c{} c{}", one.0, other.0))?;
        let mut state = lock(&self.state);
        let timeline = &mut state.timeline;
        for said in &mut timeline.phrases {
            if said.conversation == Some(other) {
                said.conversation = Some(one);
            }
        }
        if let Some(at) = timeline.conversations.iter().position(|c| c.id == other) {
            let gone = timeline.conversations.remove(at);
            for conversation in &mut timeline.conversations {
                if conversation.id == one {
                    conversation.ended_at = gone.ended_at;
                }
            }
        }
        Ok(())
    }

    fn note_text(&self, items: &[Item]) -> Result<NoteText, CommandError> {
        let state = lock(&self.state);
        let mut note = NoteText {
            text: String::new(),
            started_at: None,
            items: Vec::new(),
            private: 0,
            missing: 0,
        };
        for phrase in &state.timeline.phrases {
            if !items.contains(&Item::Phrase(phrase.id)) {
                continue;
            }
            match (&phrase.text, phrase.private) {
                (_, true) => note.private += 1,
                (None, false) => note.missing += 1,
                (Some(text), false) => {
                    if !note.text.is_empty() {
                        note.text.push('\n');
                    }
                    note.text.push_str(text);
                    note.started_at.get_or_insert(phrase.started_at);
                    note.items.push(Item::Phrase(phrase.id));
                }
            }
        }
        Ok(note)
    }

    fn save_note(&self, note: &NoteText) -> Result<(), CommandError> {
        self.record(format!("note {}", names(&note.items)))
    }

    fn copy_text(&self, text: &str) -> Result<(), CommandError> {
        self.record(format!("copy {}", text.replace('\n', " / ")))
    }

    fn export(&self, name: &str, text: &str) -> Result<Option<String>, CommandError> {
        self.record(format!("export {name} {}", text.replace('\n', " / ")))?;
        Ok(Some(name.into()))
    }

    fn phrase_clip(&self, phrase: PhraseId) -> Result<Vec<u8>, CommandError> {
        self.record(format!("clip p{}", phrase.0))?;
        Ok(tone_wav(0.2))
    }

    fn dictation_clip(&self, dictation: &Dictation) -> Result<Vec<u8>, CommandError> {
        self.record(format!("clip d{}", dictation.id.0))?;
        Ok(tone_wav(0.2))
    }
}
