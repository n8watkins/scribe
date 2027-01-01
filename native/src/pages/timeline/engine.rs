//! What the Timeline page asks of all-day listening (`scribe_core::ambient`)
//! and of History. [`CoreTimeline`] is the real engine; a proof run gets the
//! fixture engine (`fixtures::FixtureTimeline`) and the tests their own, so a
//! test or a proof never opens a microphone and never deletes anything real.
//!
//! Every call may block: the controller makes them off the interface thread.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, NaiveDate, Utc};
pub use scribe_core::ambient::pages::audio::{Reason as Silence, Time};
pub use scribe_core::ambient::pages::store::{
    Call, CallEnd, CallGap, Captures, Conversation, ConversationId, Deletion, DeletionId,
    Dictation, DictationId, Disclosure, Found, HistoryCopy, Item, Moment, NoteText, Phrase,
    PhraseId, Reason, SavedAs, Side, Source, State as PhraseState, Stretch, StretchId, StretchKind,
    Timeline, TitleBy, Uuid,
};
pub use scribe_core::ambient::pages::{About, Answer, Away, Day, Open, Problem, Status, Stay};
pub use scribe_core::ambient::{StartState, on_calls::Choice, shown::CannotStart};
use scribe_core::{
    ambient::{
        Answered, on_calls,
        pages::{self, Error, Running, Turned, audio::Sound, store},
    },
    core::Core,
    data_hygiene::{self, effective_data_dir},
    error::CommandError,
};

use crate::mark_window;
use crate::on_screen;
pub use crate::on_screen::{Recording, Shown};
use crate::pages::your_data::engine::{pick, write_export};

/// A question that waits for an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub about: About,
    pub since: Time,
}

/// How listening is doing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Now {
    /// Why there is no status, if there is none.
    pub start: StartState,
    /// There is an engine to read days from. Once calls are recorded, or were,
    /// it is there without all-day listening too.
    pub can_read: bool,
    /// `None` while there is no engine: before the setup is complete, or
    /// when it could not start.
    pub status: Option<Status>,
    /// The same as the tray and the mark on the screen show it.
    pub shown: Option<Shown>,
    /// What listening asks. What is asked about a call that can be recorded is
    /// in `shown` alone.
    pub question: Option<Asked>,
    /// By how many whole minutes the text is behind the talk.
    pub behind: i64,
    /// The key that pauses it ("Ctrl+Alt+L"), or "".
    pub key: String,
}

/// A recorded call of a day, with what the [`Timeline`] doesn't say of its
/// conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallOnDay {
    pub call: Call,
    /// Whose words each phrase has, by its id.
    pub sides: HashMap<i64, Side>,
    /// What one side missed. The other may have been heard.
    pub gaps: Vec<CallGap>,
}

pub trait TimelineEngine: Send + Sync + 'static {
    fn time(&self) -> DateTime<Utc>;
    fn now(&self) -> Now;
    fn read_day(&self, day: NaiveDate) -> Result<Day, CommandError>;
    /// The recorded calls that reach into the day, the oldest first.
    fn calls(&self, day: NaiveDate) -> Result<Vec<CallOnDay>, CommandError>;
    /// The lines with these words, on every day. One of a recorded call begins
    /// with who said it, as in a note.
    fn search(&self, words: &str, limit: usize) -> Result<Vec<Found>, CommandError>;
    fn conversation_items(&self, id: ConversationId) -> Result<Vec<Item>, CommandError>;

    // Listening itself.
    fn pause(&self) -> Result<(), CommandError>;
    fn pause_for(&self, length: Duration) -> Result<(), CommandError>;
    /// Also tries again what could not start.
    fn resume(&self) -> Result<(), CommandError>;
    /// "Pause for a guest".
    fn guest(&self) -> Result<(), CommandError>;
    /// Answers `asked`, unless something else is asked by now.
    fn answer(&self, asked: &Asked, answer: Answer) -> Result<(), CommandError>;
    /// Answers the question about a call of this number, likewise.
    fn answer_call(&self, number: u64, choice: Choice) -> Result<(), CommandError>;
    /// "Don't ask if I'm still here", for how long.
    fn stay(&self, stay: Stay) -> Result<(), CommandError>;
    /// Ends the recording of the call, not the call.
    fn stop_recording(&self, recording: &Recording) -> Result<(), CommandError>;
    /// "Still on the call": its app let go of the microphone.
    fn still_on_the_call(&self, call: Uuid) -> Result<(), CommandError>;

    // What was said.
    fn delete(&self, items: &[Item]) -> Result<Option<Deletion>, CommandError>;
    /// A recorded call, both sides. One that is still recorded is stopped.
    fn delete_call(&self, call: Uuid) -> Result<Option<Deletion>, CommandError>;
    /// The last `length`, with the sentence being said just now.
    fn delete_last(&self, length: Duration) -> Result<Option<Deletion>, CommandError>;
    /// Whether it was still in time.
    fn undo(&self, deletion: DeletionId) -> Result<bool, CommandError>;
    /// Deletes History's copies, for good.
    fn delete_in_history(&self, ids: &[String]) -> Result<(), CommandError>;
    fn set_private(&self, items: &[Item], private: bool) -> Result<(), CommandError>;
    fn set_conversation_private(&self, id: ConversationId, on: bool) -> Result<(), CommandError>;
    fn edit(&self, item: Item, text: &str) -> Result<(), CommandError>;
    /// Back to what was heard.
    fn restore(&self, item: Item) -> Result<(), CommandError>;
    /// An empty title takes it away.
    fn set_title(&self, id: ConversationId, title: &str) -> Result<(), CommandError>;
    fn split_at(&self, phrase: PhraseId) -> Result<(), CommandError>;
    fn join(&self, one: ConversationId, other: ConversationId) -> Result<(), CommandError>;

    // What leaves the Timeline: private phrases never do.
    fn note_text(&self, items: &[Item]) -> Result<NoteText, CommandError>;
    /// Saves it as a note in History, at the time it was said.
    fn save_note(&self, note: &NoteText) -> Result<(), CommandError>;
    fn copy_text(&self, text: &str) -> Result<(), CommandError>;
    /// Asks where to, and writes it there. `None` when that was canceled.
    fn export(&self, name: &str, text: &str) -> Result<Option<String>, CommandError>;

    /// A WAV file's bytes.
    fn phrase_clip(&self, phrase: PhraseId) -> Result<Vec<u8>, CommandError>;
    fn dictation_clip(&self, dictation: &Dictation) -> Result<Vec<u8>, CommandError>;
}

