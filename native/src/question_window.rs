//! What all-day listening asks, on the screen (`ui/listening-question.slint`):
//! a small card over other apps with the question and its answers, for when
//! Scribe's window is closed. The words, the answers and which question it is
//! are the Timeline's and the mark's (`on_screen`). While nothing is asked, it
//! says what is wrong with a call that is being recorded
//! (`on_screen::Notice`).
//!
//! It is the mark's kind of window (`mark_window`, `floating`, `win`): made
//! once, off screen, then only shown, hidden and moved with Windows calls,
//! never activated, not by a click either, and gone while a full-screen app is
//! in front. It stands beside the mark, or where that would be while it is
//! switched off in the settings, and clear of the pill. And:
//!
//! - It goes as soon as the engine asks nothing any more, whoever answered,
//!   and comes up again for the next question. Nothing in it moves meanwhile.
//!   One exception: "Are you still here?" is answered by any key or the mouse,
//!   so also by the hand that is on its way to "Pause now". Ended like that
//!   (`Shown::just_over`), its card stays a moment more ([`STAYS_FOR`]), and
//!   as long as the pointer is on it, with both buttons working.
//! - A click names the question it answers, so a late one answers nothing
//!   (`Listening::answer_asking`, `answer_call`). One that comes right after the card did,
//!   or after its answers changed, was meant for what was there before, and
//!   does nothing. Nor do the ones that follow it without a pause.
//! - The window never has the keyboard, so no key that is meant for another
//!   app answers anything. A screen reader reaches its buttons.
//! - An answer that could not be taken brings the card back, and it says so.
//! - A notice that was put away stays away until its reason has gone and
//!   comes again.
#![forbid(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use scribe_core::{
    ambient::{Answered, on_calls, pages::store::Uuid},
    core::{Core, CoreCell},
    events::CoreEvent,
    settings::AppSettings,
};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode};

use crate::floating::{self, Floating, phys};
use crate::on_screen::{Asking, Choice, Notice, NoticeKind, Pick, Recording, Told};
use crate::place::{self, Rect};
use crate::state::ShellState;
use crate::ui::{AnswerLook, CardAnswer, QuestionWindow, Theme};
use crate::window::{Look, custom_colors, text_stroke, theme_name};
use crate::{mark_window, pill_window};

/// Between the card and the mark, the pill and the edge of the screen, in
/// logical pixels.
const GAP: f32 = 8.0;
/// For so long after a question came up a click does nothing: a double click
/// on the one before it, or a hand already on its way to what the card
/// covers. As long as Windows waits for a second click.
pub const SETTLES_IN: Duration = Duration::from_millis(500);
/// A question that still waits this long after a click comes back: the answer
/// got lost. So does "Still on the call?".
pub const COMES_BACK_AFTER: Duration = Duration::from_secs(5);
/// The same for "Yes, record this call", which opens two devices first.
pub const RECORD_COMES_BACK_AFTER: Duration = Duration::from_secs(15);
/// For so long the card of "Are you still here?" stays after a touch of the
/// PC answered it: enough to reach a button from anywhere on the screen.
pub const STAYS_FOR: Duration = Duration::from_secs(5);
/// If the pointer is on it then, how often to look whether it still is.
pub const LOOKS_AGAIN: Duration = Duration::from_secs(1);
/// A side of a call that is missing for less than this is not worth a card: a
/// headset was plugged in, and Scribe went along.
pub const WARNS_AFTER: Duration = Duration::from_secs(2);

/// What a click on the card says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Said {
    /// To the question of this number.
    Answer { number: u64, pick: Pick },
    /// This recorded call goes on, though its app let go of the microphone.
    StillOn(Uuid),
}

thread_local! {
    static CARD: RefCell<Option<Controller>> = const { RefCell::new(None) };
    /// Set while the card's window is being made, for the backend's window
    /// attributes hook (`window::select_backend`).
    static CREATING: Cell<bool> = const { Cell::new(false) };
}

