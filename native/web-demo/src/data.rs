//! What the demo's pages show, written for a public page: the shared page
//! fixtures (`native/src/pages/*/fixtures.rs`) drive the golden pictures and
//! the proofs, so they keep their test wording; the demo sets its own data
//! on top of them here, and keeps it the same on every page (the custom
//! words Home counts are the ones Words lists, its replacements are Words'
//! rows, and every page reads one set of settings).

use std::sync::Arc;

use chrono::{DateTime, Local, Utc};
use scribe_core::error::CommandError;
use scribe_core::settings::{AppSettings, OutputMode, PasteMethod, PillDisplayMode};
use scribe_core::stats::BasicStats;
use scribe_core::text_replace::TextReplacement;
use scribe_core::transcript::{Transcript, TranscriptSearchResult};
use scribe_core::usage_stats::{DayTotal, DictatedDays, Kind};

use crate::pages::history::engine::{
    EveryTime, HistoryEngine, HistorySettings, Place, SearchQuery, Space, TimelineCopies, WrittenBy,
};
use crate::pages::history::fixtures::{self as history, FixtureHistory};
use crate::pages::home::fixtures as home;
use crate::pages::stats::{fixtures as usage, model::Read};
use crate::pages::words::fixtures as words;

/// The custom words, as the Words page shows them and Home counts them.
pub const CUSTOM_WORDS: &str = "Scribe, Tauri, whisper.cpp, Vulkan, n8builds";

/// The local AI model named on a note's summary (one Scribe's Local AI
/// page works with, through LM Studio or Ollama).
pub const NOTES_MODEL: &str = "qwen2.5-7b-instruct";

/// The settings every page reads: Home's (today's capture settings) with
/// the demo's custom words, Scribe's default theme, and the pill with its
/// live words (one of its three settings), so the dictation shows them.
pub fn settings() -> AppSettings {
    let mut settings = home::settings();
    settings.vocabulary_prompt = CUSTOM_WORDS.into();
    settings.theme = "midnight".into();
    settings.show_floating_pill = true;
    settings.pill_display_mode = PillDisplayMode::VisualizerWithText;
    settings.notes_analysis_model = NOTES_MODEL.into();
    // As the Models page shows it: the speech model stays loaded.
    settings.keep_whisper_loaded = true;
    // What a new installation gives them (`scribe_core::hotkeys::give_new_keys`).
    settings.hotkeys.paste_last_audio = Some("Ctrl+Alt+A".into());
    settings.hotkeys.paste_last_note = Some("Ctrl+Alt+Q".into());
    settings.hotkeys.toggle_listening = Some("Ctrl+Alt+L".into());
    settings.hotkeys.delete_last_minutes = Some("Ctrl+Alt+Backspace".into());
    settings
}

/// The history's day: the sample history is one day's dictations, every
/// one before this moment, and the scripted dictation joins it after
/// (`dictated_at`), so Home's "today" is the day History lists.
pub fn now() -> DateTime<Utc> {
    history::fixed_now()
}

/// When the scripted dictation number `made` (from 1) was saved: a minute
/// apart, after the sample history.
pub fn dictated_at(made: usize) -> DateTime<Utc> {
    now() + chrono::Duration::minutes(made as i64)
}

/// Home's last transcript: History's newest, inserted at the cursor as the
/// settings say.
pub fn last(history: &[Transcript]) -> Option<Transcript> {
    history
        .iter()
        .find(|t| !t.is_note)
        .cloned()
        .map(|mut last| {
            last.output_mode = Some(OutputMode::AutoPaste);
            last.paste_method = Some(PasteMethod::ClipboardPaste);
            last
        })
}

/// Home's numbers, counted from the history it sits beside: every entry is
/// today's.
pub fn stats(history: &[Transcript]) -> BasicStats {
    let words: u32 = history.iter().map(|t| t.word_count).sum();
    BasicStats {
        words_today: words,
        dictations_today: history.len() as u32,
        average_wpm: Some(148.0),
        average_transcription_latency_ms: Some(412.0),
        average_recording_duration_ms: Some(11800.0),
        most_used_model: Some(home::settings().selected_model_id.unwrap_or_default()),
        total_words_transcribed: 48_213,
    }
}

