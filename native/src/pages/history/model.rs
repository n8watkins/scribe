//! What the History page shows, decided as today's view decides it
//! (`app/src/views/History.tsx`, `components/transcript.tsx`,
//! `lib/format.ts`, `lib/deleteConfirm.ts`), with no toolkit: the
//! controller keeps one [`HistoryModel`], and `show.rs` hands its
//! [`HistoryView`] to Slint.

use std::collections::HashSet;

use chrono::{DateTime, Datelike, FixedOffset, Local, NaiveDate, Timelike, Utc};
use scribe_core::{
    error::CommandError,
    local_day::{created_at_bound, day_start},
    transcript::{Transcript, TranscriptSearchResult, TranscriptSort},
};

use super::engine::{HistorySettings, SearchQuery};
use super::fix::{FixBox, FixView};
use super::kind;
use super::space::{Removal, RemovalView, SeenEntries, SpaceRead, SpaceView};
use super::words;

/// Rows per page (`pageSize`).
pub const PAGE_SIZE: u32 = 25;

/// History's two tabs (`HISTORY_TABS` in `views/pages.tsx`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Dictations,
    Notes,
}

/// The time zone dates are shown and filtered in: the computer's, or a
/// fixed one (tests, and the proofs' pictures).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Zone {
    #[default]
    Local,
    Fixed(FixedOffset),
}

impl Zone {
    fn offset_at(self, instant: DateTime<Utc>) -> FixedOffset {
        match self {
            Zone::Local => *instant.with_timezone(&Local).offset(),
            Zone::Fixed(offset) => offset,
        }
    }

    /// The first instant of `date` here, by the rule Home's numbers for
    /// today go by.
    fn day_start(self, date: NaiveDate) -> Option<DateTime<Utc>> {
        match self {
            Zone::Local => day_start(date, &Local),
            Zone::Fixed(offset) => day_start(date, &offset),
        }
    }

    /// Today in this zone.
    pub fn today(self) -> NaiveDate {
        let now = Utc::now();
        now.with_timezone(&self.offset_at(now)).date_naive()
    }
}

// ---- today's words, number for number ---------------------------------------

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `formatDateTime`: `Intl.DateTimeFormat` with a medium date and a short
/// time, in the en-US form WebView2 writes ("Dec 8, 2026, 5:39 AM", with
/// the narrow no-break space ICU puts before AM and PM).
pub fn format_date_time(instant: DateTime<Utc>, zone: Zone) -> String {
    let local = instant.with_timezone(&zone.offset_at(instant));
    let (pm, hour) = local.hour12();
    format!(
        "{} {}, {}, {}:{:02}\u{202f}{}",
        MONTHS[local.month0() as usize],
        local.day(),
        local.year(),
        hour,
        local.minute(),
        if pm { "PM" } else { "AM" }
    )
}

/// The day alone, as in [`format_date_time`]: "Dec 8, 2026".
pub fn format_date(instant: DateTime<Utc>, zone: Zone) -> String {
    let local = instant.with_timezone(&zone.offset_at(instant));
    let month = MONTHS[local.month0() as usize];
    format!("{month} {}, {}", local.day(), local.year())
}

