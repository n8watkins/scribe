//! Invented history for the proofs and the tests: a fixture engine that
//! answers the page's commands from transcripts made up here, and a player
//! that pretends to play. Nothing here reads a real history, a real clip or
//! a real clipboard; every text is invented.
//!
//! A proof run (`--frame-proof`) gets these instead of the real engine, and
//! its requests pick a scene (`history <scene>`, `window.rs`): `empty`,
//! `filled` (twelve entries, as many as today's gallery shows), `fifty` or
//! `long` (5,000), and `words` (twelve, for fixing a word). Every command
//! the engine and the player hear is written, one per line, to their
//! journal (`history-calls.txt` in the data folder), so a proof can tell
//! that a button reached the engine.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use chrono::{DateTime, TimeZone, Utc};
use scribe_core::{
    dictation::{DictationResult, DictationStatus},
    error::CommandError,
    events::CoreEvent,
    settings::DeleteFromTimelineToo,
    transcript::{Transcript, TranscriptSearchResult, TranscriptSort},
};

use super::engine::{
    EveryTime, HistoryEngine, HistorySettings, Place, SearchQuery, Space, TimelineCopies,
    WrittenBy, transcript_audio_missing,
};
use super::player::{ClipPlayer, tone_wav};
use crate::demo_text::not_in_demo;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The moment the fixtures' history ends: every entry is some minutes
/// before it, so both windows in a picture show the same dates.
pub fn fixed_now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 7, 18, 0, 0).unwrap()
}

/// Invented dictations, none taken from anybody's history.
const TEXTS: [&str; 12] = [
    "Move the tomato seedlings to the bigger pots on Saturday and water them twice before the frost comes back.",
    "Ask the bakery whether the rye loaf can be sliced thin for the picnic, and order two of them.",
    "The lighthouse model needs a second coat of white paint on the railing. Let it dry overnight before the decals.",
    "Draft for the newsletter: our reading circle meets on the first Tuesday, and this month we start the sea novel everyone voted for. Bring a mug, the library heating is unreliable, and the coffee machine is still broken. Snacks are welcome but not required.",
    "Grocery run: lentils, two onions, ginger, a tin of coconut milk and the green curry paste.",
    "Check the bicycle chain and the rear brake pads before the long ride on Sunday.",
    "Recipe idea\nRoast the squash with cumin, then blend it with stock and a squeeze of lime.\nServe with toasted seeds.",
    "The puzzle club wants a larger table. Measure the corner by the window and look for a folding one.",
    "Remind the choir that rehearsal moves to the small hall next week because of the flower show.",
    "Sketch three layouts for the garden shed shelves and pick the one that keeps the seed trays dry.",
    "Thank the neighbor for lending the ladder and return it with a jar of plum jam.",
    "Practice the opening bars of the waltz slowly, then speed up only once the left hand is steady.",
];

const SUBJECTS: [&str; 10] = [
    "the kite workshop",
    "the herb planter",
    "the chess evening",
    "the pottery class",
    "the map of the trail",
    "the soup recipe",
    "the model railway",
    "the quilt pattern",
    "the bird feeder",
    "the photo album",
];
const ACTIONS: [&str; 8] = [
    "needs another look before Friday",
    "could use brighter colors",
    "should move to the back room",
    "is ready to share with the group",
    "wants a shorter list of steps",
    "needs two more volunteers",
    "can wait until the weekend",
    "should start earlier in the morning",
];