/// Whether the window being made now is the card's.
pub fn creating() -> bool {
    CREATING.with(Cell::get)
}

/// Starts the card on the UI thread, after the mark. `says` is told what was
/// clicked, and [`answered`] what became of an answer.
pub fn start(settings: &AppSettings, says: impl Fn(Said) + 'static) {
    let controller = Controller {
        says: Rc::new(says),
        look: Look::from_settings(settings),
        told: Told::default(),
        asking: None,
        over: None,
        leaves: Timer::default(),
        answered: None,
        failed: None,
        comes_back: Timer::default(),
        recording: None,
        put_away: Vec::new(),
        still_waits: Timer::default(),
        lasting: Vec::new(),
        lasts: Timer::default(),
        not_stopped: None,
        problem: None,
        problem_is_read: false,
        settling: false,
        settles: Timer::default(),
        ui: None,
        made: false,
        #[cfg(windows)]
        made_poll: Timer::default(),
        native: Floating::default(),
        followed: false,
        full_screen: false,
        shown: None,
        content: None,
    };
    CARD.with(|card| *card.borrow_mut() = Some(controller));
}

/// Starts the card on the running engine, on the UI thread: it follows the
/// engine's events from now on, each one after the mark did.
pub fn start_on(core: &Core, cell: CoreCell, state: &ShellState) {
    state.on_event(|event| {
        if !matches!(
            event,
            CoreEvent::Listening(_) | CoreEvent::Calls(_) | CoreEvent::SettingsChanged(_)
        ) {
            return;
        }
        let event = event.clone();
        // Fails only once the event loop is gone.
        let _ = slint::invoke_from_event_loop(move || {
            with(|card| card.on_event(&event));
        });
    });
    let settings = core.backend().db().and_then(|db| db.get_settings());
    let settings = settings.unwrap_or_else(|error| {
        log::warn!(
            "The card for listening's questions could not read the settings; it starts with the usual ones. {}",
            error.message
        );
        AppSettings::default()
    });
    start(&settings, move |said| {
        let Some(core) = cell.get() else { return };
        match said {
            Said::Answer { number, pick } => {
                let done = move |became| {
                    let _ = slint::invoke_from_event_loop(move || answered(number, became));
                };
                match pick {
                    Pick::Listening(yes) => core.listening().answer_asking(number, yes, done),
                    Pick::Call(choice) => core.listening().answer_call(number, choice, done),
                }
            }
            Said::StillOn(call) => core.listening().still_on_the_call(call),
        }
    });
    // It may have been told before the card followed.
    for event in state.told() {
        with(|card| card.on_event(&event));
    }
}

/// Ends the card: it leaves the screen at once, then its window goes.
pub fn stop() {
    let card = CARD.with(|card| card.borrow_mut().take());
    if let Some(mut card) = card {
        card.follow_app_in_front(false);
        card.hide_window();
    }
}

/// Runs `f` on the card, if it exists and is not already in use.
pub fn with<R>(f: impl FnOnce(&mut Controller) -> R) -> Option<R> {
    CARD.with(|card| {
        card.try_borrow_mut()
            .ok()
            .and_then(|mut card| card.as_mut().map(f))
    })
}

/// What became of the answer to question `number`. One that failed brings its
/// card back.
pub fn answered(number: u64, became: Answered) {
    with(|card| {
        if became == Answered::Failed && card.answered == Some(number) {
            card.comes_back.stop();
            card.answered = None;
            card.failed = Some(number);
            card.refresh();
        }
    });
}

/// "Stop" could not close both sides of the recorded call in `app`: the
/// microphone may still be open, and the card says so until it is put away.
pub fn not_stopped(app: &str) {
    with(|card| {
        card.not_stopped = Some(on_calls::not_stopped(app));
        card.refresh();
    });
}

/// The mark or the pill is somewhere else now, or the pill came or went: a
/// card on the screen is placed again. On the next turn of the event loop:
/// whoever says so is still at work, and the card asks both where they are.
pub fn follow() {
    if with(|card| card.shown.is_some()) == Some(true) {
        Timer::single_shot(Duration::ZERO, place_again);
    }
}

