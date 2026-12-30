//! The single dictation worker: one thread that owns every dictation action.
//!
//! Hotkeys, the tray, the floating pill, and the dashboard all used to start
//! and stop dictations on whatever thread noticed the request. A hotkey bound
//! through the global-shortcut plugin, a tray click, and every synchronous
//! command ran on the main (UI) thread, so stopping a dictation froze every
//! window until Whisper (and, for Transform Selection, the local LLM) was done.
//!
//! Now every source sends its request here. The worker runs them one at a
//! time, in arrival order, on its own thread, so:
//!   - the UI thread never waits for transcription, paste, or the LLM,
//!   - start, stop, discard, and paste requests from different sources can
//!     never interleave (a hotkey stop and a pill stop cannot both transcribe),
//!   - the "may this run now?" rules live in one place ([`resolve`] and
//!     [`admits`]) and are unit tested.
//!
//! Requests come in two shapes. An [`Intent`] is what a key or menu item means
//! ("toggle", "start holding"); [`resolve`] turns it into a concrete
//! [`DictationCommand`] against the status the user saw when they pressed it,
//! after [`next_dictation`] took the presses that start a dictation while the
//! last one is still being finished. The worker then
//! re-checks each command against the status at the moment it runs
//! ([`admits`]), which keeps a queued command from acting on a state it was not
//! meant for.

use std::{
    collections::VecDeque,
    future::Future,
    panic::{catch_unwind, AssertUnwindSafe},
    pin::Pin,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{channel, Receiver, RecvTimeoutError, Sender},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    task::{Context, Poll, Waker},
    thread,
    time::{Duration, Instant},
};

use crate::{
    app_state::AppStatus,
    audio::{self, RecordingResultStatus, RecordingSessionInfo, StartRecordingRequest},
    core::{Core, CoreCell, CoreLookup},
    dictation,
    error::CommandError,
    hotkey_uses::HotkeyUse,
    next_dictation::{self, TakenOver},
    output::{self, OutputResult},
    send_voice,
};

/// What a hotkey, tray item, or button asks for, before it is checked against
/// the current status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intent {
    /// Toggle hotkey: start when idle, stop when recording.
    Toggle,
    /// Hold-toggle-key + Q: start a note when idle, stop and save what records
    /// as one when recording ([`crate::send_voice`]).
    ToggleNote,
    /// Hold-toggle-key + A: start a dictation that goes out as audio when
    /// idle, stop and send it so when recording ([`crate::send_voice`]).
    ToggleVoice,
    /// Transform Selection hotkey: capture the selection and record an
    /// instruction when idle, stop when recording.
    ToggleTransform,
    /// Hold-to-talk press: start without silence auto-stop.
    StartHold,
    /// Tray "Start Dictation": start with silence auto-stop.
    StartFromTray,
    /// Hold-to-talk release, tray "Stop Dictation", silence auto-stop.
    Stop,
    /// Discard hotkey: drop the recording without transcribing.
    Cancel,
    /// Paste Last hotkey or tray item.
    PasteLast,
    /// Paste Last Audio hotkey.
    PasteLastAudio,
    /// Paste Last Note hotkey.
    PasteLastNote,
}

/// A concrete dictation action, run on the worker thread.
#[derive(Debug, Clone)]
pub enum DictationCommand {
    /// Start a dictation. Admitted while already recording, where it is a
    /// no-op that reports the active session.
    Start {
        request: Option<StartRecordingRequest>,
        allow_auto_stop: bool,
    },
    /// Start a note dictation (saved as a note, never pasted).
    StartNote,
    /// Capture the selection and record a spoken Transform Selection
    /// instruction.
    StartTransform,
    /// Stop the recording, then transcribe and output it.
    Stop,
    /// Discard the recording without transcribing.
    Cancel,
    /// Paste the Last Transcript Buffer.
    PasteLast,
    /// Paste the audio of the last thing recorded.
    PasteLastAudio,
    /// Paste the last note, as text.
    PasteLastNote,
    /// The max-duration timer of `session_id` fired: stop and transcribe it if
    /// it is still the active recording.
    FinishTimedOut { session_id: String },
    /// The microphone of `session_id` stopped sending audio: stop and
    /// transcribe whatever it captured.
    FinishDisconnected { session_id: String },
    /// The watched microphone of `session_id` sent only zeros from the
    /// start: end it, there is nothing to keep.
    FinishSilent { session_id: String },
    /// Transcribe the kept "Nothing heard" recording anyway and save it to
    /// History (`dictation::transcribe_nothing_heard`).
    TranscribeNothingHeard,
    /// Stop this recording as [`DictationCommand::Stop`] does, unless it has
    /// ended: the stops Scribe makes itself.
    StopSession { session_id: String },
    /// The job before is done: take over the dictation that was started
    /// meanwhile (`next_dictation`), and finish it when it was stopped too.
    StartNext,
}

/// What a command produced, for callers that wait for it.
#[derive(Debug, Clone)]
pub enum Outcome {
    /// The command ran and has nothing to report.
    Done,
    /// The command was not admitted in the current status and did nothing.
    Skipped,
    /// A start command ran; the active recording session.
    Started(RecordingSessionInfo),
    /// A paste command ran.
    Output(OutputResult),
    /// "Transcribe anyway" ran and saved this to History.
    Transcribed(Box<dictation::DictationResult>),
}

/// Turns an intent into a command against the status the user saw when they
/// pressed the key. `None` means the press does nothing in that status (for
/// example a toggle while Transcribing), which matches how hotkeys behaved
/// before the worker existed. `start_pending` says a start is queued but has
/// not run yet: the user already asked to record, so a quick second toggle
/// means stop, not a second start.
pub fn resolve(
    status: &AppStatus,
    start_pending: bool,
    intent: Intent,
) -> Option<DictationCommand> {
    let idle = matches!(
        status,
        AppStatus::Idle | AppStatus::Ready | AppStatus::Error
    );
    let startable = idle && !start_pending;
    let recording = *status == AppStatus::Recording || (idle && start_pending);
    let toggle = |start: DictationCommand| {
        if startable {
            Some(start)
        } else if recording {
            Some(DictationCommand::Stop)
        } else {
            None
        }
    };

    match intent {
        Intent::Toggle | Intent::ToggleVoice => toggle(DictationCommand::Start {
            request: None,
            allow_auto_stop: true,
        }),
        Intent::ToggleNote => toggle(DictationCommand::StartNote),
        Intent::ToggleTransform => toggle(DictationCommand::StartTransform),
        // Hold-to-talk never auto-stops on silence: the user is still holding
        // the key, and a pause mid-thought must not cut them off.
        Intent::StartHold => (startable || recording).then_some(DictationCommand::Start {
            request: None,
            allow_auto_stop: false,
        }),
        // Tray start behaves like the toggle hotkey (no key is held), so
        // silence auto-stop applies.
        Intent::StartFromTray => (startable || recording).then_some(DictationCommand::Start {
            request: None,
            allow_auto_stop: true,
        }),
        Intent::Stop => Some(DictationCommand::Stop),
        Intent::Cancel => Some(DictationCommand::Cancel),
        Intent::PasteLast => Some(DictationCommand::PasteLast),
        Intent::PasteLastAudio => Some(DictationCommand::PasteLastAudio),
        Intent::PasteLastNote => Some(DictationCommand::PasteLastNote),
    }
}

/// Whether `command` may run in `status`, checked on the worker right before
/// it runs. A command that is not admitted is skipped.
pub fn admits(status: &AppStatus, command: &DictationCommand) -> bool {
    let startable = matches!(
        status,
        AppStatus::Idle | AppStatus::Ready | AppStatus::Error
    );
    match command {
        DictationCommand::Start { .. } => startable || *status == AppStatus::Recording,
        DictationCommand::StartNote
        | DictationCommand::StartTransform
        | DictationCommand::TranscribeNothingHeard => startable,
        DictationCommand::Stop | DictationCommand::StopSession { .. } => {
            *status == AppStatus::Recording
        }
        // These check their own preconditions (an active session, a last
        // transcript) and no-op cleanly without one.
        DictationCommand::Cancel
        | DictationCommand::PasteLast
        | DictationCommand::PasteLastAudio
        | DictationCommand::PasteLastNote
        | DictationCommand::FinishTimedOut { .. }
        | DictationCommand::FinishDisconnected { .. }
        | DictationCommand::FinishSilent { .. }
        | DictationCommand::StartNext => true,
    }
}

/// The result of a skipped command. A caller waiting on a start hears why
/// nothing started (the dashboard shows it); everything else is a quiet no-op,
/// like a stop that arrives after silence auto-stop already stopped.
fn skipped(status: &AppStatus, command: &DictationCommand) -> Result<Outcome, CommandError> {
    match command {
        DictationCommand::Start { .. }
        | DictationCommand::StartNote
        | DictationCommand::StartTransform => Err(CommandError::new(
            "recording_unavailable",
            format!("Cannot start recording while app is {:?}.", status),
        )),
        _ => Ok(Outcome::Skipped),
    }
}

/// The side effects the worker loop drives. Production uses [`AppExecutor`];
/// tests use a fake so the queueing and gating can run without a Tauri app.
pub(crate) trait Executor: Send + 'static {
    /// The current dictation status, read right before each command.
    fn status(&self) -> Result<AppStatus, CommandError>;
    /// Runs one admitted command.
    fn execute(&self, command: DictationCommand) -> Result<Outcome, CommandError>;
    /// Runs one admitted command that was asked for at `requested` (when it
    /// was queued: the key press, for a stop; `None` when Scribe acted on its
    /// own), so a stop's latency can be measured from the press.
    fn execute_requested(
        &self,
        command: DictationCommand,
        _requested: Option<Instant>,
    ) -> Result<Outcome, CommandError> {
        self.execute(command)
    }
    /// Reports the error of a command nobody is waiting on.
    fn report(&self, error: CommandError);
    /// Counts a hotkey that did what it is for. Never waits: the next job may
    /// be the stop.
    fn count(&self, _hotkey: HotkeyUse) {}
}

