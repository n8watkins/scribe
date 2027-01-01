//! What the Listening page and the setup of all-day listening show, with no
//! toolkit in it: every word that changes, which control waits, and what a
//! change asks first.
//!
//! What the user chose in the setup is here and nowhere else until its last
//! button is pressed: leaving it halfway stores nothing.

use scribe_core::{ambient::shown, error::CommandError};

use super::engine::{
    CallsState, Change, DeleteFromTimelineToo, ListeningSettings, Mic, Now, RoomState, SHORT_KEEP,
    Setup, Speech, Status, Turned,
};
use crate::on_screen::{Main, Mark};
use crate::pages::history::model::Confirm;
pub use crate::pages::microphone::model::error_text;
use crate::pages::microphone::model::{Resolved, clean_mic_name, resolve};

/// The rows of "Keep text and audio".
pub const KEEP_OPTIONS: [&str; 2] = ["Forever", "30 days"];
/// The first row of "Microphone".
pub const SAME_MIC: &str = "Same as dictation";
/// How often the status is asked before the page stops waiting for the start
/// the user asked for: about five seconds.
const PATIENCE: u8 = 10;

/// The row of [`KEEP_OPTIONS`] for a setting, and back.
pub fn keep_row(days: Option<u16>) -> i32 {
    i32::from(days.is_some())
}

pub fn keep_days(row: i32) -> Option<u16> {
    (row == 1).then_some(SHORT_KEEP)
}

/// The rows of "When I delete in History", in the order shown.
const HISTORY_ROWS: [DeleteFromTimelineToo; 3] = [
    DeleteFromTimelineToo::Ask,
    DeleteFromTimelineToo::Never,
    DeleteFromTimelineToo::Always,
];

pub fn history_row(choice: DeleteFromTimelineToo) -> i32 {
    let row = HISTORY_ROWS.iter().position(|row| *row == choice);
    row.and_then(|row| i32::try_from(row).ok()).unwrap_or(0)
}

pub fn history_choice(row: i32) -> DeleteFromTimelineToo {
    let row = usize::try_from(row).ok();
    row.and_then(|row| HISTORY_ROWS.get(row).copied())
        .unwrap_or_default()
}

/// What the user pressed, until the engine follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Wanted {
    on: bool,
    /// The engine has answered; how often it may still be asked.
    left: Option<u8>,
}

/// A save to run, and how to undo it if the engine refuses it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Save {
    pub change: Change,
    pub undo: Change,
}

/// The four steps of the setup.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    #[default]
    What,
    OtherPeople,
    Kept,
    RoomTest,
}

impl Step {
    pub const ALL: [Step; 4] = [Step::What, Step::OtherPeople, Step::Kept, Step::RoomTest];

    /// 1 to 4, as shown.
    pub fn number(self) -> i32 {
        self as i32 + 1
    }

    fn after(self) -> Option<Step> {
        Self::ALL.get(self as usize + 1).copied()
    }

    fn before(self) -> Option<Step> {
        (self as usize).checked_sub(1).map(|at| Self::ALL[at])
    }
}

/// The setup while it is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupModel {
    pub step: Step,
    pub everyone_agrees: bool,
    pub saves_audio: bool,
    pub keep_days: Option<u16>,
    /// Where the room test is.
    pub room: RoomState,
    /// The last button was pressed and the engine has not answered.
    pub finishing: bool,
    pub error: Option<String>,
}

impl SetupModel {
    fn choices(&self) -> Setup {
        Setup {
            everyone_agrees: self.everyone_agrees,
            saves_audio: self.saves_audio,
            keep_days: self.keep_days,
        }
    }

    pub fn can_go_on(&self) -> bool {
        self.step != Step::OtherPeople || self.everyone_agrees
    }

    /// What Scribe understood in the room test, or "".
    pub fn heard(&self) -> &str {
        match &self.room {
            RoomState::Heard(text) => text,
            _ => "",
        }
    }

