//! Listening all day: opens the microphone, turns its sound into saved
//! phrases, and accounts for every stretch it did not hear.
//!
//! [`Listener`] has no thread and no clock of its own: it does something only
//! when one of its methods is called, at the time its [`Clock`] says. So a
//! test runs a whole day in seconds. [`crate::Service`] runs it for real.
//!
//! **Gaps.** From the moment a listener is made, every moment is either
//! listened to or in a [`Gap`] with a reason. At most one gap is open at a
//! time; it closes when sound arrives, or when another reason takes over.
//!
//! **Times.** The microphone's own clock isn't exact, so a sample's time is
//! not simply the start plus its number: that would be seconds off by the
//! evening. Every second the times at which sound arrived are compared with
//! its count, and the earliest one tells where the stream really is (sound
//! can arrive late, never early). A phrase keeps the time it began with, so
//! its length is exact, and none begins before the last one ended.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use crate::{
    cutter::{Cut, Cutter, Rules},
    detector::Scorer,
    disk::{can_write, Disk, Space},
    input::{sink, Input, Message, Source},
    phrase::{Phrase, Saver},
    resample::Resampler,
    time::{samples_to_micros, Clock, Now, Time},
    RATE,
};

/// Why a stretch of time was not heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Reason {
    /// The user has it turned off.
    Off,
    /// The user paused it.
    Paused,
    /// Scribe paused it: the PC is locked, nobody is there, or a call.
    Away,
    /// Scribe was not running.
    NotRunning,
    /// The PC slept.
    Asleep,
    /// No microphone, or it stopped working.
    NoMicrophone,
    /// The system says the microphone is muted, and only digital silence
    /// came from it.
    Muted,
    /// Only digital silence came from the microphone, and the system doesn't
    /// say why: a switch on the microphone itself, or one that sends nothing
    /// while the room is quiet.
    NoSound,
    /// Sound was lost between the microphone and Scribe.
    Lost,
    /// A phrase could not be written.
    NotSaved,
    /// Less than 1 GB is free.
    DiskFull,
}

/// A stretch of time that was not heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    pub start: Time,
    pub end: Time,
    pub reason: Reason,
}

/// What the microphone is really doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Asked to listen, and no sound has arrived yet.
    Starting,
    Listening,
    /// Not hearing anything since `since`.
    NotHearing {
        reason: Reason,
        since: Time,
    },
}

/// What a listener tells its caller, in the order it happened.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A phrase is on disk, whole.
    Phrase(Phrase),
    /// A stretch that was not heard is over.
    Gap(Gap),
    State(State),
    /// It should be listening and hasn't been able to for a minute: time to
    /// tell the user. Once per trouble.
    StillNotHearing(Reason),
    /// Everything up to here was heard or is in a gap. Told once a minute
    /// while nobody speaks; the caller stores it, and gives it to
    /// [`Listener::new`] after a crash.
    HeardUntil(Time),
    /// The room on the disk changed level. A phrase saved while it is
    /// [`Space::TextOnly`] should lose its sound once it has its text.
    Space(Space),
}

/// Waits between two tries to open the microphone; the last one repeats.
const RETRY_AFTER: [Duration; 5] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(30),
];
const NOTIFY_AFTER: Duration = Duration::from_secs(60);
/// Sound for this long means the trouble is over: the next one starts its
/// tries and its notice afresh. A plug with a loose contact doesn't get there.
const SETTLED_AFTER: Duration = Duration::from_secs(10);
/// An open microphone that delivers nothing for this long has failed
/// (`mic_check.rs` in scribe-core uses the same).
const STALLED_AFTER: Duration = Duration::from_secs(3);
/// A sample this close to zero is digital silence: no real microphone is so
/// quiet (`mic_check.rs` in scribe-core uses the same).
pub(crate) const DIGITAL_SILENCE: f32 = 1e-6;
/// Digital silence for this long is a mute when the system says so, and a gap
/// without one.
const MUTED_AFTER: Duration = Duration::from_secs(1);
const NO_SOUND_AFTER: Duration = Duration::from_secs(10);
const MUTE_CHECK: Duration = Duration::from_secs(1);
const SPACE_CHECK: Duration = Duration::from_secs(30);
const TELL_HEARD: Duration = Duration::from_secs(60);
/// A program that didn't run for this long was asleep with the PC.
const SLEPT: Duration = Duration::from_secs(10);
/// A PC that has been awake this long after it said it goes to sleep stayed
/// awake, or woke without saying so. The time it slept does not count: just
/// woken it may be locked, which is told a moment later.
const AWAKE_AFTER: Duration = Duration::from_secs(60);
/// Sound this many microseconds later than its count says means some was
/// lost.
const LOST: i64 = 500_000;
/// The time of day was set when it moved this many microseconds on its own.
const CLOCK_SET: i64 = 2_000_000;

