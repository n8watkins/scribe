use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::settings::{BackupKinds, OutputMode, PasteMethod, RetentionWindows};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Transcript {
    pub id: String,
    pub text: String,
    pub created_at: DateTime<Utc>,
    pub duration_ms: Option<u32>,
    pub word_count: u32,
    pub character_count: u32,
    pub model_id: Option<String>,
    pub language: Option<String>,
    pub output_mode: Option<OutputMode>,
    pub paste_method: Option<PasteMethod>,
    pub transcription_latency_ms: Option<u32>,
    /// Absolute path of the saved audio clip. None when clip saving is off
    /// or the transcript predates saved clips; the default keeps persisted
    /// pre-clip JSON (e.g. the Last Transcript Buffer) deserializing.
    #[serde(default)]
    pub audio_path: Option<String>,
    /// True for note-taking dictations (tilde+Q): saved to history but never
    /// auto-pasted, and listed in the dashboard's Notes view.
    #[serde(default)]
    pub is_note: bool,
    /// Local-LLM analysis of the transcript text (shape is whatever the
    /// user's analysis prompt asked for). Set on demand from the Notes view.
    #[serde(default)]
    pub analysis: Option<String>,
    /// The model that produced `analysis`, as reported by the LLM server.
    #[serde(default)]
    pub analysis_model: Option<String>,
    #[serde(default)]
    pub analysis_created_at: Option<DateTime<Utc>>,
    /// When the recording began. `created_at` is when its text was ready.
    /// None for entries saved before Scribe kept these times, for text that
    /// was never one recording (a combined entry), and when the PC's clock was
    /// set while it recorded; never estimated.
    #[serde(default)]
    pub started_at: Option<DateTime<Utc>>,
    /// When the recording ended.
    #[serde(default)]
    pub stopped_at: Option<DateTime<Utc>>,
    /// The PC's offset from UTC when the recording began, in minutes, so its
    /// local time stays known after a move or a clock change.
    #[serde(default)]
    pub utc_offset_minutes: Option<i32>,
    /// None for entries saved before Scribe kept it.
    #[serde(default, deserialize_with = "known_origin")]
    pub origin: Option<TranscriptOrigin>,
    /// The name of the assistant that saved it, for `origin` "assistant".
    #[serde(default)]
    pub saved_by: Option<String>,
}

/// What would come of making a dictation a note, or a note a dictation
/// (`data_hygiene::set_kind`), that the user is to know before. All empty when
/// nothing would be lost by it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KindChange {
    /// When the other kind's timer deletes the entry, if it would now stay
    /// longer or for good. In the past when that is with the next dictation.
    pub deleted: Option<DateTime<Utc>>,
    /// The same for its audio alone, when that goes before the entry.
    pub audio_deleted: Option<DateTime<Utc>>,
    /// It is in the GitHub backup, which does not have the other kind.
    pub leaves_backup: bool,
}

impl KindChange {
    /// For `entry`, with these timers and this backup.
    pub fn of(entry: &Transcript, keep: &RetentionWindows, backup: BackupKinds) -> Self {
        let end = |days: Option<u16>| {
            let days = chrono::Duration::days(days?.into());
            entry.created_at.checked_add_signed(days)
        };
        // When the text goes, and the audio, which is never after it.
        let ends = |note: bool| {
            if note {
                (end(keep.notes), end(keep.note_audio))
            } else {
                (end(keep.dictations), end(keep.dictation_audio))
            }
        };
        let sooner = |then: Option<DateTime<Utc>>, now: Option<DateTime<Utc>>| {
            then.filter(|then| now.is_none_or(|now| *then < now))
        };
        let (text_now, audio_now) = ends(entry.is_note);
        let (text_then, audio_then) = ends(!entry.is_note);
        Self {
            deleted: sooner(text_then, text_now),
            audio_deleted: sooner(audio_then, audio_now)
                .filter(|_| entry.audio_path.is_some() && audio_then != text_then),
            leaves_backup: backup.has(entry.is_note) && !backup.has(!entry.is_note),
        }
    }

    pub fn is_nothing(&self) -> bool {
        *self == Self::default()
    }
}