    /// What the room test does now, or "" when that is in [`Self::heard`] or
    /// [`Self::room_problem`].
    pub fn room_text(&self) -> &'static str {
        match self.room {
            RoomState::Opening => "Opening the microphone…",
            RoomState::Listening => "Listening. Say a sentence.",
            RoomState::Hearing => "Hearing you…",
            RoomState::Writing => "Writing it down…",
            _ => "",
        }
    }

    /// Why the room test has no text, or "".
    pub fn room_problem(&self) -> String {
        match &self.room {
            RoomState::NothingHeard => {
                "Scribe heard no words. Move the microphone closer or speak up, then try again."
                    .into()
            }
            RoomState::Muted => {
                "No sound comes from your microphone. Check that it isn't muted.".into()
            }
            RoomState::NoMicrophone(why) | RoomState::NoModel(why) => why.clone(),
            RoomState::NoText => "The speech model gave no answer. Try again.".into(),
            _ => String::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListeningModel {
    pub settings: ListeningSettings,
    /// The stored settings were read, so that no control shows a default as
    /// if it were the user's choice and takes a click on it.
    pub loaded: bool,
    /// A save is running: every setting waits.
    pub saving: bool,
    /// Everything is being deleted.
    pub deleting: bool,
    /// The last thing that failed, until the next one is asked for.
    pub error: Option<String>,
    /// None until they were read.
    pub mics: Option<Vec<Mic>>,
    pub mics_error: Option<String>,
    pub speech: Speech,
    pub now: Now,
    wanted: Option<Wanted>,
    pub setup: Option<SetupModel>,
}

fn is_on(status: Option<Status>) -> bool {
    match status {
        None | Some(Status::Off | Status::Paused { until: None }) => false,
        Some(
            Status::Starting
            | Status::Listening
            | Status::Paused { until: Some(_) }
            | Status::Away(_)
            | Status::Problem(_),
        ) => true,
    }
}

impl ListeningModel {
    // ---- the settings ----

    /// Whether the settings can be changed now.
    pub fn ready(&self) -> bool {
        self.loaded && !self.saving && !self.deleting
    }

    /// The user changed a setting: shown at once, and the save to run, or
    /// `None` when nothing changes or one is running.
    pub fn change(&mut self, change: Change) -> Option<Save> {
        if !self.ready() {
            return None;
        }
        let undo = match &change {
            Change::StartsWithScribe(_) => {
                Change::StartsWithScribe(self.settings.starts_with_scribe)
            }
            Change::Mic(_) => Change::Mic(self.settings.mic_id.clone()),
            Change::AsksWhenAway(_) => Change::AsksWhenAway(self.settings.asks_when_away),
            Change::ShowsMark(_) => Change::ShowsMark(self.settings.shows_mark),
            Change::OpenSound(_) => Change::OpenSound(self.settings.open_sound),
            Change::SavesAudio(_) => Change::SavesAudio(self.settings.saves_audio),
            Change::KeepDays(_) => Change::KeepDays(self.settings.keep_days),
            Change::HistoryDeletes(_) => Change::HistoryDeletes(self.settings.history_deletes),
            Change::AsksAboutCalls(_) => Change::AsksAboutCalls(self.settings.asks_about_calls),
        };
        if undo == change {
            return None;
        }
        self.error = None;
        self.saving = true;
        self.settings.apply(&change);
        Some(Save { change, undo })
    }

    /// The save's answer: the stored settings, or the refusal.
    pub fn saved(&mut self, save: &Save, answer: Result<ListeningSettings, CommandError>) {
        self.saving = false;
        match answer {
            Ok(stored) => self.settings = stored,
            Err(error) => {
                self.settings.apply(&save.undo);
                self.error = Some(error_text(&error));
            }
        }
    }

    /// The stored settings, read or changed elsewhere. A save that is running
    /// wins: its answer comes next.
    pub fn follow(&mut self, settings: ListeningSettings) {
        if !self.saving {
            self.settings = settings;
        }
        self.loaded = true;
    }

    /// What `change` erases of what was kept until now, asked before it is
    /// made. Before the setup there is nothing yet.
    pub fn asks_first(&self, change: &Change) -> Option<Confirm> {
        if !self.settings.set_up || !self.ready() {
            return None;
        }
        let (title, message, confirm) = match change {
            Change::SavesAudio(false) if self.settings.saves_audio => (
                "Stop saving audio?",
                "Scribe also deletes the audio it saved until now. The text stays, and so do the recordings in History.",
                "Stop and delete",
            ),
            Change::KeepDays(Some(_)) if self.settings.keep_days.is_none() => (
                "Keep only 30 days?",
                "Scribe deletes all text and audio older than 30 days now, and does so every day from now on. What is in History stays.",
                "Keep 30 days",
            ),
            _ => return None,
        };
        Some(Confirm {
            title: title.into(),
            message: message.into(),
            confirm: confirm.into(),
        })
    }

    // ---- the switch ----

    /// How "Listen all day" stands: what the user pressed, until the engine
    /// follows.
    pub fn on(&self) -> bool {
        self.wanted
            .map_or_else(|| is_on(self.now.status), |wanted| wanted.on)
    }

    /// The user pressed the switch.
    pub fn turning(&mut self, on: bool) {
        self.wanted = Some(Wanted { on, left: None });
        self.error = None;
    }

    /// What came of it.
    pub fn turned(&mut self, on: bool, answer: Result<Turned, CommandError>) {
        // Pressed again meanwhile: that answer comes next.
        if self.wanted.is_some_and(|wanted| wanted.on == on) {
            self.wanted = None;
        }
        // A guest who has to agree first is among what `note` says.
        if let Err(error) = answer {
            self.error = Some(error_text(&error));
        }
    }

    /// How listening is doing, asked again. Whether anything shown may have
    /// changed.
    pub fn look(&mut self, now: Now) -> bool {
        let wanted = self.wanted;
        let status = now.status;
        let news = self.now != now;
        self.now = now;
        if let Some(Wanted {
            on,
            left: Some(left),
        }) = self.wanted
        {
            self.wanted = match left.checked_sub(1) {
                Some(left) if is_on(status) != on => Some(Wanted {
                    on,
                    left: Some(left),
                }),
                _ => None,
            };
        }
        news || self.wanted != wanted
    }

    /// The line under "Listen all day".
    pub fn switch_text(&self) -> String {
        if !self.loaded {
            // Its line is there already, so that nothing moves down.
            return " ".into();
        }
        if !self.settings.set_up {
            return "Not set up yet. Turn it on to go through the setup.".into();
        }
        match self.settings.key.as_str() {
            "" => "You can give it a key on the Hotkeys page.".into(),
            key => format!("{} turns it off and on, in any app.", key_name(key)),
        }
    }

    /// The amber line under it: what keeps it from listening or from writing,
    /// or "".
    pub fn note(&self) -> String {
        if self.deleting || !self.loaded {
            return String::new();
        }
        let shown = self.now.shown.as_ref();
        let state = shown.filter(|_| self.settings.set_up && self.wanted.is_none());
        match state {
            Some(shown) if shown.main == Main::Listening(shown::Main::Answer) => {
                format!("{}. The question is on the Timeline.", shown.text)
            }
            Some(shown) if self.keeps_it_from_listening(shown.mark) => format!("{}.", shown.text),
            _ => self.speech_note().into(),
        }
    }

    fn keeps_it_from_listening(&self, mark: Mark) -> bool {
        match mark {
            // While Scribe asks whether anybody is still there, it listens.
            Mark::None | Mark::Listening | Mark::Answer => false,
            // Paused by the user it is off, which the switch says.
            Mark::Paused => self.on(),
            // It doesn't listen to the room during a recorded call, and the red
            // mark says what it does.
            Mark::Away | Mark::Problem | Mark::Recording => true,
        }
    }

    /// Why nothing heard becomes text at once, or "".
    pub fn speech_note(&self) -> &'static str {
        match self.speech {
            Speech::Ready => "",
            Speech::NoModel => {
                "There is no speech model yet, so no text appears. Get one on Models & language."
            }
            Speech::WaitsForDictation => {
                "The text waits for your next dictation, because \"Keep the speech model loaded\" is off on Models & language."
            }
        }
    }

    // ---- calls ----

    /// Whether the page has the card about calls.
    pub fn has_calls(&self) -> bool {
        self.now.calls.is_some()
    }

    /// Why Scribe can't ask about calls though it should, or "".
    pub fn calls_note(&self) -> String {
        match self.now.calls {
            Some(CallsState::CannotStart(why)) if self.settings.asks_about_calls => {
                format!("{}. {}", why.text_for_calls(), why.help())
            }
            _ => String::new(),
        }
    }

    // ---- the microphone ----

    fn resolved(&self) -> Resolved {
        resolve(self.mics.as_deref(), self.settings.mic_id.as_deref())
    }

    /// Whether the chosen microphone is not among the connected ones (or
    /// those are not known), so that it needs a row of its own.
    fn chosen_is_missing(&self) -> bool {
        self.settings.mic_id.is_some()
            && !matches!(
                self.resolved(),
                Resolved::Device {
                    fell_back: false,
                    ..
                }
            )
    }

    /// The rows of "Microphone" and what each one saves ("" for the one
    /// dictation uses).
    pub fn mic_rows(&self) -> Vec<(String, String)> {
        let mut rows = vec![(SAME_MIC.to_string(), String::new())];
        let connected = self.mics.iter().flatten();
        rows.extend(connected.map(|mic| (clean_mic_name(&mic.name), mic.id.clone())));
        if self.chosen_is_missing()
            && let Some(id) = &self.settings.mic_id
        {
            let name = match self.mics {
                Some(_) => "Not connected",
                None => "Your microphone",
            };
            rows.push((name.into(), id.clone()));
        }
        rows
    }

    pub fn mic_row(&self) -> usize {
        let Some(chosen) = &self.settings.mic_id else {
            return 0;
        };
        let id = match self.resolved() {
            Resolved::Device {
                mic,
                fell_back: false,
            } => mic.id,
            _ => chosen.clone(),
        };
        let rows = self.mic_rows();
        rows.iter().position(|(_, row)| *row == id).unwrap_or(0)
    }

    /// The amber line under "Microphone", or "".
    pub fn mic_note(&self) -> String {
        if let Some(error) = &self.mics_error {
            return error.clone();
        }
        if self.mics.is_some() && self.chosen_is_missing() {
            return "The one you chose isn't connected. Until it is, Scribe uses your default microphone.".into();
        }
        String::new()
    }

    // ---- the setup ----

    /// Opens the setup at its first step; not when it is complete, and not
    /// while everything is being deleted.
    pub fn open_setup(&mut self) {
        if self.setup.is_some() || self.settings.set_up || self.deleting {
            return;
        }
        self.setup = Some(SetupModel {
            step: Step::default(),
            everyone_agrees: false,
            saves_audio: self.settings.saves_audio,
            keep_days: self.settings.keep_days,
            room: RoomState::Opening,
            finishing: false,
            error: None,
        });
    }

    /// Changes something in the setup, unless its end was asked for.
    pub fn in_setup(&mut self, edit: impl FnOnce(&mut SetupModel)) {
        if let Some(setup) = self.setup.as_mut().filter(|setup| !setup.finishing) {
            edit(setup);
        }
    }

    pub fn step(&self) -> Option<Step> {
        self.setup.as_ref().map(|setup| setup.step)
    }

    pub fn next_step(&mut self) {
        self.in_setup(|setup| {
            if let Some(next) = setup.step.after().filter(|_| setup.can_go_on()) {
                setup.step = next;
                setup.error = None;
            }
        });
    }

    pub fn step_back(&mut self) {
        self.in_setup(|setup| {
            if let Some(last) = setup.step.before() {
                setup.step = last;
                setup.error = None;
            }
        });
    }

    /// Closes the setup, and forgets what was chosen in it.
    pub fn leave_setup(&mut self) {
        if self.setup.as_ref().is_some_and(|setup| !setup.finishing) {
            self.setup = None;
        }
    }

    /// The last button: what to save, or `None` when it is not the last step
    /// or not everyone agrees.
    pub fn finish(&mut self) -> Option<Setup> {
        let setup = self.setup.as_mut()?;
        if setup.step != Step::RoomTest || !setup.everyone_agrees || setup.finishing {
            return None;
        }
        setup.finishing = true;
        setup.error = None;
        Some(setup.choices())
    }

    pub fn finished(&mut self, answer: Result<(), CommandError>) {
        match answer {
            Ok(()) => {
                self.setup = None;
                self.wanted = Some(Wanted {
                    on: true,
                    left: Some(PATIENCE),
                });
            }
            Err(error) => {
                if let Some(setup) = &mut self.setup {
                    setup.finishing = false;
                    setup.error = Some(error_text(&error));
                }
            }
        }
    }
}

/// "Ctrl+Alt+L" as the user reads it.
fn key_name(key: &str) -> String {
    key.replace("Backquote", "~")
}

/// The same as its key cap shows it: "Ctrl Alt L".
pub fn key_cap(key: &str) -> String {
    key_name(key).replace('+', " ")
}

/// "Delete all": what goes, and what stays.
pub fn delete_confirm() -> Confirm {
    Confirm {
        title: "Delete all listening data?".into(),
        message: "Everything on the Timeline goes: all text, audio and titles. Listening is turned off. Your dictations and notes in History stay, and so do these settings. This can't be undone.".into(),
        confirm: "Delete all".into(),
    }
}
