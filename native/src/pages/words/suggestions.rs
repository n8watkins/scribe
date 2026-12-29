//! What the Suggestions card at the top of Words shows and how each action
//! changes it, with no toolkit in it (`docs/ASSISTANT-ACCESS.md`, section 7).
//! An assistant suggests a replacement, and nothing changes until the user
//! ticks it and presses Approve.

use scribe_core::error::CommandError;

use super::engine::{Approved, Decided, Decision, Review, Waiting};
use super::model::error_text;

/// How many waiting ones the card shows before "Show n more": an assistant
/// can have 100 waiting, and the page's own cards are under them.
const SHOWN_AT_FIRST: usize = 5;

/// What the user does with the ticked ones, or with one that is off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Approve,
    TurnDown,
}

/// A decision to run: which ones, and what to say once it worked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decide {
    pub choice: Choice,
    pub ids: Vec<String>,
    /// The pair, when there is only one.
    only: Option<(String, String)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Suggestions {
    /// `None` until the first answer.
    review: Option<Review>,
    /// By id, so a tick stays with its suggestion when others come and go.
    ticked: Vec<String>,
    /// Those whose examples are shown, by id.
    examples: Vec<String>,
    /// "Show n more" was pressed.
    all: bool,
    decided_open: bool,
    /// Approve or Turn down is running.
    deciding: bool,
    /// What the last decision did.
    said: Option<String>,
    /// Why the last decision did not work.
    error: Option<String>,
    /// The suggestions could not be read; the page's error line says it.
    unread: Option<String>,
    /// The user came here to review, before the first answer.
    came_to_review: bool,
    /// Counts the times the page should scroll to the card.
    reveal: i32,
}

impl Suggestions {
    fn waiting(&self) -> &[Waiting] {
        self.review.as_ref().map_or(&[], |review| &review.waiting)
    }

    fn decided(&self) -> &[Decided] {
        self.review.as_ref().map_or(&[], |review| &review.decided)
    }

    /// The card is there.
    pub fn any(&self) -> bool {
        !self.waiting().is_empty() || !self.decided().is_empty()
    }

    pub fn unread(&self) -> Option<&String> {
        self.unread.as_ref()
    }

    /// The engine's list. A failure keeps what is shown.
    pub fn answer(&mut self, answer: Result<Review, CommandError>) {
        match answer {
            Ok(review) => {
                self.unread = None;
                let waits = |id: &String| review.waiting.iter().any(|w| w.id == *id);
                self.ticked.retain(waits);
                self.examples.retain(waits);
                if std::mem::take(&mut self.came_to_review) && review.waiting.is_empty() {
                    self.decided_open = true;
                }
                self.review = Some(review);
            }
            Err(error) => self.unread = Some(error_text(&error)),
        }
    }

    pub fn tick(&mut self, id: &str, on: bool) {
        // What a running decision took is not changed under it.
        if self.deciding || !self.waiting().iter().any(|w| w.id == id) {
            return;
        }
        self.ticked.retain(|ticked| ticked != id);
        if on {
            self.ticked.push(id.to_string());
        }
    }

    pub fn show_examples(&mut self, id: &str, on: bool) {
        self.examples.retain(|open| open != id);
        if on {
            self.examples.push(id.to_string());
        }
    }

    pub fn show_all(&mut self) {
        self.all = true;
    }

    pub fn open_decided(&mut self, open: bool) {
        self.decided_open = open;
    }

    /// The user came to review: the page scrolls to the card, and with
    /// nothing waiting the decided ones open.
    pub fn show(&mut self) {
        self.reveal = self.reveal.wrapping_add(1);
        match &self.review {
            None => self.came_to_review = true,
            Some(review) if review.waiting.is_empty() => self.decided_open = true,
            Some(_) => {}
        }
    }

    /// The rules changed by another way, so what the last decision did may
    /// no longer be true.
    pub fn forget_said(&mut self) {
        self.said = None;
    }

    /// Approve or Turn down: the ticked ones, or `None` with none ticked or
    /// while one is running (a double press).
    pub fn decide(&mut self, choice: Choice) -> Option<Decide> {
        let chosen: Vec<&Waiting> = self
            .waiting()
            .iter()
            .filter(|w| self.ticked.contains(&w.id))
            .collect();
        let only = match chosen[..] {
            [one] => Some((one.heard.clone(), one.written.clone())),
            _ => None,
        };
        let ids = chosen.iter().map(|w| w.id.clone()).collect();
        self.start(Decide { choice, ids, only })
    }

    /// "Turn it back on" for a decided one that is off.
    pub fn turn_back_on(&mut self, id: &str) -> Option<Decide> {
        let one = self.decided().iter().find(|d| d.id == id && is_off(d))?;
        let decide = Decide {
            choice: Choice::Approve,
            ids: vec![one.id.clone()],
            only: Some((one.heard.clone(), one.written.clone())),
        };
        self.start(decide)
    }

    fn start(&mut self, decide: Decide) -> Option<Decide> {
        if self.deciding || decide.ids.is_empty() {
            return None;
        }
        self.deciding = true;
        self.said = None;
        self.error = None;
        Some(decide)
    }