/// When and where a recording was made, as its clock said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingTimes {
    pub started_at: DateTime<Utc>,
    pub stopped_at: DateTime<Utc>,
    pub utc_offset_minutes: i32,
}

/// An id no entry has.
pub(crate) fn new_id() -> String {
    format!("tx_{}", Uuid::new_v4().simple())
}

/// The one made later.
pub(crate) fn newer(one: Option<Transcript>, other: Option<Transcript>) -> Option<Transcript> {
    one.into_iter()
        .chain(other)
        .max_by_key(|entry| entry.created_at)
}

impl Transcript {
    /// Made by one recording: not joined from other entries, nor saved by an
    /// assistant. An entry from before Scribe kept origins tells by its length.
    pub(crate) fn was_recorded(&self) -> bool {
        self.duration_ms.is_some() && matches!(self.origin, None | Some(TranscriptOrigin::Spoken))
    }

    /// A note, and not one an assistant saved.
    pub(crate) fn is_own_note(&self) -> bool {
        self.is_note && self.origin != Some(TranscriptOrigin::Assistant)
    }

    /// When its recording was made. None when a part is missing or can't be
    /// right: the others say nothing without it.
    pub(crate) fn recording_times(&self) -> Option<RecordingTimes> {
        // No place is more than 14 hours from UTC.
        const FURTHEST: i32 = 14 * 60;
        let times = RecordingTimes {
            started_at: self.started_at?,
            stopped_at: self.stopped_at?,
            utc_offset_minutes: self.utc_offset_minutes?,
        };
        let right = times.started_at <= times.stopped_at
            && (-FURTHEST..=FURTHEST).contains(&times.utc_offset_minutes);
        right.then_some(times)
    }
}

/// Where an entry's text came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptOrigin {
    /// One recording.
    Spoken,
    /// Several entries joined.
    Combined,
    /// A note an assistant saved (`crate::assistants`): not the person's own
    /// words, so it is left out of their word counts.
    Assistant,
}

impl TranscriptOrigin {
    /// The name in the database and in exports.
    pub fn name(self) -> &'static str {
        match self {
            Self::Spoken => "spoken",
            Self::Combined => "combined",
            Self::Assistant => "assistant",
        }
    }
}

/// An origin a newer Scribe added reads as none, so its export still opens.
fn known_origin<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<TranscriptOrigin>, D::Error> {
    let value = Option::<String>::deserialize(deserializer)?;
    Ok(value.and_then(|value| match value.as_str() {
        "spoken" => Some(TranscriptOrigin::Spoken),
        "combined" => Some(TranscriptOrigin::Combined),
        "assistant" => Some(TranscriptOrigin::Assistant),
        _ => None,
    }))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptSearchResult {
    pub transcripts: Vec<Transcript>,
    pub total: u32,
    pub limit: u32,
    pub offset: u32,
}

/// Ordering for transcript searches. The wire values match the frontend
/// `TranscriptSort` union ("newest" | "oldest" | "longest").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptSort {
    #[default]
    #[serde(rename = "newest")]
    NewestFirst,
    #[serde(rename = "oldest")]
    OldestFirst,
    Longest,
}