/// One invented transcript: `index` 0 is the newest.
pub fn transcript(index: usize) -> Transcript {
    let text = if index < TEXTS.len() {
        TEXTS[index].to_string()
    } else {
        format!(
            "Entry {}: {} {}, and {} {}.",
            index + 1,
            capitalized(SUBJECTS[index % SUBJECTS.len()]),
            ACTIONS[(index / SUBJECTS.len()) % ACTIONS.len()],
            SUBJECTS[(index * 7 + 3) % SUBJECTS.len()],
            ACTIONS[(index * 3 + 1) % ACTIONS.len()],
        )
    };
    let words = text.split_whitespace().count() as u32;
    let is_note = index % 4 == 1;
    let minutes = (index as i64) * 53 + 7;
    let created_at = fixed_now() - chrono::Duration::minutes(minutes);
    let analysed = is_note && index % 8 == 1;
    Transcript {
        id: format!("fx{:05}", index + 1),
        character_count: text.chars().count() as u32,
        word_count: words,
        duration_ms: Some(words * 380),
        model_id: Some("small.en-q5_1".into()),
        language: Some("en".into()),
        output_mode: None,
        paste_method: None,
        transcription_latency_ms: Some(280 + ((index as u32 * 97) % 400)),
        // Every third entry has a clip, the newest included.
        audio_path: index.is_multiple_of(3).then(|| {
            format!(
                "{}/fx{:05}.wav",
                not_in_demo!("fixture-clips", "clips"),
                index + 1
            )
        }),
        is_note,
        // The web demo writes its own summaries (`native/web-demo/src/data.rs`).
        analysis: analysed.then(|| {
            not_in_demo!(
                "A short invented summary of the note.\n\n- One invented action item",
                ""
            )
            .to_string()
        }),
        analysis_model: analysed.then(|| not_in_demo!("fixture-llm", "").to_string()),
        analysis_created_at: analysed.then(|| created_at + chrono::Duration::minutes(1)),
        started_at: None,
        stopped_at: None,
        utc_offset_minutes: None,
        origin: None,
        saved_by: None,
        created_at,
        text,
    }
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// The newest entries of the `words` scene: accents, an emoji, several lines,
/// and words that the fixture's rules wrote ([`rules`]).
const WORDS: [&str; 3] = [
    "Send the Fernwick plans to Zo\u{eb} \u{1f33b} before lunch. She'll bring the well-known map, and the caf\u{e9} opens at ten.",
    "The brass lantern goes to fern wick on Monday, not to the harbor.",
    "Trip list\nRope, lamp and two maps.\nAsk Ren\u{e9} \u{1f6a3} about the boat for Sunday.",
];

/// A replacement the user approved, as the engine keeps it.
struct Rule {
    id: &'static str,
    heard: &'static str,
    written: &'static str,
    /// How often its words were put back; the second time turns it off.
    undos: u32,
    on: bool,
}

/// The `words` scene's rules. Two of them write the same name, and the
/// third was put back once before.
fn rules() -> Vec<Rule> {
    let rule = |id, heard, written, undos| Rule {
        id,
        heard,
        written,
        undos,
        on: true,
    };
    vec![
        rule("rule1", "fern wick", "Fernwick", 0),
        rule("rule2", "burn wick", "Fernwick", 0),
        rule("rule3", "lan turn", "lantern", 1),
    ]
}

/// The `words` scene: its own entries, then the ordinary ones.
fn words_scene() -> Vec<Transcript> {
    let mut all = history(12);
    for (t, text) in all.iter_mut().zip(WORDS) {
        t.text = text.into();
        t.word_count = text.split_whitespace().count() as u32;
        t.character_count = text.chars().count() as u32;
        t.duration_ms = Some(t.word_count * 380);
    }
    all
}

/// A dictation newer than all others.
fn newest() -> Transcript {
    let mut entry = transcript(0);
    entry.id = "fx-new".into();
    entry.text = "Buy more birdseed on the way home.".into();
    entry.created_at = fixed_now();
    entry
}

/// The engine's event for it.
pub fn dictated() -> CoreEvent {
    CoreEvent::DictationTranscribed(DictationResult {
        session_id: "fixture".into(),
        status: DictationStatus::Saved,
        transcript: newest(),
        model_id: "small.en-q5_1".into(),
        duration_ms: 2_000,
        transcription_latency_ms: 300,
    })
}

/// The scenes a proof can ask for, and how many entries each has.
pub fn scene_size(name: &str) -> Option<usize> {
    match name {
        "empty" => Some(0),
        "filled" => Some(12),
        "fifty" => Some(50),
        "long" => Some(5_000),
        _ => None,
    }
}

pub fn history(count: usize) -> Vec<Transcript> {
    (0..count).map(transcript).collect()
}

/// A scene's transcripts in today's wire form (what `search_transcripts`
/// answers), for today's frontend in the pictures beside the native page
/// (`native/gallery/web/frame-capture.mjs --history`).
pub fn scenes_json() -> serde_json::Value {
    serde_json::json!({
        "empty": history(0),
        "filled": history(12),
    })
}

/// The fixture engine. Its search is the database's: `LIKE` without case
/// for ASCII letters, notes only on the Notes tab, the date bounds compared
/// as text (`from` inclusive, `to` exclusive), the three sorts.
pub struct FixtureHistory {
    transcripts: Mutex<Vec<Transcript>>,
    settings: Mutex<HistorySettings>,
    rules: Mutex<Vec<Rule>>,
    /// What everything takes, the entries that are not on a page included;
    /// None fails to be read.
    space: Mutex<Option<Space>>,
    /// Entries whose recording's file is gone.
    lost: Mutex<Vec<String>>,
    /// The next call fails with this message (a proof of the error line).
    /// The entries the Timeline has a copy of, and whether with audio.
    timeline: Mutex<Vec<(String, bool)>>,
    timeline_fails: AtomicBool,
    fail_next: Mutex<Option<String>>,
    calls: Mutex<Vec<String>>,
    journal: Option<PathBuf>,
}

/// The space the fixture's history takes: "1.8 GB" of dictation audio,
/// "42 MB" of the notes' and "3 MB" of text.
pub fn space() -> Space {
    Space {
        dictation_audio: 1_800 * 1024 * 1024,
        note_audio: 42 * 1024 * 1024,
        loose_audio: 1200 * 1024,
        text: 3 * 1024 * 1024,
    }
}

/// How large a recording is: 16,000 samples of two bytes a second, and the
/// file's header.
fn recording_size(t: &Transcript) -> u64 {
    u64::from(t.duration_ms.unwrap_or_default()) * 32 + 44
}

impl FixtureHistory {
    pub fn new(count: usize, journal: Option<PathBuf>) -> Self {
        Self {
            transcripts: Mutex::new(history(count)),
            settings: Mutex::new(HistorySettings {
                notes_analysis_enabled: true,
                ..HistorySettings::default()
            }),
            rules: Mutex::new(Vec::new()),
            space: Mutex::new(Some(space())),
            lost: Mutex::new(Vec::new()),
            timeline: Mutex::new(Vec::new()),
            timeline_fails: AtomicBool::new(false),
            fail_next: Mutex::new(None),
            calls: Mutex::new(Vec::new()),
            journal,
        }
    }

    /// Another scene's transcripts from now on, and the space of a history
    /// nobody deleted from.
    pub fn set_count(&self, count: usize) {
        *lock(&self.transcripts) = history(count);
        self.set_space(Some(space()));
    }

    /// The scene for fixing a word, with its rules as they were at first.
    pub fn set_words_scene(&self) {
        *lock(&self.transcripts) = words_scene();
        *lock(&self.rules) = rules();
    }

    /// A dictation is saved while the page is open; [`dictated`] says so.
    pub fn dictate(&self) {
        self.add(newest());
    }

    /// An entry says something else from now on, as when another window or
    /// an assistant changed it.
    pub fn set_text(&self, id: &str, text: &str) {
        for t in lock(&self.transcripts).iter_mut().filter(|t| t.id == id) {
            t.text = text.into();
        }
    }

    /// `new` in place of these words of an entry.
    fn change_words(&self, id: &str, place: &Place, new: &str) -> Result<Transcript, CommandError> {
        let mut all = lock(&self.transcripts);
        let entry = all.iter_mut().find(|t| t.id == id);
        let entry = entry.ok_or_else(entry_changed)?;
        let end = place.start + place.text.len();
        if entry.text.get(place.start..end) != Some(place.text.as_str()) {
            return Err(entry_changed());
        }
        entry.text.replace_range(place.start..end, new);
        entry.word_count = entry.text.split_whitespace().count() as u32;
        entry.character_count = entry.text.chars().count() as u32;
        Ok(entry.clone())
    }

    pub fn set_settings(&self, settings: HistorySettings) {
        *lock(&self.settings) = settings;
    }

    /// What everything takes from now on; None can not be read.
    pub fn set_space(&self, space: Option<Space>) {
        *lock(&self.space) = space;
    }

    /// The file of this entry's recording is gone, as when somebody deleted
    /// it in the folder.
    pub fn lose_file(&self, id: &str) {
        lock(&self.lost).push(id.into());
    }

    fn has_file(&self, id: &str) -> bool {
        let has = |t: &Transcript| t.id == id && t.audio_path.is_some();
        lock(&self.transcripts).iter().any(has) && !lock(&self.lost).iter().any(|gone| gone == id)
    }

    /// The recordings of the entries `which` picks are gone, and the space
    /// they took is free.
    fn drop_audio(&self, which: impl Fn(&Transcript) -> bool) {
        let mut space = lock(&self.space);
        for t in lock(&self.transcripts).iter_mut().filter(|t| which(t)) {
            if t.audio_path.take().is_some()
                && let Some(space) = space.as_mut()
            {
                let taken = if t.is_note {
                    &mut space.note_audio
                } else {
                    &mut space.dictation_audio
                };
                *taken = taken.saturating_sub(recording_size(t));
            }
        }
    }

    /// All-day listening is set up with this answer to "Also delete it from
    /// the Timeline?", and the Timeline has a copy of these entries, with
    /// audio or without.
    pub fn listen(&self, rule: DeleteFromTimelineToo, copies: &[(&str, bool)]) {
        lock(&self.settings).timeline = Some(rule);
        let copies = copies.iter().map(|(id, audio)| (id.to_string(), *audio));
        *lock(&self.timeline) = copies.collect();
    }

    /// The entries the Timeline still has a copy of.
    pub fn on_timeline(&self) -> Vec<String> {
        let copies = lock(&self.timeline);
        copies.iter().map(|(id, _)| id.clone()).collect()
    }

    /// The Timeline can neither be read nor changed from now on, or can again.
    pub fn fail_timeline(&self, fails: bool) {
        self.timeline_fails.store(fails, Ordering::SeqCst);
    }

    fn timeline_works(&self) -> Result<(), CommandError> {
        if self.timeline_fails.load(Ordering::SeqCst) {
            return Err(CommandError::new(
                "timeline_store",
                "The Timeline can't be read or changed right now. Try again.",
            ));
        }
        Ok(())
    }

    /// The next command fails with `message`.
    pub fn fail_next(&self, message: &str) {
        *lock(&self.fail_next) = Some(message.to_string());
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    pub fn count(&self) -> usize {
        lock(&self.transcripts).len()
    }

    /// A transcript the engine just saved (the web demo's scripted
    /// dictation, `native/web-demo`).
    pub fn add(&self, transcript: Transcript) {
        lock(&self.transcripts).insert(0, transcript);
    }

    /// Transcripts of the caller's own from now on (the web demo's history,
    /// written for a public page, `native/web-demo/src/data.rs`).
    pub fn set_transcripts(&self, transcripts: Vec<Transcript>) {
        *lock(&self.transcripts) = transcripts;
    }

    pub fn transcripts(&self) -> Vec<Transcript> {
        lock(&self.transcripts).clone()
    }

    fn record(&self, call: String) -> Result<(), CommandError> {
        log::info!("Fixture history engine: {call}");
        write_journal(self.journal.as_ref(), &call);
        lock(&self.calls).push(call);
        match lock(&self.fail_next).take() {
            Some(message) => Err(CommandError::new("fixture_failure", message)),
            None => Ok(()),
        }
    }
}

fn write_journal(journal: Option<&PathBuf>, call: &str) {
    if let Some(path) = journal {
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut file| writeln!(file, "{call}"));
        if let Err(error) = written {
            log::warn!(
                "The fixture history could not write {}: {error}",
                path.display()
            );
        }
    }
}

fn not_found(id: &str) -> CommandError {
    CommandError::new(
        "transcript_not_found",
        format!("Transcript {id} was not found in local history."),
    )
}

/// The engine's own words for it.
fn entry_changed() -> CommandError {
    CommandError::new(
        "entry_changed",
        "This entry has changed. Choose the word again.",
    )
}

impl HistoryEngine for FixtureHistory {
    fn settings(&self) -> Result<HistorySettings, CommandError> {
        Ok(*lock(&self.settings))
    }

    fn search(&self, query: &SearchQuery) -> Result<TranscriptSearchResult, CommandError> {
        self.record(format!(
            "search query={} notes={} from={} to={} sort={:?} offset={}",
            query.query.as_deref().unwrap_or(""),
            query.notes_only,
            query.from.as_deref().unwrap_or(""),
            query.to.as_deref().unwrap_or(""),
            query.sort,
            query.offset
        ))?;
        let needle = query.query.as_ref().map(|q| q.to_ascii_lowercase());
        let all = lock(&self.transcripts);
        let mut found: Vec<&Transcript> = all
            .iter()
            .filter(|t| !query.notes_only || t.is_note)
            .filter(|t| {
                needle
                    .as_ref()
                    .is_none_or(|n| t.text.to_ascii_lowercase().contains(n.as_str()))
            })
            .filter(|t| {
                let at = t.created_at.to_rfc3339();
                query
                    .from
                    .as_ref()
                    .is_none_or(|from| at.as_str() >= from.as_str())
                    && query.to.as_ref().is_none_or(|to| at.as_str() < to.as_str())
            })
            .collect();
        match query.sort {
            TranscriptSort::NewestFirst => found.sort_by_key(|t| std::cmp::Reverse(t.created_at)),
            TranscriptSort::OldestFirst => found.sort_by_key(|t| t.created_at),
            TranscriptSort::Longest => found.sort_by(|a, b| {
                b.character_count
                    .cmp(&a.character_count)
                    .then(b.created_at.cmp(&a.created_at))
            }),
        }
        let total = found.len() as u32;
        let limit = query.limit.clamp(1, 100);
        let transcripts = found
            .into_iter()
            .skip(query.offset as usize)
            .take(limit as usize)
            .cloned()
            .collect();
        Ok(TranscriptSearchResult {
            transcripts,
            total,
            limit,
            offset: query.offset,
        })
    }

    fn copy(&self, id: &str) -> Result<(), CommandError> {
        self.record(format!("copy {id}"))
    }

    fn paste(&self, id: &str) -> Result<Option<String>, CommandError> {
        self.record(format!("paste {id}")).map(|()| None)
    }

    fn open_externally(&self, id: &str) -> Result<(), CommandError> {
        self.record(format!("open {id}"))
    }

    fn delete(&self, ids: &[String]) -> Result<(), CommandError> {
        self.record(format!("delete {}", ids.join(",")))?;
        self.drop_audio(|t| ids.contains(&t.id));
        lock(&self.transcripts).retain(|t| !ids.contains(&t.id));
        Ok(())
    }

    fn delete_audio(&self, ids: &[String]) -> Result<(), CommandError> {
        self.record(format!("delete-audio {}", ids.join(",")))?;
        self.drop_audio(|t| ids.contains(&t.id));
        Ok(())
    }

    fn delete_on_timeline(&self, ids: &[String]) -> Result<(), CommandError> {
        self.record(format!("delete-on-timeline {}", ids.join(",")))?;
        self.timeline_works()?;
        let all = lock(&self.transcripts);
        let gone = |id: &String| ids.contains(id) && !all.iter().any(|t| &t.id == id);
        lock(&self.timeline).retain(|(id, _)| !gone(id));
        Ok(())
    }

    fn clear_history(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError> {
        self.record("clear-history".into())?;
        if let Some(space) = lock(&self.space).as_mut() {
            (space.dictation_audio, space.loose_audio) = (0, 0);
        }
        lock(&self.transcripts).retain(|t| t.is_note || t.created_at > confirmed);
        Ok(())
    }

    fn clear_notes(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError> {
        self.record("clear-notes".into())?;
        if let Some(space) = lock(&self.space).as_mut() {
            space.note_audio = 0;
        }
        lock(&self.transcripts).retain(|t| !t.is_note || t.created_at > confirmed);
        Ok(())
    }

    fn clear_history_audio(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError> {
        self.record("clear-history-audio".into())?;
        self.drop_audio(|t| !t.is_note && t.created_at <= confirmed);
        if let Some(space) = lock(&self.space).as_mut() {
            (space.dictation_audio, space.loose_audio) = (0, 0);
        }
        Ok(())
    }

    fn clear_notes_audio(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError> {
        self.record("clear-notes-audio".into())?;
        self.drop_audio(|t| t.is_note && t.created_at <= confirmed);
        if let Some(space) = lock(&self.space).as_mut() {
            space.note_audio = 0;
        }
        Ok(())
    }

    // Not in the journal: the page asks for these on its own, at any moment.

    fn timeline_copies(&self, ids: &[String]) -> Result<TimelineCopies, CommandError> {
        self.timeline_works()?;
        let copies = lock(&self.timeline);
        let asked = || copies.iter().filter(|(id, _)| ids.contains(id));
        Ok(TimelineCopies {
            entries: asked().count(),
            with_audio: asked().filter(|(_, audio)| *audio).count(),
        })
    }

    fn space(&self) -> Result<Space, CommandError> {
        lock(&self.space)
            .ok_or_else(|| CommandError::new("fixture_failure", "The folder could not be read."))
    }

    fn recording_sizes(&self, ids: &[String]) -> Result<Vec<Option<u64>>, CommandError> {
        let size = |id: &String| {
            let has = self.has_file(id);
            let all = lock(&self.transcripts);
            let entry = all.iter().find(|t| &t.id == id)?;
            has.then(|| recording_size(entry))
        };
        Ok(ids.iter().map(size).collect())
    }

    fn show_file(&self, id: &str) -> Result<(), CommandError> {
        self.record(format!("show-file {id}"))?;
        let has = self.has_file(id);
        has.then_some(()).ok_or_else(transcript_audio_missing)
    }

    fn open_audio_folder(&self) -> Result<(), CommandError> {
        self.record("open-audio-folder".into())
    }

    fn clip(&self, id: &str) -> Result<Vec<u8>, CommandError> {
        self.record(format!("clip {id}"))?;
        if self.has_file(id) {
            Ok(tone_wav(1.5))
        } else {
            Err(transcript_audio_missing())
        }
    }

    fn copy_audio(&self, id: &str) -> Result<(), CommandError> {
        self.record(format!("copy-audio {id}"))?;
        let has = self.has_file(id);
        has.then_some(()).ok_or_else(transcript_audio_missing)
    }

    fn combine(&self, ids: &[String]) -> Result<String, CommandError> {
        self.record(format!("combine {}", ids.join(",")))?;
        let all = lock(&self.transcripts);
        let mut picked: Vec<&Transcript> = ids
            .iter()
            .filter_map(|id| all.iter().find(|t| &t.id == id))
            .collect();
        picked.sort_by_key(|t| t.created_at);
        Ok(picked
            .iter()
            .map(|t| t.text.as_str())
            .collect::<Vec<_>>()
            .join("\n\n"))
    }

    fn save_combined(&self, text: &str) -> Result<(), CommandError> {
        self.record(format!("save-combined {}", text.chars().count()))?;
        let mut all = lock(&self.transcripts);
        let mut saved = transcript(0);
        saved.id = format!("fxc{:04}", all.len() + 1);
        saved.text = text.to_string();
        saved.is_note = false;
        saved.audio_path = None;
        saved.analysis = None;
        saved.analysis_model = None;
        saved.created_at = fixed_now() + chrono::Duration::minutes(1);
        all.insert(0, saved);
        Ok(())
    }

    fn set_kind(&self, id: &str, note: bool) -> Result<(), CommandError> {
        let kind = if note { "note" } else { "dictation" };
        self.record(format!("set-kind {id} {kind}"))?;
        let mut space = lock(&self.space);
        let mut all = lock(&self.transcripts);
        let entry = all.iter_mut().find(|t| t.id == id);
        let entry = entry.ok_or_else(|| not_found(id))?;
        if entry.is_note != note
            && entry.audio_path.is_some()
            && let Some(space) = space.as_mut()
        {
            let (from, to) = if note {
                (&mut space.dictation_audio, &mut space.note_audio)
            } else {
                (&mut space.note_audio, &mut space.dictation_audio)
            };
            *from = from.saturating_sub(recording_size(entry));
            *to += recording_size(entry);
        }
        entry.is_note = note;
        Ok(())
    }

    fn analyze(&self, id: &str) -> Result<Transcript, CommandError> {
        self.record(format!("analyze {id}"))?;
        let mut all = lock(&self.transcripts);
        let t = all
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| not_found(id))?;
        t.analysis = Some(not_in_demo!("A fresh invented summary.", "").into());
        t.analysis_model = Some(not_in_demo!("fixture-llm", "").into());
        Ok(t.clone())
    }

    fn copy_text(&self, text: &str) -> Result<(), CommandError> {
        self.record(format!("copy-text {}", text.chars().count()))
    }

    // Fixing a word. The journal has places and lengths, never the words.

    fn fix(&self, id: &str, place: &Place, written: &str) -> Result<Transcript, CommandError> {
        self.record(format!("fix {id} {}+{}", place.start, place.text.len()))?;
        if written.trim().is_empty() {
            return Err(CommandError::new("empty_fix", "Type what this should say."));
        }
        self.change_words(id, place, written.trim())
    }

    fn preview(&self, heard: &str, written: &str) -> Result<EveryTime, CommandError> {
        self.record("preview".into())?;
        if heard == written || !heard.contains(char::is_alphanumeric) {
            return Err(CommandError::new(
                "not_a_replacement",
                "What was heard needs a letter or a digit.",
            ));
        }
        let heard = heard.to_lowercase();
        let is_rule = lock(&self.rules)
            .iter()
            .any(|rule| rule.on && rule.heard == heard && rule.written == written);
        // The fixed entry said it too.
        let all = lock(&self.transcripts);
        let said = |t: &&Transcript| t.text.to_lowercase().contains(&heard);
        let warnings = written.contains(|c: char| c.is_ascii_digit());
        Ok(EveryTime {
            is_rule,
            changed: all.iter().filter(said).count() as u32 + 1,
            of: all.len() as u32,
            warnings: warnings
                .then(|| "Contains a number.".to_string())
                .into_iter()
                .collect(),
        })
    }

    fn every_time(&self, id: &str, _heard: &str, _written: &str) -> Result<(), CommandError> {
        self.record(format!("every-time {id}"))
    }

    fn written_by(&self, id: &str, at: usize) -> Result<Vec<WrittenBy>, CommandError> {
        self.record(format!("written-by {id} {at}"))?;
        let all = lock(&self.transcripts);
        let entry = all.iter().find(|t| t.id == id).ok_or_else(entry_changed)?;
        let found = lock(&self.rules)
            .iter()
            .filter(|rule| rule.on)
            .filter_map(|rule| {
                let (start, text) = entry
                    .text
                    .match_indices(rule.written)
                    .find(|(start, text)| (*start..start + text.len()).contains(&at))?;
                Some(WrittenBy {
                    suggestion_id: rule.id.into(),
                    heard: rule.heard.into(),
                    written: rule.written.into(),
                    place: Place {
                        start,
                        text: text.into(),
                    },
                })
            })
            .collect();
        Ok(found)
    }

    fn put_back(&self, id: &str, word: &WrittenBy) -> Result<(Transcript, bool), CommandError> {
        self.record(format!("put-back {id} {}", word.suggestion_id))?;
        let entry = self.change_words(id, &word.place, &word.heard)?;
        let mut rules = lock(&self.rules);
        let rule = rules.iter_mut().find(|rule| rule.id == word.suggestion_id);
        let is_off = rule.is_some_and(|rule| {
            rule.undos += 1;
            rule.on = rule.undos < 2;
            !rule.on
        });
        Ok((entry, is_off))
    }

    fn turn_on(&self, suggestion_id: &str) -> Result<(), CommandError> {
        self.record(format!("turn-on {suggestion_id}"))?;
        for rule in lock(&self.rules).iter_mut() {
            if rule.id == suggestion_id {
                rule.on = true;
                rule.undos = 0;
            }
        }
        Ok(())
    }
}

/// A player that plays nothing: it writes `play <seconds>` and `stop` to
/// the journal and says the clip ended after the clip's length (or never,
/// with `hold`, so a proof can find the row playing).
pub struct FixturePlayer {
    journal: Option<PathBuf>,
    pub hold: bool,
    calls: Mutex<Vec<String>>,
    token: Arc<std::sync::atomic::AtomicU64>,
}

impl FixturePlayer {
    pub fn new(journal: Option<PathBuf>, hold: bool) -> Self {
        Self {
            journal,
            hold,
            calls: Mutex::new(Vec::new()),
            token: Arc::default(),
        }
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    fn record(&self, call: String) {
        write_journal(self.journal.as_ref(), &call);
        lock(&self.calls).push(call);
    }
}

impl ClipPlayer for FixturePlayer {
    fn play(&self, wav: Vec<u8>, finished: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        use std::sync::atomic::Ordering;
        let clip = super::player::Clip::decode(&wav)?;
        let length = clip.duration();
        self.record(format!("play {:.1}", length.as_secs_f32()));
        let token = self.token.fetch_add(1, Ordering::SeqCst) + 1;
        if !self.hold {
            let current = self.token.clone();
            std::thread::spawn(move || {
                std::thread::sleep(length.max(Duration::from_millis(10)));
                if current.load(Ordering::SeqCst) == token {
                    finished();
                }
            });
        }
        Ok(())
    }

    fn stop(&self) {
        use std::sync::atomic::Ordering;
        self.token.fetch_add(1, Ordering::SeqCst);
        self.record("stop".into());
    }
}
