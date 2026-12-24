//! Incremental transcription: while the user is still talking, finished
//! phrases are cut at natural pauses, made into 16 kHz WAV segments in
//! memory (a file only for a path that reads one: Parakeet, or the
//! whisper-cli fallback), and transcribed in the background through the shared
//! [`WarmTranscriber`](crate::whisper_server::WarmTranscriber). On
//! stop only the tail phrase remains to transcribe, so stop-to-text latency
//! stays near-instant regardless of recording length.
//!
//! Architecture per recording session:
//! - The recording worker owns a [`WorkerLink`] (segmenter + sender). It cuts
//!   segments and hands their WAVs to the coordinator in order.
//! - A coordinator thread receives the segments, transcribes each one,
//!   accumulates the texts in order, and emits
//!   `scribe:partial-transcript` events as it goes.
//! - The dictation stop path looks the session up in the [`Registry`] and
//!   waits (bounded) for the assembled text. Any failure anywhere degrades
//!   gracefully to the existing full-clip transcription path.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use crossbeam_channel::{bounded, unbounded, Receiver, RecvTimeoutError, Sender};
use serde::Serialize;

use crate::{
    audio::{self, FaintSound, AUTO_STOP_SPEECH_RMS, SILENCE_RMS_THRESHOLD},
    backend::BackendState,
    core::Core,
    error::CommandError,
    events::CoreEvent,
    host::Host,
    model_manager,
    voice::{SileroVad, VoiceDetector},
    whisper::{WavBytes, WhisperRequest},
};

// The pause threshold and length cap are now per-recording settings
// (`segment_pause_*` / `segment_max_ms`), passed into `Segmenter::new` from
// `start_session`. Why they are the dominant lever on "too much punctuation
// when I pause": each finalized segment is transcribed as a standalone clip, so
// Whisper closes it with sentence-final punctuation, and `append_segment` then
// concatenates them — planting a period/comma exactly where the cut happened. A
// short pause threshold (the old 350 ms) cut on nearly every mid-sentence
// hesitation, manufacturing sentence breaks all over normal speech; a longer
// one (default 3 s) lines segments up with deliberate sentence-ending pauses.
// Cutting stays pause-based (never a fixed time slice, which would cut mid-word
// and hand Whisper a truncated fragment); the length cap is only a safety net
// for speech with no qualifying pause, bounded to Whisper's ~30 s window so a
// segment can never be truncated.

/// The audio just before a segment's first chunk with sound that the segment
/// takes with it. A word often starts below that level ("hoist", "he",
/// "please"), and without its start Whisper writes another one ("voice",
/// "you", "at least"). As much as the saved recording keeps before its first
/// sound.
const SEGMENT_LEAD_MS: u64 = crate::recording_file::TRIM_PADDING_MS as u64;
/// How much audio that no segment holds is checked for a voice at a time.
const UNHEARD_MAX_MS: u64 = 10_000;
/// Such audio waiting for its check, at most (about 5 MB). Past it (the
/// speech model is that far behind) the live transcript is given up.
const UNHEARD_IN_MEMORY: usize = 16;
/// Trailing silence appended to each segment WAV. Whisper tends to drop the
/// final word when the audio ends abruptly mid-/right-after speech, which the
/// tail segment otherwise does.
const SEGMENT_TAIL_PAD_MS: u64 = 300;
/// How long the dictation stop path waits for the coordinator's assembled
/// text before falling back to full-clip transcription.
pub const RESULT_TIMEOUT: Duration = Duration::from_secs(15);

pub const PARTIAL_TRANSCRIPT_EVENT: &str = "scribe:partial-transcript";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartialTranscriptEvent {
    pub session_id: String,
    pub text: String,
    pub segments: u32,
    pub finalized: bool,
}

/// Emits a `scribe:partial-transcript` event. The dictation stop path
/// uses this for the final `finalized: true` event; the coordinator emits the
/// in-progress ones.
pub fn emit_partial_transcript(
    host: &dyn Host,
    session_id: &str,
    text: &str,
    segments: u32,
    finalized: bool,
) {
    host.emit(CoreEvent::PartialTranscript(PartialTranscriptEvent {
        session_id: session_id.to_string(),
        text: text.to_string(),
        segments,
        finalized,
    }));
}

/// Cuts a stream of audio chunks into transcribable segments. A segment is
/// finalized once it contains speech (any chunk RMS at or above
/// [`AUTO_STOP_SPEECH_RMS`]) and ends in `pause_ms` of continuous silence (when
/// pause-based cutting is enabled), or once it reaches `max_ms`, whether or not
/// it reached the speech level. Silence-only audio between segments is never
/// accumulated, but for the [`SEGMENT_LEAD_MS`] a segment starts with.
struct Segmenter {
    sample_rate: u32,
    samples: Vec<f32>,
    speech_detected: bool,
    trailing_silence_samples: usize,
    /// Where in `samples` the chunks with sound are (at or above
    /// [`SILENCE_RMS_THRESHOLD`]), as sample ranges, neighbors merged. Kept
    /// by position so a cut anywhere splits the count exactly, whatever the
    /// capture's chunk size.
    sound: Vec<std::ops::Range<usize>>,
    /// How much sound the segment taken last held, in ms: what tells a
    /// near-silent segment (see [`NEAR_SILENT_SPEECH_MS`]).
    taken_speech_ms: u64,
    /// Whether the segment taken last is quiet: it has sound (at or above
    /// [`SILENCE_RMS_THRESHOLD`]) but no chunk at the speech level
    /// ([`AUTO_STOP_SPEECH_RMS`]). A phrase said softly, or only a breath, a
    /// click or room noise.
    taken_quiet: bool,
    /// The audio since the last segment, which is in none.
    between: Between,
    /// Tells very quiet sound in it from the room.
    faint: FaintSound,
    /// Audio that no segment holds, with a faint sound in it: it may be
    /// speech too quiet for a segment. Taken after each chunk
    /// ([`WorkerLink::push_chunk`]).
    unheard: Option<Skipped>,
    /// Pause length that finalizes a segment, or `None` to disable pause-based
    /// cutting (segments then end only at `max_ms`).
    pause_ms: Option<u64>,
    /// Hard cap on segment length (Whisper-safe; the caller clamps it).
    max_ms: u64,
}

/// A segment with less sound than this (chunks at or above
/// [`SILENCE_RMS_THRESHOLD`], added up) is near-silent: a click, a breath
/// or a cough that started a segment. Counted at the silence level, not the
/// speech level, so a quiet speaker's reply is not taken for near-silence.
/// Whisper given such a segment tends to echo its prompt, the text so far,
/// and only such a segment's text may be dropped as an echo. 500 ms because two real words take more: at a brisk
/// 180 words a minute a word lasts about 330 ms, most of it voiced, while
/// the noises that start an empty segment are tens to a couple of hundred
/// ms.
const NEAR_SILENT_SPEECH_MS: u64 = 500;

impl Segmenter {
    fn new(sample_rate: u32, pause_ms: Option<u64>, max_ms: u64) -> Self {
        Self {
            sample_rate,
            samples: Vec::new(),
            speech_detected: false,
            trailing_silence_samples: 0,
            sound: Vec::new(),
            taken_speech_ms: 0,
            taken_quiet: false,
            between: Between::default(),
            faint: FaintSound::new(sample_rate),
            unheard: None,
            pause_ms,
            max_ms,
        }
    }

    /// Feeds one chunk of mono samples at the source rate. Returns the
    /// finalized segment's samples when this chunk completed one.
    fn push_chunk(&mut self, chunk: &[f32]) -> Option<Vec<f32>> {
        if chunk.is_empty() || self.sample_rate == 0 {
            return None;
        }

        let rms = audio::chunk_rms(chunk);
        let faint = self.faint.hears(chunk);
        if self.samples.is_empty() {
            // Silence between segments never starts a new segment.
            if rms < SILENCE_RMS_THRESHOLD {
                self.skip(chunk, faint);
                return None;
            }
            // The segment starts with the end of it; the rest is in none.
            let (skipped, lead) = std::mem::take(&mut self.between).split(self.lead_len());
            self.unheard = skipped;
            self.samples = lead.samples;
        }

        let start = self.samples.len();
        self.samples.extend_from_slice(chunk);
        if rms >= SILENCE_RMS_THRESHOLD {
            match self.sound.last_mut() {
                Some(last) if last.end == start => last.end = self.samples.len(),
                _ => self.sound.push(start..self.samples.len()),
            }
        }
        if rms >= AUTO_STOP_SPEECH_RMS {
            self.speech_detected = true;
            self.trailing_silence_samples = 0;
        } else if rms >= SILENCE_RMS_THRESHOLD {
            // Not speech, but not silent either: the silence run is broken.
            self.trailing_silence_samples = 0;
        } else {
            self.trailing_silence_samples += chunk.len();
        }

        if let Some(pause_ms) = self.pause_ms {
            if self.speech_detected
                && audio::duration_ms(self.trailing_silence_samples, self.sample_rate) >= pause_ms
            {
                let segment = self.take_segment();
                // The next phrase may start right now, softly.
                let lead = segment.len().saturating_sub(self.lead_len());
                self.between.samples.extend_from_slice(&segment[lead..]);
                return Some(segment);
            }
        }

        // At the cap everything goes, also sound that never reached the
        // speech level: it can be soft speech, and once the text so far is
        // not empty nothing goes back to the whole recording for it.
        if audio::duration_ms(self.samples.len(), self.sample_rate) >= self.max_ms {
            return Some(self.take_segment_at_quietest_point());
        }

        None
    }

    /// [`SEGMENT_LEAD_MS`] in samples.
    fn lead_len(&self) -> usize {
        (self.sample_rate as u64 * SEGMENT_LEAD_MS / 1_000) as usize
    }

    /// Adds audio that starts no segment to what is between segments.
    /// `faint`: there is a faint sound in it. Without one only the next
    /// segment's lead-in is held (at most twice that, to move it less
    /// often), with one everything, up to [`UNHEARD_MAX_MS`] at a time.
    fn skip(&mut self, samples: &[f32], faint: bool) {
        self.between.push(samples, faint);
        let (len, lead) = (self.between.samples.len(), self.lead_len());
        if self.between.faint.is_empty() {
            if len > 2 * lead {
                self.between.samples.drain(..len - lead);
            }
        } else if audio::duration_ms(len, self.sample_rate) >= UNHEARD_MAX_MS {
            (self.unheard, self.between) = std::mem::take(&mut self.between).split(lead);
        }
    }

    /// Final flush at stop, of the audio no segment holds: `Some` when there
    /// is a faint sound in it.
    fn take_unheard_tail(&mut self) -> Option<Skipped> {
        std::mem::take(&mut self.between).split(0).0
    }

    /// Final flush at stop: whatever is left, with no trailing-silence
    /// requirement. `None` when nothing is left. A tail is only ever
    /// kept when it holds sound (silence never starts one);
    /// [`Tail::quiet`] says none of it reached the speech level.
    fn take_tail(&mut self) -> Option<Tail> {
        if self.samples.is_empty() {
            return None;
        }
        Some(Tail {
            samples: self.take_segment(),
            quiet: self.taken_quiet,
        })
    }

    fn take_segment(&mut self) -> Vec<f32> {
        self.taken_quiet = !self.speech_detected;
        self.speech_detected = false;
        self.trailing_silence_samples = 0;
        self.taken_speech_ms =
            audio::duration_ms(sound_before(&self.sound, usize::MAX), self.sample_rate);
        self.sound.clear();
        std::mem::take(&mut self.samples)
    }

    /// The length cap was reached with no qualifying pause. Cutting
    /// exactly at the cap can land inside a word, and each side is then
    /// transcribed as half a word ("inqu" + "iring"). So the cut goes at the
    /// quietest stretch of the last [`CAP_CUT_SEARCH_MS`] (the gap between
    /// two words), and the audio after it stays as the start of the next
    /// segment, unless it holds no sound: silence starts no segment. Audio
    /// with no quieter point (a constant tone) is cut at the cap.
    fn take_segment_at_quietest_point(&mut self) -> Vec<f32> {
        self.taken_quiet = !self.speech_detected;
        let cut = quietest_cut(&self.samples, self.sample_rate);
        let rest = self.samples.split_off(cut);
        let segment = std::mem::replace(&mut self.samples, rest);
        // The sound recorded by position is split exactly at the cut.
        self.taken_speech_ms = audio::duration_ms(sound_before(&self.sound, cut), self.sample_rate);
        self.sound = sound_from(&self.sound, cut);
        if self.sound.is_empty() {
            let rest = std::mem::take(&mut self.samples);
            self.speech_detected = false;
            self.trailing_silence_samples = 0;
            let mut faint = FaintSound::new(self.sample_rate);
            let window = ((self.sample_rate as u64 * CUT_HOP_MS / 1_000) as usize).max(1);
            for chunk in rest.chunks(window) {
                let heard = faint.hears(chunk);
                self.skip(chunk, heard);
            }
            return segment;
        }
        // Whether the part that stays holds speech, which lets it end at a
        // pause: measured on it 20 ms at a time.
        let window = ((self.sample_rate as u64 * 20 / 1_000) as usize).max(1);
        self.speech_detected = self
            .samples
            .chunks(window)
            .any(|chunk| audio::chunk_rms(chunk) >= AUTO_STOP_SPEECH_RMS);
        self.trailing_silence_samples = self.trailing_silence_samples.min(self.samples.len());
        segment
    }
}

