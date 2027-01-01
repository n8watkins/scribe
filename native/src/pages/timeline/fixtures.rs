//! A fixture engine for the Timeline page's proofs, pictures and tests: a
//! day of talk kept in memory, all of it invented. No microphone is opened
//! and nothing real is read, deleted, copied or exported. A proof run
//! (`--frame-proof`) gets it instead of the real engine; every command it
//! hears is written, one per line, to its journal (`timeline-calls.txt` in
//! the data folder).

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use chrono::{DateTime, NaiveDate, TimeDelta, TimeZone, Utc};
use scribe_core::error::CommandError;

use super::engine::{
    Answer, Asked, Away, Call, CallEnd, CallGap, CallOnDay, CannotStart, Captures, Choice,
    Conversation, ConversationId, Day, Deletion, DeletionId, Dictation, DictationId, Disclosure,
    Found, HistoryCopy, Item, Moment, NoteText, Now, Open, Phrase, PhraseId, PhraseState, Reason,
    Recording, SavedAs, Side, Source, StartState, Status, Stay, Stretch, StretchId, StretchKind,
    Timeline, TimelineEngine, TitleBy, Uuid,
};
use super::model::hours_west;
use crate::made_up;
use crate::pages::history::player::tone_wav;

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
    /// A call in Discord that is being recorded, 40 seconds after its start.
    Call,
    /// The same call after 12 minutes.
    CallLater,
    /// It is over, and one side was not recorded for two minutes.
    CallOver,
}

impl Scene {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "off" => Scene::Off,
            "quiet" => Scene::Quiet,
            "day" => Scene::Day,
            "long" => Scene::Long,
            "call" => Scene::Call,
            "call-later" => Scene::CallLater,
            "call-over" => Scene::CallOver,
            _ => return None,
        })
    }
}