impl TranscriptSort {
    /// The `ORDER BY` clause (column list only) for this sort. Constant text,
    /// never user input, so it is safe to interpolate into the query.
    pub fn order_by_clause(self) -> &'static str {
        match self {
            TranscriptSort::NewestFirst => "created_at DESC",
            TranscriptSort::OldestFirst => "created_at ASC",
            // Ties broken by recency so equal-length rows have a stable order.
            TranscriptSort::Longest => "character_count DESC, created_at DESC",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptMetadata {
    pub word_count: u32,
    pub character_count: u32,
}

impl Transcript {
    pub fn new_last_buffer(
        text: impl Into<String>,
        duration_ms: Option<u32>,
        model_id: Option<String>,
        language: Option<String>,
    ) -> Option<Self> {
        let text = text.into();
        if text.trim().is_empty() {
            return None;
        }

        let metadata = metadata_for_text(&text);

        Some(Self {
            id: new_id(),
            text,
            created_at: Utc::now(),
            duration_ms,
            word_count: metadata.word_count,
            character_count: metadata.character_count,
            model_id,
            language,
            output_mode: None,
            paste_method: None,
            transcription_latency_ms: None,
            audio_path: None,
            is_note: false,
            analysis: None,
            analysis_model: None,
            analysis_created_at: None,
            started_at: None,
            stopped_at: None,
            utc_offset_minutes: None,
            origin: None,
            saved_by: None,
        })
    }
}

pub fn metadata_for_text(text: &str) -> TranscriptMetadata {
    TranscriptMetadata {
        word_count: text.split_whitespace().count() as u32,
        character_count: text.chars().count() as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_from_before_and_after_this_version_still_read() {
        let entry = Transcript::new_last_buffer("hello", None, None, None).unwrap();
        let mut json = serde_json::to_value(&entry).unwrap();
        let fields = json.as_object_mut().unwrap();
        for field in [
            "startedAt",
            "stoppedAt",
            "utcOffsetMinutes",
            "origin",
            "savedBy",
        ] {
            assert!(fields.remove(field).is_some(), "{field}");
        }
        assert_eq!(
            serde_json::from_value::<Transcript>(json.clone()).unwrap(),
            entry
        );

        json["origin"] = "from_the_future".into();
        assert_eq!(serde_json::from_value::<Transcript>(json).unwrap(), entry);
    }

    #[test]
    fn every_origin_reads_back_by_its_name() {
        for origin in [
            TranscriptOrigin::Spoken,
            TranscriptOrigin::Combined,
            TranscriptOrigin::Assistant,
        ] {
            let mut entry = Transcript::new_last_buffer("hello", None, None, None).unwrap();
            entry.origin = Some(origin);
            let json = serde_json::to_value(&entry).unwrap();
            assert_eq!(json["origin"], origin.name());
            assert_eq!(serde_json::from_value::<Transcript>(json).unwrap(), entry);
        }
    }

    #[test]
    fn metadata_counts_words_and_characters() {
        let metadata = metadata_for_text("Hello local dictation.");

        assert_eq!(metadata.word_count, 3);
        assert_eq!(metadata.character_count, 22);
    }

    #[test]
    fn last_buffer_rejects_empty_text() {
        // This is the single empty-transcription classifier: both the
        // incremental and full-clip dictation paths funnel through it, and a
        // None here means "benign empty dictation", never an error.
        assert!(Transcript::new_last_buffer("", Some(1000), None, None).is_none());
        assert!(Transcript::new_last_buffer("   ", Some(1000), None, None).is_none());
        assert!(Transcript::new_last_buffer("\n\t \r\n", Some(1000), None, None).is_none());
    }

    #[test]
    fn audio_path_defaults_to_none_for_pre_clip_json() {
        // Buffer JSON persisted before saved clips existed has no audioPath
        // key and must keep deserializing.
        let json = r#"{
            "id": "tx_legacy",
            "text": "hello",
            "createdAt": "2026-01-01T00:00:00Z",
            "durationMs": 1000,
            "wordCount": 1,
            "characterCount": 5,
            "modelId": null,
            "language": "en",
            "outputMode": null,
            "pasteMethod": null,
            "transcriptionLatencyMs": null
        }"#;

        let transcript: Transcript = serde_json::from_str(json).unwrap();
        assert_eq!(transcript.audio_path, None);
    }

    #[test]
    fn audio_path_serializes_as_camel_case() {
        let mut transcript = Transcript::new_last_buffer("hello", None, None, None).unwrap();
        transcript.audio_path = Some("C:\\clips\\tx_1.wav".to_string());

        let json = serde_json::to_value(&transcript).unwrap();
        assert_eq!(json["audioPath"], "C:\\clips\\tx_1.wav");
    }

    #[test]
    fn last_buffer_accepts_text_with_surrounding_whitespace() {
        let transcript = Transcript::new_last_buffer(" hello \n", Some(1000), None, None).unwrap();

        assert_eq!(transcript.word_count, 1);
    }
}