/// `toLocaleString()` of a whole number in en-US: thousands separated.
pub fn format_number(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// `formatCount`.
pub fn format_count(count: u64, unit: &str) -> String {
    format!(
        "{} {}",
        format_number(count),
        if count == 1 {
            unit.to_string()
        } else {
            format!("{unit}s")
        }
    )
}

/// A size as people read it: "820 bytes", "14 KB", "0.2 MB", "607 MB",
/// "1.8 GB". Kilobytes only below a tenth of a megabyte, so the recordings
/// of a list read in one unit; a tenth only below ten; "0 MB" for nothing.
pub fn size_text(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * KB;
    let b = bytes as f64;
    if bytes == 0 {
        return "0 MB".into();
    }
    if b < KB {
        return format!("{bytes} byte{}", if bytes == 1 { "" } else { "s" });
    }
    if b < 0.1 * MB {
        return format!("{:.0} KB", b / KB);
    }
    // 1,000 MB is written as the gigabyte it nearly is.
    let (value, unit) = if b < 999.5 * MB {
        (b / MB, "MB")
    } else {
        (b / (MB * KB), "GB")
    };
    let number = if value < 9.95 {
        format!("{value:.1}")
    } else {
        format_number(value.round() as u64)
    };
    format!("{} {unit}", number.strip_suffix(".0").unwrap_or(&number))
}

/// `formatDuration`. JavaScript's `toFixed(1)` rounds half away from zero
/// on the decimal it prints, as `{:.1}` does on these values.
pub fn format_duration(milliseconds: Option<u32>) -> String {
    match milliseconds {
        None => "No audio duration".into(),
        Some(ms) if ms < 1000 => format!("{ms} ms audio"),
        Some(ms) => format!("{:.1}s audio", f64::from(ms) / 1000.0),
    }
}

/// `transcriptMeta`: "12 words | small.en-q5_1 | 4.6s audio", with "Note"
/// first for a note.
pub fn transcript_meta(transcript: &Transcript) -> String {
    let mut parts = vec![
        format_count(u64::from(transcript.word_count), "word"),
        transcript
            .model_id
            .clone()
            .unwrap_or_else(|| "No model".into()),
        format_duration(transcript.duration_ms),
    ];
    if transcript.is_note {
        parts.insert(0, "Note".into());
    }
    parts.join(" | ")
}

/// `canExpand`: more than the three-line clamp shows (a line break, or over
/// 200 characters as JavaScript counts them).
pub fn can_expand(text: &str) -> bool {
    text.contains('\n') || text.trim().encode_utf16().count() > 200
}

/// The text as the collapsed row shows it: `white-space: normal` runs line
/// breaks and spaces together into one space.
pub fn clamp_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A text's lines, each drawn as a wrapping paragraph (Slint measures a
/// text with line breaks in it one line high).
pub fn lines(text: &str) -> Vec<String> {
    text.trim_end_matches(['\r', '\n'])
        .split('\n')
        .map(|line| line.trim_end_matches('\r').to_string())
        .collect()
}

/// `deleteTranscriptMessage`, for an entry with no recording (one with a
/// recording is asked about otherwise, `space`).
pub fn delete_message(transcript: &Transcript) -> String {
    let what = if transcript.is_note {
        "note"
    } else {
        "transcript"
    };
    format!("Its text is removed from this device. This {what} can't be recovered.")
}

/// `localDayBound`: the UTC instant the local day `day_offset` days after
/// `date` begins, in the form the engine compares stored times with (today's
/// view sends JavaScript's `toISOString`, which leaves out an entry from the
/// day's first millisecond).
pub fn local_day_bound(date: NaiveDate, day_offset: i64, zone: Zone) -> Option<String> {
    let day = date.checked_add_signed(chrono::Duration::days(day_offset))?;
    zone.day_start(day).map(created_at_bound)
}

/// What a confirm dialog the page asks for says (`ConfirmDialog`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirm {
    pub title: String,
    pub message: String,
    pub confirm: String,
}

// ---- the page's state --------------------------------------------------------

/// The filters above the list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filters {
    pub query: String,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub sort: TranscriptSort,
}

