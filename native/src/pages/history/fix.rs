//! Fixing a word where you see it (docs/ASSISTANT-ACCESS.md, section 6):
//! the small box beside a word in History, what it asks, and what each
//! answer does.
//!
//! The engine decides by the words' place and text together, so nothing here
//! can change a word the user did not choose. What this file sees to is that
//! the list stands still while the box is open: a load that ends meanwhile
//! is not shown but made again when the box closes.
#![forbid(unsafe_code)]

use std::sync::atomic::Ordering;

use scribe_core::{error::CommandError, transcript::Transcript};

use super::engine::{EveryTime, HistoryEngine, Place, WrittenBy};
use super::model::{HistoryModel, error_text};
use super::{HistoryController, lock, words};

/// The open box.
#[derive(Clone, Debug)]
pub struct FixBox {
    /// Which opening this is: an answer for an earlier one changes nothing.
    token: u64,
    pub id: String,
    /// The words it is about, the first and the last.
    pub words: (usize, usize),
    pub place: Place,
    pub stage: Stage,
    /// An answer is on its way; another press waits for nothing.
    pub working: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stage {
    /// The rules that wrote the word are being read. The box shows only
    /// after, so nothing moves in it under the pointer.
    Opening,
    /// "What should this say?", under the rules that can have written it.
    Asking { rules: Vec<WrittenBy> },
    /// "Fixed. Write it every time?"
    Question {
        heard: String,
        written: String,
        effect: EveryTime,
    },
    /// Something to read, and the rule that can be turned on again.
    Done {
        message: String,
        off: Option<WrittenBy>,
    },
}

/// The box as it is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FixView {
    Asking {
        text: String,
        /// Each rule's line, and its button.
        rules: Vec<(String, String)>,
        error: Option<String>,
    },
    Question {
        text: String,
        warnings: Vec<String>,
        error: Option<String>,
    },
    Done {
        message: String,
        turn_on: bool,
        error: Option<String>,
    },
}

/// The question after a fix. With no dictations to look at, only its first
/// half: "0 of your last 0" says nothing.
pub fn question(written: &str, effect: &EveryTime) -> String {
    let ask = format!("Fixed. Write {written} every time?");
    if effect.of == 0 {
        return ask;
    }
    format!(
        "{ask} It would have changed {} of your last {} dictations.",
        effect.changed, effect.of
    )
}

fn now_written(heard: &str, written: &str) -> String {
    format!("{heard} is now written as {written}.")
}

impl FixBox {
    pub fn view(&self) -> Option<FixView> {
        let error = self.error.clone();
        Some(match &self.stage {
            Stage::Opening => return None,
            Stage::Asking { rules } => FixView::Asking {
                text: self.place.text.clone(),
                rules: rules
                    .iter()
                    .map(|rule| {
                        (
                            format!("Written by your rule: {} -> {}", rule.heard, rule.written),
                            format!("Put back {}", rule.heard),
                        )
                    })
                    .collect(),
                error,
            },
            Stage::Question {
                written, effect, ..
            } => FixView::Question {
                text: question(written, effect),
                warnings: effect.warnings.clone(),
                error,
            },
            Stage::Done { message, off } => FixView::Done {
                message: message.clone(),
                turn_on: off.is_some(),
                error,
            },
        })
    }
}

impl HistoryModel {
    /// Another text for an entry that is on the page.
    fn replace(&mut self, entry: &Transcript) {
        for t in self.transcripts.iter_mut().filter(|t| t.id == entry.id) {
            *t = entry.clone();
        }
    }

    fn fix_of(&mut self, token: u64) -> Option<&mut FixBox> {
        self.fix.as_mut().filter(|fix| fix.token == token)
    }

    /// The entry is not what the box is about any more: say so, and read the
    /// list again when it closes.
    fn entry_changed(&mut self, token: u64, error: &CommandError) {
        let offset = self.offset;
        let Some(fix) = self.fix_of(token) else {
            return;
        };
        fix.stage = Stage::Done {
            message: error_text(error),
            off: None,
        };
        fix.error = None;
        fix.working = false;
        self.stale.get_or_insert(offset);
    }

