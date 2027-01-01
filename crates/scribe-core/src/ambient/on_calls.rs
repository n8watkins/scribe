//! What Scribe asks about a PC call and shows while it records one, in words.
//! **The only place that turns the engine's state into those**, for the card,
//! the red mark, the tray and the pages (docs/CALLS.md, "For the pages").
//!
//! It is apart from [`super::shown`], which says what all-day listening does
//! and is nothing before that is set up. A call is asked about and recorded
//! with listening or without it.
//!
//! A shell doesn't ask: [`super::watch`] sends it a [`Calls`] whenever it is
//! another one.

use scribe_ambient::{
    audio::{call_sound::Captures, Reason, ServiceError, Time},
    store::Uuid,
    Answer, Heard, RecordedCall,
};
use serde::Serialize;

use super::CannotStart;

/// What there is to show of calls. Nothing is the default, and what every app
/// shows that can't record them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Calls {
    /// The card: every question about a call, also one that can only be
    /// answered with "Yes, keep listening" or "Pause for this call".
    pub question: Option<CallQuestion>,
    /// The call that is recorded. As long as there is one, it has to be seen.
    pub recording: Option<Recording>,
    /// The microphone may be open though nothing is recorded any more. It is
    /// said here only when there is no all-day listening to say it.
    pub problem: Option<&'static str>,
}

/// One time a call is asked about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallQuestion {
    /// For [`super::Listening::answer_call`].
    pub number: u64,
    /// The call app as the user knows it.
    pub app: String,
    pub title: String,
    /// What waits meanwhile, if anything does.
    pub words: Option<String>,
    /// The buttons, in this order.
    pub answers: Vec<CallAnswer>,
    /// A line below them.
    pub hint: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallAnswer {
    pub choice: Choice,
    pub label: &'static str,
    /// What is saved then.
    pub saves: String,
    /// What else is saved that nobody would expect.
    pub warning: Option<&'static str>,
}

/// What a button on the card does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Choice {
    /// Both sides of this call, from the click on.
    Record,
    /// Go on as before this app came: with listening, or with the recording
    /// of another call.
    GoOn,
    /// This call is not heard.
    NotThisCall,
}

impl Choice {
    pub(super) fn answer(self) -> Answer {
        match self {
            Choice::Record => Answer::RecordThisCall,
            Choice::GoOn => Answer::KeepListening,
            Choice::NotThisCall => Answer::PauseForThisCall,
        }
    }

    fn of(answer: Answer) -> Option<Self> {
        match answer {
            Answer::RecordThisCall => Some(Choice::Record),
            Answer::KeepListening => Some(Choice::GoOn),
            Answer::PauseForThisCall => Some(Choice::NotThisCall),
            _ => None,
        }
    }
}

/// The call that is recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recording {
    /// The call's id, in the database too. The buttons name it, so that a late
    /// click never touches the next call.
    pub id: Uuid,
    pub app: String,
    /// The moment of the yes, in milliseconds since 1970. The mark counts from
    /// it.
    pub since_ms: i64,
    /// "Recording Discord since 7:32 PM", for the tray, or that it waits.
    pub text: String,
    /// What is saved, in a sentence.
    pub saves: String,
    /// Nothing of it is heard: another app has the microphone, and nobody said
    /// yes to recording that.
    pub paused: bool,
    /// What is wrong, the most urgent first. One that was clicked away comes
    /// back only after it was gone.
    pub notices: Vec<Notice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub kind: NoticeKind,
    pub title: String,
    pub words: String,
    pub button: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NoticeKind {
    /// Its button is an answer: [`super::Listening::still_on_the_call`]. The
    /// button of every other one only closes it.
    StillOnTheCall,
    /// Another app has the microphone, and the user said no to recording that.
    Waits,
    MeNotHeard,
    ThemNotHeard,
    ThemSilent,
    /// More is recorded than the call.
    Everything,
    NotSaved,
    /// The recording was stopped and may go on all the same ([`not_stopped`]).
    NotStopped,
}

/// What to say when an answer could not be taken and it is still asked.
pub const NOT_ANSWERED: &str = "That didn't work, so nothing is recorded. Try again.";

