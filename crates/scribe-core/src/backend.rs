//! The state the engine's commands share: the dictation state machine, the
//! audio service, the database, the download and sign-in registries, and the
//! locks that keep settings and GitHub writes in order.
//!
//! It lived in `commands.rs` until the Tauri commands moved to the shell
//! (app/src-tauri/src/commands).

use std::sync::Mutex;

use crate::{
    app_state::{AppEvent, AppStateMachine, AppStateSnapshot},
    audio,
    db::Database,
    error::CommandError,
    model_manager::DownloadRegistry,
    output,
    transcript::{newer, Transcript},
};

/// The state the commands share. A cheap handle: clones share one
/// [`Backend`], so the instance in Tauri state and the one [`crate::core::Core`]
/// holds are the same.
#[derive(Clone)]
pub struct BackendState(std::sync::Arc<Backend>);

impl std::ops::Deref for BackendState {
    type Target = Backend;

    fn deref(&self) -> &Backend {
        &self.0
    }
}

pub struct Backend {
    app_state: Mutex<AppStateMachine>,
    audio: Mutex<audio::AudioService>,
    db: Mutex<Database>,
    model_downloads: DownloadRegistry,
    incremental: crate::incremental::Registry,
    github_device_flows: crate::github_oauth::DeviceFlowRegistry,
    /// Serializes GitHub note/transcript syncs so the debounce worker and a
    /// manual "Sync now" can never PUT the same daily file concurrently. The
    /// `()` payload is irrelevant — it's a plain mutual-exclusion latch.
    github_sync_lock: Mutex<crate::github_backup::DaysSeen>,
    /// Serializes every settings write from read to save, so concurrent
    /// writers never lose each other's fields (see `settings_store`).
    settings_writes: Mutex<()>,
    /// Selection captured when a voice Transform Selection recording starts,
    /// held until that recording's transcription consumes it.
    pending_transform: Mutex<Option<crate::selection_transform::CapturedSelection>>,
    /// The folders Scribe writes to, for cleanup that touches files.
    dirs: crate::data_hygiene::DataDirs,
    /// When this run's engine was built: a finished recording left in the
    /// temp folder from before then was never transcribed.
    started: std::time::SystemTime,
    #[cfg(test)]
    test_started: Mutex<Option<std::time::SystemTime>>,
    /// What the stop of the current dictation found in front, so its text
    /// goes there and nowhere else (or, with no app, nowhere). Set by the
    /// stop, taken once by the output step. One slot for the whole engine is
    /// enough only because the dictation worker runs start, stop and output
    /// one at a time (`dictation_worker`): a dictation's stop and its output
    /// can't interleave with another's.
    paste_target: Mutex<Option<output::StopTarget>>,
    /// The dictation started while the one before it is still being
    /// finished.
    next_dictation: crate::next_dictation::NextDictation,
    /// Which dictations go out as voice instead of text.
    send_voice: crate::send_voice::SendVoice,
    /// What all-day listening is told of the recordings; nothing, unless it
    /// is open.
    reports: crate::ambient::reports::Reports,
    /// The latest dictation when saving it to the database failed. It was
    /// still pasted; this keeps it reachable for Paste last until the next
    /// successful save.
    unsaved_last_transcript: Mutex<Option<Transcript>>,
    /// Which microphones answer at once, so a mute switch is caught in the
    /// first moments of a recording (`mic_check`). Outside the audio lock:
    /// the recording worker learns from a recording while a stop holds it.
    mic_memory: std::sync::Arc<crate::mic_check::MicMemory>,
    /// When each microphone-off notification was last shown.
    mic_off_notifications: crate::mic_check::MicOffNotifications,
    /// Tests: a number no other backend in this process has, so what one
    /// test's engine did is never read as another's.
    #[cfg(test)]
    pub(crate) test_id: u64,
    /// Tests: what the voice detector answers, in place of the bundled
    /// tool (`None`: the tool, which tests don't have).
    #[cfg(test)]
    pub(crate) test_voice_detector: Mutex<Option<Result<std::time::Duration, String>>>,
    /// Tests: holds the next voice check until the first channel gets a
    /// message, then sends its verdict on the second (`dictation`).
    #[cfg(test)]
    pub(crate) test_voice_detector_hold: Mutex<Option<crate::dictation::DetectorHold>>,
    /// Tests: the dictation stops dead there, as a kill would stop it.
    #[cfg(test)]
    pub(crate) test_kill_at: Mutex<Option<crate::dictation::KillAt>>,
    /// Tests: what [`Backend::paste_target_at_stop`] reads in place of the
    /// desktop, which unit tests never read: each read takes the first entry
    /// while more than one is left, then reads the last one again. Empty
    /// (until a test says): unknown.
    #[cfg(test)]
    pub(crate) test_foreground: Mutex<Vec<output::StopTarget>>,
}