pub struct Listener {
    input: Box<dyn Input>,
    scorer: Box<dyn Scorer>,
    disk: Arc<dyn Disk>,
    clock: Arc<dyn Clock>,
    rules: Rules,
    folder: PathBuf,
    wanted: bool,
    /// The PC said it goes to sleep. Awake since this moment of the steady
    /// clock, as far as this program ran.
    asleep: Option<Duration>,
    stream: Option<Stream>,
    /// The open gap. None only while sound arrives.
    gap: Option<(Reason, Time)>,
    state: State,
    trouble: Option<Trouble>,
    space: Space,
    space_checked: Option<Duration>,
    mute_checked: Duration,
    told_heard: Duration,
    /// When it last finished doing something.
    rested: Duration,
    events: Vec<Event>,
}

/// Something that keeps it from listening, and the tries to get out of it.
struct Trouble {
    since: Duration,
    tries: usize,
    next: Option<Duration>,
    notified: bool,
    /// The disk has to take a file before the microphone opens again.
    disk: bool,
}

/// An open microphone.
struct Stream {
    /// Dropping it closes the microphone; what had arrived is taken after.
    open: Option<Box<dyn Send>>,
    source: Source,
    rate: u32,
    /// When it was opened, or its last sound was heard.
    active: Duration,
    hearing: Option<Hearing>,
}

/// The sound of one open microphone.
struct Hearing {
    resampler: Resampler,
    cutter: Cutter,
    saver: Saver,
    rate: u32,
    since: Duration,
    /// Samples that came in, at the microphone's rate.
    taken: u64,
    /// When the stream's first sample was heard, corrected as it goes on: by
    /// the steady clock, and what to add for the time of day.
    base: i64,
    to_time: i64,
    /// The earliest base in this second, and the sample the second ends at.
    earliest: i64,
    second_ends: u64,
    /// The input sample digital silence began at.
    silent_from: Option<u64>,
    converted: Vec<f32>,
    cuts: Vec<Cut>,
}

