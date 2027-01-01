//! The Timeline page (`docs/ROADMAP.md`, "Always-on listening"): what was
//! said, one day at a time and the morning first, with how listening is doing
//! above it. Before the setup it says what it is for, and offers that.
//!
//! - `engine`: what the page asks of all-day listening, the trait and the
//!   real one.
//! - `model`: what the page shows, in words.
//! - `fixtures`: a fixture engine for the proofs and the pictures; no
//!   microphone is opened and nothing real is read, deleted or copied.
//! - `show`: the model handed to Slint (`ui/pages/timeline.slint`) and its
//!   controls wired back.
//! - `notices`: what the page says in the window's notices, also after it
//!   closed.
//!
//! [`TimelineController`] holds the model and runs every engine call on a
//! thread: reads and changes on one, in order; pausing and answering on
//! another, so that they never wait for a read; and what may take as long as
//! the user likes (a file dialog, the clipboard, sound) on a third. The
//! window builds one when the page opens and drops it when the page or the
//! window closes; what was already asked still happens then.
//!
//! All-day listening tells nobody when something was said, so the open page
//! looks again every [`LOOK_AGAIN`] (`show::bind`'s timer).
//!
//! **Deleting** is done at once and offered back for ten seconds
//! ([`Notices::offer_undo`]). History deletes for good, so a dictation that
//! was to go there too goes when that offer ends ([`InHistoryToo`]); a quit
//! ends it and waits.

pub mod engine;
pub mod fixtures;
pub mod model;
pub mod notices;
pub mod show;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use chrono::{DateTime, NaiveDate, Utc};
use scribe_core::{
    ambient::{on_calls, shown},
    error::CommandError,
};

use engine::{
    Answer, Asked, ConversationId, Deletion, Dictation, Item, NoteText, PhraseId, STILL_OPEN,
    SavedAs, Timeline, TimelineEngine,
};
use model::{
    Choice, Edit, Editing, FOUND, LastMinutes, MenuOf, TimelineModel, Waiting, conversation_of,
    deleted_text, error_text, left_out, local, phrase_of,
};

use crate::jobs;
use crate::mark_window::how_long;
use crate::on_screen::Pick;
use crate::pages::history::model::{Tab, Zone};
use crate::pages::history::outstanding::{Outstanding, Running};
use crate::pages::history::player::ClipPlayer;
use crate::toasts::model::Tone;

/// How often the open page looks for new phrases and another status.
pub const LOOK_AGAIN: Duration = Duration::from_secs(2);

/// An answer, and which question it is for.
enum Given {
    Call(u64, on_calls::Choice),
    Listening(Asked, Answer),
}

type Hook = Arc<dyn Fn() + Send + Sync>;
type Job = Box<dyn FnOnce(&Task) + Send>;

/// The window's notices, from any thread and also after the page closed.
pub trait Notices: Send + Sync {
    fn say(&self, tone: Tone, text: String);
    /// A notice with "Undo" for ten seconds. `undo` runs when it is pressed
    /// and is dropped when the notice goes.
    fn offer_undo(&self, text: String, undo: Box<dyn FnOnce() + Send>);
}

/// The page's threads.
#[derive(Clone, Copy)]
enum On {
    Entries,
    Controls,
    Files,
}

struct Inner {
    engine: Arc<dyn TimelineEngine>,
    player: Arc<dyn ClipPlayer>,
    notices: Arc<dyn Notices>,
    model: Mutex<TimelineModel>,
    changed: Mutex<Option<Hook>>,
    jobs: Mutex<[jobs::Sender<(Job, Task)>; 3]>,
    /// A read is queued: what asks before it begins needs no other.
    reading: AtomicBool,
    /// Counts searches and sounds, so that an older one knows it is over.
    search: AtomicU64,
    sound: AtomicU64,
    /// The deletes asked for and not done yet, which a quit waits for.
    deletes: Outstanding,
}

/// The page's state and the engine behind it. Clones share one state.
#[derive(Clone)]
pub struct TimelineController {
    inner: Arc<Inner>,
}

/// See [`TimelineController::downgrade`].
#[derive(Clone)]
pub struct WeakTimeline(Weak<Inner>);