/// What to say when "Stop" could not close both sides of a call in `app`
/// ([`super::Listening::stop_recording`]).
pub fn not_stopped(app: &str) -> Notice {
    Notice {
        kind: NoticeKind::NotStopped,
        title: "The microphone may still be open".into(),
        words: format!(
            "Scribe could not end the recording of {app} properly. Quit Scribe from its tray icon \
             to be sure that nothing is recorded."
        ),
        button: "OK",
    }
}

/// The question about a call that waits.
#[derive(Debug, Clone, Copy)]
pub struct Asked<'a> {
    pub number: u64,
    pub app: &'a str,
    /// What the engine offers.
    pub answers: &'a [Answer],
}

/// What is known when somebody looks.
#[derive(Debug, Clone, Copy, Default)]
pub struct Known<'a> {
    pub asked: Option<Asked<'a>>,
    /// The app in that question is a browser.
    pub in_browser: bool,
    /// The names of the other apps that have the microphone, the recorded
    /// call's too.
    pub others: &'a [String],
    pub recording: Option<&'a RecordedCall>,
    /// All-day listening is turned on, whatever keeps it from listening.
    pub listens: bool,
    /// A microphone did not say that it is closed, and listening can't say so.
    pub is_stuck: bool,
}

/// `clock` writes a time as the user reads it: "2:50 PM".
pub fn calls(known: &Known<'_>, clock: impl Fn(Time) -> String) -> Calls {
    Calls {
        question: known.asked.map(|asked| question(known, &asked)),
        recording: known
            .recording
            .map(|call| recording(call, known, known.asked.is_some(), &clock)),
        problem: (known.is_stuck && known.recording.is_none())
            .then_some("Your microphone may still be on. Restart Scribe to be sure it's off."),
    }
}

pub(super) fn title(app: &str) -> String {
    format!("Call in {app}. Has everyone agreed to be recorded?")
}

fn question(known: &Known<'_>, asked: &Asked<'_>) -> CallQuestion {
    let Asked {
        number,
        app,
        answers,
    } = *asked;
    let other = known.recording.map(|call| call.app.as_str());
    let choices = answers.iter().filter_map(|answer| Choice::of(*answer));
    let answers: Vec<_> = choices
        .map(|choice| answer(choice, app, other, known))
        .collect();
    let can_record = answers.iter().any(|one| one.choice == Choice::Record);
    CallQuestion {
        number,
        app: app.to_string(),
        title: title(app),
        words: other.map(waits_for_an_answer),
        answers,
        hint: can_record.then_some("Wear a headset to keep the sides apart."),
    }
}

fn waits_for_an_answer(app: &str) -> String {
    format!("The recording of {app} waits until you answer.")
}

/// `other` is the app of the call that is recorded already.
fn answer(choice: Choice, app: &str, other: Option<&str>, known: &Known<'_>) -> CallAnswer {
    let (label, saves) = match (choice, other) {
        (Choice::Record, _) if known.in_browser => {
            ("Yes, record this call", format!("You and {app}'s sound"))
        }
        (Choice::Record, _) => (
            "Yes, record this call",
            format!("You and {app}, no other app"),
        ),
        (Choice::GoOn, Some(other)) => (
            "Yes, keep recording",
            format!("The recording of {other} goes on"),
        ),
        (Choice::GoOn, None) => (
            "Yes, keep listening",
            "Only what your microphone hears".into(),
        ),
        (Choice::NotThisCall, Some(_)) => (
            "Pause for this call",
            "Nothing is saved until it ends".into(),
        ),
        (Choice::NotThisCall, None) if known.listens => {
            ("Pause for this call", "Nothing is saved".into())
        }
        (Choice::NotThisCall, None) => ("Not this call", "Nothing is saved".into()),
    };
    CallAnswer {
        choice,
        label,
        saves,
        // Windows can only be asked for the whole browser.
        warning: (choice == Choice::Record && known.in_browser)
            .then_some("Also other tabs that play sound"),
    }
}