    /// The decision's answer: how many became rules (none for Turn down),
    /// or why not. After an error the ticks stay, so the user can try again;
    /// the engine's list, which follows, takes those that did work.
    pub fn done(&mut self, decide: &Decide, answer: Result<Option<&Approved>, &CommandError>) {
        self.deciding = false;
        match answer {
            Ok(approved) => {
                self.said = Some(match (approved, &decide.only) {
                    (Some(_), Some((heard, written))) => {
                        format!("{heard} is now written as {written}.")
                    }
                    (Some(approved), None) => match approved.added {
                        1 => "1 replacement added.".into(),
                        n => format!("{n} replacements added."),
                    },
                    (None, Some(_)) => "Turned down. It won't be suggested again.".into(),
                    (None, None) => "Turned down. They won't be suggested again.".into(),
                });
                self.ticked.retain(|id| !decide.ids.contains(id));
                // Also when the list can't be read right after.
                if let Some(review) = &mut self.review {
                    review.waiting.retain(|w| !decide.ids.contains(&w.id));
                }
            }
            Err(error) => self.error = Some(error_text(error)),
        }
    }

    pub fn view(&self) -> SuggestionsView {
        let waiting = self.waiting();
        // Down to the last ticked one, so none is approved out of sight.
        let ticked_to = waiting
            .iter()
            .rposition(|w| self.ticked.contains(&w.id))
            .map_or(0, |at| at + 1);
        let shown = if self.all {
            waiting.len()
        } else {
            waiting.len().min(SHOWN_AT_FIRST.max(ticked_to))
        };
        SuggestionsView {
            any: self.any(),
            count: match waiting.len() {
                0 => String::new(),
                n => format!("{n} waiting"),
            },
            waiting: waiting[..shown].iter().map(|w| self.row(w)).collect(),
            more: match waiting.len() - shown {
                0 => String::new(),
                n => format!("Show {n} more"),
            },
            can_tick: !self.deciding,
            can_decide: !self.deciding && !self.ticked.is_empty(),
            said: self.said.clone().unwrap_or_default(),
            error: self.error.clone().unwrap_or_default(),
            decided_title: format!("Decided in the last 30 days: {}", self.decided().len()),
            decided_open: self.decided_open,
            decided: self.decided().iter().map(decided_row).collect(),
            can_turn_on: !self.deciding,
            reveal: self.reveal,
        }
    }

    fn row(&self, w: &Waiting) -> WaitingRow {
        WaitingRow {
            id: w.id.clone(),
            heard: w.heard.clone(),
            written: w.written.clone(),
            from: format!("From {}", w.from),
            // Quoted and with its name before it: these are the assistant's
            // words, not Scribe's.
            says: w
                .reason
                .as_ref()
                .map(|reason| format!("{} says: \u{201c}{reason}\u{201d}", w.from))
                .unwrap_or_default(),
            warnings: w.warnings.clone(),
            count: if w.count && w.of > 0 {
                format!(
                    "Would have changed {} of your last {} {}.",
                    w.changed,
                    w.of,
                    if w.of == 1 { "dictation" } else { "dictations" }
                )
            } else {
                String::new()
            },
            examples: w.examples.clone(),
            examples_open: self.examples.contains(&w.id),
            ticked: self.ticked.contains(&w.id),
        }
    }
}

/// It is off now, so "Turn it back on" does something.
fn is_off(decided: &Decided) -> bool {
    decided.decision == Decision::Off && !decided.is_rule
}

fn decided_row(decided: &Decided) -> DecidedRow {
    let state = match (decided.decision, decided.is_rule) {
        (Decision::Approved, true) => "Approved.",
        (Decision::Approved, false) => "Approved, but no longer one of your replacements.",
        (Decision::TurnedDown, false) => "Turned down. It won't be suggested again.",
        (Decision::TurnedDown, true) => "Turned down, but it is one of your replacements.",
        (Decision::Off, false) => "You put this back twice, so the rule is off.",
        (Decision::Off, true) => "You put this back twice, but it is one of your replacements.",
    };
    DecidedRow {
        id: decided.id.clone(),
        heard: decided.heard.clone(),
        written: decided.written.clone(),
        from: match &decided.from {
            Some(name) => format!("From {name}"),
            None => "Your own fix".into(),
        },
        state,
        can_turn_on: is_off(decided),
    }
}

/// Everything the card draws. An empty text is not there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuggestionsView {
    /// The card is there at all.
    pub any: bool,
    /// "3 waiting".
    pub count: String,
    pub waiting: Vec<WaitingRow>,
    /// "Show 4 more".
    pub more: String,
    pub can_tick: bool,
    pub can_decide: bool,
    pub said: String,
    pub error: String,
    pub decided_title: String,
    pub decided_open: bool,
    pub decided: Vec<DecidedRow>,
    pub can_turn_on: bool,
    pub reveal: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaitingRow {
    pub id: String,
    pub heard: String,
    pub written: String,
    /// "From Claude Code".
    pub from: String,
    /// The reason, as the assistant's words.
    pub says: String,
    pub warnings: Vec<String>,
    /// "Would have changed 7 of your last 500 dictations."
    pub count: String,
    /// Before and after.
    pub examples: Vec<(String, String)>,
    pub examples_open: bool,
    pub ticked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecidedRow {
    pub id: String,
    pub heard: String,
    pub written: String,
    pub from: String,
    pub state: &'static str,
    /// It is off: "Turn it back on".
    pub can_turn_on: bool,
}