/// The audio between two segments: too quiet to start one.
#[derive(Default)]
struct Between {
    /// Its newest [`SEGMENT_LEAD_MS`] at least, which the next segment
    /// starts with; may begin with the end of the segment before.
    samples: Vec<f32>,
    /// Where the chunks with a faint sound start.
    faint: Vec<usize>,
}

impl Between {
    fn push(&mut self, samples: &[f32], faint: bool) {
        if faint {
            self.faint.push(self.samples.len());
        }
        self.samples.extend_from_slice(samples);
    }

    /// Its last `lead` samples, and what comes before them when there is a
    /// faint sound in that.
    fn split(mut self, lead: usize) -> (Option<Skipped>, Between) {
        let cut = self.samples.len().saturating_sub(lead);
        let rest = Between {
            samples: self.samples.split_off(cut),
            faint: self
                .faint
                .iter()
                .filter_map(|at| at.checked_sub(cut))
                .collect(),
        };
        let faint = self.faint.len() > rest.faint.len();
        let skipped = faint.then_some(Skipped {
            samples: self.samples,
            goes_on: !rest.faint.is_empty(),
        });
        (skipped, rest)
    }
}

/// Audio with a faint sound in it that no segment takes.
struct Skipped {
    samples: Vec<f32>,
    /// The faint sound goes on after it: a word may be cut at its end.
    goes_on: bool,
}

/// What is left in the segmenter at the stop.
struct Tail {
    samples: Vec<f32>,
    /// It has sound (at or above [`SILENCE_RMS_THRESHOLD`]) but no chunk at
    /// the speech level ([`AUTO_STOP_SPEECH_RMS`]): a last phrase said
    /// softly, or only a breath or a click.
    quiet: bool,
}

/// Samples of sound before index `end`.
fn sound_before(sound: &[std::ops::Range<usize>], end: usize) -> usize {
    sound
        .iter()
        .map(|range| range.end.min(end).saturating_sub(range.start))
        .sum()
}

/// The sound at or after index `start`, moved to count from it: what stays
/// when the samples before `start` are taken away.
fn sound_from(sound: &[std::ops::Range<usize>], start: usize) -> Vec<std::ops::Range<usize>> {
    sound
        .iter()
        .filter(|range| range.end > start)
        .map(|range| range.start.max(start) - start..range.end - start)
        .collect()
}

/// How far back from the length cap to look for a quiet point to cut at.
/// Gaps between words come every fraction of a second in speech, so 3 s
/// always holds several, and a segment stays at least 22 s at the 25 s cap.
const CAP_CUT_SEARCH_MS: u64 = 3_000;
/// The step the loudness is measured in.
const CUT_HOP_MS: u64 = 10;
/// The shortest silence taken for a gap between words. Shorter ones are
/// often inside a word: the closure before a "p", "t" or "k" is 50 to 80
/// ms, so a closure can qualify, and the longest silence is chosen, which
/// in speech is a gap between words.
const MIN_CUT_GAP_MS: u64 = 40;

/// The index to cut `samples` at, looking at the last
/// [`CAP_CUT_SEARCH_MS`] in whole [`CUT_HOP_MS`] steps:
/// - the middle of the longest run of steps below
///   [`SILENCE_RMS_THRESHOLD`], when one lasts [`MIN_CUT_GAP_MS`] (a tie
///   keeps the latest);
/// - otherwise (a noisy room) the middle of the quietest two-step window,
///   when it is quieter than the last one;
/// - otherwise the end: audio with nothing quieter is cut at the cap.
///
/// Costs one pass over 3 s of samples per cap cut.
fn quietest_cut(samples: &[f32], sample_rate: u32) -> usize {
    let len = samples.len();
    let hop = ((sample_rate as u64 * CUT_HOP_MS / 1_000) as usize).max(1);
    let search = (sample_rate as u64 * CAP_CUT_SEARCH_MS / 1_000) as usize;
    let steps = search.min(len) / hop;
    if steps < 2 {
        return len;
    }
    // Step `i` covers samples[from(i)..from(i) + hop], oldest first, the
    // last one ending at the end.
    let from = |i: usize| len - (steps - i) * hop;
    let loudness: Vec<f32> = (0..steps)
        .map(|i| audio::chunk_rms(&samples[from(i)..from(i) + hop]))
        .collect();

    let mut longest = (0usize, 0usize); // (steps, first step)
    let mut run = 0;
    for (i, &rms) in loudness.iter().enumerate() {
        run = if rms < SILENCE_RMS_THRESHOLD {
            run + 1
        } else {
            0
        };
        if run > 0 && run >= longest.0 {
            longest = (run, i + 1 - run);
        }
    }
    if longest.0 as u64 * CUT_HOP_MS >= MIN_CUT_GAP_MS {
        return from(longest.1) + longest.0 * hop / 2;
    }

    let window = |i: usize| audio::chunk_rms(&samples[from(i)..from(i) + 2 * hop]);
    let last = window(steps - 2);
    let mut best = (last, steps - 2);
    for i in (0..steps - 2).rev() {
        let rms = window(i);
        if rms < best.0 {
            best = (rms, i);
        }
    }
    if best.0 < last {
        from(best.1) + hop
    } else {
        len
    }
}

/// Appends one segment's transcript to the text so far. Each segment is
/// transcribed on its own, so its text can start with what only makes
/// sense attached to the one before; the join repairs that:
/// - punctuation a segment starts with (", and then") is dropped, and a
///   segment of punctuation alone (".") adds nothing. A "." followed by a
///   letter or digit is part of what follows (".5", ".NET") and stays. When
///   the dropped mark is a "," or ";" and the text ends a sentence with "."
///   (Whisper closed the segment before as a sentence), the period becomes
///   that mark: "Monday, and then";
/// - a contraction a segment starts with ("'re", "'t") is attached to the
///   word before it with no space ("they're");
/// - `echo_droppable`: the segment was near-silent (see
///   [`NEAR_SILENT_SPEECH_MS`]), the voice detector couldn't tell whether
///   there is a voice in it, and it was transcribed by Whisper, which was
///   prompted with the text so far. Whisper given near-silence tends to echo
///   that prompt, so such a segment's text is dropped when it only repeats
///   the 2 or more words the text ends with ("J. Dyer."). A segment with
///   real speech is never dropped.
///
/// Costs O(segment): only as many words of the text so far are read as the
/// segment has.
fn append_segment(joined: &mut String, text: &str, echo_droppable: bool) {
    let mut piece = text.trim();
    let mut dropped_lead = None;
    while let Some(mark) = piece
        .chars()
        .next()
        .filter(|c| matches!(c, ',' | '.' | ';' | ':' | '!' | '?'))
    {
        let after = &piece[mark.len_utf8()..];
        if mark == '.' && after.chars().next().is_some_and(char::is_alphanumeric) {
            break;
        }
        dropped_lead.get_or_insert(mark);
        piece = after.trim_start();
    }
    if piece.is_empty() {
        return;
    }
    if echo_droppable && is_echo(joined, piece) {
        return;
    }
    // A continuation starts in lowercase; a capital starts a new sentence
    // ("today. Next, the budget") and the period stays.
    if let Some(mark @ (',' | ';')) = dropped_lead {
        if piece.chars().next().is_some_and(char::is_lowercase) {
            if ends_with_abbreviation(joined) {
                joined.push(mark); // "etc., and so on"
            } else if ends_with_sentence_period(joined) {
                joined.pop();
                joined.push(mark); // "Monday, and then"
            }
        }
    }
    let attach = starts_with_contraction(piece)
        && joined
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric);
    if !joined.is_empty() && !attach {
        joined.push(' ');
    }
    joined.push_str(piece);
}

/// A word lowercased with its punctuation removed, for comparing texts.
fn comparable_word(word: &str) -> String {
    word.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Whether a segment's text is added to the transcript when the voice
/// detector can't tell whether someone spoke. A quiet segment
/// ([`Segmenter::taken_quiet`]) may be only a breath or a click, for which
/// the model writes its classic words for silence ("Thank you."); that text
/// is dropped, as the stop does for a recording it is unsure holds a voice
/// (`voice::Verdict::holds_back`). Short words a soft speaker ends on
/// ("Thanks.", "Okay.") are kept.
fn keeps_text(quiet: bool, text: &str) -> bool {
    !quiet || !crate::voice::is_silence_phrase(text, false)
}

/// Whether `piece` is 2 or more words that `joined` already ends with.
fn is_echo(joined: &str, piece: &str) -> bool {
    let words: Vec<String> = piece
        .split_whitespace()
        .map(comparable_word)
        .filter(|word| !word.is_empty())
        .collect();
    words.len() >= 2 && last_comparable_words(joined.split_whitespace().rev(), words.len()) == words
}

/// The last `count` comparable words, in order, from words given last
/// first, reading no more of them than it needs.
fn last_comparable_words<'a>(
    words_from_the_end: impl Iterator<Item = &'a str>,
    count: usize,
) -> Vec<String> {
    let mut last: Vec<String> = words_from_the_end
        .map(comparable_word)
        .filter(|word| !word.is_empty())
        .take(count)
        .collect();
    last.reverse();
    last
}

/// Abbreviations whose period is never a sentence's end: it stays when a
/// comma follows ("etc., and so on").
const ABBREVIATIONS: [&str; 24] = [
    "etc", "inc", "ltd", "mr", "mrs", "ms", "dr", "dept", "prof", "vs", "jan", "feb", "mar", "apr",
    "jun", "jul", "aug", "sep", "sept", "oct", "nov", "dec", "jr", "sr",
];

/// The stem of the text's last word when that word ends with one ".".
fn last_word_before_period(text: &str) -> Option<&str> {
    let stem = text.split_whitespace().next_back()?.strip_suffix('.')?;
    (!stem.ends_with('.')).then_some(stem)
}

/// Whether `text` ends with one of [`ABBREVIATIONS`] and its period.
fn ends_with_abbreviation(text: &str) -> bool {
    last_word_before_period(text).is_some_and(|stem| {
        let stem = stem.to_lowercase();
        ABBREVIATIONS.contains(&stem.as_str())
    })
}

/// Whether `text` ends with a sentence's period: a single "." after a word
/// of 3 or more letters or digits with no other dot ("Monday."), not an
/// ellipsis, an initial ("J."), "U.S." or one of [`ABBREVIATIONS`].
fn ends_with_sentence_period(text: &str) -> bool {
    !ends_with_abbreviation(text)
        && last_word_before_period(text).is_some_and(|stem| {
            stem.chars().count() >= 3 && stem.chars().all(char::is_alphanumeric)
        })
}

/// Whether `piece` starts with an English contraction ending ("'s", "'re",
/// "'t", "'ll", "'ve", "'d", "'m", "n't"), straight or curly apostrophe, followed by
/// neither a letter or digit ("'sup") nor a quote ("'S' is for snake").
fn starts_with_contraction(piece: &str) -> bool {
    let start: String = piece
        .chars()
        .take(5)
        .flat_map(char::to_lowercase)
        .map(|c| if c == '\u{2019}' { '\'' } else { c })
        .collect();
    ["'s", "'re", "'t", "'ll", "'ve", "'d", "'m", "n't"]
        .iter()
        .any(|ending| {
            start.strip_prefix(ending).is_some_and(|rest| {
                rest.chars().next().is_none_or(|c| {
                    !c.is_alphanumeric()
                        && !matches!(
                            c,
                            '\'' | '"' | '\u{2018}' | '\u{2019}' | '\u{201C}' | '\u{201D}'
                        )
                })
            })
        })
}

/// A segment's WAV: held in memory (`wav`), or written to `path` when
/// [`SEGMENTS_IN_MEMORY`] were already held. The warm Whisper server is
/// sent bytes in memory as they are; a path that reads a file (the
/// whisper-cli fallback, Parakeet) gets them written to `path`. The file
/// is deleted once the segment is done.
#[derive(Debug)]
struct Segment {
    path: PathBuf,
    wav: Option<WavBytes>,
    /// For a segment written to its file by the spill thread: whether the
    /// file was written, once it is. Dropping it before then has the spill
    /// thread delete the file once written.
    written: Option<Receiver<bool>>,
    /// Under [`NEAR_SILENT_SPEECH_MS`] of speech: its text may be dropped
    /// as an echo of the prompt.
    near_silent: bool,
    /// No chunk of it reached the speech level
    /// ([`Segmenter::taken_quiet`]): its text is dropped when it is only the
    /// model's words for silence.
    quiet: bool,
    /// It ends in words much softer than the rest.
    soft_ending: Option<SoftEnding>,
}

/// Live segments held in memory at once, queued or being transcribed: 2,
/// about 1.6 MB at the 25 s segment cap (16 kHz, 16-bit). When speech
/// outruns transcription (a slow CPU), later segments go to files as
/// before, so memory stays flat however far transcription falls behind.
const SEGMENTS_IN_MEMORY: usize = 2;

/// Segments waiting for the spill thread to write them, past the one it is
/// writing: 2. The recording worker never writes a file itself, so a disk
/// that stops answering never holds it up (the level meter, the stop rules
/// and the ceiling run on it); when the disk falls this far behind as
/// well, the live transcript is given up and the whole recording is
/// transcribed from its WAV at the stop, as when a segment fails. So at
/// most 5 segments are in memory (about 4 MB at the cap) and none is lost.
const SPILL_QUEUE: usize = 2;

/// A segment for the spill thread to write.
struct SpillJob {
    path: PathBuf,
    wav: Vec<u8>,
    written: Sender<bool>,
}