/// `asks`: another app is asked about right now, and the card says so.
fn recording(
    call: &RecordedCall,
    known: &Known<'_>,
    asks: bool,
    clock: &impl Fn(Time) -> String,
) -> Recording {
    let app = &call.app;
    let waits = |heard| {
        matches!(
            heard,
            Heard::No {
                reason: Reason::Away,
                ..
            }
        )
    };
    let paused = waits(call.me) || waits(call.them);
    let mut saves = match saved(call) {
        _ if paused && asks => waits_for_an_answer(app),
        Some(saves) if !paused => saves,
        _ => "Nothing is being saved right now.".into(),
    };
    if known.listens {
        saves.push_str(" The room is not listened to.");
    }
    let mut notices = notices(call, clock);
    if paused && !asks {
        let others: Vec<_> = known.others.iter().filter(|other| *other != app).collect();
        let who = match others[..] {
            [other] => format!("{other} is"),
            _ => "Another app is".into(),
        };
        let waits = Notice {
            kind: NoticeKind::Waits,
            title: "The recording waits".into(),
            words: format!(
                "{who} using the microphone, and nobody said yes to recording that. Nothing is \
                 saved until it stops."
            ),
            button: "OK",
        };
        let after = notices
            .iter()
            .take_while(|one| one.kind == NoticeKind::StillOnTheCall);
        notices.insert(after.count(), waits);
    }
    Recording {
        id: call.id,
        app: app.clone(),
        since_ms: call.since.0.div_euclid(1_000),
        text: match paused {
            true => format!("The recording of {app} waits"),
            false => format!("Recording {app} since {}", clock(call.since)),
        },
        saves,
        paused,
        notices,
    }
}

/// What of a call is being saved, and nothing that isn't. `None` when neither
/// side is.
fn saved(call: &RecordedCall) -> Option<String> {
    let theirs = match call.captures {
        Some(Captures::Everything) => "everything your PC plays".to_string(),
        Some(Captures::App) => format!("{}'s sound", call.app),
        None => String::new(),
    };
    let is_missing = |side| matches!(side, Heard::No { .. } | Heard::Broken(_));
    Some(match (is_missing(call.me), is_missing(call.them)) {
        (true, true) => return None,
        (false, true) => "Saving only your microphone.".into(),
        _ if call.captures.is_none() => "Starting to record.".into(),
        (true, false) => format!("Saving only {theirs}."),
        (false, false) => format!("Saving your microphone and {theirs}."),
    })
}

fn notices(call: &RecordedCall, clock: &impl Fn(Time) -> String) -> Vec<Notice> {
    let app = &call.app;
    let mut notices = Vec::new();
    let mut add = |kind, title: String, words: String| {
        let button = match kind {
            NoticeKind::StillOnTheCall => "Still on the call",
            _ => "OK",
        };
        notices.push(Notice {
            kind,
            title,
            words,
            button,
        });
    };
    if let Some(let_go) = call.let_go {
        let (since, ends) = (clock(let_go.since), clock(let_go.ends));
        add(
            NoticeKind::StillOnTheCall,
            "Still on the call?".into(),
            format!(
                "{app} stopped using your microphone at {since}. If you don't answer, the \
                 recording ends at {ends} and keeps only what came before {since}."
            ),
        );
    }
    let still = |other: Heard, whose: &str| match other {
        Heard::Yes => format!(" {whose} side is still being recorded."),
        _ => String::new(),
    };
    if let Some(why) = me_is_missing(call.me, clock) {
        add(
            NoticeKind::MeNotHeard,
            "Your side is not being recorded".into(),
            why + &still(call.them, "Their"),
        );
    }
    if let Some(why) = them_is_missing(app, call.them, clock) {
        add(
            NoticeKind::ThemNotHeard,
            "Their side is not being recorded".into(),
            why + &still(call.me, "Your"),
        );
    }
    if call.them_is_silent && call.them == Heard::Yes {
        add(
            NoticeKind::ThemSilent,
            format!("No sound from {app}"),
            "Nothing has come from it for a minute. If the others are talking, only your side is \
             being recorded."
                .into(),
        );
    }
    if call.captures == Some(Captures::Everything) {
        add(
            NoticeKind::Everything,
            "Everything your PC plays is being recorded".into(),
            format!(
                "Windows can't record {app} alone on this PC. Music, other apps and notification \
                 sounds are recorded too."
            ),
        );
    }
    if call.not_saved {
        add(
            NoticeKind::NotSaved,
            "The text can't be saved right now".into(),
            "The sound is saved. Scribe keeps trying.".into(),
        );
    }
    notices
}