/// The monitors, their resolution or their scaling changed.
pub fn displays_changed() {
    place_again();
}

fn place_again() {
    with(|card| {
        if card.shown.is_some() {
            card.place();
        }
    });
}

/// Another app came to the front, or may have changed its size since
/// (`only_on`), as for the mark (`mark_window::app_in_front`). A question that
/// still waits comes up once the full-screen app is gone.
pub fn app_in_front(full_screen: bool, only_on: bool) {
    with(|card| {
        let next = floating::next_out_of_the_way(card.full_screen, full_screen, only_on);
        if next != card.full_screen {
            card.full_screen = next;
            card.refresh();
        }
    });
}

/// Whether the card is being worked on right now (`pill_window::busy`).
#[cfg(windows)]
pub fn busy() -> bool {
    CARD.with(|card| card.try_borrow_mut().is_err())
}

/// Which card is on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Card {
    /// The question of this number.
    Question(u64),
    Notice(NoticeKind),
}

impl std::fmt::Display for Card {
    /// As the log has it, which CI's proofs read.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Card::Question(number) => write!(f, "question {number}"),
            Card::Notice(kind) => write!(f, "the notice {kind:?}"),
        }
    }
}

/// Everything the card says.
#[derive(Clone, Debug, PartialEq)]
struct Content {
    title: SharedString,
    words: SharedString,
    failed: SharedString,
    answers: Vec<CardAnswer>,
    tip: SharedString,
}

impl Content {
    fn of_question(asking: &Asking, failed: bool) -> Self {
        let question = &asking.question;
        Self {
            title: question.title.as_str().into(),
            words: question.words.as_str().into(),
            failed: if failed { question.failed } else { "" }.into(),
            answers: question.answers.iter().map(card_answer).collect(),
            tip: question.tip.into(),
        }
    }

    fn of_notice(notice: &Notice) -> Self {
        Self {
            title: notice.title.as_str().into(),
            words: notice.words.as_str().into(),
            failed: "".into(),
            answers: vec![CardAnswer {
                text: notice.button.into(),
                primary: notice.kind == NoticeKind::StillOnTheCall,
                ..CardAnswer::default()
            }],
            tip: "".into(),
        }
    }
}

/// An answer as the card and the Timeline draw it (`ui/answers.slint`).
pub fn card_answer(choice: &Choice) -> CardAnswer {
    CardAnswer {
        text: choice.text.into(),
        does: choice.does.as_str().into(),
        also: choice.also.into(),
        look: match choice.pick {
            pick if pick.records() => AnswerLook::Record,
            pick if pick.goes_on() => AnswerLook::Listen,
            _ => AnswerLook::Pause,
        },
        primary: choice.pick.goes_on(),
    }
}

/// Once put away it stays away for the whole call: that everything the PC
/// plays is recorded doesn't change, and the silence may be a false alarm
/// that comes and goes.
fn is_said_once(kind: NoticeKind) -> bool {
    matches!(kind, NoticeKind::Everything | NoticeKind::ThemSilent)
}

/// It may be over in a moment ([`WARNS_AFTER`]).
fn may_pass(kind: NoticeKind) -> bool {
    matches!(
        kind,
        NoticeKind::Waits | NoticeKind::MeNotHeard | NoticeKind::ThemNotHeard
    )
}