    /// A refused answer: the box stays as it is and says why.
    fn refused(&mut self, token: u64, error: &CommandError) {
        if error.code == "entry_changed" {
            self.entry_changed(token, error);
        } else if let Some(fix) = self.fix_of(token) {
            fix.error = Some(error_text(error));
            fix.working = false;
        }
    }
}

impl HistoryController {
    /// A click on a word, or on the last of several, of the entry whose text
    /// is `shown`. Nothing happens when the entry says something else by
    /// now: the words the user saw are not there.
    pub fn choose_words(&self, id: &str, shown: &str, from: usize, to: usize) {
        let token = self.inner.fix_token.fetch_add(1, Ordering::SeqCst) + 1;
        let chosen = {
            let mut m = lock(&self.inner.model);
            // An open box is answered or closed first.
            if m.fix.as_ref().is_some_and(|f| f.stage != Stage::Opening) {
                return;
            }
            let Some(entry) = m.transcript(id).filter(|t| t.text == shown) else {
                return;
            };
            let Some(place) = words::place(&entry.text, from, to) else {
                return;
            };
            let words = words::words_in(&entry.text, place.start, place.text.len());
            m.fix = Some(FixBox {
                token,
                id: id.to_string(),
                words: words.unwrap_or((from, from)),
                place: place.clone(),
                stage: Stage::Opening,
                working: false,
                error: None,
            });
            place
        };
        self.notify();
        let id = id.to_string();
        self.run(move |this| {
            let found = this.inner.engine.written_by(&id, chosen.start);
            this.change(|m| match found {
                Err(error) if error.code == "entry_changed" => m.entry_changed(token, &error),
                found => {
                    if let Err(error) = &found {
                        // The word can be fixed without knowing its rules.
                        log::warn!("Could not read a word's rules ({})", error.code);
                    }
                    if let Some(fix) = m.fix_of(token) {
                        fix.stage = Stage::Asking {
                            rules: found.unwrap_or_default(),
                        };
                    }
                }
            });
        });
    }

    /// Starts the box's answer, once: `act` runs on the page's thread, also
    /// when the box closes meanwhile. None when there is nothing to answer.
    fn answer(
        &self,
        act: impl FnOnce(&HistoryController, &dyn HistoryEngine, FixBox) + Send + 'static,
    ) {
        let fix = {
            let mut m = lock(&self.inner.model);
            let Some(fix) = m.fix.as_mut().filter(|fix| !fix.working) else {
                return;
            };
            fix.working = true;
            fix.clone()
        };
        self.run(move |this| act(this, this.inner.engine.as_ref(), fix));
    }

    /// "Fix": the entry says `written` there at once; then the question,
    /// unless these two can't be a rule or are one already.
    pub fn fix(&self, written: &str) {
        let written = written.trim().to_string();
        let same = lock(&self.inner.model).fix.as_ref().is_some_and(|fix| {
            matches!(fix.stage, Stage::Asking { .. }) && fix.place.text == written
        });
        if same {
            self.close_fix();
            return;
        }
        self.answer(move |this, engine, fix| {
            let token = fix.token;
            if !matches!(fix.stage, Stage::Asking { .. }) {
                this.change(|m| {
                    if let Some(fix) = m.fix_of(token) {
                        fix.working = false;
                    }
                });
                return;
            }
            let entry = match engine.fix(&fix.id, &fix.place, &written) {
                Ok(entry) => entry,
                Err(error) => {
                    this.change(|m| m.refused(token, &error));
                    return;
                }
            };
            let heard = fix.place.text.clone();
            let effect = engine.preview(&heard, &written);
            this.change(|m| m.replace(&entry));
            match effect {
                Ok(effect) if !effect.is_rule => this.change(|m| {
                    let Some(fix) = m.fix_of(token) else { return };
                    if let Some(words) =
                        words::words_in(&entry.text, fix.place.start, written.len())
                    {
                        fix.words = words;
                    }
                    fix.place.text = written.clone();
                    fix.stage = Stage::Question {
                        heard,
                        written,
                        effect,
                    };
                    fix.error = None;
                    fix.working = false;
                }),
                Ok(_) => this.finish_fix(token),
                Err(error) => {
                    this.finish_fix(token);
                    if error.code != "not_a_replacement" {
                        this.change(|m| m.error = Some(error_text(&error)));
                    }
                }
            }
        });
    }