/// Everything the page shows, and nothing it does.
#[derive(Clone, Debug)]
pub struct HistoryModel {
    pub tab: Tab,
    pub filters: Filters,
    pub offset: u32,
    pub total: u32,
    pub transcripts: Vec<Transcript>,
    pub loading: bool,
    pub error: Option<String>,
    pub busy: Option<String>,
    /// The notes being analyzed, or waiting for their turn: a slow analysis
    /// goes on beside the other rows' actions, and on the other tab.
    pub analyzing: Vec<String>,
    pub clearing: bool,
    pub playing: Option<String>,
    pub selected: Vec<String>,
    pub expanded: HashSet<String>,
    pub combined: Option<String>,
    pub combining: bool,
    pub saving_combined: bool,
    pub combine_copied: bool,
    /// The word being fixed.
    pub fix: Option<FixBox>,
    /// The page to read again once that is over: the list does not change
    /// under the open box.
    pub stale: Option<u32>,
    /// The space History takes (`space`).
    pub space: SpaceRead,
    /// The entries of the tab's pages seen so far.
    pub seen: SeenEntries,
    /// The open question before a delete.
    pub removal: Option<Removal>,
    pub settings: HistorySettings,
    pub zone: Zone,
}

impl Default for HistoryModel {
    fn default() -> Self {
        Self {
            tab: Tab::Dictations,
            filters: Filters::default(),
            offset: 0,
            total: 0,
            transcripts: Vec::new(),
            loading: true,
            error: None,
            busy: None,
            analyzing: Vec::new(),
            clearing: false,
            playing: None,
            selected: Vec::new(),
            expanded: HashSet::new(),
            combined: None,
            combining: false,
            saving_combined: false,
            combine_copied: false,
            fix: None,
            stale: None,
            space: SpaceRead::default(),
            seen: SeenEntries::new(),
            removal: None,
            settings: HistorySettings::default(),
            zone: Zone::Local,
        }
    }
}

/// `commandErrorMessage`.
pub fn error_text(error: &CommandError) -> String {
    crate::friendly_error::friendly_message(error)
}

impl HistoryModel {
    pub fn notes_only(&self) -> bool {
        self.tab == Tab::Notes
    }

    /// The search a load at `offset` makes.
    pub fn query_at(&self, offset: u32) -> SearchQuery {
        let trimmed = self.filters.query.trim();
        SearchQuery {
            query: (!trimmed.is_empty()).then(|| trimmed.to_string()),
            notes_only: self.notes_only(),
            from: self
                .filters
                .from
                .and_then(|day| local_day_bound(day, 0, self.zone)),
            to: self
                .filters
                .to
                .and_then(|day| local_day_bound(day, 1, self.zone)),
            sort: self.filters.sort,
            limit: PAGE_SIZE,
            offset,
        }
    }

    /// A page arrived.
    pub fn loaded(&mut self, result: TranscriptSearchResult) {
        self.see(&result.transcripts);
        self.transcripts = result.transcripts;
        self.total = result.total;
        self.offset = result.offset;
    }

    /// Another tab: the view starts again (today's `key={tab}` remounts it).
    pub fn reset_for(&mut self, tab: Tab) {
        let settings = self.settings;
        let zone = self.zone;
        let space = self.space;
        let analyzing = std::mem::take(&mut self.analyzing);
        *self = Self {
            tab,
            settings,
            zone,
            space,
            analyzing,
            ..Self::default()
        };
    }

    /// The action on this row ended; another row's may still run.
    pub fn free(&mut self, id: &str) {
        self.busy.take_if(|busy| busy == id);
    }

    pub fn transcript(&self, id: &str) -> Option<&Transcript> {
        self.transcripts.iter().find(|t| t.id == id)
    }

    pub fn toggle_select(&mut self, id: &str) {
        if let Some(at) = self.selected.iter().position(|s| s == id) {
            self.selected.remove(at);
        } else {
            self.selected.push(id.to_string());
        }
    }

    pub fn deselect(&mut self, id: &str) {
        self.selected.retain(|s| s != id);
    }

    /// `allVisibleSelected`.
    pub fn all_visible_selected(&self) -> bool {
        !self.transcripts.is_empty()
            && self
                .transcripts
                .iter()
                .all(|t| self.selected.contains(&t.id))
    }