type JobResult = Result<Outcome, CommandError>;

/// Where a job's result goes: a caller blocked in [`DictationWorker::call`],
/// or one awaiting [`DictationWorker::call_async`]. Dropping a reply unsent
/// (the worker is gone) tells either caller so.
enum Reply {
    Blocking(Sender<JobResult>),
    Async(AsyncReply),
}

impl Reply {
    fn send(self, result: JobResult) {
        match self {
            Reply::Blocking(sender) => {
                let _ = sender.send(result);
            }
            Reply::Async(reply) => reply.send(result),
        }
    }
}

struct Job {
    command: DictationCommand,
    reply: Option<Reply>,
    /// When the command was asked for (queued); `None` when Scribe acted on
    /// its own (silence auto-stop).
    requested: Option<Instant>,
    /// The hotkey that asked, to be counted if the command does it.
    hotkey: Option<HotkeyUse>,
}

/// The state an [`AsyncReply`] and its [`ReplyFuture`] share.
#[derive(Default)]
struct ReplySlot {
    result: Option<JobResult>,
    /// The reply was sent or dropped: nothing more will arrive.
    closed: bool,
    waker: Option<Waker>,
}

fn lock_slot(slot: &Mutex<ReplySlot>) -> MutexGuard<'_, ReplySlot> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The worker's half of an async reply. Sending stores the result; dropping
/// it, sent or not, wakes the waiting task, which then finds the result or,
/// when none came (the job was dropped with the worker), [`worker_gone`].
struct AsyncReply(Arc<Mutex<ReplySlot>>);

impl AsyncReply {
    fn send(self, result: JobResult) {
        lock_slot(&self.0).result = Some(result);
    }
}