    /// "Every time": the fix becomes a rule.
    pub fn fix_every_time(&self) {
        self.answer(|this, engine, fix| {
            let token = fix.token;
            let Stage::Question { heard, written, .. } = &fix.stage else {
                this.stop_working(token);
                return;
            };
            let result = engine.every_time(&fix.id, heard, written);
            this.change(|m| m.answered(token, result, now_written(heard, written)));
        });
    }

    /// "Put back" on the rule the user chose. The second time turns the rule
    /// off, which is said; the first needs no words, the entry shows it.
    pub fn put_back(&self, rule: usize) {
        self.answer(move |this, engine, fix| {
            let token = fix.token;
            let Stage::Asking { rules } = &fix.stage else {
                this.stop_working(token);
                return;
            };
            let Some(rule) = rules.get(rule) else {
                this.stop_working(token);
                return;
            };
            match engine.put_back(&fix.id, rule) {
                Ok((entry, rule_is_off)) => {
                    this.change(|m| m.replace(&entry));
                    if !rule_is_off {
                        this.finish_fix(token);
                        return;
                    }
                    this.change(|m| {
                        let Some(fix) = m.fix_of(token) else { return };
                        let place = &rule.place;
                        if let Some(words) =
                            words::words_in(&entry.text, place.start, rule.heard.len())
                        {
                            fix.words = words;
                        }
                        fix.stage = Stage::Done {
                            message: "You put this back twice, so the rule is off.".into(),
                            off: Some(rule.clone()),
                        };
                        fix.error = None;
                        fix.working = false;
                    });
                }
                Err(error) => this.change(|m| m.refused(token, &error)),
            }
        });
    }

    /// "Turn it back on".
    pub fn turn_rule_on(&self) {
        self.answer(|this, engine, fix| {
            let token = fix.token;
            let Stage::Done {
                off: Some(rule), ..
            } = &fix.stage
            else {
                this.stop_working(token);
                return;
            };
            let result = engine.turn_on(&rule.suggestion_id);
            let message = now_written(&rule.heard, &rule.written);
            this.change(|m| m.answered(token, result, message));
        });
    }

    fn stop_working(&self, token: u64) {
        self.change(|m| {
            if let Some(fix) = m.fix_of(token) {
                fix.working = false;
            }
        });
    }

    /// Cancel, "Just this once", Close, Escape or a click beside the box.
    pub fn close_fix(&self) {
        let token = lock(&self.inner.model).fix.as_ref().map(|fix| fix.token);
        if let Some(token) = token
            && let Some(offset) = self.drop_fix(token)
        {
            self.load(offset);
        }
    }

    /// The same from the page's thread, when an answer closes the box.
    fn finish_fix(&self, token: u64) {
        if let Some(offset) = self.drop_fix(token) {
            let generation = self.inner.generation.fetch_add(1, Ordering::SeqCst) + 1;
            self.load_now(generation, offset);
        }
    }

    /// Closes the box; the page to read again, if the list went stale.
    fn drop_fix(&self, token: u64) -> Option<u32> {
        let mut stale = None;
        self.change(|m| {
            if m.fix_of(token).is_some() {
                m.fix = None;
                stale = m.stale.take();
            }
        });
        stale
    }
}

impl HistoryModel {
    /// The rule is written, or why not.
    fn answered(&mut self, token: u64, result: Result<(), CommandError>, message: String) {
        match result {
            Ok(()) => {
                if let Some(fix) = self.fix_of(token) {
                    fix.stage = Stage::Done { message, off: None };
                    fix.error = None;
                    fix.working = false;
                }
            }
            Err(error) => self.refused(token, &error),
        }
    }
}