/// Writes segments to their files, in order, off the recording worker.
/// A file whose segment was dropped meanwhile (the session ended, or the
/// coordinator is gone) is deleted once written, so none is left behind.
/// Ends when the session's link is dropped.
fn run_spill(jobs: Receiver<SpillJob>, #[cfg(test)] gate: Option<Arc<Mutex<()>>>) {
    for job in jobs {
        #[cfg(test)]
        let _held = gate.as_ref().map(|gate| gate.lock());
        let ok = fs::write(&job.path, &job.wav).is_ok();
        if !ok || job.written.send(ok).is_err() {
            let _ = fs::remove_file(&job.path);
        }
    }
}

/// Audio (as a 16 kHz WAV) that is in no segment: every chunk of it was
/// under the silence level, but there is a faint sound in it.
#[derive(Debug)]
struct Unheard {
    /// Where it is written for the voice detector, which reads a file.
    path: PathBuf,
    wav: WavBytes,
    /// [`Skipped::goes_on`].
    goes_on: bool,
    /// Counts it as waiting ([`WorkerLink::unheard_waiting`]).
    _waiting: Arc<()>,
}

#[derive(Debug)]
enum Msg {
    /// An ordered, finished segment WAV (16 kHz mono PCM16) to transcribe.
    Segment(Segment),
    /// Audio that no segment holds, to check for a voice.
    Unheard(Unheard),
    /// The worker could not produce a segment; the session must fall back.
    Fail,
    /// End of stream: all segments (including the tail) have been sent.
    Finish,
    /// Discard all pending work and exit.
    Cancel,
}

/// The coordinator's assembled output for one session.
#[derive(Debug, Clone)]
pub struct AssembledTranscript {
    pub text: String,
    pub segments: u32,
}

/// Handle the dictation stop path uses to collect (or cancel) a session.
pub struct SessionHandle {
    msg_tx: Sender<Msg>,
    result_rx: Receiver<Result<AssembledTranscript, GaveUp>>,
}

/// The live transcript can't be used (a segment failed, or speech too quiet
/// for a segment was heard); the log says why. The whole recording is
/// transcribed instead.
#[derive(Debug, PartialEq, Eq)]
struct GaveUp;

impl SessionHandle {
    /// Waits for the coordinator's assembled transcript. Errors describe why
    /// the caller should fall back to full-clip transcription.
    pub fn wait(&self, timeout: Duration) -> Result<AssembledTranscript, String> {
        match self.result_rx.recv_timeout(timeout) {
            Ok(Ok(assembled)) => Ok(assembled),
            Ok(Err(GaveUp)) => Err("the live transcript was given up".to_string()),
            Err(RecvTimeoutError::Timeout) => {
                Err(format!("timed out after {} s", timeout.as_secs()))
            }
            Err(RecvTimeoutError::Disconnected) => {
                Err("the coordinator exited without a result".to_string())
            }
        }
    }

    /// Tells the coordinator to discard all pending work. Safe to call after
    /// the coordinator has already exited.
    pub fn cancel(&self) {
        let _ = self.msg_tx.send(Msg::Cancel);
    }
}

/// Maps active session ids to their coordinator handles so the dictation stop
/// path (which only sees a serialized `RecordingResult`) can find them.
#[derive(Default)]
pub struct Registry {
    sessions: Mutex<HashMap<String, SessionHandle>>,
}

impl Registry {
    fn register(&self, session_id: String, handle: SessionHandle) {
        self.lock().insert(session_id, handle);
    }

    /// Removes and returns the session's handle. Each session is consumed at
    /// most once.
    pub fn take(&self, session_id: &str) -> Option<SessionHandle> {
        self.lock().remove(session_id)
    }

    /// Removes the session and cancels any pending coordinator work. Used
    /// when a recording ends without transcription (cancelled / too short).
    pub fn discard(&self, session_id: &str) {
        if let Some(handle) = self.take(session_id) {
            handle.cancel();
        }
    }

    /// Tests: a session whose coordinator has already assembled `text`.
    #[cfg(test)]
    pub(crate) fn insert_finished(&self, session_id: &str, text: &str) {
        let (msg_tx, _) = unbounded();
        let (result_tx, result_rx) = bounded(1);
        let _ = result_tx.send(Ok(AssembledTranscript {
            text: text.to_string(),
            segments: 1,
        }));
        self.register(session_id.to_string(), SessionHandle { msg_tx, result_rx });
    }