    /// `toggleSelectAll`: this page's rows join the selection, or leave it
    /// when all of them are in it already (other pages' picks stay).
    pub fn toggle_select_all(&mut self) {
        if self.all_visible_selected() {
            let visible: HashSet<&str> = self.transcripts.iter().map(|t| t.id.as_str()).collect();
            self.selected.retain(|id| !visible.contains(id.as_str()));
        } else {
            for t in &self.transcripts {
                if !self.selected.contains(&t.id) {
                    self.selected.push(t.id.clone());
                }
            }
        }
    }

    pub fn toggle_expanded(&mut self, id: &str) {
        if !self.expanded.remove(id) {
            self.expanded.insert(id.to_string());
        }
    }

    /// The "Clear all" dialog of a tab with no audio.
    pub fn clear_confirm(&self) -> Confirm {
        if self.notes_only() {
            Confirm {
                title: "Clear all notes?".into(),
                message: "This permanently deletes every saved note (and its audio clip) on this device. Your dictation transcripts and Last Transcript Buffer are untouched. This can't be undone.".into(),
                confirm: "Clear notes".into(),
            }
        } else {
            Confirm {
                title: "Clear transcript history?".into(),
                message: "This permanently deletes every saved dictation on this device, with its audio, plus the Last Transcript Buffer, failed recordings and copies opened in an editor. Your notes are kept, and so are the usage stats, which Your data can delete. This can't be undone.".into(),
                confirm: "Clear history".into(),
            }
        }
    }

    pub fn view(&self) -> HistoryView {
        let rows: Vec<RowView> = self
            .transcripts
            .iter()
            .enumerate()
            .map(|(index, t)| self.row(index, t))
            .collect();
        let page_start = if self.total == 0 { 0 } else { self.offset + 1 };
        let page_end = (self.offset + PAGE_SIZE).min(self.total);
        let selected = self.selected.len();
        let empty = !self.loading && self.transcripts.is_empty();
        HistoryView {
            tab: self.tab,
            heading: if self.notes_only() {
                "Notes"
            } else {
                "Transcript archive"
            }
            .into(),
            records: format!("{page_start}-{page_end} of {} local records", self.total),
            notes_hint: self.notes_only(),
            history_disabled: !self.settings.history_enabled,
            loading_panel: self.loading && self.transcripts.is_empty(),
            empty_message: empty.then(|| {
                if self.notes_only() {
                    "No notes yet. Tap ~, then Q, to dictate one.".into()
                } else {
                    "No local transcript records match this view yet.".into()
                }
            }),
            error: self.error.clone(),
            can_previous: self.offset > 0 && !self.loading,
            can_next: self.offset + PAGE_SIZE < self.total && !self.loading,
            selected_count: selected,
            all_selected: self.all_visible_selected(),
            select_all_enabled: !self.transcripts.is_empty(),
            space: self.space_view(),
            removal: self.removal_view(),
            delete_enabled: selected >= 1,
            delete_text: format!("Delete ({selected})"),
            combine_enabled: selected >= 2 && !self.combining,
            combine_text: if self.combining {
                "Combining\u{2026}".into()
            } else {
                format!("Combine ({selected})")
            },
            clear_shown: !self.notes_only(),
            clear_enabled: !self.clearing && self.total > 0,
            clear_text: if self.clearing {
                "Clearing..."
            } else {
                "Clear all"
            }
            .into(),
            combine: self.combined.as_ref().map(|text| CombineView {
                text: text.clone(),
                count: format!("{selected} selected, oldest first"),
                saving: self.saving_combined,
                copied: self.combine_copied,
            }),
            fix: self.fix.as_ref().and_then(FixBox::view),
            rows,
        }
    }