const BROKEN: &str = "Something went wrong, and it stays off for the rest of this call.";
const STUCK: &str = "Your microphone doesn't answer and may still be open. It stays off for the \
                     rest of this call.";

fn me_is_missing(me: Heard, clock: &impl Fn(Time) -> String) -> Option<String> {
    let (reason, since) = match me {
        Heard::Starting | Heard::Yes => return None,
        Heard::No { reason, since } => (reason, clock(since)),
        Heard::Broken(ServiceError::Stuck) => return Some(STUCK.into()),
        Heard::Broken(_) => return Some(BROKEN.into()),
    };
    Some(match reason {
        // The card says it.
        Reason::Away => return None,
        Reason::NoMicrophone => {
            format!("No microphone has worked since {since}. Scribe keeps trying.")
        }
        Reason::Muted => format!("Your microphone has been muted or blocked since {since}."),
        Reason::NoSound => format!("No sound has come from your microphone since {since}."),
        _ => format!("Scribe has not been able to record it since {since}. It keeps trying."),
    })
}

fn them_is_missing(app: &str, them: Heard, clock: &impl Fn(Time) -> String) -> Option<String> {
    match them {
        Heard::Starting
        | Heard::Yes
        | Heard::No {
            reason: Reason::Away,
            ..
        } => None,
        Heard::No { since, .. } => Some(format!(
            "Scribe has not been able to record {app}'s sound since {}. It keeps trying.",
            clock(since)
        )),
        Heard::Broken(_) => Some(BROKEN.into()),
    }
}

/// How far asking about calls got ([`super::Listening::calls_state`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CallsState {
    /// The switch is off, or this app can't record calls.
    #[default]
    Off,
    Opening,
    /// Scribe asks when an app takes the microphone.
    On,
    /// It can't, until [`super::Listening::try_again`] or the next start. Also
    /// with the switch off, when the calls from before can't be opened.
    CannotStart(CannotStart),
}

impl CannotStart {
    /// The same as [`CannotStart::text`], for the switch "Ask to record
    /// calls". [`CannotStart::help`] goes with both.
    pub fn text_for_calls(self) -> &'static str {
        match self {
            CannotStart::VoiceDetector => {
                "Scribe can't record calls: its voice detector can't be read"
            }
            CannotStart::MicrophoneList => {
                "Scribe can't ask about calls: Windows' microphone list is missing"
            }
            CannotStart::Other => "Scribe can't record calls: something went wrong",
        }
    }
}

/// Whether an app in Windows' list of who has the microphone is a browser:
/// the sound of its other tabs can't be told from the call's.
pub(super) fn is_browser(app: &str) -> bool {
    const PROGRAMS: [&str; 16] = [
        "arc",
        "brave",
        "browser",
        "chrome",
        "chromium",
        "comet",
        "dia",
        "duckduckgo",
        "firefox",
        "floorp",
        "librewolf",
        "msedge",
        "opera",
        "vivaldi",
        "waterfox",
        "zen",
    ];
    const PACKAGES: [&str; 5] = [
        "duckduckgo.desktopbrowser",
        "mozilla.",
        "operasoftware.",
        "thebrowsercompany.arc",
        "thebrowsercompany.dia",
    ];
    let app = app.to_lowercase();
    match app.rsplit_once('#') {
        Some((_, file)) => PROGRAMS.contains(&file.strip_suffix(".exe").unwrap_or(file)),
        None => PACKAGES.iter().any(|name| app.starts_with(name)),
    }
}

#[cfg(test)]
mod tests {
    use scribe_ambient::LetGo;

    use super::*;

    const DISCORD: &str = "Discord";

    fn minute(time: Time) -> String {
        format!("7:{:02} PM", time.0 / 60_000_000)
    }

    fn at(minute: i64) -> Time {
        Time(minute * 60_000_000)
    }

    fn recorded() -> RecordedCall {
        RecordedCall {
            id: Uuid::from_u128(7),
            app: DISCORD.into(),
            since: at(32),
            captures: Some(Captures::App),
            me: Heard::Yes,
            them: Heard::Yes,
            them_is_silent: false,
            let_go: None,
            not_saved: false,
        }
    }