/// The code of the error that says that the microphone may still be open.
pub const STILL_OPEN: &str = "timeline_still_open";

/// "Yes, record this call" opens two devices first. Then the page reads anew
/// whether it is still asked.
const ANSWERS_WITHIN: Duration = Duration::from_secs(20);

pub struct CoreTimeline(pub Core);

pub(crate) fn failed(error: Error) -> CommandError {
    use store::Error as Store;
    let (code, words) = match &error {
        Error::Store(Store::NotFound) => ("timeline_gone", "It isn't on the Timeline any more."),
        Error::Store(Store::Blank) => ("timeline_blank", "The text can't be empty."),
        Error::Store(Store::NotNeighbors) => (
            "timeline_not_neighbors",
            "Only a conversation and the next one can be joined.",
        ),
        Error::Store(_) => (
            "timeline_store",
            "The Timeline can't be read or changed right now. Try again.",
        ),
        Error::Listening(_) => (
            "timeline_listening",
            "Listening can't be started right now. Try again.",
        ),
        Error::StillOpen => (
            STILL_OPEN,
            "Your microphone may still be on. Restart Scribe to be sure it's off.",
        ),
    };
    CommandError::new(code, words)
}

fn no_sound() -> CommandError {
    CommandError::new("timeline_no_sound", "Its audio isn't there any more.")
}