/// The Stats page's invented year, moved so that it ends on the history's
/// day, which has what Home counts today.
pub fn usage(stats: &BasicStats) -> Read {
    let mut read = usage::read(usage::Scene::Year);
    let today = now().with_timezone(&Local).date_naive();
    let later = today - read.today;
    read.today = today;
    read.since = read.since.map(|since| since + later);
    for total in &mut read.stats.totals {
        total.day += later;
        if total.day == today {
            match total.kind {
                Kind::Words => total.amount = stats.words_today.into(),
                Kind::Dictations => total.amount = stats.dictations_today.into(),
                // As fast as Home says, so that today is no record.
                Kind::SpokenMs => {
                    let minutes = f64::from(stats.words_today) / stats.average_wpm.unwrap_or(148.0);
                    total.amount = (minutes * 60_000.0) as u64;
                }
                _ => {}
            }
        }
    }
    for uses in &mut read.stats.hotkeys.days {
        uses.date += later;
    }
    read
}

/// The same days for Home's map.
pub fn usage_days(read: &Read) -> DictatedDays {
    let for_the_map =
        |t: &&DayTotal| matches!(t.kind, Kind::Words | Kind::Dictations | Kind::SpokenMs);
    DictatedDays {
        on: true,
        totals: read
            .stats
            .totals
            .iter()
            .filter(for_the_map)
            .cloned()
            .collect(),
    }
}

fn row(from: &str, to: &str) -> TextReplacement {
    TextReplacement {
        from: from.into(),
        to: to.into(),
    }
}

/// The replacements, as Words lists them and Home counts them.
pub fn replacements() -> Vec<TextReplacement> {
    vec![
        row("nate builds", "n8builds"),
        row("clawed", "Claude"),
        row("super base", "Supabase"),
        row("t hub", "T-Hub"),
        row("scribe app", "Scribe"),
        row("my site", "n8builds.dev"),
    ]
}

/// The Words page: the default scene with the demo's words and rows.
pub fn words_scene() -> words::Scene {
    let mut scene = words::scene("default").expect("the Words page's default scene");
    scene.settings.vocabulary = CUSTOM_WORDS.into();
    scene.info.rows = replacements();
    scene
}

/// What the local AI writes for each note, by the note's first words.
const SUMMARIES: [(&str, &str); 3] = [
    (
        "Ask the bakery",
        "Order rye bread for the picnic.\n\n- Ask the bakery to slice the rye loaf thin\n- Order two loaves",
    ),
    (
        "Check the bicycle chain",
        "Get the bike ready for Sunday's long ride.\n\n- Check the chain\n- Check the rear brake pads",
    ),
    (
        "Sketch three layouts",
        "Plan the garden shed shelves.\n\n- Sketch three shelf layouts\n- Pick the one that keeps the seed trays dry",
    ),
];

/// The history: the shared fixture's dictations, each note's summary as a
/// local AI model would write it.
pub fn history(count: usize) -> Vec<Transcript> {
    (0..count)
        .map(|index| {
            let mut transcript = history::transcript(index);
            // The demo keeps no recordings, so no entry offers one.
            transcript.audio_path = None;
            if transcript.analysis.is_some() {
                summarize(&mut transcript);
            }
            transcript
        })
        .collect()
}

/// A note's summary, as the local AI writes it: the written one for the
/// sample notes, else the note's first sentence.
fn summarize(transcript: &mut Transcript) {
    let summary = SUMMARIES
        .iter()
        .find(|(start, _)| transcript.text.starts_with(start))
        .map(|(_, summary)| summary.to_string())
        .unwrap_or_else(|| {
            let first = transcript.text.split_inclusive(['.', '\n']).next();
            first.unwrap_or_default().trim().to_string()
        });
    transcript.analysis = Some(summary);
    transcript.analysis_model = Some(NOTES_MODEL.into());
}

/// The History page's engine: the shared fixture's answers, but a note's
/// summary is the demo's (`summarize`), not the fixture's test wording.
pub struct DemoHistory(pub Arc<FixtureHistory>);

impl std::ops::Deref for DemoHistory {
    type Target = FixtureHistory;
    fn deref(&self) -> &FixtureHistory {
        &self.0
    }
}