    fn card(app: &str, answers: &[Choice], known: Known<'_>) -> Vec<(Choice, String)> {
        let answers: Vec<Answer> = answers.iter().map(|choice| choice.answer()).collect();
        let asked = question(
            &known,
            &Asked {
                number: 3,
                app,
                answers: &answers,
            },
        );
        assert_eq!(
            (asked.number, asked.title),
            (
                3,
                format!("Call in {app}. Has everyone agreed to be recorded?")
            )
        );
        let records = answers.contains(&Answer::RecordThisCall);
        assert_eq!(
            asked.hint.is_some(),
            records,
            "a headset is for a recording"
        );
        let waits = known.recording.map(|call| waits_for_an_answer(&call.app));
        assert_eq!(asked.words, waits);
        let button = |one: CallAnswer| {
            let warning = one.warning.map(|words| format!(" ({words})"));
            let warning = warning.unwrap_or_default();
            (one.choice, format!("{}: {}{warning}", one.label, one.saves))
        };
        asked.answers.into_iter().map(button).collect()
    }

    #[test]
    fn each_answer_says_what_it_saves() {
        use Choice::*;
        let on = Known {
            listens: true,
            ..Known::default()
        };
        let text = |choice, words: &str| (choice, words.to_string());
        let pause = text(NotThisCall, "Pause for this call: Nothing is saved");
        let keep = text(GoOn, "Yes, keep listening: Only what your microphone hears");
        let record = text(
            Record,
            "Yes, record this call: You and Discord, no other app",
        );
        assert_eq!(
            card(DISCORD, &[Record, GoOn, NotThisCall], on),
            [record.clone(), keep.clone(), pause.clone()]
        );
        // The switch is off: as it was before calls could be recorded.
        assert_eq!(card(DISCORD, &[GoOn, NotThisCall], on), [keep, pause]);
        let off = Known::default();
        assert_eq!(
            card(DISCORD, &[Record, NotThisCall], off),
            [record, text(NotThisCall, "Not this call: Nothing is saved")]
        );
        let browser = Known {
            in_browser: true,
            ..off
        };
        assert_eq!(
            card("Google Chrome", &[Record], browser),
            [text(
                Record,
                "Yes, record this call: You and Google Chrome's sound \
                 (Also other tabs that play sound)"
            )]
        );
        let call = recorded();
        for listens in [false, true] {
            let second = Known {
                recording: Some(&call),
                listens,
                ..off
            };
            assert_eq!(
                card("Zoom", &[GoOn, NotThisCall], second),
                [
                    text(
                        GoOn,
                        "Yes, keep recording: The recording of Discord goes on"
                    ),
                    text(
                        NotThisCall,
                        "Pause for this call: Nothing is saved until it ends"
                    )
                ]
            );
        }
    }

    #[test]
    fn a_recording_says_what_it_saves_and_since_when() {
        let off = Known::default();
        let on = Known {
            listens: true,
            ..off
        };
        let shown = recording(&recorded(), &off, false, &minute);
        assert_eq!(shown.text, "Recording Discord since 7:32 PM");
        assert_eq!(shown.saves, "Saving your microphone and Discord's sound.");
        assert_eq!(shown.since_ms, 32 * 60_000);
        assert!(!shown.paused && shown.notices.is_empty());
        let shown = recording(&recorded(), &on, false, &minute);
        assert!(shown.saves.ends_with("The room is not listened to."));

        let away = Heard::No {
            reason: Reason::Away,
            since: at(33),
        };
        let other_app = RecordedCall {
            me: away,
            them: away,
            ..recorded()
        };
        let shown = recording(&other_app, &on, true, &minute);
        assert!(shown.paused && shown.notices.is_empty(), "the card says it");
        assert!(shown
            .saves
            .starts_with("The recording of Discord waits until you answer."));
        // Answered with a no, or Scribe can't name the other app.
        for (others, who) in [
            (vec![DISCORD.to_string(), "Zoom".into()], "Zoom is using"),
            (vec![DISCORD.to_string()], "Another app is using"),
        ] {
            let no = Known {
                others: &others,
                ..off
            };
            let shown = recording(&other_app, &no, false, &minute);
            assert_eq!(shown.saves, "Nothing is being saved right now.");
            let [waits] = &shown.notices[..] else {
                panic!("one notice, not {:?}", shown.notices);
            };
            assert_eq!(waits.kind, NoticeKind::Waits);
            assert!(waits.words.starts_with(who), "{}", waits.words);
        }
    }

