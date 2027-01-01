//! What dictation tells all-day listening: which recordings began, ended, and
//! were saved or not.
//!
//! The calls are at the places where it happens, not on the events for the
//! windows: a recording that fails, one that is discarded before its turn and
//! one that is discarded as Scribe closes send none. They only write the
//! report down and put it in line, so they cost a dictation nothing and may
//! be made with any lock held. While nobody listens they do nothing at all.
//!
//! **The name of a recording** is its session id with the time it began. The
//! engine keeps that name over a crash, when nothing here is left: the time
//! then finds the dictation in History, if it got there.

use std::{
    collections::VecDeque,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use chrono::{DateTime, Local, Utc};
use crossbeam_channel::{unbounded, Receiver, Sender};
use scribe_ambient::audio::Time;

use crate::{
    audio::RecordingResult,
    transcript::{RecordingTimes, Transcript},
};

/// How many recordings are remembered. The engine asks about one again when
/// it could not store what became of it, which it does within a minute.
const REMEMBERED: usize = 64;
/// A recording that ended this long ago and was neither saved nor given up
/// never will be: what was said must not be held back for good. The longest
/// a transcription may take is half an hour, twice.
const GIVEN_UP: Duration = Duration::from_secs(2 * 60 * 60);

/// For the engine, in the order it happened. `session` is the name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Report {
    Began {
        session: String,
        at: Time,
    },
    Ended {
        session: String,
        at: Time,
    },
    /// Ask what became of it.
    Settled {
        session: String,
    },
}

/// What is known of a recording.
#[derive(Debug, Clone)]
pub(crate) enum Known {
    Underway,
    /// Its transcript has this id. Whether History has it is for History to
    /// say: with History off, or after a failed save, it has not.
    Saved {
        transcript_id: String,
        times: RecordingTimes,
        pasted_audio: bool,
    },
    Gone,
    /// Not from this run: History has it when one began then.
    Before {
        started_at: String,
    },
}

/// Lives in the backend, whether or not anybody listens.
#[derive(Default)]
pub struct Reports(Mutex<Book>);

#[derive(Default)]
struct Book {
    /// `None` while nobody listens.
    out: Option<Sender<Report>>,
    /// Counts who listened.
    connection: u64,
    recordings: VecDeque<Recording>,
}

struct Recording {
    id: String,
    session: String,
    ended: Option<Instant>,
    pasted_audio: bool,
    became: Known,
}

impl Reports {
    /// From now on every recording is reported here. The number is for
    /// [`Self::disconnect_from`].
    pub(crate) fn connect(&self) -> (u64, Receiver<Report>) {
        let (out, reports) = unbounded();
        let mut book = self.book();
        *book = Book {
            out: Some(out),
            connection: book.connection + 1,
            recordings: VecDeque::new(),
        };
        (book.connection, reports)
    }

    /// Ends that one, and leaves another that took its place alone.
    pub(crate) fn disconnect_from(&self, connection: u64) {
        let mut book = self.book();
        if book.connection == connection {
            book.out = None;
        }
    }

    pub(crate) fn disconnect(&self) {
        self.book().out = None;
    }

    #[cfg(test)]
    pub(crate) fn listened_to(&self) -> bool {
        self.book().out.is_some()
    }

    /// A dictation, a note or the instruction for a transform is recorded.
    pub(crate) fn began(&self, id: &str, at: DateTime<Utc>) {
        let mut book = self.book();
        if book.out.is_none() {
            return;
        }
        let session = format!("{id}@{}", at.to_rfc3339());
        book.remember(Recording {
            id: id.to_string(),
            session: session.clone(),
            ended: None,
            pasted_audio: false,
            became: Known::Underway,
        });
        book.report(Report::Began {
            session,
            at: time(at),
        });
    }

    /// Its recording is over, however it ended.
    pub(crate) fn ended(&self, id: &str, at: DateTime<Utc>) {
        let mut book = self.book();
        let Some(recording) = book.recording(id) else {
            return;
        };
        recording.ended = Some(Instant::now());
        let session = recording.session.clone();
        book.report(Report::Ended {
            session,
            at: time(at),
        });
    }

    /// The app in front took it as sound.
    pub(crate) fn pasted_audio(&self, id: &str) {
        if let Some(recording) = self.book().recording(id) {
            recording.pasted_audio = true;
        }
    }

    /// There will be no text for it. Also said of one that is not reported (a
    /// test clip, or one that began before listening opened).
    pub(crate) fn gone(&self, id: &str) {
        let mut book = self.book();
        let Some(recording) = book.recording(id) else {
            return;
        };
        recording.became = Known::Gone;
        let session = recording.session.clone();
        book.report(Report::Settled { session });
    }

    /// Its text was handed to History. Also for a recording that was never
    /// reported: "Transcribe anyway" works under a session of its own.
    pub(crate) fn saved(&self, recording: &RecordingResult, transcript: &Transcript) {
        let mut book = self.book();
        if book.out.is_none() {
            return;
        }
        let id = &recording.session_id;
        if book.recording(id).is_none() {
            book.remember(Recording {
                id: id.clone(),
                session: id.clone(),
                ended: Some(Instant::now()),
                pasted_audio: false,
                became: Known::Underway,
            });
        }
        let Some(known) = book.recording(id) else {
            return;
        };
        known.became = Known::Saved {
            transcript_id: transcript.id.clone(),
            times: times(recording),
            pasted_audio: known.pasted_audio,
        };
        let session = known.session.clone();
        book.report(Report::Settled { session });
    }

    /// What became of the recording with this name.
    pub(crate) fn known(&self, session: &str) -> Known {
        let book = self.book();
        let found = book.recordings.iter().find(|r| r.session == session);
        match found {
            Some(recording) => match (&recording.became, recording.ended) {
                (Known::Underway, Some(at)) if at.elapsed() >= GIVEN_UP => Known::Gone,
                (became, _) => became.clone(),
            },
            None => match session.split_once('@') {
                Some((_, started_at)) => Known::Before {
                    started_at: started_at.to_string(),
                },
                None => Known::Gone,
            },
        }
    }

    fn book(&self) -> MutexGuard<'_, Book> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Book {
    fn report(&self, report: Report) {
        if let Some(out) = &self.out {
            let _ = out.send(report);
        }
    }

    fn recording(&mut self, id: &str) -> Option<&mut Recording> {
        self.out.as_ref()?;
        self.recordings.iter_mut().find(|r| r.id == id)
    }

    fn remember(&mut self, recording: Recording) {
        self.recordings.push_back(recording);
        if self.recordings.len() > REMEMBERED {
            self.recordings.pop_front();
        }
    }
}

/// When it was said. Without times (the PC's clock was set meanwhile, or it
/// was kept by an old version) its length says when it ended: a recording
/// that is transcribed hours later ended long ago.
fn times(recording: &RecordingResult) -> RecordingTimes {
    recording.times.unwrap_or_else(|| {
        let from = recording.started_at;
        let length = i64::try_from(recording.duration_ms).unwrap_or(0);
        RecordingTimes {
            started_at: from,
            stopped_at: from + chrono::Duration::milliseconds(length),
            utc_offset_minutes: from.with_timezone(&Local).offset().local_minus_utc() / 60,
        }
    })
}

fn time(at: DateTime<Utc>) -> Time {
    Time(at.timestamp_micros())
}