/// How listening is doing, by the name a proof gives it
/// ([`made_up::listening`], and the states without an engine).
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
            can_read: start == StartState::Open,
            ..Now::default()
        });
    }
    let made_up = made_up::listening(name)?;
    let since = made_up.since;
    Some(Now {
        // Calls alone: listening is not set up.
        start: match made_up.shown.is_set_up {
            true => start,
            false => StartState::NotSetUp,
        },
        can_read: true,
        status: made_up.status.filter(|_| made_up.shown.is_set_up),
        question: made_up
            .about
            .filter(|_| made_up.shown.is_set_up)
            .map(|about| Asked { about, since }),
        shown: Some(made_up.shown),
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

const CALL: [(Side, u32, &str); 4] = [
    (Side::Them, 8, "Hey, how did the move go?"),
    (
        Side::Me,
        11,
        "Good. Only one lamp broke, and the couch just fit through the door.",
    ),
    (
        Side::Them,
        19,
        "Do you want help with the shelves on Saturday?",
    ),
    (Side::Me, 24, "Yes please. I'll make lunch."),
];

/// The recorded call's conversation.
pub const CALL_ID: i64 = 6;

/// A day whose evening has a recorded call, and the moment of `scene`.
fn the_call(scene: Scene) -> (Timeline, CallOnDay, DateTime<Utc>) {
    let mut day = Timeline::default();
    talk(
        &mut day,
        5,
        at(28, 18, 48, 0),
        at(28, 19, 15, 0),
        None,
        &[
            "The soup needs something sour",
            "Lemon, or a little vinegar.",
        ],
    );
    let mut sides = HashMap::new();
    let mut say = |from: Moment, side: Side, text: &str| {
        let id = CALL_ID * 1000 + sides.len() as i64;
        sides.insert(id, side);
        let mut said = phrase(id, CALL_ID, from, 3, text);
        said.source = Source::Call;
        day.phrases.push(said);
    };
    // One after the other from `from`, 11 seconds apart.
    let more = |say: &mut dyn FnMut(Moment, Side, &str), from: Moment, count: usize| {
        for n in 0..count {
            let side = [Side::Them, Side::Me][n % 2];
            let from = from + TimeDelta::seconds(11 * n as i64);
            say(from, side, SMALL_TALK[n % SMALL_TALK.len()]);
        }
    };
    for (side, second, text) in CALL {
        say(at(28, 19, 32, second), side, text);
    }
    let (now, ended) = match scene {
        Scene::CallOver => {
            more(&mut say, at(28, 19, 32, 34), 90);
            let drill = "The drill is still in a box somewhere.";
            say(at(28, 19, 50, 58), Side::Me, drill);
            let mine = "I can bring mine. Hello? I can't hear you.";
            say(at(28, 19, 51, 40), Side::Them, mine);
            let sorry = "Sorry, the cable came loose.";
            say(at(28, 19, 53, 6), Side::Me, sorry);
            more(&mut say, at(28, 19, 53, 20), 103);
            (at(28, 20, 20, 0), Some(at(28, 20, 14, 0)))
        }
        Scene::CallLater => {
            more(&mut say, at(28, 19, 32, 34), 61);
            (
                made_up::during_the_call().with_timezone(&hours_west(8)),
                None,
            )
        }
        _ => (at(28, 19, 32, 40), None),
    };
    let last = day.phrases.last().expect("somebody spoke").ended_at;
    let from = day.phrases[2].started_at;
    day.conversations
        .push(conversation(CALL_ID, from, last, None));
    // All-day listening was away for it a little longer than it was recorded.
    day.stretches.push(gap(
        60,
        Reason::Call,
        at(28, 19, 31, 50),
        ended.map(|at| at + TimeDelta::seconds(10)),
    ));
    let call = CallOnDay {
        call: recorded_call(at(28, 19, 32, 0), ended),
        sides,
        gaps: match scene {
            Scene::CallOver => vec![CallGap {
                side: Side::Me,
                gap: gap(
                    61,
                    Reason::Unplugged,
                    at(28, 19, 51, 2),
                    Some(at(28, 19, 53, 0)),
                ),
            }],
            _ => Vec::new(),
        },
    };
    (day, call, now.to_utc())
}

fn recorded_call(from: Moment, ended: Option<Moment>) -> Call {
    Call {
        uuid: made_up::CALL,
        app_key: "discord.exe".into(),
        app_name: "Discord".into(),
        agreed_at: from,
        started_at: from,
        ended_at: ended,
        ended_by: ended.map(|_| CallEnd::Stopped),
        captures: Some(Captures::App),
        conversation: Some(ConversationId(CALL_ID)),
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

struct State {
    time: DateTime<Utc>,
    now: Now,
    open: Option<Open>,
    timeline: Timeline,
    calls: Vec<CallOnDay>,
    /// What each delete took.
    deleted: Vec<(DeletionId, Timeline, Vec<CallOnDay>)>,
    /// The deletes that can't be undone any more.
    too_late: bool,
    /// Part of what is deleted next was sent to this assistant.
    sent_to: Option<String>,
}

impl State {
    /// "Me: " and "Them: " before what was said on a recorded call.
    fn with_side(&self, phrase: &Phrase, text: &str) -> String {
        let side = self
            .calls
            .iter()
            .find_map(|one| one.sides.get(&phrase.id.0));
        match side {
            Some(side) => format!("{}: {text}", side.label()),
            None => text.into(),
        }
    }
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
                calls: Vec::new(),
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
        let (timeline, calls, time) = match scene {
            Scene::Off | Scene::Quiet => (Timeline::default(), Vec::new(), now()),
            Scene::Day => (the_day(), Vec::new(), now()),
            Scene::Long => (the_long_day(), Vec::new(), now()),
            Scene::Call | Scene::CallLater | Scene::CallOver => {
                let (timeline, call, time) = the_call(scene);
                (timeline, vec![call], time)
            }
        };
        {
            let mut state = lock(&self.state);
            (state.timeline, state.calls, state.time) = (timeline, calls, time);
        }
        self.set_now(match scene {
            Scene::Off => Now::default(),
            Scene::Call | Scene::CallLater => now_named("recording").expect("a state"),
            _ => now_named("listening").expect("a state"),
        });
    }

    /// How listening is doing from now on; it doesn't listen since 3:05 PM, or
    /// since the yes to a call that is recorded.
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
        let recording = now
            .shown
            .as_ref()
            .and_then(|shown| shown.recording.as_ref());
        let recorded = recording.and_then(|call| DateTime::from_timestamp_millis(call.since_ms));
        state.open = reason.map(|reason| Open {
            reason,
            since: recorded.unwrap_or(at(28, 15, 5, 0).to_utc()),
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

    /// What is known of the recorded call from now on.
    pub fn change_call(&self, change: impl FnOnce(&mut CallOnDay)) {
        if let Some(call) = lock(&self.state).calls.first_mut() {
            change(call);
        }
    }

    /// The call is being recorded from now on.
    fn record_call(&self) {
        let time = lock(&self.state).time;
        let mut now = now_named("recording").expect("a state");
        let shown = now.shown.as_mut();
        if let Some(recording) = shown.and_then(|shown| shown.recording.as_mut()) {
            recording.since_ms = time.timestamp_millis();
        }
        self.set_now(now);
        let call = Call {
            conversation: None,
            ..recorded_call(time.with_timezone(&hours_west(8)), None)
        };
        lock(&self.state).calls = vec![CallOnDay {
            call,
            sides: HashMap::new(),
            gaps: Vec::new(),
        }];
    }

    /// Its recording ends, if it goes on.
    fn end_call(&self) {
        let mut state = lock(&self.state);
        let time = state.time.with_timezone(&hours_west(8));
        for CallOnDay { call, .. } in &mut state.calls {
            if call.ended_at.is_none() {
                (call.ended_at, call.ended_by) = (Some(time), Some(CallEnd::Stopped));
            }
        }
    }

    /// Somebody says something now, in the last conversation or on the call
    /// that is being recorded: there the two sides take turns.
    pub fn say(&self, text: &str) {
        let mut state = lock(&self.state);
        let id = 100_000 + state.timeline.phrases.len() as i64;
        let from = state.time.with_timezone(&hours_west(8)) - TimeDelta::seconds(3);
        let state = &mut *state;
        let mut calls = state.calls.iter_mut();
        if let Some(on_day) = calls.find(|one| one.call.ended_at.is_none()) {
            let side = [Side::Them, Side::Me][on_day.sides.len() % 2];
            on_day.sides.insert(id, side);
            if on_day.call.conversation.is_none() {
                on_day.call.conversation = Some(ConversationId(CALL_ID));
                let begins = conversation(CALL_ID, from, from, None);
                state.timeline.conversations.push(begins);
            }
        }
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
        // A call that is over goes with its last phrase.
        let left = state.timeline.phrases.iter();
        let left: HashSet<i64> = left.filter_map(|p| Some(p.conversation?.0)).collect();
        let all = std::mem::take(&mut state.calls);
        let (calls, left) = all.into_iter().partition(|one| {
            let id = one.call.conversation;
            one.call.ended_at.is_some() && !id.is_some_and(|id| left.contains(&id.0))
        });
        state.calls = left;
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
        state.deleted.push((id, taken, calls));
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

    fn calls(&self, day: NaiveDate) -> Result<Vec<CallOnDay>, CommandError> {
        let state = lock(&self.state);
        let on = |call: &Call| {
            let ended = call.ended_at.map(|at| at.date_naive());
            call.started_at.date_naive() <= day && ended.is_none_or(|ended| ended >= day)
        };
        let calls = state.calls.iter().filter(|one| on(&one.call));
        Ok(calls.cloned().collect())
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
                text: state.with_side(phrase, text),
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
            Answer::RecordThisCall => self.answer_call(1, Choice::Record),
            Answer::StillHere => self.listen("answer still-here", "listening"),
            Answer::Stay(stay) => self.stay(stay),
        }
    }

    fn answer_call(&self, _number: u64, choice: Choice) -> Result<(), CommandError> {
        match choice {
            Choice::Record => {
                self.record("answer record-this-call".into())?;
                self.record_call();
                Ok(())
            }
            Choice::GoOn => self.listen("answer keep-listening", "listening"),
            Choice::NotThisCall => self.listen("answer pause-for-this-call", "call-paused"),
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

    fn stop_recording(&self, recording: &Recording) -> Result<(), CommandError> {
        self.listen(&format!("stop-recording {}", recording.app), "listening")?;
        self.end_call();
        Ok(())
    }

    fn still_on_the_call(&self, _call: Uuid) -> Result<(), CommandError> {
        self.listen("still-on-the-call", "recording")
    }

    fn delete_call(&self, call: Uuid) -> Result<Option<Deletion>, CommandError> {
        self.record("delete-call".into())?;
        let conversation = {
            let state = lock(&self.state);
            let found = state.calls.iter().find(|one| one.call.uuid == call);
            let Some(found) = found else {
                return Ok(None);
            };
            found.call.conversation
        };
        let recorded = self
            .now()
            .shown
            .is_some_and(|shown| shown.recording.is_some());
        if recorded {
            self.set_now(now_named("listening").expect("a state"));
            self.end_call();
        }
        let items = match conversation {
            Some(id) => self.conversation_items(id)?,
            None => Vec::new(),
        };
        Ok(Some(self.take(|item, _| items.contains(&item))))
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
        let Some(at) = state.deleted.iter().position(|(id, ..)| *id == deletion) else {
            return Ok(false);
        };
        let (_, back, calls) = state.deleted[at].clone();
        state.calls.extend(calls);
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
                    note.text.push_str(&state.with_side(phrase, text));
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