impl Listener {
    /// Doesn't open anything. `folder` is where all-day listening keeps its
    /// data; phrases go below its `audio` folder.
    ///
    /// `heard_until` is the last moment the caller knows was accounted for
    /// (the last phrase, gap or [`Event::HeardUntil`] it stored), so that the
    /// time in between becomes a gap too.
    pub fn new(
        folder: &Path,
        rules: Rules,
        scorer: Box<dyn Scorer>,
        input: Box<dyn Input>,
        disk: Arc<dyn Disk>,
        clock: Arc<dyn Clock>,
        heard_until: Option<Time>,
    ) -> Self {
        let now = clock.now();
        let (reason, since) = match heard_until {
            Some(since) => (Reason::NotRunning, since),
            None => (Reason::Off, now.time),
        };
        Self {
            input,
            scorer,
            disk,
            clock,
            rules,
            folder: folder.to_path_buf(),
            wanted: false,
            asleep: None,
            stream: None,
            gap: Some((reason, since)),
            state: State::NotHearing { reason, since },
            trouble: None,
            space: Space::Enough,
            space_checked: None,
            mute_checked: now.steady,
            told_heard: now.steady,
            rested: now.steady,
            events: Vec::new(),
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// What happened since the last call.
    pub fn events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// Opens the microphone and listens until [`Listener::stop`]. While the
    /// PC goes to sleep, or is just waking, [`Listener::wake`] opens it.
    pub fn start(&mut self) {
        if !self.wanted {
            self.wanted = true;
            self.trouble = None;
            match self.asleep {
                Some(_) => self.not_heard(Reason::Asleep, None),
                None => self.open(),
            }
        }
        self.rest();
    }

    /// Closes the microphone and ends the phrase being spoken. It is closed
    /// when this returns, and nothing opens it again but
    /// [`Listener::start`].
    pub fn stop(&mut self, reason: Reason) {
        self.wanted = false;
        let until = self.close();
        self.trouble = None;
        self.not_heard(reason, until);
        self.rest();
    }

    /// Ends the phrase being spoken now, so that everything said so far is
    /// in the events. Listening goes on, and so does the sentence: the next
    /// phrase begins with the next sample.
    pub fn cut(&mut self) {
        self.take_sound(None);
        if let Some(hearing) = self.stream.as_mut().and_then(|s| s.hearing.as_mut()) {
            hearing.cutter.end_phrase(&mut hearing.cuts);
            hearing.save(&mut self.events);
        }
        self.check_saved();
        self.rest();
    }

    /// The PC is about to sleep: closes the microphone.
    pub fn sleep(&mut self) {
        self.asleep = Some(self.clock.now().steady);
        let until = self.close();
        if self.wanted {
            self.not_heard(Reason::Asleep, until);
        }
        self.rest();
    }

    /// The PC woke: opens the microphone again if it should be open.
    pub fn wake(&mut self) {
        if self.asleep.take().is_some() && self.wanted {
            self.trouble = None;
            self.open();
        }
        self.rest();
    }

    /// Takes the sound that arrived and does what is due. Call it often: ten
    /// times a second is enough.
    pub fn step(&mut self) {
        let now = self.clock.now().steady;
        let idle = now.saturating_sub(self.rested);
        if let Some(since) = self.asleep {
            if idle >= SLEPT {
                self.asleep = Some(now);
            } else if now.saturating_sub(since) >= AWAKE_AFTER {
                self.wake();
            }
            return self.rest();
        }
        if idle >= SLEPT {
            self.slept(idle);
        }
        self.take_sound(None);
        self.check_silence(now);
        self.check_space(false);
        self.check_stalled(now);
        if let Some(trouble) = &mut self.trouble {
            if trouble.next.is_some_and(|next| now >= next) {
                trouble.next = None;
                self.open();
            }
        }
        self.notify(now);
        self.tell_heard(now);
        self.rest();
    }

    /// Nothing ran for `idle`: the PC slept and nobody said so. What was heard
    /// before is still waiting; the microphone may have died in its sleep.
    fn slept(&mut self, idle: Duration) {
        let Some(stream) = &mut self.stream else {
            return;
        };
        // Unless the microphone went on, and only this program was held up.
        let waiting = stream.source.waiting() as f64 / f64::from(stream.rate.max(1));
        if waiting * 2.0 >= idle.as_secs_f64() {
            return;
        }
        stream.open = None;
        self.take_sound(Some(self.rested + Duration::from_secs(1)));
        let until = self.end_stream();
        self.not_heard(Reason::Asleep, until);
        self.open();
    }

    fn open(&mut self) {
        self.check_space(true);
        if self.space == Space::Full {
            return self.in_trouble(Reason::DiskFull, None);
        }
        let disk = self.trouble.as_ref().is_some_and(|trouble| trouble.disk);
        if disk && !can_write(&*self.disk, &self.folder) {
            return self.in_trouble(Reason::NotSaved, None);
        }
        let (sink, source) = sink(Arc::clone(&self.clock));
        match self.input.open(sink) {
            Ok(open) => {
                self.stream = Some(Stream {
                    open: Some(open.stream),
                    source,
                    rate: open.rate,
                    active: self.clock.now().steady,
                    hearing: None,
                });
            }
            Err(error) => {
                log::warn!("The microphone can't be opened: {error}");
                self.in_trouble(Reason::NoMicrophone, None);
            }
        }
    }

    /// Closes the microphone, then takes what had arrived and ends the
    /// phrase. Returns when the last sample was heard, if there was any.
    fn close(&mut self) -> Option<Time> {
        self.stream.as_mut()?.open = None;
        self.take_sound(None);
        self.end_stream()
    }

    fn end_stream(&mut self) -> Option<Time> {
        let mut hearing = self.stream.take()?.hearing?;
        let end = hearing.finish(&mut *self.scorer, &mut self.events);
        if let Some(from) = hearing.saver.take_unsaved() {
            self.not_heard(Reason::NotSaved, Some(from));
        }
        Some(end)
    }

    /// It should listen and can't: tries again later.
    fn in_trouble(&mut self, reason: Reason, since: Option<Time>) {
        self.not_heard(reason, since);
        let now = self.clock.now().steady;
        let trouble = self.trouble.get_or_insert(Trouble {
            since: now,
            tries: 0,
            next: None,
            notified: false,
            disk: false,
        });
        trouble.disk = reason == Reason::NotSaved;
        trouble.next = Some(now + RETRY_AFTER[trouble.tries.min(RETRY_AFTER.len() - 1)]);
        trouble.tries += 1;
    }

    fn notify(&mut self, now: Duration) {
        let hearing = self.stream.as_ref().and_then(|s| s.hearing.as_ref());
        let settled =
            hearing.is_some_and(|hearing| now.saturating_sub(hearing.since) >= SETTLED_AFTER);
        if settled && self.gap.is_none() {
            self.trouble = None;
        }
        if let (Some(trouble), Some((reason, _))) = (&mut self.trouble, self.gap) {
            if !trouble.notified && now.saturating_sub(trouble.since) >= NOTIFY_AFTER {
                trouble.notified = true;
                self.events.push(Event::StillNotHearing(reason));
            }
        }
    }

    /// Nothing is heard from `since` on (now, if not given).
    fn not_heard(&mut self, reason: Reason, since: Option<Time>) {
        if self.gap.is_some_and(|(open, _)| open == reason) {
            return;
        }
        let since = since.unwrap_or_else(|| self.clock.now().time);
        self.end_gap(since);
        self.gap = Some((reason, since));
    }

    fn end_gap(&mut self, end: Time) {
        if let Some((reason, start)) = self.gap.take() {
            if end > start {
                self.events.push(Event::Gap(Gap { start, end, reason }));
            }
        }
    }

    /// Takes what the microphone delivered, up to a moment if one is given.
    fn take_sound(&mut self, until: Option<Duration>) {
        while let Some(stream) = &mut self.stream {
            match stream.source.next() {
                None => return,
                Some(Message::Sound { samples, heard }) => {
                    if until.is_some_and(|until| heard.steady > until) {
                        return;
                    }
                    stream.active = stream.active.max(heard.steady);
                    self.hear(samples, heard);
                }
                // It is being closed already.
                Some(Message::Failed(_)) if stream.open.is_none() => {}
                Some(Message::Failed(error)) => {
                    log::warn!("The microphone stopped: {error}");
                    let until = self.close();
                    self.in_trouble(Reason::NoMicrophone, until);
                }
            }
        }
    }

    fn hear(&mut self, mut samples: Vec<f32>, heard: Now) {
        let Some(stream) = &mut self.stream else {
            return;
        };
        let rate = stream.rate;
        let hearing = stream.hearing.take();
        let Some(mut hearing) = hearing.or_else(|| self.begin(rate, samples.len(), heard)) else {
            log::warn!("The microphone has an unusable rate: {rate}");
            self.stream = None;
            return self.in_trouble(Reason::NoMicrophone, None);
        };
        // One sample that is not a number would stay in the detector for good.
        for sample in &mut samples {
            if !sample.is_finite() {
                *sample = 0.0;
            }
        }

        let before = hearing.taken;
        hearing.taken += samples.len() as u64;
        let silent = samples.iter().all(|s| s.abs() <= DIGITAL_SILENCE);
        if silent && !self.input.silence_is_real() {
            hearing.silent_from.get_or_insert(before);
        } else {
            hearing.silent_from = None;
            if let Some((_, start)) = self.gap {
                // What came before is in the gap: no phrase reaches into it.
                let time = hearing.time_of_input(before).max(start);
                hearing.saver.break_time(Some(time));
                hearing.cutter.not_before(hearing.at_16k(before));
                self.end_gap(time);
            }
        }
        let lost = hearing.keep_time(before, heard, &mut self.events);
        hearing.resampler.push(&samples, &mut hearing.converted);
        hearing.cut(&mut *self.scorer);
        hearing.save(&mut self.events);
        if let Some(gap) = lost.filter(|_| self.gap.is_none()) {
            self.events.push(Event::Gap(gap));
        }
        if let Some(stream) = &mut self.stream {
            stream.hearing = Some(hearing);
        }
        self.check_saved();
    }

    /// The first sound of a microphone that was just opened.
    fn begin(&mut self, rate: u32, samples: usize, heard: Now) -> Option<Hearing> {
        self.scorer.reset();
        let saver = Saver::new(
            &self.folder,
            Arc::clone(&self.disk),
            Arc::clone(&self.clock),
            &self.rules,
        );
        Hearing::new(rate, samples, heard, self.rules.clone(), saver)
    }

    /// Stops listening when a phrase could not be written, and tries again
    /// like with a missing microphone.
    fn check_saved(&mut self) {
        let hearing = self.stream.as_mut().and_then(|s| s.hearing.as_mut());
        if let Some(from) = hearing.and_then(|hearing| hearing.saver.take_unsaved()) {
            self.close();
            self.in_trouble(Reason::NotSaved, Some(from));
        }
    }

    /// Digital silence for a while is a gap: the microphone is muted.
    fn check_silence(&mut self, now: Duration) {
        let Some(hearing) = self.stream.as_ref().and_then(|s| s.hearing.as_ref()) else {
            return;
        };
        let Some(from) = hearing.silent_from else {
            return;
        };
        let samples = hearing.taken - from;
        let silent = Duration::from_micros(input_micros(samples, hearing.rate) as u64);
        let checked = now.saturating_sub(self.mute_checked) < MUTE_CHECK;
        if silent < MUTED_AFTER || checked || hearing.cutter.in_phrase() {
            return;
        }
        self.mute_checked = now;
        let since = hearing.time_of_input(from);
        let since = since.max(hearing.saver.last_end().unwrap_or(since));
        let reason = match self.input.muted() {
            Some(true) => Reason::Muted,
            _ if silent >= NO_SOUND_AFTER => Reason::NoSound,
            _ => return,
        };
        // An open gap already covers the time so far.
        let since = self.gap.is_none().then_some(since);
        self.not_heard(reason, since);
    }

    fn check_stalled(&mut self, now: Duration) {
        let active = self.stream.as_ref().map(|stream| stream.active);
        if active.is_some_and(|active| now.saturating_sub(active) >= STALLED_AFTER) {
            log::warn!("The microphone is open but delivers nothing");
            let until = self.close();
            self.in_trouble(Reason::NoMicrophone, until);
        }
    }

    fn check_space(&mut self, at_once: bool) {
        let now = self.clock.now().steady;
        let due = self
            .space_checked
            .is_none_or(|last| now.saturating_sub(last) >= SPACE_CHECK);
        if !self.wanted || !(due || at_once) {
            return;
        }
        self.space_checked = Some(now);
        let space = Space::of(self.disk.free());
        if space != self.space {
            self.space = space;
            self.events.push(Event::Space(space));
        }
        if space == Space::Full && self.stream.is_some() {
            let until = self.close();
            self.in_trouble(Reason::DiskFull, until);
        }
    }

    fn tell_heard(&mut self, now: Duration) {
        let hearing = self.stream.as_ref().and_then(|s| s.hearing.as_ref());
        let Some(hearing) = hearing.filter(|hearing| !hearing.cutter.in_phrase()) else {
            return;
        };
        if self.gap.is_none() && now.saturating_sub(self.told_heard) >= TELL_HEARD {
            self.told_heard = now;
            let until = hearing.time_of_input(hearing.taken);
            self.events.push(Event::HeardUntil(until));
        }
    }

    /// The end of every call: tells the state if it changed.
    fn rest(&mut self) {
        let opening = self.wanted && self.asleep.is_none() && self.trouble.is_none();
        let state = match self.gap {
            None => State::Listening,
            Some((reason @ (Reason::Muted | Reason::NoSound), since)) => {
                State::NotHearing { reason, since }
            }
            // The gap it was in ends with the first sound.
            Some(_) if opening => State::Starting,
            Some((reason, since)) => State::NotHearing { reason, since },
        };
        if state != self.state {
            self.state = state;
            self.events.push(Event::State(state));
        }
        self.rested = self.clock.now().steady;
    }
}

impl Drop for Listener {
    /// The phrase being spoken is finished, though nobody hears of it any
    /// more: [`crate::recover`] finds it.
    fn drop(&mut self) {
        self.close();
    }
}

impl Hearing {
    fn new(rate: u32, first: usize, heard: Now, rules: Rules, saver: Saver) -> Option<Self> {
        Some(Self {
            resampler: Resampler::new(rate)?,
            cutter: Cutter::new(rules),
            saver,
            rate,
            since: heard.steady,
            taken: 0,
            base: micros(heard.steady) - input_micros(first as u64, rate),
            to_time: heard.time.0 - micros(heard.steady),
            earliest: i64::MAX,
            second_ends: u64::from(rate),
            silent_from: None,
            converted: Vec::new(),
            cuts: Vec::new(),
        })
    }

    fn time_of_input(&self, sample: u64) -> Time {
        Time(self.base + self.to_time + input_micros(sample, self.rate))
    }

    fn at_16k(&self, sample: u64) -> u64 {
        sample * u64::from(RATE) / u64::from(self.rate)
    }

    /// Compares the count of samples with the clocks once a second. Returns
    /// a gap when sound is missing before input sample `before`.
    fn keep_time(&mut self, before: u64, heard: Now, events: &mut Vec<Event>) -> Option<Gap> {
        let base = micros(heard.steady) - input_micros(self.taken, self.rate);
        self.earliest = self.earliest.min(base);
        if self.taken < self.second_ends {
            return None;
        }
        self.second_ends = self.taken + u64::from(self.rate);
        let base = std::mem::replace(&mut self.earliest, i64::MAX);
        let to_time = heard.time.0 - micros(heard.steady);
        let clock_set = (to_time - self.to_time).abs() > CLOCK_SET;
        let lost = base - self.base > LOST;
        if !clock_set && !lost {
            self.base = base;
            self.to_time = to_time;
            return None;
        }
        // The phrase so far has the old times, and the next one the new ones.
        // What was lost was lost in the last second or two.
        self.cutter.end_phrase(&mut self.cuts);
        self.save(events);
        let start = self.time_of_input(before);
        let start = start.max(self.saver.last_end().unwrap_or(start));
        self.base = base;
        self.to_time = to_time;
        if clock_set {
            log::info!("The clock was set: the next phrase has the new time");
            self.saver.break_time(None);
            return None;
        }
        let end = self.time_of_input(before);
        self.saver.break_time(Some(end));
        (end > start).then_some(Gap {
            start,
            end,
            reason: Reason::Lost,
        })
    }

    /// Cuts what came out of the resampler.
    fn cut(&mut self, scorer: &mut dyn Scorer) {
        self.cutter.push(&self.converted, scorer, &mut self.cuts);
        self.converted.clear();
    }

    /// Writes what the cutter said.
    fn save(&mut self, events: &mut Vec<Event>) {
        let first = self.base + self.to_time;
        let time_of = move |sample| Time(first + samples_to_micros(sample));
        for cut in self.cuts.drain(..) {
            self.saver.handle(cut, &time_of, &mut |phrase| {
                events.push(Event::Phrase(phrase));
            });
        }
    }

    /// The stream is over. Returns when its last sample was heard.
    fn finish(&mut self, scorer: &mut dyn Scorer, events: &mut Vec<Event>) -> Time {
        self.resampler.finish(&mut self.converted);
        self.cut(scorer);
        self.cutter.finish(scorer, &mut self.cuts);
        self.save(events);
        let end = self.time_of_input(self.taken);
        end.max(self.saver.last_end().unwrap_or(end))
    }
}

fn micros(duration: Duration) -> i64 {
    duration.as_micros() as i64
}

fn input_micros(samples: u64, rate: u32) -> i64 {
    (i128::from(samples) * 1_000_000 / i128::from(rate)) as i64
}