impl Drop for AsyncReply {
    fn drop(&mut self) {
        let waker = {
            let mut slot = lock_slot(&self.0);
            slot.closed = true;
            slot.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

/// The caller's half of an async reply: resolves to the job's result. Needs
/// no particular async runtime and holds no thread while it waits.
struct ReplyFuture(Arc<Mutex<ReplySlot>>);

impl Future for ReplyFuture {
    type Output = JobResult;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<JobResult> {
        let mut slot = lock_slot(&self.0);
        if let Some(result) = slot.result.take() {
            return Poll::Ready(result);
        }
        if slot.closed {
            return Poll::Ready(Err(worker_gone()));
        }
        slot.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

fn async_reply() -> (AsyncReply, ReplyFuture) {
    let slot = Arc::new(Mutex::new(ReplySlot::default()));
    (AsyncReply(slot.clone()), ReplyFuture(slot))
}

/// Handle to the worker thread. Clones share the one worker; the `Core`
/// holds one.
#[derive(Clone)]
pub struct DictationWorker {
    sender: Sender<Job>,
    /// Start commands queued but not yet run (see [`resolve`]).
    pending_starts: Arc<AtomicUsize>,
    /// Commands queued or running. A dictation's output and save run inside
    /// its stop job, partly while the status reads Ready, so only this says
    /// for sure that no dictation is mid-way (the updater waits for it).
    jobs: Arc<AtomicUsize>,
    /// Set while a job that finishes a dictation runs: its text may still
    /// be on its way to the app while the status reads Ready.
    finishing: Arc<AtomicBool>,
    /// Set while Scribe closes for an update's setup: new dictations and
    /// pastes are refused (see [`DictationWorker::close_for_update`]).
    closing: Arc<AtomicBool>,
    /// Voice checks still finishing after their dictation went out without
    /// them (`voice::LateChecks`): stopped before an update's setup.
    late_checks: Arc<crate::voice::LateChecks>,
}

fn is_start(command: &DictationCommand) -> bool {
    matches!(
        command,
        DictationCommand::Start { .. }
            | DictationCommand::StartNote
            | DictationCommand::StartTransform
    )
}

impl DictationWorker {
    /// Starts the worker for a shell that hands it the `Core` through `cell`,
    /// which the shell fills right after `Core::new`.
    ///
    /// The worker never keeps the `Core`: it calls [`CoreCell::lookup`] once
    /// per job and drops the `Core` when that job ends. So the `Core`, which
    /// holds this worker's sender, can be dropped while the worker exists,
    /// and the worker thread then ends with the last sender. Before the cell
    /// is filled, jobs wait in arrival order and none is dropped. Once every
    /// `Core` handle is gone, whether or not a job ever ran, the waiting job
    /// and every later one are answered `dictation_worker_unavailable`.
    pub fn spawn_on(cell: CoreCell) -> std::io::Result<Self> {
        Self::spawn_finding(move || cell.lookup().map(|core| AppExecutor { core }))
    }

    /// [`DictationWorker::spawn_on`] for tests: finds the `Core` through
    /// `cell` the same way and runs each job on the executor `executor_for`
    /// builds from it, so no job reaches the microphone or the clipboard.
    #[cfg(test)]
    pub(crate) fn spawn_on_for_tests<E: Executor>(
        cell: CoreCell,
        executor_for: impl Fn(Core) -> E + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::spawn_finding(move || cell.lookup().map(&executor_for))
    }

    /// Starts the worker with an executor that is ready now.
    #[cfg(test)]
    pub(crate) fn spawn_with_executor<E: Executor + Clone>(executor: E) -> std::io::Result<Self> {
        Self::spawn_finding(move || CoreLookup::Ready(executor.clone()))
    }

    /// Starts the worker thread. `find_executor` is asked for an executor
    /// once per job, which runs the job and is dropped with it, so the
    /// worker keeps no executor (and no engine) between jobs. While it
    /// answers `NotFilled`, it is asked again every [`EXECUTOR_POLL`] while
    /// jobs queue up in order; `Gone` answers the job
    /// `dictation_worker_unavailable`.
    fn spawn_finding<E: Executor>(
        find_executor: impl FnMut() -> CoreLookup<E> + Send + 'static,
    ) -> std::io::Result<Self> {
        let (sender, receiver) = channel::<Job>();
        let pending_starts = Arc::new(AtomicUsize::new(0));
        let pending = Arc::clone(&pending_starts);
        let jobs = Arc::new(AtomicUsize::new(0));
        let running = Arc::clone(&jobs);
        let finishing = Arc::new(AtomicBool::new(false));
        let is_finishing = Arc::clone(&finishing);
        thread::Builder::new()
            .name("scribe-dictation".to_string())
            .spawn(move || {
                worker_loop(find_executor, &receiver, &pending, &running, &is_finishing)
            })?;
        Ok(Self {
            sender,
            pending_starts,
            jobs,
            finishing,
            closing: Arc::new(AtomicBool::new(false)),
            late_checks: Arc::default(),
        })
    }

    /// Whether a command is queued or running: a dictation may be mid-way
    /// even while the status reads Ready (between the transcript and its
    /// paste, and between the paste and its save).
    pub fn has_work(&self) -> bool {
        self.jobs.load(Ordering::SeqCst) > 0
    }

    /// Scribe is about to close for an update's setup: from now on the
    /// worker refuses commands that would start a dictation or a paste,
    /// with a short notice, until [`DictationWorker::reopen`]. Returns
    /// whether it is closed with no work left; when work arrived meanwhile
    /// it reopens and returns `false` (the caller waits and tries again).
    /// Race-free with [`Self::enqueue`]: a command counts as work before it
    /// looks at the latch, and the latch is set before the work is counted.
    /// Once closed, voice checks still finishing after their dictation went
    /// out are stopped and tidied up, so no voice detector runs from Scribe's
    /// folder while the setup replaces it.
    pub fn close_for_update(&self) -> bool {
        self.closing.store(true, Ordering::SeqCst);
        if self.has_work() {
            self.reopen();
            return false;
        }
        self.late_checks.stop_all();
        true
    }

    /// The voice checks still finishing after their dictation went out.
    pub fn late_checks(&self) -> &Arc<crate::voice::LateChecks> {
        &self.late_checks
    }

    /// Takes back [`Self::close_for_update`] (the exit was refused).
    pub fn reopen(&self) {
        self.closing.store(false, Ordering::SeqCst);
    }

    /// Resolves `intent` against `status` (and any start still queued) and
    /// queues the resulting command without waiting for it. `hotkey` is
    /// counted when the command does what it asks.
    pub(crate) fn submit_intent(
        &self,
        intent: Intent,
        hotkey: Option<HotkeyUse>,
        status: impl FnOnce() -> Result<AppStatus, CommandError>,
    ) -> Result<(), CommandError> {
        // Read the pending count before the status: a start that finishes in
        // between has already moved the status to Recording.
        let start_pending = self.pending_starts.load(Ordering::SeqCst) > 0;
        let status = status()?;
        match resolve(&status, start_pending, intent) {
            // A refusal (Scribe is closing for an update) goes back to the
            // caller, which shows it.
            Some(command) => self.enqueue_requested(command, None, Some(Instant::now()), hotkey),
            None => {
                log::debug!("Ignored {:?} while {:?}", intent, status);
                Ok(())
            }
        }
    }

    /// Whether a job that finishes a dictation is running.
    fn finishing(&self) -> bool {
        self.finishing.load(Ordering::SeqCst)
    }

    /// Queues a command without waiting. `Err` when it is refused because
    /// Scribe is closing for an update.
    pub(crate) fn queue(&self, command: DictationCommand) -> Result<(), CommandError> {
        self.enqueue(command, None)
    }

    /// Queues a command without waiting. Its error, if any, is reported as a
    /// recording error, the same way hotkey errors always were.
    pub fn send(&self, command: DictationCommand) {
        let _ = self.enqueue(command, None);
    }

    /// [`Self::send`] for a command nobody asked for (silence auto-stop): it
    /// is not timed as a request.
    pub(crate) fn send_on_its_own(&self, command: DictationCommand) {
        let _ = self.enqueue_requested(command, None, None, None);
    }

    /// Queues a command and blocks until it has run. Never call this on the
    /// main thread; async callers use [`DictationWorker::call_async`].
    pub fn call(&self, command: DictationCommand) -> Result<Outcome, CommandError> {
        let (reply, receiver) = channel();
        let _ = self.enqueue(command, Some(Reply::Blocking(reply)));
        receiver.recv().unwrap_or_else(|_| Err(worker_gone()))
    }

    /// Queues a command now and returns a future of its result, the same
    /// result [`DictationWorker::call`] returns, without holding any thread
    /// while it waits. Queueing never blocks, so this is safe on any thread.
    pub fn call_async(
        &self,
        command: DictationCommand,
    ) -> impl Future<Output = Result<Outcome, CommandError>> + Send + 'static {
        let (reply, future) = async_reply();
        let _ = self.enqueue(command, Some(Reply::Async(reply)));
        future
    }

    /// Queues a command. `Err` only when it is refused because Scribe is
    /// closing for an update (a waiting caller hears it through `reply`
    /// too).
    fn enqueue(&self, command: DictationCommand, reply: Option<Reply>) -> Result<(), CommandError> {
        self.enqueue_requested(command, reply, Some(Instant::now()), None)
    }

    /// [`Self::enqueue`] for a command asked for at `requested` (`None`:
    /// nobody asked; Scribe acts on its own), by `hotkey` when one did.
    fn enqueue_requested(
        &self,
        command: DictationCommand,
        reply: Option<Reply>,
        requested: Option<Instant>,
        hotkey: Option<HotkeyUse>,
    ) -> Result<(), CommandError> {
        let start = is_start(&command);
        // Counted as work first, then checked against the latch (see
        // close_for_update).
        self.jobs.fetch_add(1, Ordering::SeqCst);
        if self.closing.load(Ordering::SeqCst) && begins_output(&command) {
            self.jobs.fetch_sub(1, Ordering::SeqCst);
            log::info!(
                "Refused {:?}: Scribe is closing to install an update",
                command
            );
            if let Some(reply) = reply {
                reply.send(Err(closing_for_update()));
            }
            return Err(closing_for_update());
        }
        if start {
            self.pending_starts.fetch_add(1, Ordering::SeqCst);
        }
        if let Err(error) = self.sender.send(Job {
            command,
            reply,
            requested,
            hotkey,
        }) {
            self.jobs.fetch_sub(1, Ordering::SeqCst);
            if start {
                self.pending_starts.fetch_sub(1, Ordering::SeqCst);
            }
            // The worker thread is gone; tell a waiting caller instead of
            // leaving it blocked.
            log::error!(
                "Dictation worker is not running; dropped {:?}",
                error.0.command
            );
            if let Some(reply) = error.0.reply {
                reply.send(Err(worker_gone()));
            }
        }
        Ok(())
    }
}

/// Commands that start something the update's exit would cut off: a
/// dictation (of any kind) or a paste.
fn begins_output(command: &DictationCommand) -> bool {
    is_start(command)
        || matches!(
            command,
            DictationCommand::PasteLast
                | DictationCommand::PasteLastAudio
                | DictationCommand::PasteLastNote
                | DictationCommand::StartNext
        )
}

/// Commands that end in a dictation's text: while one runs, a start records
/// beside it (`next_dictation`).
fn finishes_dictation(command: &DictationCommand) -> bool {
    matches!(
        command,
        DictationCommand::Stop
            | DictationCommand::StopSession { .. }
            | DictationCommand::FinishTimedOut { .. }
            | DictationCommand::FinishDisconnected { .. }
            | DictationCommand::FinishSilent { .. }
            | DictationCommand::TranscribeNothingHeard
            | DictationCommand::StartNext
    )
}

fn closing_for_update() -> CommandError {
    CommandError::new(
        "closing_for_update",
        "Scribe is restarting to install an update. Try again in a moment.",
    )
}

fn worker_gone() -> CommandError {
    CommandError::new(
        "dictation_worker_unavailable",
        "Scribe's dictation worker stopped. Restart Scribe to dictate again.",
    )
}

/// How often the worker looks for its executor (the engine) while the shell
/// has not built it yet.
const EXECUTOR_POLL: Duration = Duration::from_millis(50);

/// The worker thread: runs every job in arrival order. Ends when every sender
/// is gone, which is app shutdown (or the last `Core` dropped).
fn worker_loop<E: Executor>(
    mut find_executor: impl FnMut() -> CoreLookup<E>,
    receiver: &Receiver<Job>,
    pending_starts: &AtomicUsize,
    jobs: &AtomicUsize,
    finishing: &AtomicBool,
) {
    // Jobs that arrived while the worker waited for its executor, in order.
    let mut backlog = VecDeque::new();
    loop {
        let job = match backlog.pop_front() {
            Some(job) => job,
            None => match receiver.recv() {
                Ok(job) => job,
                Err(_) => return,
            },
        };
        let start = is_start(&job.command);
        let finished = || {
            finishing.store(false, Ordering::SeqCst);
            if start {
                pending_starts.fetch_sub(1, Ordering::SeqCst);
            }
            jobs.fetch_sub(1, Ordering::SeqCst);
        };
        match wait_for_executor(&mut find_executor, receiver, &mut backlog) {
            // The executor, and the engine it holds, is dropped with its job.
            Found::Ready(executor) => {
                finishing.store(finishes_dictation(&job.command), Ordering::SeqCst);
                run_job(&executor, job, finished)
            }
            Found::Gone => engine_gone(job, finished),
            // The channel closed while waiting: the app is shutting down.
            // Dropping the waiting jobs tells their callers the worker is
            // gone.
            Found::Closed => return,
        }
    }
}

/// What [`wait_for_executor`] found.
enum Found<E> {
    Ready(E),
    /// The engine is gone for good (every `Core` handle was dropped).
    Gone,
    /// Every sender is gone before the engine came.
    Closed,
}

/// A job that arrived after the engine went away (every `Core` handle was
/// dropped, whether or not a job ever ran on it): it cannot run. A waiting
/// caller hears that the worker is gone; a fire-and-forget job is logged, as
/// when the worker thread itself is gone.
fn engine_gone(job: Job, finished: impl FnOnce()) {
    finished();
    log::error!(
        "Dictation worker has no engine any more; dropped {:?}",
        job.command
    );
    if let Some(reply) = job.reply {
        reply.send(Err(worker_gone()));
    }
}

/// Finds the executor for one job: asks once, and while the shell has not
/// built the engine yet (`NotFilled`) waits for it, asking again every
/// [`EXECUTOR_POLL`]. Jobs that arrive meanwhile join `backlog`, in order,
/// so none is dropped whatever the startup timing.
fn wait_for_executor<E>(
    find_executor: &mut impl FnMut() -> CoreLookup<E>,
    receiver: &Receiver<Job>,
    backlog: &mut VecDeque<Job>,
) -> Found<E> {
    loop {
        match find_executor() {
            CoreLookup::Ready(executor) => return Found::Ready(executor),
            CoreLookup::Gone => return Found::Gone,
            CoreLookup::NotFilled => {}
        }
        match receiver.recv_timeout(EXECUTOR_POLL) {
            Ok(job) => backlog.push_back(job),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Found::Closed,
        }
    }
}

/// Runs one job. `finished` runs once the command is done (or skipped), before
/// a waiting caller hears back.
fn run_job<E: Executor>(executor: &E, job: Job, finished: impl FnOnce()) {
    let Job {
        command,
        reply,
        requested,
        hotkey,
    } = job;
    let before = executor.status();
    let was_recording = matches!(before, Ok(AppStatus::Recording));
    let starts = is_start(&command);
    let cancels = matches!(command, DictationCommand::Cancel);
    let result = match before {
        Ok(status) if admits(&status, &command) => {
            // A panic in one dictation must not take the worker (and with it
            // every hotkey) down for the rest of the session. The panic hook
            // has already logged it.
            catch_unwind(AssertUnwindSafe(|| {
                executor.execute_requested(command, requested)
            }))
            .unwrap_or_else(|_| {
                Err(CommandError::new(
                    "dictation_failed",
                    "Something went wrong with that dictation. Try again.",
                ))
            })
        }
        Ok(status) => {
            log::debug!("Skipped {:?} while {:?}", command, status);
            skipped(&status, &command)
        }
        Err(error) => Err(error),
    };
    finished();

    if let Some(hotkey) = hotkey {
        // A start that opened no microphone, or found one recording, and a
        // discard with nothing to drop did nothing.
        let records = || matches!(executor.status(), Ok(AppStatus::Recording));
        let did = match &result {
            Ok(Outcome::Output(_)) => true,
            Ok(_) if starts => !was_recording && records(),
            Ok(_) => cancels && was_recording,
            Err(_) => false,
        };
        if did {
            executor.count(hotkey);
        }
    }

    match reply {
        Some(reply) => reply.send(result),
        None => {
            if let Err(error) = result {
                executor.report(error);
            }
        }
    }
}

/// Resolves `intent` against the current status and queues the resulting
/// command. Safe to call from any thread, including the main thread and the
/// audio callback thread: it never waits for the command to run.
pub fn submit(core: &Core, intent: Intent) {
    submit_from(core, intent, None);
}

/// [`submit`] for a hotkey, which is counted when it does something
/// ([`crate::hotkey_uses`]).
pub(crate) fn submit_hotkey(core: &Core, intent: Intent) {
    submit_from(core, intent, HotkeyUse::of(intent));
}

fn submit_from(core: &Core, intent: Intent, hotkey: Option<HotkeyUse>) {
    let worker = core.dictation_worker();
    send_voice::asked(core, intent);
    let now = core.backend().next_dictation().now();
    match next_dictation::takes(core, intent, hotkey, worker.finishing(), now) {
        Ok(true) => return,
        Ok(false) => {}
        Err(error) => return next_dictation::refuse(core, error),
    }
    let status = || Ok(core.backend().app_state()?.status().clone());
    if let Err(error) = core
        .dictation_worker()
        .submit_intent(intent, hotkey, status)
    {
        audio::emit_recording_error(core.host().as_ref(), error);
    }
}

/// Runs `command` on the worker and waits for it without holding the calling
/// async task's thread, on any async runtime: the worker wakes the task when
/// the command has run. The task keeps no `Core` while it waits.
pub async fn request(core: Core, command: DictationCommand) -> Result<Outcome, CommandError> {
    let result = core.dictation_worker().call_async(command);
    drop(core);
    result.await
}

/// Pastes the Last Transcript Buffer on the worker, so it never pastes over
/// a dictation that is being output (`paste_last_transcript`). Waits as
/// [`request`] does.
pub async fn paste_last(core: Core) -> Result<OutputResult, CommandError> {
    pasted(request(core, DictationCommand::PasteLast).await?)
}

/// [`paste_last`] for a caller that waits on a thread of its own (the
/// native Home page's Insert).
pub fn paste_last_blocking(core: &Core) -> Result<OutputResult, CommandError> {
    pasted(core.dictation_worker().call(DictationCommand::PasteLast)?)
}

/// What a paste-last command's outcome tells its caller: a paste, or that
/// it was not admitted (a dictation was busy).
fn pasted(outcome: Outcome) -> Result<OutputResult, CommandError> {
    match outcome {
        Outcome::Output(result) => Ok(result),
        _ => Err(CommandError::new(
            "paste_failed",
            "The last transcript could not be pasted.",
        )),
    }
}

/// Production side effects: the real audio, transcription, and output paths.
struct AppExecutor {
    core: Core,
}

impl Executor for AppExecutor {
    fn status(&self) -> Result<AppStatus, CommandError> {
        Ok(self.core.backend().app_state()?.status().clone())
    }

    fn execute(&self, command: DictationCommand) -> Result<Outcome, CommandError> {
        execute(&self.core, command, Some(Instant::now()))
    }

    fn execute_requested(
        &self,
        command: DictationCommand,
        requested: Option<Instant>,
    ) -> Result<Outcome, CommandError> {
        execute(&self.core, command, requested)
    }

    fn report(&self, error: CommandError) {
        refresh_tray(&self.core);
        // A start refused because the microphone is off was already
        // announced (cue, notification, `scribe:microphone-off`); a
        // recording error on top would be a second toast for one press.
        if crate::mic_check::MicOff::from_code(&error.code).is_some() {
            return;
        }
        audio::emit_recording_error(self.core.host().as_ref(), error);
    }

    fn count(&self, hotkey: HotkeyUse) {
        crate::hotkey_uses::count(&self.core, hotkey);
    }
}

/// Q, A and Shift may change what records now, unless it is a transform's
/// instruction or a test clip.
fn began(core: &Core, session: &RecordingSessionInfo) {
    if !session.is_transform && !session.is_test_clip {
        send_voice::began(core, &session.session_id, session.is_note);
    }
}

/// Runs one admitted command, asked for at `requested` (`None`: Scribe acted
/// on its own).
fn execute(
    core: &Core,
    command: DictationCommand,
    requested: Option<Instant>,
) -> Result<Outcome, CommandError> {
    // Final already when a key asked for the stop.
    let ends = match &command {
        DictationCommand::Stop => core
            .backend()
            .audio()?
            .active_session_id()
            .map(str::to_owned),
        DictationCommand::StopSession { session_id }
        | DictationCommand::FinishTimedOut { session_id }
        | DictationCommand::FinishDisconnected { session_id }
        | DictationCommand::FinishSilent { session_id } => Some(session_id.clone()),
        _ => None,
    };
    if let Some(session_id) = ends {
        send_voice::ended(core, &session_id);
    }
    let outcome = match command {
        DictationCommand::Start {
            request,
            allow_auto_stop,
        } => {
            let session =
                audio::start_requested_recording(core, request, allow_auto_stop, requested)?;
            began(core, &session);
            Outcome::Started(session)
        }
        DictationCommand::StartNote => {
            let request = StartRecordingRequest {
                is_note: true,
                ..Default::default()
            };
            let session = audio::start_requested_recording(core, Some(request), true, requested)?;
            began(core, &session);
            Outcome::Started(session)
        }
        DictationCommand::StartTransform => {
            start_transform(core)?;
            Outcome::Done
        }
        DictationCommand::Stop => {
            stop_and_transcribe(core, requested)?;
            Outcome::Done
        }
        DictationCommand::StopSession { session_id } => {
            let active = core.backend().audio()?.active_session_id() == Some(&session_id);
            if !active {
                return Ok(Outcome::Skipped);
            }
            stop_and_transcribe(core, requested)?;
            Outcome::Done
        }
        DictationCommand::Cancel => {
            audio::cancel_recording(core)?;
            Outcome::Done
        }
        DictationCommand::PasteLast => Outcome::Output(output::paste_last_transcript(core)?),
        DictationCommand::PasteLastAudio => Outcome::Output(output::paste_last_audio(core)?),
        DictationCommand::PasteLastNote => Outcome::Output(output::paste_last_note(core)?),
        DictationCommand::FinishTimedOut { session_id } => {
            audio::finish_timed_out_recording(core, &session_id)?;
            Outcome::Done
        }
        DictationCommand::FinishDisconnected { session_id } => {
            // The disconnect already told the user what happened; a
            // failure to salvage the audio is only logged.
            if let Err(error) = audio::finish_disconnected_recording(core, &session_id) {
                log::warn!(
                    "Could not recover from a mid-recording audio stream error: {}",
                    error.message
                );
            }
            Outcome::Done
        }
        DictationCommand::FinishSilent { session_id } => {
            // Already announced; a failure to finish is only logged.
            if let Err(error) = audio::finish_silent_recording(core, &session_id) {
                log::warn!(
                    "Could not end a recording from a silent microphone: {}",
                    error.message
                );
            }
            Outcome::Done
        }
        DictationCommand::StartNext => match next_dictation::take_over(core)? {
            TakenOver::Nothing => Outcome::Skipped,
            TakenOver::Recording => {
                // As a start does.
                core.warm_transcriber().prewarm();
                Outcome::Done
            }
            TakenOver::Stopped(at) => {
                stop_and_transcribe(core, Some(at))?;
                Outcome::Done
            }
        },
        DictationCommand::TranscribeNothingHeard => {
            match dictation::transcribe_nothing_heard(core)? {
                Some(result) => Outcome::Transcribed(Box::new(result)),
                None => Outcome::Done,
            }
        }
    };
    refresh_tray(core);
    Ok(outcome)
}

fn refresh_tray(core: &Core) {
    if let Ok(machine) = core.backend().app_state() {
        let status = machine.status().clone();
        drop(machine);
        core.host().update_tray_status(status);
    }
}

/// Stops the active recording and finishes it: a too-short tap is reported as
/// "nothing heard"; anything else is transcribed and output. `requested`:
/// when the stop was asked for (the key press), the start of the logged
/// stop-to-paste time; `None` for silence auto-stop, timed from the end of
/// the recording instead.
fn stop_and_transcribe(core: &Core, requested: Option<Instant>) -> Result<(), CommandError> {
    let result = audio::stop_recording(core)?;
    refresh_tray(core);

    if result.status == RecordingResultStatus::TooShort {
        // A quick tap of the toggle hotkey is benign, not an error: the state
        // machine already returned to Idle (AudioTooShort), so just tell the
        // frontend nothing was heard.
        dictation::emit_dictation_empty(crate::dictation_state::Parts::of(core));
        return Ok(());
    }

    match requested {
        Some(requested) => dictation::transcribe_requested_recording(core, result, requested)?,
        None => dictation::transcribe_recording(core, result)?,
    };
    Ok(())
}

/// Where the system can't copy the selection out of another app, the
/// typed-instruction panel on the dashboard stands in for it.
fn start_transform(core: &Core) -> Result<(), CommandError> {
    if crate::platform::can_capture_selection() {
        crate::hotkeys::start_transform(core)
    } else {
        core.host().open_dashboard(Some("dashboard"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier, Mutex};
    use std::time::Duration;

    const ALL_STATUSES: [AppStatus; 8] = [
        AppStatus::Idle,
        AppStatus::Recording,
        AppStatus::Stopping,
        AppStatus::Transcribing,
        AppStatus::Pasting,
        AppStatus::Ready,
        AppStatus::Error,
        AppStatus::Paused,
    ];

    fn label(command: &DictationCommand) -> &'static str {
        match command {
            DictationCommand::Start {
                allow_auto_stop: true,
                ..
            } => "start",
            DictationCommand::Start {
                allow_auto_stop: false,
                ..
            } => "start-hold",
            DictationCommand::StartNote => "start-note",
            DictationCommand::StartTransform => "start-transform",
            DictationCommand::Stop => "stop",
            DictationCommand::Cancel => "cancel",
            DictationCommand::PasteLast => "paste-last",
            DictationCommand::PasteLastAudio => "paste-last-audio",
            DictationCommand::PasteLastNote => "paste-last-note",
            DictationCommand::FinishTimedOut { .. } => "timed-out",
            DictationCommand::FinishDisconnected { .. } => "disconnected",
            DictationCommand::FinishSilent { .. } => "silent",
            DictationCommand::TranscribeNothingHeard => "transcribe-nothing-heard",
            DictationCommand::StopSession { .. } => "stop-session",
            DictationCommand::StartNext => "start-next",
        }
    }

    #[test]
    fn a_paste_last_that_did_not_paste_says_so() {
        for outcome in [Outcome::Skipped, Outcome::Done] {
            let error = pasted(outcome).unwrap_err();
            assert_eq!(error.code, "paste_failed");
            assert_eq!(error.message, "The last transcript could not be pasted.");
        }
    }

    fn resolved(status: AppStatus, intent: Intent) -> Option<&'static str> {
        resolve(&status, false, intent).as_ref().map(label)
    }

    /// What starts something when idle and stops what records.
    const TOGGLES: [Intent; 4] = [
        Intent::Toggle,
        Intent::ToggleNote,
        Intent::ToggleVoice,
        Intent::ToggleTransform,
    ];

    #[test]
    fn toggles_start_when_startable_and_stop_when_recording() {
        for status in [AppStatus::Idle, AppStatus::Ready, AppStatus::Error] {
            assert_eq!(resolved(status.clone(), Intent::Toggle), Some("start"));
            assert_eq!(resolved(status.clone(), Intent::ToggleVoice), Some("start"));
            assert_eq!(
                resolved(status.clone(), Intent::ToggleNote),
                Some("start-note")
            );
            assert_eq!(
                resolved(status, Intent::ToggleTransform),
                Some("start-transform")
            );
        }
        for intent in TOGGLES {
            assert_eq!(resolved(AppStatus::Recording, intent), Some("stop"));
        }
    }

    #[test]
    fn presses_while_busy_or_paused_do_nothing() {
        for status in [
            AppStatus::Stopping,
            AppStatus::Transcribing,
            AppStatus::Pasting,
            AppStatus::Paused,
        ] {
            for intent in [
                Intent::Toggle,
                Intent::ToggleNote,
                Intent::ToggleVoice,
                Intent::ToggleTransform,
                Intent::StartHold,
                Intent::StartFromTray,
            ] {
                assert_eq!(
                    resolved(status.clone(), intent),
                    None,
                    "{intent:?} in {status:?}"
                );
            }
        }
    }

    #[test]
    fn a_toggle_behind_a_queued_start_stops_but_a_busy_press_is_still_ignored() {
        for intent in TOGGLES {
            let command = resolve(&AppStatus::Idle, true, intent);
            assert_eq!(command.as_ref().map(label), Some("stop"));
            assert_eq!(
                resolve(&AppStatus::Transcribing, true, intent).map(|c| label(&c)),
                None
            );
        }
    }

    #[test]
    fn hold_to_talk_never_auto_stops_and_tray_start_does() {
        assert_eq!(
            resolved(AppStatus::Idle, Intent::StartHold),
            Some("start-hold")
        );
        assert_eq!(
            resolved(AppStatus::Idle, Intent::StartFromTray),
            Some("start")
        );
        // Starting again while recording reports the active session.
        assert_eq!(
            resolved(AppStatus::Recording, Intent::StartHold),
            Some("start-hold")
        );
    }

    #[test]
    fn stop_cancel_and_paste_always_queue() {
        for status in ALL_STATUSES {
            assert_eq!(resolved(status.clone(), Intent::Stop), Some("stop"));
            assert_eq!(resolved(status.clone(), Intent::Cancel), Some("cancel"));
            for (intent, command) in [
                (Intent::PasteLast, "paste-last"),
                (Intent::PasteLastAudio, "paste-last-audio"),
                (Intent::PasteLastNote, "paste-last-note"),
            ] {
                assert_eq!(resolved(status.clone(), intent), Some(command));
            }
        }
    }

    #[test]
    fn admits_stop_only_while_recording() {
        for status in ALL_STATUSES {
            assert_eq!(
                admits(&status, &DictationCommand::Stop),
                status == AppStatus::Recording,
                "{status:?}"
            );
        }
    }

    #[test]
    fn admits_note_and_transform_starts_only_when_startable() {
        for status in ALL_STATUSES {
            let startable = matches!(
                status,
                AppStatus::Idle | AppStatus::Ready | AppStatus::Error
            );
            assert_eq!(admits(&status, &DictationCommand::StartNote), startable);
            assert_eq!(
                admits(&status, &DictationCommand::StartTransform),
                startable
            );
            let start = DictationCommand::Start {
                request: None,
                allow_auto_stop: true,
            };
            assert_eq!(
                admits(&status, &start),
                startable || status == AppStatus::Recording
            );
        }
    }

    #[test]
    fn a_skipped_start_explains_itself_and_other_skips_are_quiet() {
        let start = DictationCommand::Start {
            request: None,
            allow_auto_stop: true,
        };
        let error = skipped(&AppStatus::Transcribing, &start).unwrap_err();
        assert_eq!(error.code, "recording_unavailable");
        assert!(matches!(
            skipped(&AppStatus::Idle, &DictationCommand::Stop),
            Ok(Outcome::Skipped)
        ));
    }

    /// A fake executor with a tiny state machine of its own: starts move to
    /// Recording, stops go through Transcribing back to Idle. It records the
    /// order commands ran in and can be told to panic.
    #[derive(Clone, Default)]
    struct Fake {
        status: Arc<Mutex<Option<AppStatus>>>,
        ran: Arc<Mutex<Vec<&'static str>>>,
        reported: Arc<Mutex<Vec<String>>>,
        /// Time each start takes to open the mic.
        start_delay: Duration,
        /// Time each stop "transcribes" for.
        stop_delay: Duration,
        panic_on_cancel: bool,
        /// Starts end like one that finds no microphone.
        no_mic: bool,
        counted: Arc<Mutex<Vec<HotkeyUse>>>,
    }

    impl Fake {
        fn current(&self) -> AppStatus {
            self.status
                .lock()
                .unwrap()
                .clone()
                .unwrap_or(AppStatus::Idle)
        }

        fn set(&self, status: AppStatus) {
            *self.status.lock().unwrap() = Some(status);
        }

        fn ran(&self) -> Vec<&'static str> {
            self.ran.lock().unwrap().clone()
        }
    }

    impl Executor for Fake {
        fn status(&self) -> Result<AppStatus, CommandError> {
            Ok(self.current())
        }

        fn execute(&self, command: DictationCommand) -> Result<Outcome, CommandError> {
            self.ran.lock().unwrap().push(label(&command));
            match command {
                DictationCommand::Start { .. }
                | DictationCommand::StartNote
                | DictationCommand::StartTransform => {
                    thread::sleep(self.start_delay);
                    if self.no_mic {
                        return Err(CommandError::new("no_mic", "No microphone."));
                    }
                    self.set(AppStatus::Recording);
                }
                DictationCommand::Stop => {
                    self.set(AppStatus::Transcribing);
                    thread::sleep(self.stop_delay);
                    self.set(AppStatus::Idle);
                }
                DictationCommand::Cancel if self.panic_on_cancel => panic!("cancel blew up"),
                DictationCommand::Cancel => self.set(AppStatus::Idle),
                DictationCommand::PasteLast
                | DictationCommand::PasteLastAudio
                | DictationCommand::PasteLastNote => {
                    return Err(CommandError::new("no_last_transcript", "Nothing to paste."))
                }
                DictationCommand::FinishTimedOut { .. }
                | DictationCommand::StopSession { .. }
                | DictationCommand::FinishDisconnected { .. }
                | DictationCommand::FinishSilent { .. }
                | DictationCommand::TranscribeNothingHeard
                | DictationCommand::StartNext => {}
            }
            Ok(Outcome::Done)
        }

        fn report(&self, error: CommandError) {
            self.reported.lock().unwrap().push(error.code);
        }

        fn count(&self, hotkey: HotkeyUse) {
            self.counted.lock().unwrap().push(hotkey);
        }
    }

    fn start() -> DictationCommand {
        DictationCommand::Start {
            request: None,
            allow_auto_stop: true,
        }
    }

    #[test]
    fn runs_commands_in_arrival_order_and_gates_on_the_status_when_they_run() {
        let fake = Fake::default();
        let worker = DictationWorker::spawn_with_executor(fake.clone()).unwrap();

        worker.send(start());
        worker.send(DictationCommand::Stop);
        // Arrives after the stop has finished: nothing is recording any more,
        // so it is skipped instead of stopping a dictation it never saw.
        worker.send(DictationCommand::Stop);
        let outcome = worker.call(DictationCommand::Stop).unwrap();

        assert!(matches!(outcome, Outcome::Skipped));
        assert_eq!(fake.ran(), vec!["start", "stop"]);
        assert_eq!(fake.current(), AppStatus::Idle);
    }

    #[test]
    fn a_fast_double_toggle_starts_then_stops() {
        let fake = Fake {
            start_delay: Duration::from_millis(50),
            ..Fake::default()
        };
        let worker = DictationWorker::spawn_with_executor(fake.clone()).unwrap();

        // The second press lands while the first start is still opening the
        // mic, so the status the user's key sees is still Idle.
        let toggle = || {
            worker
                .submit_intent(Intent::Toggle, None, || Ok(fake.current()))
                .unwrap()
        };
        toggle();
        toggle();
        // Queued last, so it returns once both toggles have run.
        worker
            .call(DictationCommand::FinishTimedOut {
                session_id: String::new(),
            })
            .unwrap();

        assert_eq!(fake.ran(), vec!["start", "stop", "timed-out"]);
        assert_eq!(fake.current(), AppStatus::Idle);
        assert_eq!(worker.pending_starts.load(Ordering::SeqCst), 0);
    }

    /// Presses each intent as its hotkey, one after another without waiting,
    /// and gives the uses counted.
    fn counted(fake: &Fake, intents: &[Intent]) -> Vec<HotkeyUse> {
        let worker = DictationWorker::spawn_with_executor(fake.clone()).unwrap();
        for intent in intents {
            let status = || Ok(fake.current());
            let hotkey = HotkeyUse::of(*intent);
            worker.submit_intent(*intent, hotkey, status).unwrap();
        }
        // Queued last: everything before it has run and been counted.
        let _ = worker.call(DictationCommand::StartNext);
        let uses = fake.counted.lock().unwrap().clone();
        uses
    }

    #[test]
    fn a_hotkey_counts_when_it_did_something() {
        use Intent::*;
        let slow = || Fake {
            start_delay: Duration::from_millis(50),
            ..Fake::default()
        };
        // The second press comes while the microphone still opens.
        assert_eq!(
            counted(&slow(), &[Toggle, Toggle]),
            [HotkeyUse::ToggleDictation]
        );
        assert_eq!(
            counted(&slow(), &[StartHold, Stop, StartHold]),
            [HotkeyUse::HoldToTalk, HotkeyUse::HoldToTalk]
        );
        assert_eq!(
            counted(&slow(), &[ToggleNote, Cancel, Cancel]),
            [HotkeyUse::NoteDictation, HotkeyUse::DiscardDictation]
        );
        assert_eq!(
            counted(&slow(), &[ToggleVoice, ToggleNote]),
            [HotkeyUse::ToggleDictation],
            "how it ends does not count"
        );
        assert_eq!(
            counted(&slow(), &[ToggleTransform, StartHold]),
            [HotkeyUse::TransformSelection]
        );
        // Nothing to drop, nothing to paste, no microphone.
        let nothing = [Cancel, PasteLast, PasteLastAudio, PasteLastNote];
        assert!(counted(&slow(), &nothing).is_empty());
        let no_mic = Fake {
            no_mic: true,
            ..Fake::default()
        };
        assert!(counted(&no_mic, &[Toggle]).is_empty());
    }

    /// The updater waits on this: a job queued or running counts as work,
    /// whatever the status says meanwhile.
    #[test]
    fn has_work_while_a_job_is_queued_or_running() {
        let fake = Fake {
            stop_delay: Duration::from_millis(300),
            ..Fake::default()
        };
        let worker = DictationWorker::spawn_with_executor(fake.clone()).unwrap();
        assert!(!worker.has_work());
        worker.send(start());
        worker.send(DictationCommand::Stop);
        assert!(worker.has_work());
        // Mid-stop the fake reads Transcribing; the job is still running.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while fake.current() != AppStatus::Transcribing && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(worker.has_work());
        // Queued last, so it returns once the stop has finished.
        let _ = worker.call(DictationCommand::Cancel);
        assert!(!worker.has_work());
    }

    /// While Scribe closes for an update, a new dictation or paste is
    /// refused with a notice; a closing that finds work under way reopens.
    #[test]
    fn closing_for_an_update_refuses_new_dictations() {
        let fake = Fake {
            stop_delay: Duration::from_millis(300),
            ..Fake::default()
        };
        let worker = DictationWorker::spawn_with_executor(fake.clone()).unwrap();
        assert!(worker.close_for_update());
        let refused = worker.call(start()).unwrap_err();
        assert_eq!(refused.code, "closing_for_update");
        assert_eq!(
            worker.call(DictationCommand::PasteLast).unwrap_err().code,
            "closing_for_update"
        );
        let toggled = worker.submit_intent(Intent::Toggle, None, || Ok(fake.current()));
        assert_eq!(toggled.unwrap_err().code, "closing_for_update");
        assert!(fake.ran().is_empty(), "nothing ran: {:?}", fake.ran());
        assert!(!worker.has_work());
        assert_eq!(worker.pending_starts.load(Ordering::SeqCst), 0);

        // Reopened, and a dictation under way keeps it open.
        worker.reopen();
        worker.send(start());
        worker.send(DictationCommand::Stop);
        assert!(!worker.close_for_update(), "work was under way");
        // Still open: a later start is admitted.
        let _ = worker.call(DictationCommand::Cancel);
        assert!(worker.call(start()).is_ok());
    }

    #[test]
    fn a_waiting_caller_gets_the_error_and_a_fire_and_forget_error_is_reported() {
        let fake = Fake::default();
        let worker = DictationWorker::spawn_with_executor(fake.clone()).unwrap();

        let error = worker.call(DictationCommand::PasteLast).unwrap_err();
        assert_eq!(error.code, "no_last_transcript");
        assert!(fake.reported.lock().unwrap().is_empty());

        worker.send(DictationCommand::PasteLast);
        // A call queued behind it runs only after the send finished.
        worker.call(DictationCommand::Cancel).unwrap();
        assert_eq!(
            *fake.reported.lock().unwrap(),
            vec!["no_last_transcript".to_string()]
        );
    }

    #[test]
    fn a_panicking_command_does_not_stop_the_worker() {
        let fake = Fake {
            panic_on_cancel: true,
            ..Fake::default()
        };
        let worker = DictationWorker::spawn_with_executor(fake.clone()).unwrap();

        let error = worker.call(DictationCommand::Cancel).unwrap_err();
        assert_eq!(error.code, "dictation_failed");
        worker.call(start()).unwrap();
        assert_eq!(fake.ran(), vec!["cancel", "start"]);
        assert_eq!(fake.current(), AppStatus::Recording);
    }

    #[test]
    fn stops_from_many_sources_at_once_transcribe_exactly_once() {
        let fake = Fake {
            stop_delay: Duration::from_millis(20),
            ..Fake::default()
        };
        let worker = Arc::new(DictationWorker::spawn_with_executor(fake.clone()).unwrap());
        worker.call(start()).unwrap();

        // Hotkey, pill, tray, dashboard, and silence auto-stop all ask to stop
        // the same recording at the same moment.
        let sources = 5;
        let barrier = Arc::new(Barrier::new(sources));
        let handles: Vec<_> = (0..sources)
            .map(|_| {
                let worker = Arc::clone(&worker);
                let barrier = Arc::clone(&barrier);
                thread::spawn(move || {
                    barrier.wait();
                    worker.call(DictationCommand::Stop).unwrap()
                })
            })
            .collect();
        let outcomes: Vec<Outcome> = handles.into_iter().map(|h| h.join().unwrap()).collect();

        let done = outcomes
            .iter()
            .filter(|outcome| matches!(outcome, Outcome::Done))
            .count();
        assert_eq!(done, 1, "exactly one stop transcribes");
        assert_eq!(fake.ran(), vec!["start", "stop"]);
    }

    fn wait_until(what: &str, done: impl Fn() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(std::time::Instant::now() < deadline, "timed out: {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn jobs_sent_before_the_engine_exists_wait_for_it_and_run_in_order() {
        use std::sync::atomic::AtomicBool;

        let fake = Fake::default();
        let ready = Arc::new(AtomicBool::new(false));
        let asked = Arc::new(AtomicUsize::new(0));
        let worker = {
            let (fake, ready, asked) = (fake.clone(), ready.clone(), asked.clone());
            DictationWorker::spawn_finding(move || {
                asked.fetch_add(1, Ordering::SeqCst);
                if ready.load(Ordering::SeqCst) {
                    CoreLookup::Ready(fake.clone())
                } else {
                    CoreLookup::NotFilled
                }
            })
            .unwrap()
        };

        // A hotkey start and stop land before the shell has built the engine.
        worker.send(start());
        worker.send(DictationCommand::Stop);
        // The worker keeps looking for the engine without running or
        // dropping anything.
        wait_until("the worker looks for the engine again", || {
            asked.load(Ordering::SeqCst) >= 3
        });
        assert!(fake.ran().is_empty());

        ready.store(true, Ordering::SeqCst);
        // Queued last, so it returns once both earlier jobs have run.
        let outcome = worker.call(DictationCommand::Stop).unwrap();
        assert!(matches!(outcome, Outcome::Skipped));
        assert_eq!(fake.ran(), vec!["start", "stop"]);
        assert_eq!(worker.pending_starts.load(Ordering::SeqCst), 0);

        // Once found, the engine is looked up once per job (it is not kept
        // between jobs), with no more polling.
        let asked_once_found = asked.load(Ordering::SeqCst);
        worker.call(start()).unwrap();
        worker.call(DictationCommand::Stop).unwrap();
        assert_eq!(asked.load(Ordering::SeqCst), asked_once_found + 2);
        assert_eq!(fake.ran(), vec!["start", "stop", "start", "stop"]);
    }

    /// Lets a test hold the engine as an `Arc` and hand the worker only a
    /// weak reference to it, the way `CoreCell` does with the `Core`.
    impl Executor for Arc<Fake> {
        fn status(&self) -> Result<AppStatus, CommandError> {
            self.as_ref().status()
        }

        fn execute(&self, command: DictationCommand) -> Result<Outcome, CommandError> {
            self.as_ref().execute(command)
        }

        fn report(&self, error: CommandError) {
            self.as_ref().report(error)
        }
    }

    /// Sets its flag when dropped: the worker thread dropped its lookup,
    /// which it does only when it ends.
    struct SetOnDrop(Arc<std::sync::atomic::AtomicBool>);

    impl Drop for SetOnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    /// The `CoreCell` contract, on a stand-in engine behind a weak
    /// reference: the worker keeps no strong reference between jobs, so
    /// the engine can be dropped while the worker exists; jobs after that
    /// are answered at once, not left polling; and the worker thread ends
    /// once its last sender is gone. The same on a real `Core`:
    /// `a_core_dropped_before_any_job_answers_every_job_unavailable`.
    #[test]
    fn the_engine_can_be_dropped_while_the_worker_exists() {
        use std::sync::atomic::AtomicBool;

        let engine = Arc::new(Fake::default());
        let watch = Arc::downgrade(&engine);
        let ended = Arc::new(AtomicBool::new(false));
        let worker = {
            let cell = Arc::downgrade(&engine);
            let guard = SetOnDrop(ended.clone());
            DictationWorker::spawn_finding(move || {
                let _guard = &guard;
                match cell.upgrade() {
                    Some(engine) => CoreLookup::Ready(engine),
                    None => CoreLookup::Gone,
                }
            })
            .unwrap()
        };

        // Every wait has a deadline, so a regression fails instead of hanging.
        call_within_deadline(&worker, start()).unwrap();
        call_within_deadline(&worker, DictationCommand::Stop).unwrap();
        assert_eq!(engine.ran(), vec!["start", "stop"]);
        // Each job's handle is dropped right after the job.
        wait_until("the worker lets go of the engine", || {
            Arc::strong_count(&engine) == 1
        });

        drop(engine);
        assert!(watch.upgrade().is_none(), "nothing else holds the engine");

        // A waiting caller hears the engine is gone instead of waiting.
        let error = call_within_deadline(&worker, start()).unwrap_err();
        assert_eq!(error.code, "dictation_worker_unavailable");
        let error = block_on(worker.call_async(DictationCommand::Stop)).unwrap_err();
        assert_eq!(error.code, "dictation_worker_unavailable");
        // A fire-and-forget start is dropped without leaving a start pending.
        worker.send(start());
        call_within_deadline(&worker, DictationCommand::Cancel).unwrap_err();
        assert_eq!(worker.pending_starts.load(Ordering::SeqCst), 0);
        assert!(!ended.load(Ordering::SeqCst));

        // The helper threads' worker clones are gone once they replied, so
        // dropping this last handle closes the channel.
        drop(worker);
        wait_until("the worker thread ends", || ended.load(Ordering::SeqCst));
    }

    /// Polls `future` on this thread until it is ready, parking in between:
    /// the worker's wake unparks it.
    fn block_on<F: Future>(future: F) -> F::Output {
        struct Unpark(thread::Thread);
        impl std::task::Wake for Unpark {
            fn wake(self: Arc<Self>) {
                self.0.unpark();
            }
        }
        let waker = Waker::from(Arc::new(Unpark(thread::current())));
        let mut context = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        // A reply that never comes fails the test instead of hanging it.
        let deadline = std::time::Instant::now() + TEST_DEADLINE;
        loop {
            if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
                return output;
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            assert!(!left.is_zero(), "the reply never came");
            thread::park_timeout(left);
        }
    }

    /// How long a test waits for the worker before it fails.
    const TEST_DEADLINE: Duration = Duration::from_secs(10);

    /// [`DictationWorker::call`] on a helper thread, failing the test when
    /// no reply comes within [`TEST_DEADLINE`] instead of hanging it.
    fn call_within_deadline(worker: &DictationWorker, command: DictationCommand) -> JobResult {
        let worker = worker.clone();
        let (done, result) = channel();
        thread::spawn(move || {
            let _ = done.send(worker.call(command));
        });
        result
            .recv_timeout(TEST_DEADLINE)
            .expect("the reply never came")
    }

    #[test]
    fn an_async_caller_gets_what_a_blocking_caller_gets_in_order() {
        let fake = Fake {
            stop_delay: Duration::from_millis(20),
            ..Fake::default()
        };
        let worker = DictationWorker::spawn_with_executor(fake.clone()).unwrap();

        // Queued when called, in order with every other source.
        let started = worker.call_async(start());
        worker.send(DictationCommand::Stop);
        let late_stop = worker.call_async(DictationCommand::Stop);
        assert!(matches!(block_on(started), Ok(Outcome::Done)));
        assert!(matches!(block_on(late_stop), Ok(Outcome::Skipped)));
        assert_eq!(fake.ran(), vec!["start", "stop"]);

        // An error goes to the waiting caller, not to the error event.
        let error = block_on(worker.call_async(DictationCommand::PasteLast)).unwrap_err();
        assert_eq!(error.code, "no_last_transcript");
        fake.set(AppStatus::Transcribing);
        // A start that is skipped is an error for whoever waits for it.
        let ran = fake.ran();
        let error = block_on(worker.call_async(start())).unwrap_err();
        assert_eq!(error.code, "recording_unavailable");
        let error = worker.call(start()).unwrap_err();
        assert_eq!(error.code, "recording_unavailable");
        assert_eq!(fake.ran(), ran, "a skipped start ran");
        assert!(fake.reported.lock().unwrap().is_empty());
        assert_eq!(worker.pending_starts.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn an_async_caller_is_never_left_waiting_when_the_worker_is_gone() {
        // The worker thread is gone before the command is queued.
        let (sender, receiver) = channel::<Job>();
        drop(receiver);
        let gone = DictationWorker {
            sender,
            pending_starts: Arc::new(AtomicUsize::new(0)),
            jobs: Arc::new(AtomicUsize::new(0)),
            finishing: Arc::default(),
            closing: Arc::new(AtomicBool::new(false)),
            late_checks: Arc::default(),
        };
        let error = block_on(gone.call_async(DictationCommand::Stop)).unwrap_err();
        assert_eq!(error.code, "dictation_worker_unavailable");
        // A job that could not be queued is not work.
        assert!(!gone.has_work());

        // The worker shuts down (its last sender dropped) while the command
        // still waits for an engine that never came.
        let waiting = DictationWorker::spawn_finding(|| CoreLookup::<Fake>::NotFilled).unwrap();
        let pending = waiting.call_async(start());
        drop(waiting);
        let error = block_on(pending).unwrap_err();
        assert_eq!(error.code, "dictation_worker_unavailable");
    }

    #[test]
    fn an_async_reply_can_cross_threads_and_outlive_the_worker_handle() {
        fn send_static<T: Send + 'static>(_: &T) {}
        let worker = DictationWorker::spawn_with_executor(Fake::default()).unwrap();
        let reply = worker.call_async(DictationCommand::Cancel);
        send_static(&reply);
        drop(worker);
        let outcome = thread::spawn(move || block_on(reply)).join().unwrap();
        assert!(matches!(outcome, Ok(Outcome::Done)));
    }

    #[test]
    fn an_idle_worker_does_not_look_for_the_engine() {
        let asked = Arc::new(AtomicUsize::new(0));
        let worker = {
            let asked = asked.clone();
            DictationWorker::spawn_finding(move || {
                asked.fetch_add(1, Ordering::SeqCst);
                CoreLookup::Ready(Fake::default())
            })
            .unwrap()
        };
        thread::sleep(Duration::from_millis(120));
        assert_eq!(asked.load(Ordering::SeqCst), 0);
        worker.call(DictationCommand::Cancel).unwrap();
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    /// The regression step 3b fixes: a cell filled and emptied before any
    /// job ran used to look unfilled, so the first job polled until the
    /// channel closed, and a caller holding a worker handle (which keeps the
    /// channel open) never heard back.
    #[test]
    fn a_core_dropped_before_any_job_answers_every_job_unavailable() {
        use crate::core::test_core::TestCore;

        let TestCore {
            core,
            cell,
            ran,
            dir: _dir,
            ..
        } = TestCore::new();
        let worker = core.dictation_worker().clone();
        core.shutdown();
        drop(core);
        assert!(matches!(cell.lookup(), CoreLookup::Gone));

        let error = block_on(worker.call_async(start())).unwrap_err();
        assert_eq!(error.code, "dictation_worker_unavailable");
        let error = call_within_deadline(&worker, DictationCommand::Stop).unwrap_err();
        assert_eq!(error.code, "dictation_worker_unavailable");
        // A fire-and-forget start is dropped too, without leaving a start
        // pending (the call behind it returns only after it was handled).
        worker.send(start());
        let error = block_on(worker.call_async(DictationCommand::Cancel)).unwrap_err();
        assert_eq!(error.code, "dictation_worker_unavailable");
        assert_eq!(worker.pending_starts.load(Ordering::SeqCst), 0);
        assert!(ran.lock().unwrap().is_empty());
    }

    #[test]
    fn a_cell_driven_worker_runs_jobs_on_the_real_core_then_answers_unavailable_once_it_is_gone() {
        use crate::core::test_core::TestCore;

        let TestCore {
            core,
            cell,
            ran,
            dir: _dir,
            ..
        } = TestCore::new();
        let worker = core.dictation_worker().clone();
        let outcome = block_on(worker.call_async(DictationCommand::Cancel)).unwrap();
        assert!(matches!(outcome, Outcome::Done));
        // Not admitted while the real state machine is idle.
        let outcome = block_on(worker.call_async(DictationCommand::Stop)).unwrap();
        assert!(matches!(outcome, Outcome::Skipped));
        assert_eq!(*ran.lock().unwrap(), vec!["Cancel".to_string()]);

        // The worker may still hold the last job's `Core` for a moment after
        // replying, but it lets go before it takes the next job, so the next
        // job finds the engine gone.
        core.shutdown();
        drop(core);
        let error = block_on(worker.call_async(DictationCommand::Cancel)).unwrap_err();
        assert_eq!(error.code, "dictation_worker_unavailable");
        assert!(matches!(cell.lookup(), CoreLookup::Gone));
        assert_eq!(*ran.lock().unwrap(), vec!["Cancel".to_string()]);
    }

    #[test]
    fn jobs_waiting_for_an_engine_that_goes_away_are_all_answered_in_order() {
        #[derive(Clone, Copy)]
        enum Engine {
            NotFilled,
            Gone,
        }
        let engine = Arc::new(Mutex::new(Engine::NotFilled));
        let (asked, was_asked) = channel::<()>();
        let worker = {
            let engine = engine.clone();
            DictationWorker::spawn_finding(move || {
                let _ = asked.send(());
                match *engine.lock().unwrap() {
                    Engine::NotFilled => CoreLookup::<Fake>::NotFilled,
                    Engine::Gone => CoreLookup::Gone,
                }
            })
            .unwrap()
        };

        let first = worker.call_async(start());
        worker.send(start());
        let last = worker.call_async(DictationCommand::Stop);
        // The worker is waiting for the engine: asked, and asked again.
        for _ in 0..2 {
            was_asked
                .recv_timeout(TEST_DEADLINE)
                .expect("the worker looks for the engine");
        }

        *engine.lock().unwrap() = Engine::Gone;
        assert_eq!(
            block_on(first).unwrap_err().code,
            "dictation_worker_unavailable"
        );
        assert_eq!(
            block_on(last).unwrap_err().code,
            "dictation_worker_unavailable"
        );
        // Both starts were handled, the fire-and-forget one before `last`.
        assert_eq!(worker.pending_starts.load(Ordering::SeqCst), 0);
        // And every later job too, at once.
        let error = call_within_deadline(&worker, DictationCommand::Cancel).unwrap_err();
        assert_eq!(error.code, "dictation_worker_unavailable");
    }

    #[test]
    fn the_caller_is_never_left_waiting_when_the_worker_is_gone() {
        let (sender, receiver) = channel::<Job>();
        drop(receiver);
        let worker = DictationWorker {
            sender,
            pending_starts: Arc::new(AtomicUsize::new(0)),
            jobs: Arc::new(AtomicUsize::new(0)),
            finishing: Arc::default(),
            closing: Arc::new(AtomicBool::new(false)),
            late_checks: Arc::default(),
        };
        let error = worker.call(DictationCommand::Stop).unwrap_err();
        assert_eq!(error.code, "dictation_worker_unavailable");
    }

    /// Notes whether each stop it runs was asked for.
    #[derive(Clone, Default)]
    struct StopTimes(Arc<Mutex<Vec<bool>>>);

    impl Executor for StopTimes {
        fn status(&self) -> Result<AppStatus, CommandError> {
            Ok(AppStatus::Recording)
        }

        fn execute(&self, _command: DictationCommand) -> Result<Outcome, CommandError> {
            unreachable!("the worker passes when each command was asked for")
        }

        fn execute_requested(
            &self,
            _command: DictationCommand,
            requested: Option<Instant>,
        ) -> Result<Outcome, CommandError> {
            self.0.lock().unwrap().push(requested.is_some());
            Ok(Outcome::Done)
        }

        fn report(&self, _error: CommandError) {}
    }

    /// A stop the user asks for is timed from the request; silence
    /// auto-stop, which nobody asked for, is not (its dictation is timed
    /// from the end of its recording).
    #[test]
    fn only_a_stop_someone_asked_for_carries_its_request_time() {
        let times = StopTimes::default();
        let worker = DictationWorker::spawn_with_executor(times.clone()).unwrap();
        let recording = || Ok(AppStatus::Recording);
        worker.submit_intent(Intent::Stop, None, recording).unwrap();
        worker.send_on_its_own(DictationCommand::StopSession {
            session_id: "s".into(),
        });
        wait_until("both stops ran", || times.0.lock().unwrap().len() == 2);
        assert_eq!(*times.0.lock().unwrap(), [true, false]);
    }

    /// An engine that records a quiet room in place of the microphone, in an
    /// app where Shift sends the voice.
    fn recorder() -> crate::core::test_core::TestCore {
        let test = crate::core::test_core::TestCore::new();
        test.host.turn_voice(true);
        let state = test.core.backend();
        let clip = test.dir.path().join("microphone.wav");
        audio::write_wav(&clip, &[1e-3, -1e-3].repeat(16_000)).unwrap();
        state.audio().unwrap().test_clip = Some(clip);
        // The selected model's file must exist; it is never run.
        let model = crate::models::catalog_model(crate::models::DEFAULT_MODEL_ID).unwrap();
        let models = crate::model_manager::models_dir(test.core.host().as_ref());
        std::fs::create_dir_all(&models).unwrap();
        std::fs::write(models.join(model.filename), b"not a model").unwrap();
        {
            let db = state.db().unwrap();
            let mut settings = db.get_settings().unwrap();
            settings.sounds_enabled = false;
            db.save_settings(&settings).unwrap();
        }
        test
    }

    /// The keyboard from now on: Shift, or nothing, is held.
    fn hold_shift(core: &Core, held: bool) {
        let mut keys = send_voice::Keys::default();
        if held {
            keys.press(0xA0);
        }
        *core.backend().send_voice().test_keys.lock().unwrap() = Some(keys);
    }

    fn started(core: &Core, command: DictationCommand) -> RecordingSessionInfo {
        match execute(core, command, None) {
            Ok(Outcome::Started(session)) => session,
            other => panic!("nothing records: {other:?}"),
        }
    }

    /// [`started`], asked for with the hold-to-talk keys and Shift.
    fn started_with_shift(core: &Core, command: DictationCommand) -> RecordingSessionInfo {
        hold_shift(core, true);
        send_voice::asked(core, Intent::StartHold);
        started(core, command)
    }

    /// The choice goes by the keys at the press, and the worker may run the
    /// command as soon as it is queued.
    #[test]
    fn a_press_chooses_text_or_voice_before_its_command_is_queued() {
        use crate::{events::CoreEvent, send_voice::VoiceSendEvent};

        let test = recorder();
        let core = &test.core;
        hold_shift(core, false);
        let session = started(core, start());
        hold_shift(core, true);

        // The clock is read right before the queueing: while it is held here,
        // the press gets as far as its choice.
        let clock = core.backend().next_dictation().test_clock.lock().unwrap();
        let press = {
            let core = core.clone();
            thread::spawn(move || submit(&core, Intent::Toggle))
        };
        wait_until("the press is a stop as voice", || {
            let voice = |event: &CoreEvent| {
                matches!(
                    event,
                    CoreEvent::VoiceSend(VoiceSendEvent::Recording { voice: true })
                )
            };
            test.host.events().iter().any(voice)
        });
        assert!(!core.dictation_worker().has_work());
        drop(clock);
        press.join().unwrap();
        wait_until("the stop ran", || *test.ran.lock().unwrap() == ["Stop"]);
        assert!(send_voice::take(core, &session.session_id));
        test.core.shutdown();
    }

    /// What Q and A chose is what the stopped recording is: a note is never
    /// pasted, and one made text again is, as any dictation. In the Tauri app
    /// they choose nothing.
    #[test]
    fn a_recording_is_stopped_as_what_q_and_a_made_it() {
        use crate::letter_keys::Letter::{Note, Voice};
        for letters_choose in [true, false] {
            for (is_note, taps, ends_as_note) in [
                (false, &[] as &[_], false),
                (false, &[Note], true),
                (false, &[Note, Note], false),
                (false, &[Note, Voice], false),
                (true, &[], true),
                (true, &[Note], false),
                (true, &[Voice], false),
                (true, &[Voice, Note], true),
            ] {
                let test = recorder();
                if letters_choose {
                    test.host.turn_voice(true);
                    test.host.turn_letters_on();
                }
                let core = &test.core;
                hold_shift(core, false);
                let command = if is_note {
                    DictationCommand::StartNote
                } else {
                    start()
                };
                let session = started(core, command);
                assert_eq!(session.is_note, is_note);
                for letter in taps {
                    send_voice::choose(core, *letter);
                }
                send_voice::asked(core, Intent::Toggle);
                let stopped = audio::stop_recording(core).unwrap();
                let expected = if letters_choose {
                    ends_as_note
                } else {
                    is_note
                };
                assert_eq!(stopped.is_note, expected, "{is_note}, {taps:?}");
                test.core.shutdown();
            }
        }
    }

    /// Q and A are taken once something records, so a start that fails has
    /// none to let go, and leaves nothing for the next one.
    #[test]
    fn a_start_that_fails_takes_no_letters() {
        let test = recorder();
        test.host.turn_letters_on();
        let core = &test.core;
        let model = crate::models::catalog_model(crate::models::DEFAULT_MODEL_ID).unwrap();
        let models = crate::model_manager::models_dir(core.host().as_ref());
        std::fs::remove_file(models.join(model.filename)).unwrap();
        hold_shift(core, false);
        for intent in [Intent::ToggleVoice, Intent::ToggleNote] {
            send_voice::asked(core, intent);
            let command = if intent == Intent::ToggleNote {
                DictationCommand::StartNote
            } else {
                start()
            };
            assert!(execute(core, command, None).is_err());
            send_voice::choose(core, crate::letter_keys::Letter::Note);
            send_voice::watch(core, "never recorded");
        }
        let taken = test.host.calls().into_iter().any(|call| {
            matches!(
                call,
                crate::host::HostCall::RegisterShortcut(_)
                    | crate::host::HostCall::UnregisterShortcut(_)
            )
        });
        assert!(!taken);
        test.core.shutdown();
    }

    /// Only a recording that `send_voice` was told of can go out as voice, and
    /// Shift with the start says nothing for a note.
    #[test]
    fn shift_chooses_for_a_dictation_but_not_for_a_note_or_a_transform() {
        let recording = |is_note, is_transform| DictationCommand::Start {
            request: Some(StartRecordingRequest {
                is_note,
                is_transform,
                ..Default::default()
            }),
            allow_auto_stop: true,
        };
        for (start, voice) in [
            (start(), true),
            (recording(false, false), true),
            (recording(true, false), false),
            (DictationCommand::StartNote, false),
            (recording(false, true), false),
        ] {
            let test = recorder();
            test.host.turn_letters_on();
            let core = &test.core;
            let what = format!("{start:?}");
            let session = started_with_shift(core, start);
            let as_voice = send_voice::take(core, &session.session_id);
            assert_eq!(as_voice, voice, "{what}");
            test.core.shutdown();
        }
    }

    /// A start while the microphone is tested reports the test clip, which is
    /// long enough here for a busy machine to get to the start in time.
    #[test]
    fn shift_does_not_choose_for_a_test_clip() {
        let test = recorder();
        let core = &test.core;
        let clip = {
            let core = core.clone();
            thread::spawn(move || audio::record_test_clip(&core, Some(3_000)))
        };
        wait_until("the test clip records", || {
            let audio = core.backend().audio().unwrap();
            audio.active_session_id().is_some()
        });
        let session = started_with_shift(core, start());
        assert!(session.is_test_clip);
        assert!(!send_voice::take(core, &session.session_id));
        clip.join().unwrap().unwrap();
        test.core.shutdown();
    }

    /// Scribe asked for the stop of a dictation that ended meanwhile, and the
    /// next one already records.
    #[test]
    fn a_late_stop_leaves_the_choice_of_the_recording_that_runs_open() {
        let test = recorder();
        let core = &test.core;
        hold_shift(core, false);
        let session = started(core, start());
        let late = DictationCommand::StopSession {
            session_id: "ended before".into(),
        };
        assert!(matches!(execute(core, late, None), Ok(Outcome::Skipped)));
        hold_shift(core, true);
        send_voice::asked(core, Intent::Stop);
        assert!(send_voice::take(core, &session.session_id));
        test.core.shutdown();
    }
}