impl HistoryEngine for DemoHistory {
    fn settings(&self) -> Result<HistorySettings, CommandError> {
        self.0.settings()
    }
    fn search(&self, query: &SearchQuery) -> Result<TranscriptSearchResult, CommandError> {
        self.0.search(query)
    }
    fn copy(&self, id: &str) -> Result<(), CommandError> {
        self.0.copy(id)
    }
    fn paste(&self, id: &str) -> Result<Option<String>, CommandError> {
        self.0.paste(id)
    }
    fn open_externally(&self, id: &str) -> Result<(), CommandError> {
        self.0.open_externally(id)
    }
    fn delete(&self, ids: &[String]) -> Result<(), CommandError> {
        self.0.delete(ids)
    }
    fn delete_audio(&self, ids: &[String]) -> Result<(), CommandError> {
        self.0.delete_audio(ids)
    }
    fn timeline_copies(&self, ids: &[String]) -> Result<TimelineCopies, CommandError> {
        self.0.timeline_copies(ids)
    }
    fn delete_on_timeline(&self, ids: &[String]) -> Result<(), CommandError> {
        self.0.delete_on_timeline(ids)
    }
    fn clear_history(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError> {
        self.0.clear_history(confirmed)
    }
    fn clear_notes(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError> {
        self.0.clear_notes(confirmed)
    }
    fn clear_history_audio(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError> {
        self.0.clear_history_audio(confirmed)
    }
    fn clear_notes_audio(&self, confirmed: DateTime<Utc>) -> Result<(), CommandError> {
        self.0.clear_notes_audio(confirmed)
    }
    /// The demo keeps no recordings; its texts take next to nothing.
    fn space(&self) -> Result<Space, CommandError> {
        let all = self.0.transcripts();
        Ok(Space {
            text: all.iter().map(|t| t.text.len() as u64).sum(),
            ..Space::default()
        })
    }
    fn recording_sizes(&self, ids: &[String]) -> Result<Vec<Option<u64>>, CommandError> {
        self.0.recording_sizes(ids)
    }
    fn show_file(&self, id: &str) -> Result<(), CommandError> {
        self.0.show_file(id)
    }
    fn open_audio_folder(&self) -> Result<(), CommandError> {
        self.0.open_audio_folder()
    }
    fn clip(&self, id: &str) -> Result<Vec<u8>, CommandError> {
        self.0.clip(id)
    }
    fn copy_audio(&self, id: &str) -> Result<(), CommandError> {
        self.0.copy_audio(id)
    }
    fn combine(&self, ids: &[String]) -> Result<String, CommandError> {
        self.0.combine(ids)
    }
    fn save_combined(&self, text: &str) -> Result<(), CommandError> {
        self.0.save_combined(text)
    }
    fn set_kind(&self, id: &str, note: bool) -> Result<(), CommandError> {
        self.0.set_kind(id, note)
    }
    fn analyze(&self, id: &str) -> Result<Transcript, CommandError> {
        self.0.analyze(id)?;
        let mut all = self.0.transcripts();
        let note = all
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| CommandError::new("not_found", "That note is gone."))?;
        summarize(note);
        let note = note.clone();
        self.0.set_transcripts(all);
        Ok(note)
    }
    fn copy_text(&self, text: &str) -> Result<(), CommandError> {
        self.0.copy_text(text)
    }
    fn fix(&self, id: &str, place: &Place, written: &str) -> Result<Transcript, CommandError> {
        self.0.fix(id, place, written)
    }
    fn preview(&self, heard: &str, written: &str) -> Result<EveryTime, CommandError> {
        self.0.preview(heard, written)
    }
    fn every_time(&self, id: &str, heard: &str, written: &str) -> Result<(), CommandError> {
        self.0.every_time(id, heard, written)
    }
    fn written_by(&self, id: &str, at: usize) -> Result<Vec<WrittenBy>, CommandError> {
        self.0.written_by(id, at)
    }
    fn put_back(&self, id: &str, word: &WrittenBy) -> Result<(Transcript, bool), CommandError> {
        self.0.put_back(id, word)
    }
    fn turn_on(&self, suggestion_id: &str) -> Result<(), CommandError> {
        self.0.turn_on(suggestion_id)
    }
}