/// The card, on the UI thread.
pub struct Controller {
    says: Rc<dyn Fn(Said)>,
    look: Look,
    told: Told,
    /// What the engine asks now.
    asking: Option<Asking>,
    /// The question whose card stays though a touch answered it.
    over: Option<Asking>,
    leaves: Timer,
    /// The question that was clicked: its card is gone before the engine has
    /// taken the answer.
    answered: Option<u64>,
    /// The question whose answer could not be taken.
    failed: Option<u64>,
    comes_back: Timer,
    /// The call that is being recorded.
    recording: Option<Recording>,
    /// What the user has read about it.
    put_away: Vec<NoticeKind>,
    /// "Still on the call" was clicked, and the engine has not taken it yet.
    still_waits: Timer,
    /// What has been wrong with it for [`WARNS_AFTER`].
    lasting: Vec<NoticeKind>,
    lasts: Timer,
    /// "Stop" failed.
    not_stopped: Option<Notice>,
    /// A microphone may be open though nothing is recorded any more.
    problem: Option<Notice>,
    problem_is_read: bool,
    /// The card came up, or changed, a moment ago.
    settling: bool,
    settles: Timer,
    ui: Option<QuestionWindow>,
    /// The window exists and has its style; until then it is not touched.
    made: bool,
    /// Windows: looks for the native window until Slint has made it.
    #[cfg(windows)]
    made_poll: Timer,
    native: Floating,
    /// The app in front is followed: there is something to show.
    followed: bool,
    full_screen: bool,
    /// What is on the screen.
    shown: Option<Card>,
    /// What was last written into the window.
    content: Option<Content>,
}

impl Controller {
    /// The card's window, once made (for tests).
    pub fn window(&self) -> Option<&QuestionWindow> {
        self.ui.as_ref()
    }

    /// Whether the window is on screen.
    pub fn shown(&self) -> bool {
        self.shown.is_some()
    }

    /// Where the window is, in physical screen pixels.
    pub fn bounds(&self) -> Rect {
        self.native.bounds(self.slint_window())
    }

    /// Takes in one engine event.
    pub fn on_event(&mut self, event: &CoreEvent) {
        match event {
            CoreEvent::SettingsChanged(settings) => {
                // The mark may be in another place too.
                self.look = Look::from_settings(settings);
            }
            CoreEvent::Listening(_) | CoreEvent::Calls(_) => {
                let state = self.told.take_in(event).flatten();
                let problem = state.as_ref().and_then(|state| state.problem.as_ref());
                let asking = state.as_ref().and_then(|state| state.question.as_ref());
                let over = state.as_ref().and_then(|state| state.just_over);
                let ends = self.over.as_ref().is_some_and(|o| Some(o.number) != over);
                let recording = state.as_ref().and_then(|state| state.recording.as_ref());
                let is_news =
                    recording != self.recording.as_ref() || problem != self.problem.as_ref();
                if asking == self.asking.as_ref() && !ends && !is_news {
                    return;
                }
                if is_news {
                    self.follow_recording(recording);
                    self.problem_is_read &= problem.is_some();
                    self.problem = problem.cloned();
                }
                if ends {
                    self.over = None;
                }
                let last = std::mem::replace(&mut self.asking, asking.cloned());
                let stays = |last: &Asking| {
                    // Not when it was answered on the card, or is not there.
                    Some(last.number) == over && self.shown == Some(Card::Question(last.number))
                };
                if let Some(last) = last.filter(stays) {
                    self.over = Some(last);
                    self.leaves_after(STAYS_FOR);
                }
            }
            _ => return,
        }
        self.refresh();
    }

    /// The question to show, unless it was just answered here.
    fn waits(&self) -> Option<&Asking> {
        let asking = self.asking.as_ref().or(self.over.as_ref())?;
        (self.answered != Some(asking.number)).then_some(asking)
    }

    /// Takes in what is known of the recorded call now.
    fn follow_recording(&mut self, recording: Option<&Recording>) {
        let id = |recording: Option<&Recording>| recording.map(|recording| recording.id);
        if id(recording) != id(self.recording.as_ref()) {
            self.put_away.clear();
            self.lasting.clear();
        }
        let now: Vec<NoticeKind> = recording
            .iter()
            .flat_map(|recording| &recording.notices)
            .map(|notice| notice.kind)
            .collect();
        self.put_away
            .retain(|kind| now.contains(kind) || is_said_once(*kind));
        self.lasting.retain(|kind| now.contains(kind));
        self.recording = recording.cloned();
        let is_new = |kind: &NoticeKind| may_pass(*kind) && !self.lasting.contains(kind);
        if !now.iter().any(is_new) {
            self.lasts.stop();
        } else if !self.lasts.running() {
            self.lasts.start(TimerMode::SingleShot, WARNS_AFTER, || {
                with(|card| {
                    let now = card.recording.iter().flat_map(|now| &now.notices);
                    card.lasting = now.map(|notice| notice.kind).collect();
                    card.refresh();
                });
            });
        }
    }