    #[test]
    fn a_side_that_is_missing_is_not_said_to_be_saved() {
        let no = Heard::No {
            reason: Reason::NoMicrophone,
            since: at(40),
        };
        let gone = Heard::Broken(ServiceError::Gone);
        let (app, all) = (Some(Captures::App), Some(Captures::Everything));
        for (me, them, captures, saves) in [
            (
                Heard::Starting,
                Heard::Starting,
                None,
                "Starting to record.",
            ),
            (no, Heard::Yes, app, "Saving only Discord's sound."),
            (
                gone,
                Heard::Yes,
                all,
                "Saving only everything your PC plays.",
            ),
            (Heard::Yes, no, None, "Saving only your microphone."),
            (Heard::Yes, gone, app, "Saving only your microphone."),
            (no, no, app, "Nothing is being saved right now."),
        ] {
            let call = RecordedCall {
                me,
                them,
                captures,
                ..recorded()
            };
            let shown = recording(&call, &Known::default(), false, &minute);
            assert_eq!(shown.saves, saves);
        }
    }

    #[test]
    fn what_is_wrong_is_said_and_never_more_than_is_true() {
        use NoticeKind::*;
        let says = |call: RecordedCall| {
            let notices = notices(&call, &minute).into_iter();
            let all: Vec<_> = notices
                .map(|one| {
                    (
                        one.kind,
                        format!("{}: {}", one.title, one.words),
                        one.button,
                    )
                })
                .collect();
            all
        };
        let no = |reason| Heard::No {
            reason,
            since: at(51),
        };
        let no_microphone = no(Reason::NoMicrophone);
        let me = says(RecordedCall {
            me: no_microphone,
            ..recorded()
        });
        let words = "Your side is not being recorded: No microphone has worked since 7:51 PM. \
                     Scribe keeps trying. Their side is still being recorded.";
        assert_eq!(me, [(MeNotHeard, words.to_string(), "OK")]);

        let both = says(RecordedCall {
            me: no_microphone,
            them: no_microphone,
            ..recorded()
        });
        assert_eq!(both.len(), 2);
        assert!(both[1].1.contains("Discord's sound since 7:51 PM"));
        for (_, words, _) in both {
            assert!(!words.contains("still being recorded"), "{words}");
        }

        let call = says(RecordedCall {
            let_go: Some(LetGo {
                since: at(2),
                ends: at(5),
            }),
            them: Heard::Broken(ServiceError::Gone),
            captures: Some(Captures::Everything),
            not_saved: true,
            ..recorded()
        });
        let kinds: Vec<_> = call.iter().map(|one| one.0).collect();
        assert_eq!(kinds, [StillOnTheCall, ThemNotHeard, Everything, NotSaved]);
        assert_eq!(call[0].2, "Still on the call");
        assert!(call[0].1.ends_with(
            "Discord stopped using your microphone at 7:02 PM. If you don't answer, the \
             recording ends at 7:05 PM and keeps only what came before 7:02 PM."
        ));

        let silent = says(RecordedCall {
            them_is_silent: true,
            ..recorded()
        });
        assert_eq!(silent[0].0, ThemSilent);
    }

    #[test]
    fn browsers_are_known_by_their_program_or_their_package() {
        for app in [
            "C:#Program Files#Google#Chrome#Application#chrome.exe",
            "C:#Program Files (x86)#Microsoft#Edge#Application#MSEDGE.EXE",
            "C:#Users#me#AppData#Local#Mozilla Firefox#firefox.exe",
            "Mozilla.Firefox_n80bbvh6b1yt2",
            "TheBrowserCompany.Arc_ttt1ap7aakyb4",
        ] {
            assert!(is_browser(app), "{app}");
        }
        for app in [
            "C:#Users#me#AppData#Local#Discord#app-1.0#Discord.exe",
            "C:#Chrome#talk.exe",
            "MSTeams_8wekyb3d8bbwe",
            "",
        ] {
            assert!(!is_browser(app), "{app}");
        }
    }
}