    fn row(&self, index: usize, t: &Transcript) -> RowView {
        let busy = self.busy.as_deref() == Some(t.id.as_str()) || self.analyzing.contains(&t.id);
        let playing = self.playing.as_deref() == Some(t.id.as_str());
        let expandable = can_expand(&t.text);
        let offer_analyze = self.notes_only() && self.settings.notes_analysis_enabled;
        let expanded = expandable && self.expanded.contains(&t.id);
        let paragraphs = lines(&t.text);
        RowView {
            words_before: if expanded {
                words::before_each(&paragraphs)
            } else {
                Vec::new()
            },
            fixing: self
                .fix
                .as_ref()
                .filter(|fix| fix.id == t.id)
                .map(|fix| fix.words),
            id: t.id.clone(),
            first: index == 0,
            date: format_date_time(t.created_at, self.zone),
            kind_label: kind::label(t).into(),
            clamp_text: clamp_text(&t.text),
            paragraphs,
            text: t.text.clone(),
            meta: match self.recording_size(&t.id) {
                Some(size) => format!("{} | {size}", transcript_meta(t)),
                None => transcript_meta(t),
            },
            can_expand: expandable,
            expanded,
            selected: self.selected.contains(&t.id),
            busy,
            has_audio: t.audio_path.is_some(),
            playing,
            play_label: if playing {
                "Stop playback"
            } else {
                "Play recording"
            }
            .into(),
            insert_label: if busy {
                "Working..."
            } else {
                "Insert into focused app"
            }
            .into(),
            offer_analyze,
            analyze_label: if busy {
                "Analyzing..."
            } else if t.analysis.is_some() {
                "Re-run notes analysis"
            } else {
                "Analyze with local LLM"
            }
            .into(),
            analysis_lines: t.analysis.as_deref().map(lines).unwrap_or_default(),
            analysis: t.analysis.clone().unwrap_or_default(),
            analysis_model: t
                .analysis_model
                .clone()
                .unwrap_or_else(|| "local LLM".into()),
        }
    }
}

/// One row (`TranscriptRow`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowView {
    pub id: String,
    /// The list's first row: its tooltips open below (history.css).
    pub first: bool,
    pub date: String,
    /// "Make this a note", or a dictation.
    pub kind_label: String,
    pub clamp_text: String,
    /// The text's lines as `white-space: pre-wrap` keeps them (an empty
    /// one is a blank line), for the open row.
    pub paragraphs: Vec<String>,
    /// How many of the entry's words come before each of them (none for a
    /// closed row, which shows no paragraphs).
    pub words_before: Vec<usize>,
    /// The first and last word being fixed.
    pub fixing: Option<(usize, usize)>,
    pub text: String,
    pub meta: String,
    pub can_expand: bool,
    pub expanded: bool,
    pub selected: bool,
    pub busy: bool,
    pub has_audio: bool,
    pub playing: bool,
    pub play_label: String,
    pub insert_label: String,
    pub offer_analyze: bool,
    pub analyze_label: String,
    /// Empty when there is none.
    pub analysis: String,
    pub analysis_lines: Vec<String>,
    pub analysis_model: String,
}

/// The combine preview (`combinedText !== null`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CombineView {
    pub text: String,
    pub count: String,
    pub saving: bool,
    pub copied: bool,
}

/// The page, as it is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryView {
    pub tab: Tab,
    pub heading: String,
    pub records: String,
    pub notes_hint: bool,
    pub history_disabled: bool,
    pub loading_panel: bool,
    pub empty_message: Option<String>,
    pub error: Option<String>,
    pub can_previous: bool,
    pub can_next: bool,
    pub selected_count: usize,
    pub all_selected: bool,
    pub select_all_enabled: bool,
    pub space: SpaceView,
    pub removal: Option<RemovalView>,
    pub delete_enabled: bool,
    pub delete_text: String,
    pub combine_enabled: bool,
    pub combine_text: String,
    pub clear_shown: bool,
    pub clear_enabled: bool,
    pub clear_text: String,
    pub combine: Option<CombineView>,
    pub fix: Option<FixView>,
    pub rows: Vec<RowView>,
}