impl WeakTimeline {
    pub fn upgrade(&self) -> Option<TimelineController> {
        self.0.upgrade().map(|inner| TimelineController { inner })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a job reaches: the engine, held, so that a job asked for before the
/// page closed still runs; and the page, if it is still open.
#[derive(Clone)]
struct Task {
    engine: Arc<dyn TimelineEngine>,
    notices: Arc<dyn Notices>,
    deletes: Outstanding,
    page: Weak<Inner>,
}

/// A sound to play.
enum Sound {
    Phrase(PhraseId),
    Dictation(Dictation),
}

impl Sound {
    fn item(&self) -> Item {
        match self {
            Sound::Phrase(id) => Item::Phrase(*id),
            Sound::Dictation(dictation) => Item::Dictation(dictation.id),
        }
    }
}

/// The copies in History of what was deleted, which go when nobody can undo
/// that any more: when this is dropped.
struct InHistoryToo {
    engine: Arc<dyn TimelineEngine>,
    notices: Arc<dyn Notices>,
    ids: Vec<String>,
    /// A quit waits for it from the start.
    running: Option<Running>,
}

impl InHistoryToo {
    /// It was undone.
    fn keep(mut self) {
        self.ids.clear();
    }
}

impl Drop for InHistoryToo {
    fn drop(&mut self) {
        let ids = std::mem::take(&mut self.ids);
        let running = self.running.take();
        if ids.is_empty() {
            return;
        }
        let (engine, notices) = (self.engine.clone(), self.notices.clone());
        let started = jobs::spawn("timeline-history", move || {
            let _running = running;
            if let Err(error) = engine.delete_in_history(&ids) {
                log::warn!("History could not delete a dictation ({})", error.code);
                notices.say(
                    Tone::Error,
                    format!(
                        "The dictation could not be deleted from History. {}",
                        error_text(&error)
                    ),
                );
            }
        });
        if let Err(error) = started {
            log::error!("History could not delete a dictation: {error}");
        }
    }
}

impl Task {
    fn page(&self) -> Option<TimelineController> {
        self.page
            .upgrade()
            .map(|inner| TimelineController { inner })
    }

    /// Changes what the page shows, if it is still open.
    fn change<R>(&self, edit: impl FnOnce(&mut TimelineModel) -> R) -> Option<R> {
        self.page().map(|page| page.change(edit))
    }

    fn failed(&self, error: &CommandError) {
        self.change(|m| m.error = Some(error_text(error)));
    }

    /// Reads how listening is doing and the day, and shows what is new.
    fn read(&self) {
        self.read_the_day();
        self.look_for_the_last();
    }

    /// "Delete the last 10 minutes?" that found nothing looks again, and its
    /// minutes count back from now: what is said while it is open can be
    /// deleted from it. Once there is something it stays as it is.
    fn look_for_the_last(&self) {
        let waits = |last: &LastMinutes| last.is_empty() && !last.busy;
        let Some((mut last, zone)) = self.page().and_then(|page| {
            let model = lock(&page.inner.model);
            let last = model.last.clone().filter(waits)?;
            Some((last, model.zone))
        }) else {
            return;
        };
        let asked = std::mem::replace(&mut last.asked, self.engine.time());
        // A read that fails is made again with the next one.
        let Ok(days) = self.days(&last, zone) else {
            return;
        };
        last.found(&days);
        self.change(|m| {
            if let Some(open) = m
                .last
                .as_mut()
                .filter(|open| open.asked == asked && waits(open))
            {
                *open = last;
            }
        });
    }

    fn read_the_day(&self) {
        let Some(page) = self.page() else {
            return;
        };
        // From here on another change needs another read.
        page.inner.reading.store(false, Ordering::SeqCst);
        let day = lock(&page.inner.model).day;
        let (now, time) = (self.engine.now(), self.engine.time());
        // The calls after the day: a call that is older than its last phrase
        // would leave that phrase without a side.
        let read = self.engine.read_day(day);
        let read = read.and_then(|read| Ok((read, self.engine.calls(day)?)));
        let (read, calls) = match read {
            Ok(read) => read,
            Err(error) => {
                log::warn!("Could not read the Timeline ({})", error.code);
                return self.failed(&error);
            }
        };
        let same = {
            let model = lock(&page.inner.model);
            // Another day was asked for meanwhile: its own read follows.
            if model.day != day {
                return;
            }
            model.loaded
                && model.known
                && model.now == now
                && model.open == read.open
                && model.timeline == read.timeline
                && model.calls == calls
                && model.time.timestamp() / 60 == time.timestamp() / 60
        };
        if same {
            return;
        }
        page.change(|m| {
            m.known = true;
            m.now = now;
            m.time = time;
            m.read(read.timeline, read.open, calls);
        });
    }

    /// Deletes `items` and offers them back.
    fn delete(&self, what: &str, items: &[Item], running: Running) {
        let gone = format!("{what} deleted.");
        self.deleted(what, &gone, self.engine.delete(items), running);
    }

    /// Tells what became of a delete, and offers back what is gone.
    fn deleted(
        &self,
        what: &str,
        gone: &str,
        answer: Result<Option<Deletion>, CommandError>,
        running: Running,
    ) {
        self.read();
        match answer {
            Ok(Some(deletion)) => self.offer_back(gone, deletion, &[], running),
            // It was gone already.
            Ok(None) => {}
            Err(error) => {
                log::warn!("Could not delete from the Timeline ({})", error.code);
                let text = format!("{what} could not be deleted. {}", error_text(&error));
                if self.change(|m| m.error = Some(text.clone())).is_none() {
                    self.deletes.settled(Some(text));
                }
            }
        }
    }

    /// Those of its dictations that are `in_history` go there too, once it
    /// can't be undone any more.
    fn offer_back(&self, said: &str, deletion: Deletion, in_history: &[String], running: Running) {
        let zone = self.page().map_or(Zone::Local, |page| page.model().zone);
        let gone = deletion.dictations.iter().map(|copy| &copy.history_id);
        let ids: Vec<String> = gone.filter(|id| in_history.contains(id)).cloned().collect();
        let text = deleted_text(said, &deletion, zone, deletion.dictations.len() - ids.len());
        let too = (!ids.is_empty()).then(|| InHistoryToo {
            engine: self.engine.clone(),
            notices: self.notices.clone(),
            ids,
            running: Some(running),
        });
        let task = self.clone();
        let undo = move || {
            if let Some(too) = too {
                too.keep();
            }
            let started = jobs::spawn("timeline-undo", move || {
                match task.engine.undo(deletion.id) {
                    Ok(true) => {}
                    Ok(false) => task
                        .notices
                        .say(Tone::Error, "It was too late to undo that.".into()),
                    Err(error) => {
                        log::warn!("Could not undo a delete ({})", error.code);
                        task.notices.say(
                            Tone::Error,
                            format!("That could not be undone. {}", error_text(&error)),
                        );
                    }
                }
                if let Some(page) = task.page() {
                    page.refresh();
                }
            });
            if let Err(error) = started {
                log::error!("Could not undo a delete: {error}");
            }
        };
        self.notices.offer_undo(text, Box::new(undo));
    }

    /// The days a question about the last minutes reaches into.
    fn days(&self, last: &LastMinutes, zone: Zone) -> Result<Vec<Timeline>, CommandError> {
        let first = local(last.from(), zone).date_naive();
        let second = local(last.asked, zone).date_naive();
        let mut days = vec![self.engine.read_day(first)?.timeline];
        if second != first {
            days.push(self.engine.read_day(second)?.timeline);
        }
        Ok(days)
    }

    /// The text of `items` for `then`, or a notice that there is none.
    fn text_of(&self, items: &[Item], what: &str) -> Option<NoteText> {
        match self.engine.note_text(items) {
            Ok(note) if !note.text.trim().is_empty() => Some(note),
            Ok(note) => {
                self.notices.say(
                    Tone::Info,
                    format!("Nothing to {what}.{}", left_out(note.private, note.missing)),
                );
                None
            }
            Err(error) => {
                log::warn!("Could not read the Timeline's text ({})", error.code);
                self.failed(&error);
                None
            }
        }
    }

    /// A change that is done or refused, and then the day again.
    fn write(&self, answer: Result<(), CommandError>) {
        if let Err(error) = &answer {
            log::warn!("Could not change the Timeline ({})", error.code);
            self.failed(error);
        }
        self.read();
    }

    /// Plays the first of `sounds`, then the rest.
    fn play(&self, token: u64, mut sounds: VecDeque<Sound>) {
        let Some(page) = self.page() else {
            return;
        };
        if page.inner.sound.load(Ordering::SeqCst) != token {
            return;
        }
        let Some(sound) = sounds.pop_front() else {
            page.change(|m| {
                m.playing = None;
                m.playing_all = None;
            });
            return;
        };
        let clip = match &sound {
            Sound::Phrase(id) => self.engine.phrase_clip(*id),
            Sound::Dictation(dictation) => self.engine.dictation_clip(dictation),
        };
        let weak = page.downgrade();
        let finished = Box::new(move || {
            if let Some(page) = weak.upgrade() {
                page.run(On::Files, move |task| task.play(token, sounds));
            }
        });
        let played = clip
            .map_err(|error| error_text(&error))
            .and_then(|wav| page.inner.player.play(wav, finished));
        // Stopped while it was being opened.
        if page.inner.sound.load(Ordering::SeqCst) != token {
            page.inner.player.stop();
            return;
        }
        page.change(|m| match played {
            Ok(()) => m.playing = Some(sound.item()),
            Err(error) => {
                m.playing = None;
                m.playing_all = None;
                m.error = Some(error);
            }
        });
    }
}

impl TimelineController {
    /// The page with the window's `deletes`, which every opening shares.
    pub fn keeping(
        engine: Arc<dyn TimelineEngine>,
        player: Arc<dyn ClipPlayer>,
        notices: Arc<dyn Notices>,
        zone: Zone,
        deletes: Outstanding,
    ) -> Self {
        let queue = |name: &str| {
            let (send, receive) = jobs::channel::<(Job, Task)>();
            if let Err(error) = jobs::serve(name, receive, |(job, task)| job(&task)) {
                log::warn!("The Timeline page's thread could not start: {error}");
            }
            send
        };
        let jobs = [
            queue("timeline"),
            queue("timeline-controls"),
            queue("timeline-files"),
        ];
        let model = TimelineModel::new(zone, engine.time());
        Self {
            inner: Arc::new(Inner {
                engine,
                player,
                notices,
                model: Mutex::new(model),
                changed: Mutex::new(None),
                jobs: Mutex::new(jobs),
                reading: AtomicBool::new(false),
                search: AtomicU64::new(0),
                sound: AtomicU64::new(0),
                deletes,
            }),
        }
    }

    /// A handle that does not keep the page alive.
    pub fn downgrade(&self) -> WeakTimeline {
        WeakTimeline(Arc::downgrade(&self.inner))
    }

    /// Called (on any thread) each time what the page shows changed.
    pub fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        *lock(&self.inner.changed) = Some(Arc::new(hook));
    }

    pub fn model(&self) -> TimelineModel {
        lock(&self.inner.model).clone()
    }

    fn change<R>(&self, edit: impl FnOnce(&mut TimelineModel) -> R) -> R {
        let result = edit(&mut lock(&self.inner.model));
        let hook = lock(&self.inner.changed).clone();
        if let Some(hook) = hook {
            hook();
        }
        result
    }

    /// Runs `job` on one of the page's threads, after what it was given
    /// before.
    fn run(&self, on: On, job: impl FnOnce(&Task) + Send + 'static) {
        let task = Task {
            engine: self.inner.engine.clone(),
            notices: self.inner.notices.clone(),
            deletes: self.inner.deletes.clone(),
            page: Arc::downgrade(&self.inner),
        };
        let sent = lock(&self.inner.jobs)[on as usize].send((Box::new(job), task));
        if sent.is_err() {
            log::warn!("A thread of the Timeline page is gone; an action was dropped");
        }
    }

    /// Waits until every job queued so far, and what those queued, has run
    /// (tests and proofs).
    pub fn wait_idle(&self) {
        for on in [On::Files, On::Controls, On::Entries, On::Files, On::Entries] {
            let (done, wait) = std::sync::mpsc::channel::<()>();
            self.run(on, move |_| {
                let _ = done.send(());
            });
            let _ = wait.recv_timeout(Duration::from_secs(20));
        }
    }

    /// The page opened.
    pub fn start(&self) {
        let (weak, deletes) = (self.downgrade(), self.inner.deletes.clone());
        self.run(On::Entries, move |_| {
            deletes.opened(move |error| {
                let Some(page) = weak.upgrade() else {
                    return false;
                };
                page.run(On::Entries, move |task| {
                    task.read();
                    if error.is_some() {
                        task.change(|m| m.error = error);
                    }
                });
                true
            });
        });
        self.refresh();
        self.run(On::Entries, |task| {
            if let Some(error) = task.deletes.take_left() {
                task.change(|m| m.error = Some(error));
            }
        });
    }

    /// The page or the window closes: the sound stops with it.
    pub fn close(&self) {
        self.stop_sound();
    }

    /// Reads again, once for all that asked before the read begins.
    pub fn refresh(&self) {
        if !self.inner.reading.swap(true, Ordering::SeqCst) {
            self.run(On::Entries, Task::read);
        }
    }

    /// The error line's Refresh.
    pub fn retry(&self) {
        self.change(|m| m.error = None);
        self.refresh();
    }

    // ---- listening ----

    fn control(
        &self,
        what: impl FnOnce(&dyn TimelineEngine) -> Result<(), CommandError> + Send + 'static,
    ) {
        self.change(|m| m.error = None);
        self.run(On::Controls, move |task| {
            if let Err(error) = what(&*task.engine) {
                log::warn!("Listening did not do what was asked ({})", error.code);
                task.failed(&error);
            }
            if let Some(page) = task.page() {
                page.refresh();
            }
        });
    }

    pub fn pause(&self) {
        self.control(|engine| engine.pause());
    }

    /// Resume, "Turn on" while it is off, and "Try again".
    pub fn resume(&self) {
        self.control(|engine| engine.resume());
    }

    /// The question's answer `at`, as it stands on the page.
    pub fn answer(&self, at: usize) {
        let model = self.model();
        let (Some(question), Some(waiting)) = (model.question(), model.waiting()) else {
            return;
        };
        let Some(choice) = question.answers.get(at) else {
            return;
        };
        let given = match (&waiting, choice.pick) {
            (Waiting::Call(number), Pick::Call(choice)) => Given::Call(*number, choice),
            (Waiting::Listening(asked), Pick::Listening(yes)) => {
                match shown::answer(&asked.about, yes) {
                    Some(answer) => Given::Listening(asked.clone(), answer),
                    None => return self.pause(),
                }
            }
            _ => return,
        };
        self.change(|m| {
            m.error = None;
            m.not_taken = None;
        });
        self.run(On::Controls, move |task| {
            let answered = match given {
                Given::Call(number, choice) => task.engine.answer_call(number, choice),
                Given::Listening(asked, answer) => task.engine.answer(&asked, answer),
            };
            if let Err(error) = answered {
                log::warn!("An answer was not taken ({})", error.code);
                // It is still asked, and the question itself says so. That the
                // microphone may be open is news all the same.
                task.change(|m| m.not_taken = Some(waiting));
                if error.code == STILL_OPEN {
                    task.failed(&error);
                }
            }
            if let Some(page) = task.page() {
                page.refresh();
            }
        });
    }

    // ---- the call that is being recorded ----

    /// How long it has been recorded: "12:04". "" while none is.
    pub fn recorded_for(&self) -> String {
        let model = lock(&self.inner.model);
        let Some(recording) = model.recording() else {
            return String::new();
        };
        let now = self.inner.engine.time().timestamp_micros();
        how_long(recording.since_ms, now).0
    }

    /// Ends the recording, not the call.
    pub fn stop_recording(&self) {
        let recording = self.change(|m| {
            let recording = m.recording().cloned()?;
            m.stopping = Some(recording.id);
            Some(recording)
        });
        if let Some(recording) = recording {
            self.control(move |engine| engine.stop_recording(&recording));
        }
    }

    pub fn still_on_the_call(&self) {
        if let Some(recording) = self.model().recording() {
            let call = recording.id;
            self.control(move |engine| engine.still_on_the_call(call));
        }
    }

    // ---- days and the search ----

    pub fn go_to(&self, day: NaiveDate) {
        self.stop_sound();
        self.inner.search.fetch_add(1, Ordering::SeqCst);
        self.change(|m| m.go_to(day));
        self.refresh();
    }

    pub fn earlier(&self) {
        if let Some(day) = self.model().day.pred_opt() {
            self.go_to(day);
        }
    }

    pub fn later(&self) {
        let model = self.model();
        if let Some(day) = model.day.succ_opt().filter(|_| !model.is_today()) {
            self.go_to(day);
        }
    }

    pub fn go_to_today(&self) {
        self.go_to(local(self.inner.engine.time(), self.model().zone).date_naive());
    }

    /// Searches every day. While somebody types, only the last words are
    /// looked for.
    pub fn search(&self, words: &str) {
        let token = self.inner.search.fetch_add(1, Ordering::SeqCst) + 1;
        let words = words.trim().to_string();
        self.change(|m| {
            m.query = words.clone();
            if words.is_empty() {
                m.found = None;
            }
        });
        if words.is_empty() {
            return;
        }
        self.run(On::Entries, move |task| {
            let latest =
                |page: &TimelineController| page.inner.search.load(Ordering::SeqCst) == token;
            if !task.page().is_some_and(|page| latest(&page)) {
                return;
            }
            let answer = task.engine.search(&words, FOUND);
            let Some(page) = task.page().filter(latest) else {
                return;
            };
            match answer {
                Ok(found) => page.change(|m| m.found = Some(found)),
                Err(error) => {
                    log::warn!("Could not search the Timeline ({})", error.code);
                    task.failed(&error);
                }
            }
        });
    }

    /// Goes to a line the search found.
    pub fn open_found(&self, row: &str) {
        let found = self.model().found.unwrap_or_default();
        let Some(found) = found.into_iter().find(|found| match found.item {
            Item::Phrase(id) => phrase_of(row) == Some(id),
            Item::Dictation(id) => row == format!("d{}", id.0),
        }) else {
            return;
        };
        self.go_to(found.started_at.date_naive());
        self.run(On::Entries, move |task| {
            task.change(|m| m.open_at(found.item));
        });
    }

    /// The row to bring into view, once.
    pub fn take_reveal(&self) -> Option<String> {
        lock(&self.inner.model).reveal.take()
    }

    // ---- the list ----

    /// A conversation's row, "44 more phrases" or "44 phrases before this".
    pub fn toggle_open(&self, row: &str) {
        self.change(|m| m.toggle(row));
    }

    pub fn tick(&self, row: &str) {
        let Some(id) = phrase_of(row) else {
            return;
        };
        self.change(|m| {
            if !m.ticked.remove(&id.0) {
                m.ticked.insert(id.0);
            }
        });
    }

    /// Where History has a dictation's row.
    pub fn history_tab(&self, row: &str) -> Option<Tab> {
        let model = self.model();
        Some(match model.dictation(row)?.saved_as {
            SavedAs::Note => Tab::Notes,
            SavedAs::Text | SavedAs::Audio => Tab::Dictations,
        })
    }

    /// Play or stop: a phrase, a dictation, or everything said in a
    /// conversation.
    pub fn play(&self, row: &str) {
        let model = self.model();
        let conversation = conversation_of(row);
        let sounds: VecDeque<Sound> = if let Some(id) = conversation {
            let phrases = model.timeline.phrases.iter();
            phrases
                .filter(|p| p.conversation == Some(id) && p.audio.is_some())
                .map(|p| Sound::Phrase(p.id))
                .collect()
        } else if let Some(id) = phrase_of(row) {
            [Sound::Phrase(id)].into()
        } else if let Some(dictation) = model.dictation(row) {
            [Sound::Dictation(dictation.clone())].into()
        } else {
            return;
        };
        let playing = match conversation {
            Some(id) => model.playing_all == Some(id),
            None => {
                model.playing_all.is_none()
                    && model.playing.is_some()
                    && model.playing == sounds.front().map(Sound::item)
            }
        };
        self.stop_sound();
        if playing {
            return;
        }
        let token = self.inner.sound.load(Ordering::SeqCst);
        self.change(|m| {
            m.error = None;
            m.playing_all = conversation;
        });
        self.run(On::Files, move |task| task.play(token, sounds));
    }

    fn stop_sound(&self) {
        self.inner.sound.fetch_add(1, Ordering::SeqCst);
        self.inner.player.stop();
        let playing = {
            let model = lock(&self.inner.model);
            model.playing.is_some() || model.playing_all.is_some()
        };
        if playing {
            self.change(|m| {
                m.playing = None;
                m.playing_all = None;
            });
        }
    }

    // ---- the ticked phrases ----

    fn take_ticked(&self) -> Vec<Item> {
        self.change(|m| {
            let items = m.ticked_items();
            m.ticked.clear();
            m.error = None;
            items
        })
    }

    pub fn note_ticked(&self) {
        let items = self.take_ticked();
        self.note(move |_| Ok(items));
    }

    fn note(
        &self,
        items: impl FnOnce(&dyn TimelineEngine) -> Result<Vec<Item>, CommandError> + Send + 'static,
    ) {
        self.run(On::Entries, move |task| {
            let items = match items(&*task.engine) {
                Ok(items) => items,
                Err(error) => return task.failed(&error),
            };
            let Some(note) = task.text_of(&items, "save") else {
                return;
            };
            match task.engine.save_note(&note) {
                Ok(()) => task.notices.say(
                    Tone::Success,
                    format!("Note saved.{}", left_out(note.private, note.missing)),
                ),
                Err(error) => {
                    log::warn!("Could not save a note from the Timeline ({})", error.code);
                    task.failed(&error);
                }
            }
        });
    }

    pub fn copy_ticked(&self) {
        let items = self.model().ticked_items();
        self.run(On::Files, move |task| {
            let Some(note) = task.text_of(&items, "copy") else {
                return;
            };
            match task.engine.copy_text(&note.text) {
                Ok(()) => task.notices.say(
                    Tone::Success,
                    format!("Copied.{}", left_out(note.private, note.missing)),
                ),
                Err(error) => {
                    log::warn!("Could not copy from the Timeline ({})", error.code);
                    task.failed(&error);
                }
            }
        });
    }

    pub fn delete_ticked(&self) {
        let what = self.model().ticked_text();
        let items = self.take_ticked();
        if items.is_empty() {
            return;
        }
        self.stop_sound();
        let running = self.inner.deletes.begin("a delete on the Timeline");
        self.run(On::Entries, move |task| task.delete(&what, &items, running));
    }

    /// Asks where to and writes `items` there, under `title`.
    fn export(
        &self,
        title: Option<String>,
        items: impl FnOnce(&dyn TimelineEngine) -> Result<Vec<Item>, CommandError> + Send + 'static,
    ) {
        let today = self.model().today();
        self.run(On::Files, move |task| {
            let items = match items(&*task.engine) {
                Ok(items) => items,
                Err(error) => return task.failed(&error),
            };
            let Some(note) = task.text_of(&items, "export") else {
                return;
            };
            let text = export_text(title.as_deref(), &note);
            let day = note.started_at.map_or(today, |at| at.date_naive());
            match task.engine.export(&format!("timeline-{day}.md"), &text) {
                Ok(Some(_)) => task.notices.say(
                    Tone::Success,
                    format!("Exported.{}", left_out(note.private, note.missing)),
                ),
                // Canceled.
                Ok(None) => {}
                Err(error) => {
                    log::warn!("Could not export from the Timeline ({})", error.code);
                    task.failed(&error);
                }
            }
        });
    }

    // ---- the menus ----

    pub fn open_menu(&self, menu: MenuOf) {
        self.change(|m| {
            m.menu = Some(menu);
            // Its conversation may be gone by now.
            if m.menu_items().is_empty() {
                m.menu = None;
            }
        });
    }

    pub fn close_menu(&self) {
        self.change(|m| m.menu = None);
    }

    /// The menu's item `at`.
    pub fn choose(&self, at: usize) {
        let choice = self.change(|m| {
            let choice = m.menu_items().get(at).and_then(|item| item.choice);
            m.menu = None;
            m.error = None;
            choice
        });
        let Some(choice) = choice else {
            return;
        };
        match choice {
            Choice::PauseFor(minutes) => self.control(move |engine| {
                engine.pause_for(Duration::from_secs(u64::from(minutes) * 60))
            }),
            Choice::Guest => self.control(|engine| engine.guest()),
            Choice::Stay(stay) => self.control(move |engine| engine.stay(stay)),
            Choice::Note(id) => self.note(move |engine| engine.conversation_items(id)),
            Choice::Rename(id) => self.rename(id),
            Choice::Join(one, other) => {
                self.run(On::Entries, move |task| {
                    task.write(task.engine.join(one, other));
                });
            }
            Choice::Export(id) => {
                let title = self
                    .model()
                    .conversation(id)
                    .and_then(|conversation| conversation.title.clone());
                self.export(title, move |engine| engine.conversation_items(id));
            }
            Choice::Private(id, private) => self.run(On::Entries, move |task| {
                task.write(task.engine.set_conversation_private(id, private));
            }),
            Choice::Delete(id) => self.delete_conversation(id),
            Choice::ExportTicked => {
                let items = self.model().ticked_items();
                self.export(None, move |_| Ok(items));
            }
            Choice::TickedPrivate(private) => {
                let items = self.take_ticked();
                self.run(On::Entries, move |task| {
                    task.write(task.engine.set_private(&items, private));
                });
            }
            Choice::Split(phrase) => {
                self.take_ticked();
                self.run(On::Entries, move |task| {
                    task.write(task.engine.split_at(phrase));
                });
            }
        }
    }

    fn delete_conversation(&self, id: ConversationId) {
        self.stop_sound();
        let model = self.model();
        let call = model.call(id).map(|on_day| on_day.call.uuid);
        let live = model.recording().is_some_and(|one| Some(one.id) == call);
        let running = self.inner.deletes.begin("a delete on the Timeline");
        self.run(On::Entries, move |task| {
            if let Some(call) = call {
                let gone = match live {
                    true => "Recording stopped. Call deleted, both sides.",
                    false => "Call deleted, both sides.",
                };
                return task.deleted("Call", gone, task.engine.delete_call(call), running);
            }
            match task.engine.conversation_items(id) {
                Ok(items) => task.delete("Conversation", &items, running),
                Err(error) => task.failed(&error),
            }
        });
    }

    // ---- new words ----

    /// The pencil beside a phrase.
    pub fn edit(&self, row: &str) {
        let Some(id) = phrase_of(row) else {
            return;
        };
        self.change(|m| {
            m.edit = m.phrase(id).map(|phrase| Edit {
                what: Editing::Phrase(id),
                text: phrase.text.clone().unwrap_or_default(),
                heard: phrase.original.clone().filter(|_| phrase.edited),
                busy: false,
                error: None,
            });
        });
    }

    fn rename(&self, id: ConversationId) {
        self.change(|m| {
            m.edit = m.conversation(id).map(|conversation| Edit {
                what: Editing::Title(id),
                text: conversation.title.clone().unwrap_or_default(),
                heard: None,
                busy: false,
                error: None,
            });
        });
    }

    pub fn type_text(&self, text: &str) {
        self.change(|m| {
            if let Some(edit) = m.edit.as_mut().filter(|edit| !edit.busy) {
                edit.text = text.into();
            }
        });
    }

    pub fn close_edit(&self) {
        self.change(|m| {
            m.edit.take_if(|edit| !edit.busy);
        });
    }

    pub fn save_edit(&self) {
        self.finish_edit(|engine, edit| match edit.what {
            Editing::Phrase(id) => {
                let line = edit.text.split_whitespace().collect::<Vec<_>>().join(" ");
                engine.edit(Item::Phrase(id), &line)
            }
            Editing::Title(id) => engine.set_title(id, edit.text.trim()),
        });
    }

    /// Back to what was heard.
    pub fn restore(&self) {
        self.finish_edit(|engine, edit| match edit.what {
            Editing::Phrase(id) => engine.restore(Item::Phrase(id)),
            Editing::Title(_) => Ok(()),
        });
    }

    fn finish_edit(
        &self,
        what: impl FnOnce(&dyn TimelineEngine, &Edit) -> Result<(), CommandError> + Send + 'static,
    ) {
        let edit = self.change(|m| {
            let edit = m.edit.as_mut().filter(|edit| !edit.busy)?;
            edit.busy = true;
            edit.error = None;
            Some(edit.clone())
        });
        let Some(edit) = edit else {
            return;
        };
        self.run(On::Entries, move |task| match what(&*task.engine, &edit) {
            Ok(()) => {
                task.read();
                task.change(|m| m.edit = None);
            }
            Err(error) => {
                log::warn!("Could not change the Timeline's text ({})", error.code);
                task.change(|m| {
                    if let Some(edit) = &mut m.edit {
                        edit.busy = false;
                        edit.error = Some(error_text(&error));
                    }
                });
            }
        });
    }

    // ---- the last 10 minutes ----

    /// Asks "Delete the last 10 minutes?", counted back from `asked`: the
    /// moment of the click or of the key. A question that is open already
    /// stays as it was asked.
    pub fn ask_last_minutes(&self, asked: DateTime<Utc>) {
        let last = self.change(|m| {
            if m.last.is_some() {
                return None;
            }
            m.menu = None;
            m.edit.take_if(|edit| !edit.busy);
            m.last = Some(LastMinutes::new(asked));
            m.last.clone().map(|last| (last, m.zone))
        });
        let Some((last, zone)) = last else {
            return;
        };
        self.run(On::Entries, move |task| {
            let days = task.days(&last, zone);
            task.change(|m| {
                let Some(open) = m.last.as_mut().filter(|open| open.asked == asked) else {
                    return;
                };
                match &days {
                    Ok(days) => open.found(days),
                    Err(error) => open.error = Some(error_text(error)),
                }
            });
        });
    }

    /// The page's own button.
    pub fn ask_last_minutes_now(&self) {
        self.ask_last_minutes(self.inner.engine.time());
    }

    pub fn show_what_was_heard(&self, open: bool) {
        self.change(|m| {
            if let Some(last) = &mut m.last {
                last.open = open;
            }
        });
    }

    pub fn also_in_history(&self, also: bool) {
        self.change(|m| {
            if let Some(last) = m.last.as_mut().filter(|last| !last.busy) {
                last.in_history = also;
            }
        });
    }

    pub fn keep_last_minutes(&self) {
        self.change(|m| {
            m.last.take_if(|last| !last.busy);
        });
    }

    pub fn delete_last_minutes(&self) {
        let last = self.change(|m| {
            let last = m.last.as_mut().filter(|last| !last.busy)?;
            last.busy = true;
            last.error = None;
            Some((last.clone(), m.zone))
        });
        let Some((last, zone)) = last else {
            return;
        };
        self.stop_sound();
        let running = self.inner.deletes.begin("a delete on the Timeline");
        self.run(On::Entries, move |task| {
            let days = || task.days(&last, zone);
            let delete = || {
                // Read before the delete, while they are on the Timeline.
                let in_history = if last.in_history {
                    last.history_ids(&days()?)
                } else {
                    Vec::new()
                };
                let now = task.engine.time();
                let deletion = if last.engine_cuts(now) {
                    let length = (now - last.from()).to_std().unwrap_or_default();
                    task.engine.delete_last(length)?
                } else {
                    task.engine.delete(&last.items(&days()?))?
                };
                Ok((deletion, in_history))
            };
            let answer: Result<_, CommandError> = delete();
            task.read();
            match answer {
                Ok((deletion, in_history)) => {
                    task.change(|m| m.last = None);
                    match deletion {
                        Some(deletion) => {
                            task.offer_back(
                                "Last 10 minutes deleted.",
                                deletion,
                                &in_history,
                                running,
                            );
                        }
                        None => task.notices.say(
                            Tone::Info,
                            "There was nothing to delete in those 10 minutes.".into(),
                        ),
                    }
                }
                Err(error) => {
                    log::warn!("Could not delete the last minutes ({})", error.code);
                    let text = format!("They could not be deleted. {}", error_text(&error));
                    let told = task.change(|m| {
                        if let Some(last) = &mut m.last {
                            last.busy = false;
                            last.error = Some(text.clone());
                        }
                    });
                    if told.is_none() {
                        task.deletes.settled(Some(text));
                    }
                }
            }
        });
    }
}

/// What "Export" writes: Markdown, a paragraph for each phrase.
fn export_text(title: Option<&str>, note: &NoteText) -> String {
    let when = note
        .started_at
        .map(|at| format!("{}, {}", at.format("%B %-d, %Y"), model::clock(at)));
    let title = title.map(str::to_string).or_else(|| when.clone());
    let mut text = String::new();
    if let Some(title) = &title {
        text += &format!("# {title}\n\n");
    }
    if let Some(when) = when.filter(|when| Some(when) != title.as_ref()) {
        text += &format!("{when}\n\n");
    }
    text += &note.text.lines().collect::<Vec<_>>().join("\n\n");
    text.push('\n');
    text
}