impl BackendState {
    pub fn new(
        db: Database,
        audio_temp_dir: std::path::PathBuf,
        dirs: crate::data_hygiene::DataDirs,
    ) -> Self {
        let mic_memory = std::sync::Arc::new(crate::mic_check::MicMemory::open(
            dirs.data_dir.join(crate::mic_check::MicMemory::FILE_NAME),
        ));
        Self(std::sync::Arc::new(Backend {
            mic_memory,
            mic_off_notifications: Default::default(),
            #[cfg(test)]
            test_id: {
                static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            },
            #[cfg(test)]
            test_voice_detector: Mutex::new(None),
            #[cfg(test)]
            test_voice_detector_hold: Mutex::new(None),
            #[cfg(test)]
            test_foreground: Mutex::new(Vec::new()),
            #[cfg(test)]
            test_kill_at: Mutex::new(None),
            dirs,
            started: std::time::SystemTime::now(),
            #[cfg(test)]
            test_started: Mutex::new(None),
            app_state: Mutex::new(AppStateMachine::default()),
            audio: Mutex::new(audio::AudioService::new(audio_temp_dir)),
            db: Mutex::new(db),
            model_downloads: DownloadRegistry::default(),
            incremental: crate::incremental::Registry::default(),
            github_device_flows: crate::github_oauth::DeviceFlowRegistry::default(),
            github_sync_lock: Mutex::default(),
            settings_writes: Mutex::new(()),
            pending_transform: Mutex::new(None),
            paste_target: Mutex::new(None),
            next_dictation: Default::default(),
            send_voice: Default::default(),
            reports: Default::default(),
            unsaved_last_transcript: Mutex::new(None),
        }))
    }
}

impl Backend {
    pub(crate) fn next_dictation(&self) -> &crate::next_dictation::NextDictation {
        &self.next_dictation
    }

    pub(crate) fn send_voice(&self) -> &crate::send_voice::SendVoice {
        &self.send_voice
    }

    pub(crate) fn reports(&self) -> &crate::ambient::reports::Reports {
        &self.reports
    }

    /// Records where the dictation that is stopping should paste. `None`
    /// clears it: a dictation starting, so nothing carries over.
    pub fn set_paste_target(&self, target: Option<output::StopTarget>) {
        if let Ok(mut slot) = self.paste_target.lock() {
            *slot = target;
        }
    }

    /// What the user has in front right now, for a stop to pin
    /// ([`output::paste_target_at_stop`]); in unit tests, what the test says.
    #[cfg(not(test))]
    pub(crate) fn paste_target_at_stop(&self) -> output::StopTarget {
        output::paste_target_at_stop()
    }

    #[cfg(test)]
    pub(crate) fn paste_target_at_stop(&self) -> output::StopTarget {
        let mut reads = self
            .test_foreground
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if reads.len() > 1 {
            reads.remove(0)
        } else {
            reads
                .first()
                .copied()
                .unwrap_or(output::StopTarget::Unknown)
        }
    }

    /// The paste target recorded at the dictation's stop, which stays for
    /// [`Self::take_paste_target`].
    pub(crate) fn paste_target(&self) -> Option<output::StopTarget> {
        self.paste_target.lock().ok().and_then(|slot| *slot)
    }

    /// Takes the paste target recorded at the dictation's stop (consumed once).
    pub fn take_paste_target(&self) -> Option<output::StopTarget> {
        self.paste_target
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
    }

    /// Remembers (or, with `None`, forgets) a dictation that could not be
    /// saved.
    pub fn set_unsaved_last_transcript(&self, transcript: Option<Transcript>) {
        if let Ok(mut slot) = self.unsaved_last_transcript.lock() {
            *slot = transcript;
        }
    }

    /// Forgets a dictation that could not be saved, unless it was made after
    /// the user agreed to a clear at `confirmed`.
    pub(crate) fn forget_unsaved_confirmed(&self, confirmed: chrono::DateTime<chrono::Utc>) {
        if let Ok(mut slot) = self.unsaved_last_transcript.lock() {
            slot.take_if(|unsaved| !crate::db::made_since(unsaved.created_at, confirmed));
        }
    }

    /// Takes the recording away from a dictation that could not be saved, if
    /// `which` names it, and answers where its file is.
    pub(crate) fn take_unsaved_audio(
        &self,
        which: impl FnOnce(&Transcript) -> bool,
    ) -> Option<String> {
        let mut slot = self.unsaved_last_transcript.lock().ok()?;
        slot.as_mut()
            .filter(|unsaved| which(unsaved))?
            .audio_path
            .take()
    }

    /// The Last Transcript Buffer: an unsaved dictation when the last save
    /// failed (it is newer than anything in the database), else the saved one.
    pub fn last_transcript(&self) -> Result<Option<Transcript>, CommandError> {
        match self.unsaved() {
            Some(transcript) => Ok(Some(transcript)),
            None => self.db()?.get_last_transcript(),
        }
    }