/// `sound` as a WAV file's bytes: mono, 16-bit.
pub fn wav(sound: &Sound) -> Result<Vec<u8>, CommandError> {
    let failed = |error: hound::Error| {
        CommandError::new(
            "timeline_wav",
            format!("The audio can't be played. {error}"),
        )
    };
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: sound.rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut bytes = std::io::Cursor::new(Vec::new());
    let mut writer = hound::WavWriter::new(&mut bytes, spec).map_err(failed)?;
    for sample in &sound.samples {
        writer
            .write_sample((sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16)
            .map_err(failed)?;
    }
    writer.finalize().map_err(failed)?;
    Ok(bytes.into_inner())
}

impl CoreTimeline {
    /// The engine. To be let go of soon: closing Scribe waits for that.
    fn engine(&self) -> Result<Arc<Running>, CommandError> {
        self.0.listening().engine().ok_or_else(|| self.why_none())
    }

    /// Why there is no engine.
    fn why_none(&self) -> CommandError {
        let (code, words) = match self.0.listening().start_state() {
            StartState::NotSetUp => ("timeline_off", "All-day listening isn't set up yet."),
            StartState::Opening | StartState::Open => (
                "timeline_starting",
                "Listening is still starting. Try again in a moment.",
            ),
            StartState::CannotStart(_) => (
                "timeline_cannot_start",
                "Listening couldn't start, so the Timeline can't be read or changed.",
            ),
        };
        CommandError::new(code, words)
    }
}

impl TimelineEngine for CoreTimeline {
    fn time(&self) -> DateTime<Utc> {
        Utc::now()
    }

    fn now(&self) -> Now {
        let listening = self.0.listening();
        let settings = self.0.backend().db().and_then(|db| db.get_settings()).ok();
        Now {
            start: listening.start_state(),
            status: listening.status(),
            can_read: listening.engine().is_some(),
            shown: on_screen::join(listening.shown().as_ref(), &listening.calls()),
            question: listening.question().map(|question| Asked {
                about: question.about,
                since: question.since,
            }),
            behind: listening
                .engine()
                .and_then(|engine| engine.behind().ok().flatten())
                .map_or(0, |behind| behind.by.num_minutes()),
            key: settings
                .and_then(|settings| settings.hotkeys.toggle_listening)
                .unwrap_or_default(),
        }
    }

    /// Before the setup there is nothing on any day. What can't be read
    /// because nothing started, the model knows from [`Now::start`].
    fn read_day(&self, day: NaiveDate) -> Result<Day, CommandError> {
        match self.0.listening().engine() {
            Some(engine) => engine.read_day(day).map_err(failed),
            None => Ok(Day {
                timeline: Timeline::default(),
                open: None,
            }),
        }
    }

    fn calls(&self, day: NaiveDate) -> Result<Vec<CallOnDay>, CommandError> {
        let Some(engine) = self.0.listening().engine() else {
            return Ok(Vec::new());
        };
        let mut calls = Vec::new();
        for call in engine.calls(day).map_err(failed)? {
            // `None`: it was deleted a moment ago.
            if let Some(whole) = engine.whole_call(call.uuid).map_err(failed)? {
                let phrases = whole.phrases.into_iter();
                calls.push(CallOnDay {
                    call: whole.call,
                    sides: phrases.map(|line| (line.phrase.id.0, line.side)).collect(),
                    gaps: whole.gaps,
                });
            }
        }
        Ok(calls)
    }

    fn search(&self, words: &str, limit: usize) -> Result<Vec<Found>, CommandError> {
        let listening = self.0.listening();
        let Some(engine) = listening.engine() else {
            return match listening.start_state() {
                StartState::NotSetUp => Ok(Vec::new()),
                _ => Err(self.why_none()),
            };
        };
        let search = store::Search {
            words,
            from: None,
            to: None,
            private: true,
            limit,
        };
        let mut found = engine.search(&search).map_err(failed)?;
        for line in &mut found {
            if let Item::Phrase(phrase) = line.item
                && let Some((_, side)) = engine.side_of(phrase).map_err(failed)?
            {
                line.text = format!("{}: {}", side.label(), line.text);
            }
        }
        Ok(found)
    }

    fn conversation_items(&self, id: ConversationId) -> Result<Vec<Item>, CommandError> {
        self.engine()?.conversation_items(id).map_err(failed)
    }

    fn pause(&self) -> Result<(), CommandError> {
        let engine = self.engine()?;
        // The key was faster: pressed again it would go on.
        if matches!(engine.status(), Status::Paused { .. } | Status::Off) {
            return Ok(());
        }
        engine.toggle().map(drop).map_err(failed)
    }

    fn pause_for(&self, length: Duration) -> Result<(), CommandError> {
        self.engine()?.pause_for(length).map_err(failed)
    }

    fn resume(&self) -> Result<(), CommandError> {
        if let StartState::CannotStart(_) = self.0.listening().start_state() {
            self.0.listening().try_again(&self.0);
            return Ok(());
        }
        let engine = self.engine()?;
        // Paused for a call it is still turned on. Off and on again, it asks
        // about that call once more; the microphone stays closed until the
        // answer.
        if engine.toggle().map_err(failed)? == Turned::Off {
            engine.toggle().map_err(failed)?;
        }
        Ok(())
    }

    fn guest(&self) -> Result<(), CommandError> {
        self.engine()?.someone_is_here().map_err(failed)
    }

    fn answer(&self, asked: &Asked, answer: Answer) -> Result<(), CommandError> {
        let engine = self.engine()?;
        match engine.question() {
            Some(question) if question.about == asked.about && question.since == asked.since => {
                self.0.listening().is_answered();
                engine.answer(question.id, answer).map(drop).map_err(failed)
            }
            _ => Ok(()),
        }
    }

    fn answer_call(&self, number: u64, choice: Choice) -> Result<(), CommandError> {
        let (done, answered) = std::sync::mpsc::channel();
        self.0
            .listening()
            .answer_call(number, choice, move |became| {
                let _ = done.send(became);
            });
        match answered.recv_timeout(ANSWERS_WITHIN) {
            Ok(Answered::Taken | Answered::TooLate) => Ok(()),
            Ok(Answered::Failed) | Err(_) => Err(CommandError::new(
                "timeline_not_answered",
                on_calls::NOT_ANSWERED,
            )),
        }
    }

    fn stay(&self, stay: Stay) -> Result<(), CommandError> {
        let engine = self.engine()?;
        self.0.listening().is_answered();
        engine.stay(Some(stay)).map_err(failed)
    }

    /// As the mark's own Stop, which says so when the microphone may still be
    /// open.
    fn stop_recording(&self, recording: &Recording) -> Result<(), CommandError> {
        let (core, call, app) = (self.0.clone(), recording.id, recording.app.clone());
        // Fails only once the event loop is gone, and the engine with it.
        let _ = slint::invoke_from_event_loop(move || {
            mark_window::stop_recording(&core, call, app);
        });
        Ok(())
    }

    fn still_on_the_call(&self, call: Uuid) -> Result<(), CommandError> {
        self.0.listening().still_on_the_call(call);
        Ok(())
    }

    fn delete(&self, items: &[Item]) -> Result<Option<Deletion>, CommandError> {
        self.engine()?.delete(items).map_err(failed)
    }

    fn delete_call(&self, call: Uuid) -> Result<Option<Deletion>, CommandError> {
        self.engine()?.delete_call(call).map_err(failed)
    }

    fn delete_last(&self, length: Duration) -> Result<Option<Deletion>, CommandError> {
        self.engine()?.delete_last(length).map_err(failed)
    }

    fn undo(&self, deletion: DeletionId) -> Result<bool, CommandError> {
        self.engine()?.undo(deletion).map_err(failed)
    }

    fn delete_in_history(&self, ids: &[String]) -> Result<(), CommandError> {
        data_hygiene::delete_transcripts(&self.0, ids).map(drop)
    }

    fn set_private(&self, items: &[Item], private: bool) -> Result<(), CommandError> {
        self.engine()?.set_private(items, private).map_err(failed)
    }

    fn set_conversation_private(&self, id: ConversationId, on: bool) -> Result<(), CommandError> {
        self.engine()?
            .set_conversation_private(id, on)
            .map_err(failed)
    }

    fn edit(&self, item: Item, text: &str) -> Result<(), CommandError> {
        self.engine()?.edit(item, text).map_err(failed)
    }

    fn restore(&self, item: Item) -> Result<(), CommandError> {
        self.engine()?.restore(item).map_err(failed)
    }

    fn set_title(&self, id: ConversationId, title: &str) -> Result<(), CommandError> {
        self.engine()?
            .set_title(id, title, TitleBy::Hand)
            .map_err(failed)
    }

    fn split_at(&self, phrase: PhraseId) -> Result<(), CommandError> {
        self.engine()?.split_at(phrase).map(drop).map_err(failed)
    }

    fn join(&self, one: ConversationId, other: ConversationId) -> Result<(), CommandError> {
        self.engine()?.join(one, other).map(drop).map_err(failed)
    }

    fn note_text(&self, items: &[Item]) -> Result<NoteText, CommandError> {
        self.engine()?.note_text(items).map_err(failed)
    }

    fn save_note(&self, note: &NoteText) -> Result<(), CommandError> {
        let engine = self.engine()?;
        let said_at = note.started_at.unwrap_or_else(|| Utc::now().fixed_offset());
        let id = pages::save_note(&self.0, &note.text, said_at)?;
        // The note is there: without this only a later delete of it doesn't
        // ask about the phrases.
        if engine.note_made(&id, &note.items).is_err() {
            log::warn!("The Timeline doesn't know of a note made from it");
        }
        Ok(())
    }

    fn copy_text(&self, text: &str) -> Result<(), CommandError> {
        let failed = |error: arboard::Error| {
            CommandError::new(
                "clipboard_write_failed",
                format!("Could not write the clipboard. {error}"),
            )
        };
        arboard::Clipboard::new()
            .map_err(failed)?
            .set_text(text.to_string())
            .map_err(failed)
    }

    fn export(&self, name: &str, text: &str) -> Result<Option<String>, CommandError> {
        let Some(path) = pick::save_file(&effective_data_dir(&self.0), name)? else {
            return Ok(None);
        };
        write_export(&path, text)?;
        Ok(Some(path.to_string_lossy().into_owned()))
    }

    fn phrase_clip(&self, phrase: PhraseId) -> Result<Vec<u8>, CommandError> {
        let sound = self.engine()?.sound(phrase).map_err(failed)?;
        wav(&sound.ok_or_else(no_sound)?)
    }

    fn dictation_clip(&self, dictation: &Dictation) -> Result<Vec<u8>, CommandError> {
        wav(&pages::dictation_sound(&self.0, dictation)?.ok_or_else(no_sound)?)
    }
}