    /// The most urgent thing to know about the recorded call that was not put
    /// away yet.
    fn notice(&self) -> Option<&Notice> {
        self.recording.as_ref()?.notices.iter().find(|notice| {
            !self.put_away.contains(&notice.kind)
                && (!may_pass(notice.kind) || self.lasting.contains(&notice.kind))
        })
    }

    /// The card there is to show.
    fn card(&self) -> Option<(Card, Content)> {
        let of = |notice: &Notice| (Card::Notice(notice.kind), Content::of_notice(notice));
        let problem = self.problem.as_ref().filter(|_| !self.problem_is_read);
        if let Some(notice) = self.not_stopped.as_ref().or(problem) {
            return Some(of(notice));
        }
        if let Some(asking) = self.waits() {
            let failed = self.failed == Some(asking.number);
            let content = Content::of_question(asking, failed);
            return Some((Card::Question(asking.number), content));
        }
        self.notice().map(of)
    }

    /// Takes the card of a question that is over away after `time`, or once
    /// the pointer has left it.
    fn leaves_after(&self, time: Duration) {
        self.leaves.start(TimerMode::SingleShot, time, || {
            with(|card| {
                if card.over.is_none() {
                    return;
                }
                let (x, y) = floating::cursor();
                if card.shown() && place::on_screen(&[card.bounds()], x, y) {
                    card.leaves_after(LOOKS_AGAIN);
                } else {
                    card.over = None;
                    card.refresh();
                }
            });
        });
    }

    /// Brings the window in line with the state.
    fn refresh(&mut self) {
        if self.full_screen {
            // Nothing waits any more that could come up after the game.
            self.over = None;
        }
        let card = self.card();
        if card.is_some() != self.followed {
            self.follow_app_in_front(card.is_some());
        }
        let wanted = card.filter(|_| !self.full_screen);
        if self.ui.is_none() {
            if wanted.is_none() {
                return;
            }
            if let Err(error) = self.make_window() {
                log::error!("The card for listening's questions could not be made: {error}");
                return;
            }
        }
        if !self.made {
            // The window is still being made; it calls back when it is.
            return;
        }
        let Some((card, content)) = wanted else {
            self.hide_window();
            return;
        };
        if self.shown.is_none()
            && let Some(window) = self.slint_window()
        {
            // A hidden window is not drawn, so Slint still has the last
            // question's buttons. This ends them: the new ones fade from no
            // old theme and remember no mouse.
            window.dispatch_event(WindowEvent::PointerExited);
        }
        let changed = self.content.as_ref() != Some(&content);
        self.write(&content, changed);
        self.content = Some(content);
        self.place();
        if changed || self.shown.is_none() {
            // Another button may be under the pointer now.
            self.settle();
        }
        if self.shown != Some(card) {
            let up = self.shown.replace(card).is_some();
            log::info!("The card for {card} is shown");
            if !up {
                self.show_window();
                // Windows may tell a hidden window of a new scale only now.
                self.place();
            }
        }
    }

    /// Follows the app in front only while there is a card to show.
    fn follow_app_in_front(&mut self, on: bool) {
        self.followed = on;
        #[cfg(windows)]
        if crate::window::on_winit() {
            self.full_screen = crate::win::watch_for_question(on);
        }
    }

    fn settle(&mut self) {
        self.settling = true;
        self.settles.start(TimerMode::SingleShot, SETTLES_IN, || {
            with(|card| card.settling = false);
        });
    }