    /// The entry whose save failed.
    fn unsaved(&self) -> Option<Transcript> {
        let slot = self.unsaved_last_transcript.lock().ok()?;
        slot.clone()
    }

    /// The last thing recorded, a dictation or a note, for Paste Last Audio.
    pub fn last_recorded(&self) -> Result<Option<Transcript>, CommandError> {
        let unsaved = self.unsaved().filter(Transcript::was_recorded);
        Ok(newer(unsaved, self.db()?.last_recorded()?))
    }

    /// The last note taken on this PC, for Paste Last Note.
    pub fn last_note(&self) -> Result<Option<Transcript>, CommandError> {
        let unsaved = self.unsaved().filter(Transcript::is_own_note);
        Ok(newer(unsaved, self.db()?.last_note()?))
    }

    /// Stashes the selection captured at the start of a voice transform. Every
    /// way a transform recording ends takes it back out (`take_pending_transform`
    /// on transcription, `discard_pending_transform` on cancel or a too-short
    /// recording). A leftover found here is stale and is dropped.
    pub fn set_pending_transform(&self, captured: crate::selection_transform::CapturedSelection) {
        if let Ok(mut slot) = self.pending_transform.lock() {
            *slot = Some(captured);
        }
    }

    /// Drops the pending transform. Called when a transform recording ends
    /// without a transcription.
    pub fn discard_pending_transform(&self) {
        drop(self.take_pending_transform());
    }

    /// Takes the pending transform selection, if any (consumed exactly once).
    pub fn take_pending_transform(&self) -> Option<crate::selection_transform::CapturedSelection> {
        self.pending_transform
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
    }

    pub fn app_state(&self) -> Result<std::sync::MutexGuard<'_, AppStateMachine>, CommandError> {
        self.app_state
            .lock()
            .map_err(|_| CommandError::new("state_lock_poisoned", "Could not access app state."))
    }

    pub fn db(&self) -> Result<std::sync::MutexGuard<'_, Database>, CommandError> {
        self.db
            .lock()
            .map_err(|_| CommandError::new("database_lock_poisoned", "Could not access database."))
    }

    /// Tests: whether no one holds the database right now.
    #[cfg(test)]
    pub(crate) fn db_is_free(&self) -> bool {
        self.db.try_lock().is_ok()
    }

    pub fn audio(&self) -> Result<std::sync::MutexGuard<'_, audio::AudioService>, CommandError> {
        self.audio.lock().map_err(|_| {
            CommandError::new("audio_lock_poisoned", "Could not access audio service.")
        })
    }

    pub(crate) fn mic_memory(&self) -> &std::sync::Arc<crate::mic_check::MicMemory> {
        &self.mic_memory
    }

    pub(crate) fn mic_off_notifications(&self) -> &crate::mic_check::MicOffNotifications {
        &self.mic_off_notifications
    }

    pub fn dirs(&self) -> &crate::data_hygiene::DataDirs {
        &self.dirs
    }

    /// When this run's engine was built.
    pub(crate) fn started(&self) -> std::time::SystemTime {
        #[cfg(test)]
        if let Some(started) = *self
            .test_started
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            return started;
        }
        self.started
    }

    /// A start later than the real one (a test of what the next start
    /// does).
    #[cfg(test)]
    pub(crate) fn set_started(&self, started: std::time::SystemTime) {
        *self
            .test_started
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(started);
    }

    pub fn model_downloads(&self) -> &DownloadRegistry {
        &self.model_downloads
    }

    pub fn github_device_flows(&self) -> &crate::github_oauth::DeviceFlowRegistry {
        &self.github_device_flows
    }

    /// Acquires the GitHub-sync mutex, held for the duration of one sync entry
    /// point so syncs run one at a time. It guards which days the backup is
    /// known to have. Each is noted whole, after its file was compared, so a
    /// poisoned lock (a prior sync thread panicked while holding it) carries no
    /// corrupt state: recover with `into_inner` and carry on.
    pub fn github_sync_lock(&self) -> std::sync::MutexGuard<'_, crate::github_backup::DaysSeen> {
        self.github_sync_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The settings write lock. Take it (via `settings_store::lock`) before
    /// the database lock whenever settings are read in order to be written.
    pub fn settings_writes(&self) -> &Mutex<()> {
        &self.settings_writes
    }

    /// Active incremental transcription sessions, keyed by recording session
    /// id.
    pub fn incremental(&self) -> &crate::incremental::Registry {
        &self.incremental
    }

    pub fn transition_app_state(&self, event: AppEvent) -> Result<AppStateSnapshot, CommandError> {
        self.app_state()?
            .transition(event)
            .map_err(|error| CommandError::new("invalid_state_transition", error.to_string()))
    }
}