    /// Tests: whether the session is still registered.
    #[cfg(test)]
    pub(crate) fn contains(&self, session_id: &str) -> bool {
        self.lock().contains_key(session_id)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, SessionHandle>> {
        self.sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The recording worker's side of a session: segments the live audio and
/// hands finished segment WAVs to the coordinator.
pub struct WorkerLink {
    session_id: String,
    temp_dir: PathBuf,
    msg_tx: Sender<Msg>,
    segmenter: Segmenter,
    next_segment: u32,
    failed: bool,
    /// Segments in memory, not yet done by the coordinator.
    in_memory: Arc<AtomicUsize>,
    /// The spill thread's queue, started at the first segment past
    /// [`SEGMENTS_IN_MEMORY`].
    spill: Option<Sender<SpillJob>>,
    next_unheard: u32,
    /// Held once more by each [`Unheard`] not yet done by the coordinator.
    unheard_waiting: Arc<()>,
    /// Holds the spill thread before each write while a test holds it.
    #[cfg(test)]
    spill_gate: Option<Arc<Mutex<()>>>,
}

impl WorkerLink {
    fn new(
        session_id: &str,
        temp_dir: PathBuf,
        msg_tx: Sender<Msg>,
        segmenter: Segmenter,
        in_memory: Arc<AtomicUsize>,
    ) -> Self {
        Self {
            session_id: session_id.to_string(),
            temp_dir,
            msg_tx,
            segmenter,
            next_segment: 0,
            failed: false,
            in_memory,
            spill: None,
            next_unheard: 0,
            unheard_waiting: Arc::default(),
            #[cfg(test)]
            spill_gate: None,
        }
    }

    /// Feeds one chunk of mono samples at the source rate.
    pub fn push_chunk(&mut self, chunk: &[f32]) {
        if self.failed {
            return;
        }
        if let Some(segment) = self.segmenter.push_chunk(chunk) {
            self.send_segment(segment, self.segmenter.taken_quiet);
        }
        if let Some(unheard) = self.segmenter.unheard.take() {
            self.send_unheard(unheard);
        }
    }

    /// Flushes the tail segment and signals end-of-stream so the
    /// coordinator assembles its result.
    ///
    /// A quiet tail ([`Tail::quiet`]) is sent too once a segment was: the
    /// text so far is then not empty, so the dictation uses it and never
    /// falls back to the full recording, and a soft last phrase dropped
    /// here would be lost from the transcript. The coordinator leaves it out
    /// when there is no voice in it ([`add_segment`]). With no
    /// segment sent, a quiet tail is left out as before: the coordinator
    /// then has no text, and the whole recording is transcribed, after
    /// the stop's speech check.
    pub fn finish(mut self) {
        if !self.failed {
            // First: it was said before the tail, and when it sends the
            // whole recording to the model, the tail need not be transcribed.
            if let Some(unheard) = self.segmenter.take_unheard_tail() {
                self.send_unheard(unheard);
            }
            match self.segmenter.take_tail() {
                Some(tail) if !tail.quiet => self.send_segment(tail.samples, false),
                Some(tail) if self.next_segment > 0 => self.send_segment(tail.samples, true),
                _ => {}
            }
        }
        let _ = self.msg_tx.send(Msg::Finish);
    }

    /// Discards the session (recording cancelled or too short).
    pub fn cancel(self) {
        let _ = self.msg_tx.send(Msg::Cancel);
    }

    /// Sends audio that no segment holds to be checked for a voice.
    fn send_unheard(&mut self, skipped: Skipped) {
        let samples = padded_samples(skipped.samples, self.segmenter.sample_rate);
        let waiting = Arc::strong_count(&self.unheard_waiting) - 1;
        let message = match audio::wav_bytes(&samples) {
            Ok(wav) if waiting < UNHEARD_IN_MEMORY => {
                self.next_unheard += 1;
                Msg::Unheard(Unheard {
                    path: self.temp_dir.join(format!(
                        "{}-segment-unheard-{}.wav",
                        self.session_id, self.next_unheard
                    )),
                    wav: WavBytes(Arc::new(wav)),
                    goes_on: skipped.goes_on,
                    _waiting: self.unheard_waiting.clone(),
                })
            }
            _ => {
                log::warn!(
                    "Too far behind to check the quiet parts of session {}; falling back to full-clip transcription.",
                    self.session_id
                );
                self.failed = true;
                Msg::Fail
            }
        };
        let _ = self.msg_tx.send(message);
    }

    /// `quiet`: the samples never reached the speech level
    /// ([`Segmenter::taken_quiet`]).
    fn send_segment(&mut self, samples: Vec<f32>, quiet: bool) {
        let normalized = padded_samples(samples, self.segmenter.sample_rate);
        let path = self.temp_dir.join(format!(
            "{}-segment-{}.wav",
            self.session_id, self.next_segment
        ));
        self.next_segment += 1;
        let near_silent = self.segmenter.taken_speech_ms < NEAR_SILENT_SPEECH_MS;

        let segment = audio::wav_bytes(&normalized).and_then(|wav| {
            if self.in_memory.load(Ordering::SeqCst) < SEGMENTS_IN_MEMORY {
                self.in_memory.fetch_add(1, Ordering::SeqCst);
                return Ok(Segment {
                    path,
                    wav: Some(WavBytes(Arc::new(wav))),
                    written: None,
                    near_silent,
                    quiet,
                    soft_ending: soft_ending(&normalized),
                });
            }
            self.spill(path, wav, near_silent, quiet)
        });
        match segment {
            Ok(segment) => {
                let _ = self.msg_tx.send(Msg::Segment(segment));
            }
            Err(error) => {
                log::warn!(
                    "Could not make incremental segment WAV for session {}; falling back to full-clip transcription. {}",
                    self.session_id,
                    error.message
                );
                self.failed = true;
                let _ = self.msg_tx.send(Msg::Fail);
            }
        }
    }

    /// Hands a segment to the spill thread to be written to `path`, never
    /// waiting: an error when the thread can't start or is
    /// [`SPILL_QUEUE`] behind (the session then falls back).
    fn spill(
        &mut self,
        path: PathBuf,
        wav: Vec<u8>,
        near_silent: bool,
        quiet: bool,
    ) -> Result<Segment, CommandError> {
        let behind = || {
            CommandError::new(
                "recording_failed",
                "The disk is too far behind to keep the live segments.",
            )
        };
        if self.spill.is_none() {
            let (jobs_tx, jobs_rx) = bounded(SPILL_QUEUE);
            #[cfg(test)]
            let gate = self.spill_gate.clone();
            std::thread::Builder::new()
                .name("incremental-spill".into())
                .spawn(move || {
                    run_spill(
                        jobs_rx,
                        #[cfg(test)]
                        gate,
                    )
                })
                .map_err(|error| {
                    CommandError::new(
                        "recording_failed",
                        format!("Could not start writing the live segments. {error}"),
                    )
                })?;
            self.spill = Some(jobs_tx);
        }
        let (written_tx, written_rx) = bounded(1);
        let job = SpillJob {
            path: path.clone(),
            wav,
            written: written_tx,
        };
        self.spill
            .as_ref()
            .ok_or_else(behind)?
            .try_send(job)
            .map_err(|_| behind())?;
        Ok(Segment {
            path,
            wav: None,
            written: Some(written_rx),
            near_silent,
            quiet,
            soft_ending: None,
        })
    }
}

/// The end of a segment, said much more softly than the rest of it after a
/// short pause ("... on Friday evening. [a second] Please."). Beside the
/// louder words the model leaves such an ending out.
#[derive(Debug)]
struct SoftEnding {
    /// The ending alone, for the voice detector.
    alone: WavBytes,
    /// The whole segment with the ending as loud as the rest.
    raised: WavBytes,
}

/// The window the level is measured in, at 16 kHz: 20 ms.
const LEVEL_WINDOW: usize = 320;
/// How much softer than the rest an ending is, to be raised: under 0.3 of
/// its level (-10 dB). At -12 dB the model left out 2 of 15 last words after
/// a second's pause, at -18 dB 8 and at -24 dB 13; at the same level none
/// (`docs/VOICE-CHECK.md`).
const SOFT_ENDING_LEVEL: f32 = 0.3;
/// The pause before it, in windows: 400 ms, longer than the gaps inside and
/// between words said in one go.
const SOFT_ENDING_PAUSE: usize = 20;
/// Softer than this it is not told from the room.
const SOFT_ENDING_FAINTEST: f32 = 0.003;
/// The most it is raised: 24 dB.
const SOFT_ENDING_MAX_GAIN: f32 = 16.0;

/// The soft ending of a segment (its 16 kHz samples, padded), if it has one.
fn soft_ending(samples: &[f32]) -> Option<SoftEnding> {
    let levels: Vec<f32> = samples.chunks(LEVEL_WINDOW).map(audio::chunk_rms).collect();
    // The level of the rest: its loud windows, but not the loudest, which
    // may be a cough.
    let mut sound: Vec<f32> = levels
        .iter()
        .copied()
        .filter(|level| *level >= SILENCE_RMS_THRESHOLD)
        .collect();
    sound.sort_by(f32::total_cmp);
    let rest = *sound.get(sound.len() * 9 / 10)?;
    let after = 1 + levels
        .iter()
        .rposition(|level| *level >= rest * SOFT_ENDING_LEVEL)?;
    let (_, later) = levels[after..].split_at_checked(SOFT_ENDING_PAUSE)?;
    let ending = later.iter().copied().fold(0.0, f32::max);
    if ending < SOFT_ENDING_FAINTEST {
        return None;
    }
    // It starts after the first pause that long; its lead-in goes with it.
    let mut pause = 0;
    let first = after
        + levels[after..].iter().position(|level| {
            let starts = *level >= ending * SOFT_ENDING_LEVEL;
            if starts && pause >= SOFT_ENDING_PAUSE {
                return true;
            }
            pause = if starts { 0 } else { pause + 1 };
            false
        })?;
    let start = (first - SOFT_ENDING_PAUSE / 2) * LEVEL_WINDOW;
    let gain = (rest / ending).min(SOFT_ENDING_MAX_GAIN);
    let mut raised = samples.to_vec();
    for (at, sample) in raised[start..].iter_mut().enumerate() {
        // Raised over 20 ms, so it makes no click.
        let ramp = (at as f32 / LEVEL_WINDOW as f32).min(1.0);
        *sample = (*sample * (1.0 + (gain - 1.0) * ramp)).clamp(-1.0, 1.0);
    }
    Some(SoftEnding {
        alone: WavBytes(Arc::new(audio::wav_bytes(&samples[start..]).ok()?)),
        raised: WavBytes(Arc::new(audio::wav_bytes(&raised).ok()?)),
    })
}

/// `samples` as the speech model reads them (16 kHz), with
/// [`SEGMENT_TAIL_PAD_MS`] of silence after them.
fn padded_samples(samples: Vec<f32>, sample_rate: u32) -> Vec<f32> {
    let mut normalized = audio::normalize_to_whisper_wav_samples(samples, sample_rate);
    let pad_samples = (audio::TARGET_SAMPLE_RATE as u64 * SEGMENT_TAIL_PAD_MS / 1_000) as usize;
    normalized.extend(std::iter::repeat_n(0.0, pad_samples));
    normalized
}

/// Tests outside this module: a link with no coordinator, and what it sent,
/// each segment as the 16 kHz samples of its WAV (the trailing pad
/// included), in order.
#[cfg(test)]
pub(crate) fn test_link(
    dir: &std::path::Path,
    session: &str,
    rate: u32,
    pause_ms: Option<u64>,
    max_ms: u64,
) -> (WorkerLink, impl Fn() -> Vec<Vec<i16>>) {
    let (msg_tx, msg_rx) = unbounded::<Msg>();
    let link = WorkerLink::new(
        session,
        dir.to_path_buf(),
        msg_tx,
        Segmenter::new(rate, pause_ms, max_ms),
        Arc::default(),
    );
    let sent = move || {
        msg_rx
            .try_iter()
            .filter_map(|message| match message {
                Msg::Segment(segment) => {
                    let bytes = match &segment.wav {
                        Some(wav) => wav.0.as_slice().to_vec(),
                        None => {
                            let _ = segment.written.as_ref().map(|written| written.recv());
                            fs::read(&segment.path).unwrap()
                        }
                    };
                    let reader = hound::WavReader::new(std::io::Cursor::new(bytes)).unwrap();
                    Some(reader.into_samples::<i16>().map(Result::unwrap).collect())
                }
                _ => None,
            })
            .collect()
    };
    (link, sent)
}

/// Starts the per-session coordinator thread and registers its handle.
/// Returns the worker's link, or None when the coordinator could not start
/// (the caller then behaves exactly as if incremental were disabled).
pub fn start_session(
    core: &Core,
    session_id: &str,
    temp_dir: PathBuf,
    source_sample_rate: u32,
    pause_ms: Option<u64>,
    max_ms: u64,
) -> Option<WorkerLink> {
    let (msg_tx, msg_rx) = unbounded::<Msg>();
    let (result_tx, result_rx) = bounded::<Result<AssembledTranscript, GaveUp>>(1);

    let registry_state = core.backend();
    registry_state.incremental().register(
        session_id.to_string(),
        SessionHandle {
            msg_tx: msg_tx.clone(),
            result_rx,
        },
    );

    let coordinator_core = core.clone();
    let coordinator_session = session_id.to_string();
    let in_memory = Arc::new(AtomicUsize::new(0));
    let spawned = std::thread::Builder::new()
        .name("incremental-transcribe".to_string())
        .spawn({
            let in_memory = in_memory.clone();
            move || {
                run_coordinator(
                    coordinator_core,
                    coordinator_session,
                    msg_rx,
                    result_tx,
                    in_memory,
                )
            }
        });

    if let Err(error) = spawned {
        log::warn!(
            "Could not start incremental transcription coordinator for session {}; falling back to full-clip transcription. {}",
            session_id,
            error
        );
        registry_state.incremental().take(session_id);
        return None;
    }

    log::info!(
        "Incremental transcription active for session {} (segment pause {}, cap {} ms)",
        session_id,
        match pause_ms {
            Some(ms) => format!("{} ms", ms),
            None => "disabled".to_string(),
        },
        max_ms
    );
    Some(WorkerLink::new(
        session_id,
        temp_dir,
        msg_tx,
        Segmenter::new(source_sample_rate, pause_ms, max_ms),
        in_memory,
    ))
}

/// Settings and model resolved once per session, at the first segment.
struct SegmentContext {
    engine: crate::models::EngineKind,
    model_id: String,
    model_path: PathBuf,
    language: String,
    translate: bool,
    vocabulary_prompt: String,
    // FILLER: gate, captured once when the session starts.
    filler: Option<crate::filler::FillerConfig>,
    // GPU prefs, captured once so every segment in a session uses the same
    // backend (and so the warm server doesn't restart mid-session).
    gpu: crate::settings::GpuAcceleration,
    gpu_device_index: Option<u32>,
}

/// What the coordinator asks of the engine about one part of a dictation.
trait LiveEngine {
    /// The model's text for `segment`, given the text so far.
    fn transcribe(&mut self, segment: &Segment, so_far: &str) -> Result<String, String>;
    /// Whether the model is given the text so far, and so may echo it.
    fn is_prompted(&self) -> bool;
    /// Whether the voice detector hears a voice in the WAV `path`, written
    /// there first when it is only in memory (`wav`). `None` when the
    /// detector can't tell: it is missing, failed or was too slow.
    fn hears_voice(&mut self, path: &Path, wav: Option<&WavBytes>) -> Option<bool>;
}

/// The app's speech model and voice detector, for one session.
struct SessionEngine {
    core: Core,
    session_id: String,
    context: Option<SegmentContext>,
    /// Found at the first check.
    detector: Option<SileroVad>,
    /// The detector failed once: not asked again in this session, so a
    /// detector that is stuck never holds up more than one phrase.
    detector_failed: bool,
}

impl LiveEngine for SessionEngine {
    fn transcribe(&mut self, segment: &Segment, so_far: &str) -> Result<String, String> {
        transcribe_segment(
            &self.core,
            &self.session_id,
            &mut self.context,
            segment,
            so_far,
        )
    }

    fn is_prompted(&self) -> bool {
        // Parakeet is not prompted with the text so far.
        self.context
            .as_ref()
            .is_some_and(|context| context.engine != crate::models::EngineKind::Parakeet)
    }

    fn hears_voice(&mut self, path: &Path, wav: Option<&WavBytes>) -> Option<bool> {
        if self.detector_failed {
            return None;
        }
        let heard = match crate::dictation::test_voice_detector(&self.core) {
            Some(answer) => answer,
            None => self.speech_in(path, wav),
        };
        match heard {
            Ok(speech) => Some(!speech.is_zero()),
            Err(error) => {
                log::warn!(
                    "Session {}: the voice detector could not check a part of it; going on without it: {error}",
                    self.session_id
                );
                self.detector_failed = true;
                None
            }
        }
    }
}

impl SessionEngine {
    fn speech_in(&mut self, path: &Path, wav: Option<&WavBytes>) -> Result<Duration, String> {
        let detector = match self.detector.take() {
            Some(detector) => detector,
            None => SileroVad::bundled(self.core.host().as_ref())
                .map_err(|error| error.message)?
                .for_live_parts(),
        };
        if let Some(wav) = wav {
            fs::write(path, wav.0.as_slice())
                .map_err(|error| format!("could not write its WAV: {error}"))?;
        }
        let speech = detector.speech(path);
        self.detector = Some(detector);
        speech
    }
}

/// Transcribes `segment` and adds its text to the text so far. `Ok(false)`
/// when it is left out: it holds only a click, a breath or noise, for which
/// the model writes words nobody said ("Thanks for watching!").
///
/// Loudness can't tell a breath from a soft "Thank you.", so the voice
/// detector is asked:
/// - a segment with little sound, or none at the speech level, is asked
///   about first; without a voice it isn't transcribed at all;
/// - any other is asked about only when its text is one the model writes for
///   noise (a voice then keeps it).
///
/// When the detector can't tell, everything is transcribed and kept but a
/// quiet segment's classic words for silence ([`keeps_text`]).
///
/// A segment that ends in words much softer than the rest ([`SoftEnding`])
/// is given to the model with them raised when there is a voice in them.
fn add_segment(
    engine: &mut impl LiveEngine,
    segment: &mut Segment,
    joined: &mut String,
) -> Result<bool, String> {
    let unsure = segment.near_silent || segment.quiet;
    let mut voice = None;
    if unsure {
        voice = engine.hears_voice(&segment.path, segment.wav.as_ref());
        if voice == Some(false) {
            return Ok(false);
        }
    }
    if let Some(ending) = segment.soft_ending.take() {
        if engine.hears_voice(&segment.path, Some(&ending.alone)) == Some(true) {
            segment.wav = Some(ending.raised);
        }
        // The detector's copy; the segment itself is in memory.
        let _ = fs::remove_file(&segment.path);
    }
    let text = engine.transcribe(segment, joined)?;
    if !unsure && !text.trim().is_empty() && crate::voice::is_silence_phrase(&text, true) {
        voice = engine.hears_voice(&segment.path, segment.wav.as_ref());
        if voice == Some(false) {
            return Ok(false);
        }
    }
    if voice != Some(true) && !keeps_text(segment.quiet, &text) {
        return Ok(false);
    }
    // Words the detector heard were said, also when they repeat the ones
    // before ("I told him no, no." "No, no.").
    let droppable = segment.near_silent && voice != Some(true) && engine.is_prompted();
    append_segment(joined, &text, droppable);
    Ok(true)
}

/// Adds what was said in `unheard`, audio that is in no segment, to the
/// text so far. False when the live transcript can't be used any more: there
/// may be words in it that are not in the text. The whole recording is then
/// transcribed.
///
/// A voice in it is transcribed on its own: beside louder speech the model
/// leaves such quiet words out of the whole recording's text. The whole
/// recording decides when nothing was said before it (it then goes through
/// the stop's speech check), when a word may be cut at its end, when the
/// model writes nothing or only its words for silence ("Thank you.") for it,
/// and when the detector can't tell. The model isn't given the text so far:
/// for a word this faint it writes a variation of it ("Please read the
/// book.").
fn add_unheard(engine: &mut impl LiveEngine, unheard: Unheard, joined: &mut String) -> bool {
    let voice = engine.hears_voice(&unheard.path, Some(&unheard.wav));
    let added = match voice {
        Some(false) => true,
        Some(true) if !unheard.goes_on && !joined.is_empty() => {
            let segment = Segment {
                path: unheard.path.clone(),
                wav: Some(unheard.wav),
                written: None,
                near_silent: true,
                quiet: true,
                soft_ending: None,
            };
            match engine.transcribe(&segment, "") {
                Ok(text) if !crate::voice::is_silence_phrase(&text, false) => {
                    let before = joined.len();
                    append_segment(joined, &text, false);
                    joined.len() > before
                }
                _ => false,
            }
        }
        _ => false,
    };
    let _ = fs::remove_file(&unheard.path);
    added
}

fn run_coordinator(
    core: Core,
    session_id: String,
    msg_rx: Receiver<Msg>,
    result_tx: Sender<Result<AssembledTranscript, GaveUp>>,
    in_memory: Arc<AtomicUsize>,
) {
    let host = core.host().clone();
    let engine = SessionEngine {
        core,
        session_id: session_id.clone(),
        context: None,
        detector: None,
        detector_failed: false,
    };
    coordinate(
        engine,
        host.as_ref(),
        &session_id,
        msg_rx,
        result_tx,
        in_memory,
    )
}

fn coordinate(
    mut engine: impl LiveEngine,
    host: &dyn Host,
    session_id: &str,
    msg_rx: Receiver<Msg>,
    result_tx: Sender<Result<AssembledTranscript, GaveUp>>,
    in_memory: Arc<AtomicUsize>,
) {
    // A segment is done: its file goes, and one held in memory makes room.
    let done = |segment: Segment| {
        let _ = fs::remove_file(&segment.path);
        if segment.wav.is_some() {
            in_memory.fetch_sub(1, Ordering::SeqCst);
        }
    };
    // The text so far, each segment appended once as it is transcribed.
    let mut joined = String::new();
    let mut segments: u32 = 0;
    let mut failed = false;

    loop {
        match msg_rx.recv() {
            Ok(Msg::Segment(mut segment)) => {
                // A segment the spill thread writes: wait for its file (on
                // this thread, never the recording worker's).
                if !failed
                    && segment
                        .written
                        .as_ref()
                        .is_some_and(|written| written.recv() != Ok(true))
                {
                    log::warn!(
                        "Could not write an incremental segment for session {}; falling back to full-clip transcription.",
                        session_id
                    );
                    failed = true;
                }
                if !failed {
                    match add_segment(&mut engine, &mut segment, &mut joined) {
                        Ok(added) => {
                            segments += 1;
                            if !added {
                                log::info!(
                                    "Session {}: segment {} holds no voice, only a noise; leaving it out",
                                    session_id,
                                    segments
                                );
                            }
                            emit_partial_transcript(host, session_id, &joined, segments, false);
                        }
                        Err(error) => {
                            log::warn!(
                                "Incremental segment transcription failed for session {}; falling back to full-clip transcription. {}",
                                session_id,
                                error
                            );
                            failed = true;
                        }
                    }
                }
                done(segment);
            }
            Ok(Msg::Unheard(unheard)) => {
                if !failed && !add_unheard(&mut engine, unheard, &mut joined) {
                    log::info!(
                        "Session {session_id}: there may be speech too quiet for the live transcript; the whole recording will be transcribed"
                    );
                    failed = true;
                }
            }
            Ok(Msg::Fail) => failed = true,
            Ok(Msg::Finish) => {
                let result = if failed {
                    Err(GaveUp)
                } else {
                    Ok(AssembledTranscript {
                        text: std::mem::take(&mut joined),
                        segments,
                    })
                };
                let _ = result_tx.send(result);
                break;
            }
            Ok(Msg::Cancel) | Err(_) => break,
        }
    }

    // Session over (finish, cancel, or all senders gone): delete any segment
    // files still queued so nothing is left behind in the temp dir.
    while let Ok(message) = msg_rx.try_recv() {
        if let Msg::Segment(segment) = message {
            done(segment);
        }
    }
}

fn transcribe_segment(
    core: &Core,
    session_id: &str,
    context: &mut Option<SegmentContext>,
    segment: &Segment,
    accumulated: &str,
) -> Result<String, String> {
    if context.is_none() {
        *context = Some(segment_context(
            core.host().as_ref(),
            core.backend(),
            session_id,
        )?);
    }
    let context = context.as_ref().expect("segment context resolved above");
    // Parakeet's sidecar reads a file; Whisper's warm server is sent the
    // bytes (and its whisper-cli fallback writes them out if it runs).
    let wav = match &segment.wav {
        Some(wav) if context.engine == crate::models::EngineKind::Parakeet => {
            fs::write(&segment.path, wav.0.as_slice())
                .map_err(|error| format!("Could not write the segment WAV. {error}"))?;
            None
        }
        // In memory, or already a file (`None`).
        wav => wav.clone(),
    };

    let transcription = core
        .warm_transcriber()
        .transcribe(WhisperRequest {
            engine: context.engine,
            model_id: context.model_id.clone(),
            model_path: context.model_path.clone(),
            wav_path: segment.path.clone(),
            wav,
            language: context.language.clone(),
            translate: context.translate,
            vocabulary_prompt: crate::prompt_budget::prompt_with_context(
                &context.vocabulary_prompt,
                accumulated,
            ),
            filler: context.filler.clone(), // FILLER
            gpu: context.gpu,
            gpu_device_index: context.gpu_device_index,
        })
        .map_err(|error| error.message)?;

    Ok(transcription.text)
}

fn segment_context(
    host: &dyn Host,
    state: &BackendState,
    session_id: &str,
) -> Result<SegmentContext, String> {
    let db = state.db().map_err(|error| error.message)?;
    let settings = db.get_settings().map_err(|error| error.message)?;
    let (model_id, model_path) =
        model_manager::session_model_path(host, &db, session_id).map_err(|error| error.message)?;

    Ok(SegmentContext {
        engine: crate::models::catalog_model(&model_id)
            .map(|model| model.engine)
            .unwrap_or(crate::models::EngineKind::Whisper),
        model_id,
        model_path,
        language: crate::dictation::whisper_language(&settings.language),
        translate: settings.translate_to_english,
        filler: crate::filler::FillerConfig::from_settings(&settings),
        vocabulary_prompt: settings.vocabulary_prompt,
        gpu: settings.gpu_acceleration,
        gpu_device_index: settings.gpu_device_index,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 16_000;
    /// 20 ms chunks at 16 kHz, matching the trim window granularity.
    const CHUNK: usize = 320;
    /// Pause/cap the tests construct segmenters with, independent of the
    /// shipped defaults so the assertions don't drift if those change.
    const TEST_PAUSE_MS: u64 = 1_000;
    const TEST_MAX_MS: u64 = 25_000;

    /// A segmenter with pause-based cutting on, at the test pause/cap.
    fn new_segmenter() -> Segmenter {
        Segmenter::new(RATE, Some(TEST_PAUSE_MS), TEST_MAX_MS)
    }

    fn speech(ms: usize) -> Vec<f32> {
        vec![0.5; RATE as usize * ms / 1_000]
    }

    fn silence(ms: usize) -> Vec<f32> {
        vec![0.0; RATE as usize * ms / 1_000]
    }

    /// Above the silence threshold but below the speech threshold.
    fn quiet(ms: usize) -> Vec<f32> {
        vec![0.02; RATE as usize * ms / 1_000]
    }

    /// Trailing silence included in a finalized segment: the pause threshold
    /// rounded up to the 20 ms chunk that crossed it.
    fn silence_marker_len() -> usize {
        ((RATE as u64 * TEST_PAUSE_MS / 1_000) as usize).div_ceil(CHUNK) * CHUNK
    }

    /// The tail at the stop, which must hold speech.
    fn speech_tail(segmenter: &mut Segmenter) -> Vec<f32> {
        let tail = segmenter.take_tail().expect("a tail");
        assert!(!tail.quiet, "the tail has no speech");
        tail.samples
    }

    /// Feeds samples in 20 ms chunks and collects every finalized segment.
    fn feed(segmenter: &mut Segmenter, samples: &[f32]) -> Vec<Vec<f32>> {
        samples
            .chunks(CHUNK)
            .filter_map(|chunk| segmenter.push_chunk(chunk))
            .collect()
    }

    #[test]
    fn finalizes_on_silence_after_speech() {
        let mut segmenter = new_segmenter();
        let mut audio = speech(1_000);
        // A pause comfortably past the finalize threshold.
        audio.extend(silence(TEST_PAUSE_MS as usize + 400));

        let segments = feed(&mut segmenter, &audio);

        // 1 s of speech plus the trailing-silence marker, rounded up to the
        // chunk that crossed the threshold.
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].len(), 16_000 + silence_marker_len());
        assert!(segmenter.take_tail().is_none());
    }

    #[test]
    fn brief_pause_below_threshold_does_not_split_a_segment() {
        // The punctuation-on-pauses fix: a short hesitation (well under the
        // pause threshold) must NOT finalize a segment, so Whisper sees one
        // continuous phrase and does not punctuate the gap. With the old 350 ms
        // threshold this pause would have cut a segment and planted a sentence
        // break here.
        let mut segmenter = new_segmenter();
        let pause = silence(TEST_PAUSE_MS as usize / 2);
        let mut audio = speech(1_000);
        audio.extend_from_slice(&pause);
        audio.extend(speech(1_000));

        let segments = feed(&mut segmenter, &audio);

        assert!(
            segments.is_empty(),
            "a sub-threshold hesitation must not split the segment"
        );
        // It all flushes as one segment at stop: both speech runs plus the
        // hesitation between them, transcribed together.
        let tail = speech_tail(&mut segmenter);
        assert_eq!(tail.len(), RATE as usize * 2 + pause.len());
    }

    #[test]
    fn pause_disabled_never_cuts_on_silence() {
        // With pause-based cutting off (the user's "disable the pause" setting),
        // even a long silence must not finalize a segment — only the length cap
        // (large here) can.
        let mut segmenter = Segmenter::new(RATE, None, TEST_MAX_MS);
        let mut audio = speech(1_000);
        audio.extend(silence(3_000));

        let segments = feed(&mut segmenter, &audio);

        assert!(
            segments.is_empty(),
            "pause-disabled must not cut on silence"
        );
        let tail = speech_tail(&mut segmenter);
        // The whole thing — speech and the long pause — stays one segment.
        assert_eq!(tail.len(), RATE as usize * 4);
    }

    #[test]
    fn length_cap_still_bounds_segments_when_pause_disabled() {
        // The safety cap is independent of pause cutting: a 2 s cap finalizes a
        // 2 s segment out of 3 s of continuous speech.
        let mut segmenter = Segmenter::new(RATE, None, 2_000);

        let segments = feed(&mut segmenter, &speech(3_000));

        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].len(), RATE as usize * 2);
        let tail = speech_tail(&mut segmenter);
        assert_eq!(tail.len(), RATE as usize);
    }

    #[test]
    fn does_not_finalize_without_speech() {
        let mut segmenter = new_segmenter();
        let mut audio = quiet(2_000);
        audio.extend(silence(1_000));

        let segments = feed(&mut segmenter, &audio);

        assert!(segments.is_empty());
        // What is left is a quiet tail: sound, but no speech.
        let tail = segmenter.take_tail().expect("a tail");
        assert!(tail.quiet);
        assert_eq!(tail.samples.len(), RATE as usize * 3);
        assert!(segmenter.take_tail().is_none());
    }

    #[test]
    fn finalizes_at_hard_cap_during_continuous_speech() {
        let mut segmenter = new_segmenter();

        let segments = feed(&mut segmenter, &speech(27_000));

        assert_eq!(segments.len(), 1);
        // Finalized at the 25 s cap (the first chunk that crosses it).
        assert_eq!(segments[0].len(), RATE as usize * 25);
        // The rest stays buffered as the next segment's start.
        let tail = speech_tail(&mut segmenter);
        assert_eq!(tail.len(), RATE as usize * 2);
    }

    /// Sound that stays between the two loudness levels (soft speech): the
    /// buffer is bounded at the cap, and every sample of it is sent, none
    /// thrown away.
    #[test]
    fn soft_sound_at_the_hard_cap_is_sent_never_discarded() {
        let mut segmenter = new_segmenter();

        let segments = feed(&mut segmenter, &quiet(60_000));

        assert_eq!(segments.len(), 2);
        assert!(segmenter.taken_quiet);
        let tail = segmenter.take_tail().expect("a tail");
        assert!(tail.quiet);
        assert!(tail.samples.len() <= RATE as usize * 25 + CHUNK);
        let sent: usize = segments.iter().map(Vec::len).sum();
        assert_eq!(sent + tail.samples.len(), RATE as usize * 60);
    }

    /// A soft remark, then a think longer than the cap: the remark is sent
    /// when the cap comes. What is left after the cut is silence, which
    /// starts no segment.
    #[test]
    fn a_soft_remark_before_a_long_think_is_sent() {
        let mut segmenter = new_segmenter();
        let mut audio = quiet(1_500);
        audio.extend(silence(27_000));

        let segments = feed(&mut segmenter, &audio);

        assert_eq!(segments.len(), 1);
        let remark = quiet(1_500);
        assert!(segments[0][..remark.len()] == remark[..]);
        assert!(segmenter.take_tail().is_none(), "silence was kept");
    }

    /// The first word after a pause often starts softly ("h", "th", "f"),
    /// below the level that starts a segment: the segment takes the 300 ms
    /// before that point with it, as the saved recording does.
    #[test]
    fn a_segment_starts_with_the_audio_just_before_its_first_loud_chunk() {
        let breath = vec![0.01; RATE as usize * 100 / 1_000];
        let lead = RATE as usize * SEGMENT_LEAD_MS as usize / 1_000;
        let mut segmenter = new_segmenter();
        let mut audio = silence(1_000);
        audio.extend(&breath);
        audio.extend(speech(1_000));
        audio.extend(silence(TEST_PAUSE_MS as usize));

        let segments = feed(&mut segmenter, &audio);
        assert_eq!(segments.len(), 1);
        assert!(segments[0][lead - breath.len()..lead] == breath[..]);
        assert_eq!(segments[0][lead], 0.5);

        // Right after a cut at a pause: the lead is the end of that pause.
        let mut next = breath.clone();
        next.extend(speech(500));
        assert!(feed(&mut segmenter, &next).is_empty());
        let tail = speech_tail(&mut segmenter);
        assert_eq!(tail.len(), lead + RATE as usize / 2);
        assert!(tail[lead - breath.len()..lead] == breath[..]);
        assert_eq!(tail[lead], 0.5);
    }

    #[test]
    fn leading_silence_is_never_accumulated() {
        let mut segmenter = new_segmenter();
        let mut audio = silence(1_000);
        audio.extend(speech(1_000));
        audio.extend(silence(TEST_PAUSE_MS as usize + 400));

        let segments = feed(&mut segmenter, &audio);

        // The leading second of silence is skipped but for the lead-in: the
        // segment is that, the speech and the trailing-silence marker.
        assert_eq!(segments.len(), 1);
        let lead = RATE as usize * SEGMENT_LEAD_MS as usize / 1_000;
        assert_eq!(segments[0].len(), lead + 16_000 + silence_marker_len());
    }

    #[test]
    fn tail_flushes_speech_without_silence_requirement() {
        let mut segmenter = new_segmenter();

        let segments = feed(&mut segmenter, &speech(300));

        assert!(segments.is_empty());
        let tail = speech_tail(&mut segmenter);
        assert_eq!(tail.len(), 4_800);
        // The tail consumed the buffer; a second flush yields nothing.
        assert!(segmenter.take_tail().is_none());
    }

    #[test]
    fn joins_segments_with_single_spaces_dropping_empties() {
        let texts = [" Hello there. ", "", "   ", "Second phrase."];
        assert_eq!(join(&texts), "Hello there. Second phrase.");
        assert_eq!(join(&[]), "");
    }

    /// How segments were joined before: trimmed, with one space between.
    fn old_join(texts: &[&str]) -> String {
        texts
            .iter()
            .map(|text| text.trim())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Segments with real speech, none of them droppable as an echo.
    fn join(texts: &[&str]) -> String {
        join_marked(&texts.iter().map(|text| (*text, false)).collect::<Vec<_>>())
    }

    /// Segments each marked whether its text may be dropped as an echo.
    fn join_marked(texts: &[(&str, bool)]) -> String {
        let mut joined = String::new();
        for (text, echo_droppable) in texts {
            append_segment(&mut joined, text, *echo_droppable);
        }
        joined
    }

    /// Each pattern a segment boundary produced, before and after, on the
    /// same segment texts.
    #[test]
    fn segment_joins_repair_what_a_cut_leaves() {
        let cases: [(&[&str], &str, &str); 5] = [
            // A segment starting with a contraction.
            (
                &["I think they", "'re right."],
                "I think they 're right.",
                "I think they're right.",
            ),
            (
                &["The best in America", "'s history."],
                "The best in America 's history.",
                "The best in America's history.",
            ),
            (
                &["It just doesn", "\u{2019}t work."],
                "It just doesn \u{2019}t work.",
                "It just doesn\u{2019}t work.",
            ),
            // Punctuation alone, or leading a segment.
            (
                &["That was the first part.", ".", "Then the second."],
                "That was the first part. . Then the second.",
                "That was the first part. Then the second.",
            ),
            (
                &["We met on Monday.", ", and then we left."],
                "We met on Monday. , and then we left.",
                "We met on Monday, and then we left.",
            ),
        ];
        for (texts, before, after) in cases {
            assert_eq!(old_join(texts), before);
            assert_eq!(join(texts), after, "{texts:?}");
        }
    }

    /// The owner's repeated tail: near-silent segments that only repeat the
    /// text's last words are dropped.
    #[test]
    fn a_near_silent_echo_of_the_text_is_dropped() {
        let texts = [
            ("Best regards, J. Dyer.", false),
            (", J. Dyer.", true),
            ("J. Dyer.", true),
        ];
        assert_eq!(
            old_join(&texts.map(|(text, _)| text)),
            "Best regards, J. Dyer. , J. Dyer. J. Dyer."
        );
        assert_eq!(join_marked(&texts), "Best regards, J. Dyer.");
    }

    /// Replies that repeat the text's last words are real speech: kept
    /// when the segment had speech, and a one-word reply is kept even when
    /// near-silent (an echo is only dropped at 2 words or more).
    #[test]
    fn a_reply_repeating_the_last_words_is_kept() {
        let cases = [
            (["Is that OK?", "OK."], "Is that OK? OK."),
            (["Did you say no?", "No."], "Did you say no? No."),
            (
                ["Tell them thanks.", "Thanks."],
                "Tell them thanks. Thanks.",
            ),
            (["The total is 1, 2, 3.", "3."], "The total is 1, 2, 3. 3."),
            (
                ["Go to the store.", "The store."],
                "Go to the store. The store.",
            ),
        ];
        for (texts, kept) in cases {
            assert_eq!(join(&texts), kept, "with speech: {texts:?}");
        }
        for (texts, kept) in &cases[..4] {
            assert_eq!(
                join_marked(&[(texts[0], false), (texts[1], true)]),
                *kept,
                "one word, near-silent: {texts:?}"
            );
        }
        // Two words, near-silent, transcribed by Whisper: taken for an
        // echo.
        assert_eq!(
            join_marked(&[("Go to the store.", false), ("The store.", true)]),
            "Go to the store."
        );
    }

    /// A stand-in for the model and the detector. The model writes `text`
    /// for every segment; the detector answers `voice`.
    struct Fake {
        text: &'static str,
        /// What it writes for a quiet segment instead.
        quiet_text: Option<&'static str>,
        voice: Option<bool>,
        prompted: bool,
        transcribed: Arc<AtomicUsize>,
        checked: Arc<AtomicUsize>,
        /// The samples it was given, for each segment held in memory.
        given: Arc<Mutex<Vec<Vec<f32>>>>,
    }

    impl Fake {
        fn new(text: &'static str, voice: Option<bool>) -> Self {
            Self {
                text,
                quiet_text: None,
                voice,
                prompted: true,
                transcribed: Arc::default(),
                checked: Arc::default(),
                given: Arc::default(),
            }
        }

        /// The text after `so_far`, for a segment marked so.
        fn adds(&mut self, near_silent: bool, quiet: bool, so_far: &str) -> String {
            let mut segment = Segment {
                path: PathBuf::new(),
                wav: None,
                written: None,
                near_silent,
                quiet,
                soft_ending: None,
            };
            let mut joined = so_far.to_string();
            add_segment(self, &mut segment, &mut joined).unwrap();
            joined
        }
    }

    impl LiveEngine for Fake {
        fn transcribe(&mut self, segment: &Segment, _: &str) -> Result<String, String> {
            self.transcribed.fetch_add(1, Ordering::SeqCst);
            if let Some(wav) = &segment.wav {
                let reader = hound::WavReader::new(std::io::Cursor::new(&wav.0[..])).unwrap();
                let samples = reader.into_samples::<i16>();
                let samples = samples.map(|s| f32::from(s.unwrap()) / f32::from(i16::MAX));
                self.given.lock().unwrap().push(samples.collect());
            }
            let text = self.quiet_text.filter(|_| segment.quiet);
            Ok(text.unwrap_or(self.text).to_string())
        }

        fn is_prompted(&self) -> bool {
            self.prompted
        }

        fn hears_voice(&mut self, _: &Path, _: Option<&WavBytes>) -> Option<bool> {
            self.checked.fetch_add(1, Ordering::SeqCst);
            self.voice
        }
    }

    /// Only a near-silent segment transcribed by Whisper, which is prompted
    /// with the text so far, may be dropped as an echo; never one from
    /// Parakeet, which gets no prompt.
    #[test]
    fn only_a_near_silent_whisper_segment_may_be_dropped() {
        let so_far = "Best regards, J. Dyer.";
        let twice = "Best regards, J. Dyer. J. Dyer.";
        let mut whisper = Fake::new("J. Dyer.", None);
        assert_eq!(whisper.adds(true, false, so_far), so_far);
        assert_eq!(whisper.adds(false, false, so_far), twice);
        let mut parakeet = Fake::new("J. Dyer.", None);
        parakeet.prompted = false;
        assert_eq!(parakeet.adds(true, false, so_far), twice);
    }

    /// A last phrase that repeats the one before ("I told him no, no." and,
    /// after a pause, "No, no.") was said when the detector hears a voice:
    /// it is no echo of the prompt.
    #[test]
    fn a_repeat_said_after_a_pause_is_not_an_echo() {
        for quiet in [false, true] {
            let mut engine = Fake::new("No, no.", Some(true));
            assert_eq!(
                engine.adds(true, quiet, "I told him no, no."),
                "I told him no, no. No, no."
            );
        }
    }

    /// The owner's "it types words I never said": a stop key, a click or a
    /// breath after a pause is a segment of its own, and the model writes
    /// words for it. Without a voice it is never given to the model.
    #[test]
    fn a_click_after_a_pause_adds_no_words() {
        for text in ["We'll see you next week.", "Thank you.", "Bye!"] {
            for quiet in [false, true] {
                let mut engine = Fake::new(text, Some(false));
                assert_eq!(engine.adds(true, quiet, "Send it."), "Send it.");
                assert_eq!(engine.transcribed.load(Ordering::SeqCst), 0);
            }
        }
        // A longer noise (a chair, a door) that the model takes for its
        // usual words: checked after.
        let mut engine = Fake::new("Thanks for watching!", Some(false));
        assert_eq!(engine.adds(false, false, "Send it."), "Send it.");
    }

    /// Words said softly after a pause are kept, also those the model
    /// writes for silence, when the detector hears a voice.
    #[test]
    fn a_soft_thank_you_after_a_pause_is_kept() {
        for (near_silent, quiet) in [(true, true), (false, true), (true, false), (false, false)] {
            let mut engine = Fake::new("Thank you.", Some(true));
            assert_eq!(
                engine.adds(near_silent, quiet, "Send it."),
                "Send it. Thank you.",
                "near-silent {near_silent}, quiet {quiet}"
            );
        }
    }

    /// A detector that is missing or fails never costs a word that was kept
    /// before it was asked: only a quiet segment's classic words for
    /// silence are left out.
    #[test]
    fn without_the_detector_no_words_are_lost() {
        for (near_silent, quiet) in [(true, true), (false, true), (true, false), (false, false)] {
            let mut engine = Fake::new("Okay.", None);
            let text = engine.adds(near_silent, quiet, "Send it.");
            assert_eq!(text, "Send it. Okay.");
            let mut engine = Fake::new("Thank you.", None);
            let text = engine.adds(near_silent, quiet, "Send it.");
            assert_eq!(text == "Send it. Thank you.", !quiet);
        }
    }

    /// Ordinary speech never waits for the detector.
    #[test]
    fn ordinary_speech_is_not_checked() {
        let mut engine = Fake::new("We ship it on Friday.", Some(false));
        assert_eq!(
            engine.adds(false, false, "Hi."),
            "Hi. We ship it on Friday."
        );
        assert_eq!(engine.checked.load(Ordering::SeqCst), 0);
    }

    /// Feeds `audio` through a session with the stand-in engine; what the
    /// stop collects. No file may be left behind.
    fn session(audio: &[f32], engine: Fake) -> Result<AssembledTranscript, GaveUp> {
        let dir = tempfile::tempdir().unwrap();
        let in_memory: Arc<AtomicUsize> = Arc::default();
        let (mut link, msg_rx) = test_link(dir.path(), "session", RATE, in_memory.clone(), None);
        for chunk in audio.chunks(CHUNK) {
            link.push_chunk(chunk);
        }
        link.finish();
        let (result_tx, result_rx) = bounded(1);
        let test = crate::core::test_core::TestCore::new();
        coordinate(
            engine,
            test.host.as_ref(),
            "session",
            msg_rx,
            result_tx,
            in_memory,
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        result_rx.try_recv().unwrap()
    }

    /// Under the silence level, clearly above the (digitally silent) room.
    fn very_quiet(ms: usize) -> Vec<f32> {
        vec![0.012; RATE as usize * ms / 1_000]
    }

    /// The owner's "it's cutting off the last little bit": a last word too
    /// quiet to start a segment. Beside louder speech the model leaves it
    /// out of the whole recording's text, so it is transcribed on its own.
    /// The same between two phrases.
    #[test]
    fn a_very_quiet_word_after_a_pause_is_transcribed_on_its_own() {
        let pause = TEST_PAUSE_MS as usize + 400;
        let spoken = speech(1_000);
        let at_the_end = [&spoken[..], &silence(pause), &very_quiet(300)].concat();
        let in_the_middle = [&at_the_end[..], &silence(pause), &spoken].concat();
        for (audio, text) in [
            (at_the_end, "Words. Words."),
            (in_the_middle, "Words. Words. Words."),
        ] {
            let result = session(&audio, Fake::new("Words.", Some(true))).unwrap();
            assert_eq!(result.text, text);
            // The model wrote nothing for it, or only its words for silence:
            // the whole recording decides.
            for unsure in ["", "Thank you."] {
                let mut engine = Fake::new("Words.", Some(true));
                engine.quiet_text = Some(unsure);
                assert!(session(&audio, engine).is_err(), "{unsure:?}");
            }
        }
    }

    /// The owner's "it's cutting off the last little bit": a last word said
    /// softly a second after the rest is in the same phrase, where the model
    /// leaves it out. With a voice in it, the model is given the phrase with
    /// its ending as loud as the rest; a breath or a click there is not
    /// raised.
    #[test]
    fn a_soft_word_at_the_end_of_a_phrase_is_raised() {
        let spoken = speech(1_000);
        let word = |level: f32| vec![level; RATE as usize * 300 / 1_000];
        let phrase = |level: f32, pause: usize| {
            [&spoken[..], &silence(pause), &word(level), &silence(100)].concat()
        };
        for (name, audio, voice, last) in [
            ("a soft word", phrase(0.05, 500), Some(true), 0.5),
            (
                "very soft: 24 dB at most",
                phrase(0.01, 500),
                Some(true),
                0.16,
            ),
            ("a breath", phrase(0.05, 500), Some(false), 0.05),
            ("can't tell", phrase(0.05, 500), None, 0.05),
            ("said in one go", phrase(0.05, 200), Some(true), 0.05),
            ("nearly as loud", phrase(0.2, 500), Some(true), 0.2),
        ] {
            let engine = Fake::new("Words.", voice);
            let given = engine.given.clone();
            session(&audio, engine).unwrap();
            let given = given.lock().unwrap();
            assert_eq!(given.len(), 1, "{name}: one run of the model");
            let word_starts = given[0].len() - RATE as usize * 700 / 1_000;
            let middle = RATE as usize * 100 / 1_000;
            let heard = audio::chunk_rms(&given[0][word_starts + middle..][..middle]);
            assert!((heard - last).abs() < 0.01, "{name}: {heard}");
            // The rest is as it was.
            let before = audio::chunk_rms(&given[0][..RATE as usize]);
            assert!((before - 0.5).abs() < 0.01, "{name}: {before}");
        }
    }

    /// Speech under the silence level never starts a segment. Where it can't
    /// be transcribed on its own (nothing came before it, it goes on for
    /// long, or the detector can't tell), the live text is given up for the
    /// whole recording's, unless the detector says that nobody spoke.
    #[test]
    fn speech_too_quiet_for_a_segment_goes_to_the_whole_recording() {
        let pause = TEST_PAUSE_MS as usize + 400;
        let spoken = speech(1_000);
        let remark = very_quiet(900);
        let at_the_end = [&spoken[..], &silence(pause), &remark].concat();
        let in_the_middle = [&at_the_end[..], &silence(pause), &spoken].concat();
        // After a moment of the room, which every recording starts with.
        let at_the_start = [&silence(100)[..], &remark, &silence(pause), &spoken].concat();
        // Words with short gaps: a steady sound is the room's.
        let sentence = [very_quiet(300), silence(200)].concat().repeat(50);
        let for_long = [&spoken[..], &silence(pause), &sentence].concat();
        for (name, audio, alone) in [
            ("end", at_the_end, true),
            ("middle", in_the_middle, true),
            ("start", at_the_start, false),
            ("for long", for_long, false),
        ] {
            let result = session(&audio, Fake::new("Words.", Some(true)));
            assert_eq!(result.is_ok(), alone, "{name}, a voice");
            let result = session(&audio, Fake::new("Words.", None));
            assert!(result.is_err(), "{name}, can't tell");
            let result = session(&audio, Fake::new("Words.", Some(false)));
            assert!(result.is_ok(), "{name}, no voice");
        }
    }

    /// Pauses with nothing in them, a room's steady noise, and the soft
    /// start of a word that its segment holds: nothing to check, so nothing
    /// to wait for.
    #[test]
    fn silence_between_phrases_is_not_checked() {
        let onset = very_quiet(100);
        let spoken = speech(1_000);
        let room = vec![0.006; RATE as usize * 12];
        for pause in [silence(12_000), room] {
            let audio = [&pause[..], &onset, &spoken, &pause, &onset, &spoken, &pause].concat();
            let engine = Fake::new("Words.", Some(true));
            let checked = engine.checked.clone();
            let result = session(&audio, engine).unwrap();
            assert_eq!(result.text, "Words. Words.");
            assert_eq!(checked.load(Ordering::SeqCst), 0);
        }
    }

    /// The segmenter counts each segment's speech: a segment started by a
    /// short noise is near-silent, one with a phrase is not, and the mark
    /// reaches the coordinator with the segment.
    #[test]
    fn a_segment_with_little_speech_is_marked_near_silent() {
        let dir = tempfile::tempdir().unwrap();
        let in_memory = Arc::new(AtomicUsize::new(0));
        let (mut link, msg_rx) = test_link(dir.path(), "near", RATE, in_memory, None);
        let mut audio = speech(200); // a click or a breath
        audio.extend(silence(TEST_PAUSE_MS as usize + 100));
        audio.extend(speech(NEAR_SILENT_SPEECH_MS as usize)); // a phrase
        audio.extend(silence(TEST_PAUSE_MS as usize + 100));
        for chunk in audio.chunks(CHUNK) {
            link.push_chunk(chunk);
        }
        let marks: Vec<bool> = segments_sent(&msg_rx)
            .iter()
            .map(|segment| segment.near_silent)
            .collect();
        assert_eq!(marks, [true, false]);

        // At the cap, the speech is split exactly between the segment cut
        // and the audio that stays: 24.5 s, and 0.5 s after it.
        let mut segmenter = new_segmenter();
        let mut audio = speech(24_500);
        audio.extend(silence(60));
        audio.extend(speech(500));
        assert_eq!(feed(&mut segmenter, &audio).len(), 1);
        assert_eq!(segmenter.taken_speech_ms, 24_500);
        speech_tail(&mut segmenter);
        assert_eq!(segmenter.taken_speech_ms, 500);
    }

    /// A quiet speaker: a reply whose level sits between the silence level
    /// (0.015) and the speech level (0.03), after one louder syllable, is
    /// not near-silent. Counted at the speech level it had 40 ms.
    #[test]
    fn a_soft_reply_is_not_near_silent() {
        let dir = tempfile::tempdir().unwrap();
        let in_memory = Arc::new(AtomicUsize::new(0));
        let (mut link, msg_rx) = test_link(dir.path(), "soft", RATE, in_memory, None);
        let soft = 0.02;
        assert!(SILENCE_RMS_THRESHOLD < soft && soft < AUTO_STOP_SPEECH_RMS);
        let mut audio = speech(40);
        audio.extend(vec![soft; RATE as usize * 700 / 1_000]);
        audio.extend(silence(TEST_PAUSE_MS as usize + 100));
        for chunk in audio.chunks(CHUNK) {
            link.push_chunk(chunk);
        }
        let segments = segments_sent(&msg_rx);
        assert_eq!(segments.len(), 1);
        assert!(!segments[0].near_silent);
        assert_eq!(link.segmenter.taken_speech_ms, 740);
    }

    /// Capture chunks larger than the 20 ms the cut measures in (100 ms
    /// here): the sound is split at the cut by position, so each part
    /// gets exactly its own and the two add up to all of it.
    #[test]
    fn the_cap_cut_splits_the_sound_exactly_with_large_chunks() {
        let chunk = RATE as usize / 10;
        let mut segmenter = Segmenter::new(RATE, Some(TEST_PAUSE_MS), TEST_MAX_MS);
        // 22 s of speech, a 200 ms gap, then speech past the cap to 25.1 s.
        let mut audio = speech(22_000);
        audio.extend(silence(200));
        audio.extend(speech(2_900));
        let cuts: Vec<Vec<f32>> = audio
            .chunks(chunk)
            .filter_map(|part| segmenter.push_chunk(part))
            .collect();
        assert_eq!(cuts.len(), 1);
        // Cut in the middle of the gap.
        assert_eq!(cuts[0].len(), RATE as usize * 22_100 / 1_000);
        assert_eq!(segmenter.taken_speech_ms, 22_000);
        speech_tail(&mut segmenter);
        assert_eq!(segmenter.taken_speech_ms, 2_900);
    }

    /// A "." directly before a letter or digit is part of what follows and
    /// stays, in any segment, the first one too.
    #[test]
    fn a_leading_dot_of_a_number_or_name_stays() {
        assert_eq!(
            join(&["The dose is", ".5 milligrams."]),
            "The dose is .5 milligrams."
        );
        assert_eq!(join(&["We use", ".NET for it."]), "We use .NET for it.");
        assert_eq!(join(&[".NET is fine."]), ".NET is fine.");
        assert_eq!(join(&[". .5 left."]), ".5 left.");
    }

    /// A contraction attaches only to a word, and never when a quote
    /// follows it: that is a quoted letter, not a contraction.
    #[test]
    fn a_contraction_attaches_only_to_a_word() {
        assert_eq!(
            join(&["He wrote", "'S' is for snake."]),
            "He wrote 'S' is for snake."
        );
        assert_eq!(join(&["He said,", "'s fine."]), "He said, 's fine.");
        assert_eq!(join(&["Tom said", "'sup to me."]), "Tom said 'sup to me.");
        assert_eq!(
            join(&["I think they", "'re right."]),
            "I think they're right."
        );
        assert_eq!(join(&["We", "don't know."]), "We don't know.");
        assert_eq!(join(&["We do", "n't know."]), "We don't know.");
    }

    /// A segment that starts with "," or ";" and goes on in lowercase
    /// continues the sentence the one before closed: the period becomes that
    /// mark. An abbreviation keeps its period and takes the mark after it; a
    /// capital starts a new sentence and the period stays. An initial or
    /// "U.S." keeps its period.
    #[test]
    fn a_continued_sentence_takes_its_comma_back() {
        assert_eq!(
            join(&["We met on Monday.", ", and then we left."]),
            "We met on Monday, and then we left."
        );
        assert_eq!(join(&["We met Mrs.", ", Smith."]), "We met Mrs. Smith.");
        assert_eq!(
            join(&["Apples, pears, etc.", ", and so on."]),
            "Apples, pears, etc., and so on."
        );
        assert_eq!(
            join(&["That's all for today.", ", Next, the budget."]),
            "That's all for today. Next, the budget."
        );
        assert_eq!(
            join(&["We meet in Jan.", ", or later."]),
            "We meet in Jan., or later."
        );
        assert_eq!(
            join(&["It rained all Monday.", "; we stayed in."]),
            "It rained all Monday; we stayed in."
        );
        assert_eq!(join(&["Signed, J.", ", Dyer."]), "Signed, J. Dyer.");
        assert_eq!(join(&["We met Mr.", ", Smith."]), "We met Mr. Smith.");
        assert_eq!(
            join(&["Made in the U.S.", ", mostly."]),
            "Made in the U.S. mostly."
        );
        assert_eq!(join(&["Where?", ", there."]), "Where? there.");
    }

    /// The echo check reads only as many words of the text so far as the
    /// segment has, from the end: a join costs O(segment), not
    /// O(transcript).
    #[test]
    fn the_echo_check_reads_only_the_last_words() {
        let joined = "word ".repeat(10_000) + "J. Dyer.";
        let read = std::cell::Cell::new(0);
        let words = joined
            .split_whitespace()
            .rev()
            .inspect(|_| read.set(read.get() + 1));
        assert_eq!(last_comparable_words(words, 2), ["j", "dyer"]);
        assert_eq!(read.get(), 2);
        assert!(is_echo(&joined, "J. Dyer."));
    }

    /// Speech that runs past the cap with a short gap between words just
    /// before it: the segment is cut in that gap, not at the cap in the
    /// middle of the next word, and the word goes whole to the next
    /// segment. Before, the cut was at exactly 25 s.
    #[test]
    fn the_cap_cuts_in_the_gap_between_words_not_inside_one() {
        let mut segmenter = new_segmenter();
        // 24.5 s of speech, a 60 ms gap between two words, then a word
        // running across the 25 s cap to 26 s.
        let mut audio = speech(24_500);
        audio.extend(silence(60));
        let word_starts = audio.len();
        audio.extend(speech(1_440));

        let segments = feed(&mut segmenter, &audio);

        assert_eq!(segments.len(), 1);
        let cut = segments[0].len();
        assert!(
            (RATE as usize * 24_500 / 1_000..=word_starts).contains(&cut),
            "cut at sample {cut}, not in the gap"
        );
        assert!(cut < RATE as usize * 25, "cut at the cap, inside the word");
        // The whole word is the next segment's start, which knows it
        // holds speech.
        let tail = speech_tail(&mut segmenter);
        assert_eq!(cut + tail.len(), audio.len());
        assert!(tail[word_starts - cut..].iter().all(|&s| s == 0.5));
    }

    /// The quiet point is searched for only in the last 3 s: a gap earlier
    /// than that is never chosen, so a segment stays near the cap.
    #[test]
    fn the_cap_cut_looks_back_only_three_seconds() {
        let mut segmenter = Segmenter::new(RATE, None, TEST_MAX_MS);
        let mut audio = speech(20_000);
        audio.extend(silence(100));
        audio.extend(speech(6_000));

        let segments = feed(&mut segmenter, &audio);

        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].len(), RATE as usize * 25);
    }

    #[test]
    fn quietest_cut_finds_the_gap_and_ties_keep_the_end() {
        let rate = 48_000;
        let mut samples = vec![0.4; rate as usize * 10];
        let gap = rate as usize * 9;
        samples[gap..gap + rate as usize / 20].fill(0.0);
        let cut = quietest_cut(&samples, rate);
        assert!((gap..gap + rate as usize / 20).contains(&cut), "{cut}");

        let flat = vec![0.4; rate as usize * 10];
        assert_eq!(quietest_cut(&flat, rate), flat.len());
    }

    /// A stop closure (the silence before a "p" or "t", 60 ms here, inside
    /// a word) near the cap and a longer gap between words (120 ms) before
    /// it: the cut lands in the gap, not in the word.
    #[test]
    fn the_cap_cut_prefers_a_word_gap_to_a_closure() {
        let mut samples = speech(25_000);
        let gap = RATE as usize * 23_000 / 1_000;
        samples[gap..gap + RATE as usize * 120 / 1_000].fill(0.0);
        let closure = RATE as usize * 24_700 / 1_000;
        samples[closure..closure + RATE as usize * 60 / 1_000].fill(0.0);
        let cut = quietest_cut(&samples, RATE);
        assert!(
            (gap..gap + RATE as usize * 120 / 1_000).contains(&cut),
            "cut at {cut}, not in the gap at {gap}"
        );
    }

    /// In a noisy room nothing is below the silence level: the quietest
    /// whole 20 ms window wins. The last candidate is a whole window too,
    /// so 10 ms of quieter audio at the very end does not win by being
    /// measured alone.
    #[test]
    fn the_cap_cut_compares_whole_windows_only() {
        let mut samples = vec![0.4; RATE as usize * 25];
        let dip = RATE as usize * 23_500 / 1_000;
        samples[dip..dip + RATE as usize * 20 / 1_000].fill(0.03);
        let end = samples.len() - RATE as usize * 10 / 1_000;
        samples[end..].fill(0.02);
        let cut = quietest_cut(&samples, RATE);
        assert!(
            (dip..=dip + RATE as usize * 20 / 1_000).contains(&cut),
            "cut at {cut}, not in the dip at {dip}"
        );
    }

    #[test]
    fn partial_transcripts_go_to_the_host_with_todays_payload() {
        let fixture = crate::dictation_state::test_parts::Fixture::new();

        emit_partial_transcript(fixture.host.as_ref(), "session-1", "Hello", 1, false);
        emit_partial_transcript(fixture.host.as_ref(), "session-1", "Hello there", 2, true);

        assert_eq!(
            fixture.sent(),
            [
                (
                    PARTIAL_TRANSCRIPT_EVENT,
                    serde_json::json!({
                        "sessionId": "session-1",
                        "text": "Hello",
                        "segments": 1,
                        "finalized": false,
                    })
                ),
                (
                    PARTIAL_TRANSCRIPT_EVENT,
                    serde_json::json!({
                        "sessionId": "session-1",
                        "text": "Hello there",
                        "segments": 2,
                        "finalized": true,
                    })
                ),
            ]
        );
    }

    /// A live segment goes to the coordinator as WAV bytes, with no file in
    /// the temp folder, and the bytes are those the segment's file had: the
    /// same samples, resampled and padded as before, so Whisper hears the
    /// same audio.
    #[test]
    fn a_segment_is_sent_from_memory_with_the_file_s_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let rate = 48_000;
        let (msg_tx, msg_rx) = unbounded::<Msg>();
        let mut link = WorkerLink::new(
            "memory",
            dir.path().to_path_buf(),
            msg_tx,
            Segmenter::new(rate, Some(TEST_PAUSE_MS), TEST_MAX_MS),
            Arc::default(),
        );
        let samples: Vec<f32> = (0..rate as usize * 2)
            .map(|index| 0.5 * (index as f32 * 0.05).sin())
            .collect();
        link.send_segment(samples.clone(), false);
        let Ok(Msg::Segment(segment)) = msg_rx.try_recv() else {
            panic!("no segment sent");
        };
        assert_eq!(
            fs::read_dir(dir.path()).unwrap().count(),
            0,
            "a segment file was written"
        );
        let mut expected = audio::normalize_to_whisper_wav_samples(samples, rate);
        let pad = (audio::TARGET_SAMPLE_RATE as u64 * SEGMENT_TAIL_PAD_MS / 1_000) as usize;
        expected.extend(std::iter::repeat_n(0.0, pad));
        let file = dir.path().join("expected.wav");
        audio::write_wav(&file, &expected).unwrap();
        assert!(
            *segment.wav.unwrap().0 == fs::read(&file).unwrap(),
            "the segment's bytes differ from its file's"
        );
        assert_eq!(segment.path, dir.path().join("memory-segment-0.wav"));
    }