    /// Writes the user's theme into the window, and the card when it is
    /// another one: new buttons forget the keyboard and the mouse.
    fn write(&self, content: &Content, changed: bool) {
        let Some(ui) = &self.ui else { return };
        let theme = ui.global::<Theme>();
        theme.set_name(theme_name(&self.look.theme));
        theme.set_custom(custom_colors(&self.look.custom));
        if changed {
            ui.set_question(content.title.clone());
            ui.set_words(content.words.clone());
            ui.set_failed(content.failed.clone());
            ui.set_tip(content.tip.clone());
            let explains = content.answers.iter().any(|answer| !answer.does.is_empty());
            let (row, explained) = match explains {
                true => (&[][..], &content.answers[..]),
                false => (&content.answers[..], &[][..]),
            };
            ui.set_answers(ModelRc::from(row));
            ui.set_explained(ModelRc::from(explained));
        }
        ui.set_asks(true);
        if changed {
            // Slint makes the rows of a list when it draws or hears of an
            // event, and a hidden window does neither: the card would be as
            // high as the last one. No mouse is on these buttons yet.
            ui.window().dispatch_event(WindowEvent::PointerExited);
        }
    }

    /// Gives the window its size and its place beside the mark.
    fn place(&self) {
        let Some(ui) = &self.ui else { return };
        let window = self.slint_window();
        let spot = mark_window::with(|mark| mark.spot(|at| self.native.scale_at(window, at)));
        let Some(mark) = spot else {
            log::warn!("There is no mark for the card of listening's question to stand by");
            return;
        };
        let pill = pill_window::with(|pill| pill.on_screen()).flatten();
        let monitors = floating::monitors();
        // Twice at most: a move to a monitor with another scale changes the
        // size.
        for _ in 0..2 {
            let scale = self.native.scale(window);
            let theme = ui.global::<Theme>();
            theme.set_device_scale(scale);
            if cfg!(windows) && crate::window::on_winit() {
                theme.set_text_stroke(text_stroke(scale));
            }
            let size = (
                phys(ui.get_wide(), scale),
                (ui.get_tall() * scale).ceil() as i32,
            );
            let next = place::over_mark(&monitors, mark, pill, phys(GAP, scale), size);
            if next != self.bounds() {
                log::debug!(
                    "The question's card is placed at {},{}, {}x{} ({} monitor(s))",
                    next.x,
                    next.y,
                    next.w,
                    next.h,
                    monitors.len()
                );
                self.native.set_bounds(window, next);
            }
            if self.native.scale(window) == scale {
                break;
            }
            // Its words are measured anew once Slint knows the scale too.
            Timer::single_shot(Duration::ZERO, place_again);
        }
    }

    /// A click on one of the answers, by its place, or a screen reader's. The
    /// card goes at once.
    fn on_answer(&mut self, index: usize) {
        let Some((card, _)) = self.card().filter(|_| self.shown.is_some()) else {
            return;
        };
        if self.settling {
            log::info!("A click on the card for {card} came too soon and does nothing");
            // Somebody who clicks on and on means none of them.
            self.settle();
            return;
        }
        match card {
            Card::Question(number) => self.on_pick(number, index),
            Card::Notice(kind) => self.on_read(kind),
        }
        self.refresh();
    }

    fn on_pick(&mut self, number: u64, index: usize) {
        let answers = self.waits().map(|asking| &asking.question.answers);
        let Some(choice) = answers.and_then(|answers| answers.get(index)) else {
            return;
        };
        let pick = choice.pick;
        log::info!(
            "Question {number} was answered on its card: {}",
            choice.text
        );
        if self.over.take().is_some() && pick.goes_on() {
            // The touch said so already.
            return;
        }
        if self.recording.is_some() && !pick.goes_on() {
            // The answer said that the recording waits now.
            self.put_away.push(NoticeKind::Waits);
        }
        self.answered = Some(number);
        self.failed = None;
        let after = match pick.records() {
            true => RECORD_COMES_BACK_AFTER,
            false => COMES_BACK_AFTER,
        };
        self.comes_back.start(TimerMode::SingleShot, after, || {
            with(|card| {
                card.answered = None;
                card.refresh();
            });
        });
        self.say(Said::Answer { number, pick });
    }