    /// A link for tests, its spill thread held at `gate` while it is held.
    fn test_link(
        dir: &std::path::Path,
        session: &str,
        rate: u32,
        in_memory: Arc<AtomicUsize>,
        gate: Option<Arc<Mutex<()>>>,
    ) -> (WorkerLink, Receiver<Msg>) {
        let (msg_tx, msg_rx) = unbounded::<Msg>();
        let mut link = WorkerLink::new(
            session,
            dir.to_path_buf(),
            msg_tx,
            Segmenter::new(rate, Some(TEST_PAUSE_MS), TEST_MAX_MS),
            in_memory,
        );
        link.spill_gate = gate;
        (link, msg_rx)
    }

    /// Sends a segment, then waits until the spill thread (if it has
    /// one queued) has taken it, so the queue's count is exact.
    fn send_and_hand_over(link: &mut WorkerLink, samples: &[f32]) {
        link.send_segment(samples.to_vec(), false);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while link.spill.as_ref().is_some_and(|jobs| !jobs.is_empty()) {
            assert!(
                std::time::Instant::now() < deadline,
                "the spill thread never took it"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn segments_sent(msg_rx: &Receiver<Msg>) -> Vec<Segment> {
        msg_rx
            .try_iter()
            .map(|message| match message {
                Msg::Segment(segment) => segment,
                other => panic!("{other:?}"),
            })
            .collect()
    }

    /// The owner's "it cuts off the end": a phrase, a pause that finalizes
    /// it, then a last phrase said more softly (trailing off, turned away
    /// from the microphone), and the stop. That last phrase is sound (over
    /// [`SILENCE_RMS_THRESHOLD`]) but never reaches the speech level
    /// ([`AUTO_STOP_SPEECH_RMS`]). It must still go to the coordinator:
    /// the text so far is not empty, so nothing falls back to the full
    /// recording, and a tail dropped here is lost from the transcript.
    #[test]
    fn a_soft_last_phrase_after_a_pause_is_still_transcribed() {
        let dir = tempfile::tempdir().unwrap();
        let in_memory = Arc::new(AtomicUsize::new(0));
        let (mut link, msg_rx) = test_link(dir.path(), "soft-end", RATE, in_memory, None);
        let mut audio = speech(1_000);
        audio.extend(silence(TEST_PAUSE_MS as usize + 400));
        audio.extend(quiet(600));
        for chunk in audio.chunks(CHUNK) {
            link.push_chunk(chunk);
        }
        link.finish();

        let messages: Vec<Msg> = msg_rx.try_iter().collect();
        assert!(matches!(messages.last(), Some(Msg::Finish)), "{messages:?}");
        let segments: Vec<&Segment> = messages
            .iter()
            .filter_map(|message| match message {
                Msg::Segment(segment) => Some(segment),
                _ => None,
            })
            .collect();
        assert_eq!(segments.len(), 2, "the soft last phrase was dropped");
        let pad = (audio::TARGET_SAMPLE_RATE as u64 * SEGMENT_TAIL_PAD_MS / 1_000) as usize;
        let wav = segments[1].wav.as_ref().expect("held in memory");
        let samples = (wav.0.len() - 44) / 2;
        // The phrase, and the lead-in before it.
        assert_eq!(
            samples,
            RATE as usize * (600 + SEGMENT_LEAD_MS as usize) / 1_000 + pad
        );
        assert!(!segments[0].quiet);
        assert!(segments[1].quiet);
    }

    /// A recording with no speech-level sound at all sends no segment: the
    /// coordinator has no text, and the stop transcribes the whole
    /// recording after its speech check, as before.
    #[test]
    fn a_quiet_alone_is_left_to_the_whole_recording() {
        let dir = tempfile::tempdir().unwrap();
        let in_memory = Arc::new(AtomicUsize::new(0));
        let (mut link, msg_rx) = test_link(dir.path(), "quiet-only", RATE, in_memory, None);
        for chunk in quiet(800).chunks(CHUNK) {
            link.push_chunk(chunk);
        }
        link.finish();

        let messages: Vec<Msg> = msg_rx.try_iter().collect();
        assert!(matches!(messages.as_slice(), [Msg::Finish]), "{messages:?}");
    }

    /// A quiet segment's text is kept unless it is only the model's classic
    /// words for silence; any other segment's text is always kept.
    #[test]
    fn a_quiet_segment_drops_only_the_words_for_silence() {
        assert!(keeps_text(true, "Talk soon."));
        assert!(keeps_text(true, "Thanks."));
        assert!(keeps_text(true, "Okay."));
        assert!(!keeps_text(true, "Thank you."));
        assert!(!keeps_text(true, " you"));
        assert!(!keeps_text(true, ""));
        assert!(keeps_text(false, "Thank you."));
    }

    /// Transcription slower than speech: at most `SEGMENTS_IN_MEMORY`
    /// segments are held in memory at once; the next ones go to files with
    /// the same bytes, written by the spill thread, and a segment the
    /// coordinator is done with makes room in memory again. No segment is
    /// lost, and none is left on disk when the session ends with segments
    /// still queued.
    #[test]
    fn segments_past_the_memory_bound_go_to_files() {
        let dir = tempfile::tempdir().unwrap();
        let rate = 16_000;
        let in_memory = Arc::new(AtomicUsize::new(0));
        let (mut link, msg_rx) = test_link(dir.path(), "bound", rate, in_memory.clone(), None);
        let samples: Vec<f32> = (0..rate as usize)
            .map(|index| 0.5 * (index as f32 * 0.05).sin())
            .collect();
        // Five segments while none is transcribed.
        for _ in 0..5 {
            send_and_hand_over(&mut link, &samples);
        }
        let segments = segments_sent(&msg_rx);
        assert_eq!(segments.len(), 5);
        let held = segments.iter().filter(|s| s.wav.is_some()).count();
        assert_eq!(held, SEGMENTS_IN_MEMORY);
        assert_eq!(in_memory.load(Ordering::SeqCst), SEGMENTS_IN_MEMORY);
        let in_memory_bytes = segments[0].wav.clone().unwrap().0;
        for (index, segment) in segments.iter().enumerate() {
            match &segment.wav {
                Some(_) => assert!(index < SEGMENTS_IN_MEMORY, "segment {index}"),
                None => {
                    let written = segment.written.as_ref().unwrap().recv();
                    assert_eq!(written, Ok(true), "segment {index}");
                    assert_eq!(
                        fs::read(&segment.path).unwrap(),
                        *in_memory_bytes,
                        "segment {index}'s file"
                    );
                }
            }
        }

        // The session is cancelled with them all still queued: the
        // coordinator gives the count back and deletes every file.
        let (queue_tx, queue_rx) = unbounded::<Msg>();
        queue_tx.send(Msg::Cancel).unwrap();
        for segment in segments {
            queue_tx.send(Msg::Segment(segment)).unwrap();
        }
        let core = crate::core::test_core::TestCore::new();
        let (result_tx, _result_rx) = bounded(1);
        run_coordinator(
            core.core.clone(),
            "bound".into(),
            queue_rx,
            result_tx,
            in_memory.clone(),
        );
        assert_eq!(in_memory.load(Ordering::SeqCst), 0);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);

        // Room again: the next segment is held in memory.
        link.send_segment(samples, false);
        let Ok(Msg::Segment(segment)) = msg_rx.try_recv() else {
            panic!("no segment sent");
        };
        assert!(segment.wav.is_some());
    }

    /// A disk that stops answering while transcription is behind: the
    /// recording worker never waits for it. With 2 segments in memory, one
    /// held by the stuck spill thread and 2 queued for it, the next
    /// segment gives the live transcript up (`Fail`: the whole recording is
    /// transcribed from its WAV at the stop) instead of waiting or holding
    /// more. When the disk answers, the queued files are written, and one
    /// whose segment was dropped meanwhile (the coordinator gone) is
    /// deleted once written: nothing is left behind.
    #[test]
    fn a_frozen_disk_never_holds_the_recording_worker_up() {
        let dir = tempfile::tempdir().unwrap();
        let rate = 16_000;
        let gate = Arc::new(Mutex::new(()));
        let held = gate.lock().unwrap();
        let in_memory = Arc::new(AtomicUsize::new(0));
        let (mut link, msg_rx) = test_link(
            dir.path(),
            "frozen",
            rate,
            in_memory.clone(),
            Some(gate.clone()),
        );
        let samples: Vec<f32> = (0..rate as usize)
            .map(|index| 0.5 * (index as f32 * 0.05).sin())
            .collect();
        // 2 in memory, 1 taken by the spill thread (stuck at the gate),
        // 2 queued for it: all sent while the disk is frozen.
        for _ in 0..SEGMENTS_IN_MEMORY + 1 {
            send_and_hand_over(&mut link, &samples);
        }
        for _ in 0..SPILL_QUEUE {
            link.send_segment(samples.clone(), false);
        }
        assert!(!link.failed);
        // One more: the worker does not wait, the live transcript is
        // given up.
        link.send_segment(samples.clone(), false);
        assert!(link.failed);
        let messages: Vec<Msg> = msg_rx.try_iter().collect();
        assert!(matches!(messages.last(), Some(Msg::Fail)), "{messages:?}");
        let mut segments: Vec<Segment> = messages
            .into_iter()
            .filter_map(|message| match message {
                Msg::Segment(segment) => Some(segment),
                _ => None,
            })
            .collect();
        assert_eq!(segments.len(), SEGMENTS_IN_MEMORY + 1 + SPILL_QUEUE);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);

        // The first queued one is dropped before its file is written.
        let dropped = segments.remove(SEGMENTS_IN_MEMORY + 1);
        let dropped_path = dropped.path.clone();
        drop(dropped);
        drop(held);
        for segment in &segments[SEGMENTS_IN_MEMORY..] {
            assert_eq!(segment.written.as_ref().unwrap().recv(), Ok(true));
            assert!(segment.path.exists());
        }
        // Written in order: the dropped one was handled before the last.
        assert!(!dropped_path.exists(), "a dropped segment's file was left");
        assert_eq!(in_memory.load(Ordering::SeqCst), SEGMENTS_IN_MEMORY);
    }

    /// A request with the WAV in memory and no file: whisper-cli, which
    /// reads a file, gets the bytes written to the request's path first.
    #[test]
    fn the_whisper_cli_fallback_gets_the_segment_as_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("segment.wav");
        let model = dir.path().join("model.bin");
        fs::write(&model, b"not a model").unwrap();
        let bytes = audio::wav_bytes(&[0.1; 1_600]).unwrap();
        let request = WhisperRequest {
            engine: crate::models::EngineKind::Whisper,
            model_id: "tiny.en".into(),
            model_path: model,
            wav_path: wav.clone(),
            wav: Some(WavBytes(bytes.clone().into())),
            language: "en".into(),
            translate: false,
            vocabulary_prompt: String::new(),
            filler: None,
            gpu: crate::settings::GpuAcceleration::Off,
            gpu_device_index: None,
        };
        assert!(request.has_audio());
        let root = dir.path();
        let host = crate::host::RecordingHost::new(
            crate::paths::Paths::from_parts(
                root.join("data"),
                root.join("cache"),
                root.join("logs"),
                None,
                None,
            ),
            crate::host::Flavor::Stable,
        );
        // No whisper-cli in tests: it fails after the file is there.
        let _ = crate::whisper::transcribe(&host, request);
        assert_eq!(fs::read(&wav).unwrap(), bytes);
    }
}