    /// The button of a notice.
    fn on_read(&mut self, kind: NoticeKind) {
        log::info!("The notice {kind:?} was put away");
        if kind == NoticeKind::NotStopped {
            // The same news, whoever brought it.
            self.not_stopped = None;
            self.problem_is_read = true;
            return;
        }
        let Some(call) = self.recording.as_ref().map(|recording| recording.id) else {
            return;
        };
        self.put_away.push(kind);
        if kind == NoticeKind::StillOnTheCall {
            self.still_waits
                .start(TimerMode::SingleShot, COMES_BACK_AFTER, || {
                    with(|card| {
                        card.put_away
                            .retain(|kind| *kind != NoticeKind::StillOnTheCall);
                        card.refresh();
                    });
                });
            self.say(Said::StillOn(call));
        }
    }

    /// On the next turn of the event loop, out of the card.
    fn say(&self, said: Said) {
        let says = self.says.clone();
        Timer::single_shot(Duration::ZERO, move || says(said));
    }

    // ----- the native window -----

    /// Makes the window, as the pill's is made (`pill_window`).
    fn make_window(&mut self) -> Result<(), slint::PlatformError> {
        // As the mark's: until the native window exists, the hook gives the
        // card's attributes.
        CREATING.set(crate::window::on_winit());
        let ui = QuestionWindow::new().inspect_err(|_| CREATING.set(false))?;
        ui.on_answer(|index| {
            with(|card| card.on_answer(index as usize));
        });
        #[cfg(windows)]
        if crate::window::on_winit() {
            if let Err(error) = ui.show() {
                CREATING.set(false);
                return Err(error);
            }
            self.ui = Some(ui);
            self.made_poll
                .start(TimerMode::Repeated, Duration::from_millis(5), || {
                    with(Controller::when_made);
                });
            return Ok(());
        }
        self.ui = Some(ui);
        self.made = true;
        Ok(())
    }

    /// Windows: once the window exists, hides and styles it, then shows
    /// what there is to show.
    #[cfg(windows)]
    fn when_made(&mut self) {
        let Some(hwnd) = self.slint_window().and_then(crate::win::hwnd_of) else {
            return;
        };
        self.made_poll.stop();
        CREATING.set(false);
        crate::win::hide(hwnd);
        crate::win::style_small(hwnd, crate::win::Small::Question);
        self.native.adopt(hwnd);
        self.made = true;
        let first = self.native.bounds(self.slint_window());
        log::info!(
            "The question card's window {:#x} was made at {},{} (extended style {:#x})",
            hwnd.0,
            first.x,
            first.y,
            crate::win::ex_style(hwnd)
        );
        self.refresh();
    }

    fn slint_window(&self) -> Option<&slint::Window> {
        self.ui.as_ref().map(|ui| ui.window())
    }

    fn show_window(&self) {
        #[cfg(windows)]
        if let Some(hwnd) = self.native.hwnd() {
            crate::win::show_on_top(hwnd);
            return;
        }
        if let Some(ui) = &self.ui
            && let Err(error) = ui.show()
        {
            log::warn!("The question's card could not be shown: {error}");
        }
    }

    fn hide_window(&mut self) {
        let Some(card) = self.shown.take() else {
            return;
        };
        log::info!("The card for {card} is hidden");
        if let Some(ui) = &self.ui {
            ui.set_asks(false);
        }
        #[cfg(windows)]
        if let Some(hwnd) = self.native.hwnd() {
            crate::win::hide(hwnd);
            return;
        }
        if let Some(ui) = &self.ui
            && let Err(error) = ui.hide()
        {
            log::warn!("The question's card could not be hidden: {error}");
        }
    }
}
