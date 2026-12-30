//! How often each hotkey is used, per local day, kept on this PC only. It
//! holds an action, a date and a number: never what was said, nor where it
//! was pasted. "Keep usage stats" turns it off, and its delete takes these
//! too ([`crate::usage_stats`]).
//!
//! A dictation counts once, under the hotkey that started it: the press or
//! release that ends it does not, nor does a press that did nothing (no
//! microphone, no text to paste, nothing to discard).
//! A desktop shortcut that runs `Scribe toggle` ([`crate::remote_command`])
//! counts as the hotkey it stands for. The tray and the window's buttons do
//! not count, nor do the keys of all-day listening.

use chrono::{DateTime, Local, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use crate::{core::Core, dictation_worker::Intent};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyUse {
    /// Started a dictation with hold to talk.
    HoldToTalk,
    /// Started a dictation with the toggle, alone or with A.
    ToggleDictation,
    /// Started a note.
    NoteDictation,
    /// Started a spoken instruction for the selected text.
    TransformSelection,
    PasteLastTranscript,
    PasteLastAudio,
    PasteLastNote,
    /// Dropped a recording.
    DiscardDictation,
    OpenDashboard,
}

impl HotkeyUse {
    /// What a hotkey's `intent` counts as when it does something.
    pub(crate) fn of(intent: Intent) -> Option<Self> {
        match intent {
            Intent::StartHold => Some(Self::HoldToTalk),
            Intent::Toggle | Intent::ToggleVoice => Some(Self::ToggleDictation),
            Intent::ToggleNote => Some(Self::NoteDictation),
            Intent::ToggleTransform => Some(Self::TransformSelection),
            Intent::PasteLast => Some(Self::PasteLastTranscript),
            Intent::PasteLastAudio => Some(Self::PasteLastAudio),
            Intent::PasteLastNote => Some(Self::PasteLastNote),
            Intent::Cancel => Some(Self::DiscardDictation),
            Intent::Stop | Intent::StartFromTray => None,
        }
    }
}

/// The uses of one hotkey on one day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyUseCount {
    /// The PC's local date.
    pub date: NaiveDate,
    pub action: HotkeyUse,
    pub uses: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyUses {
    /// When Scribe began counting: nothing is known of the time before.
    pub counted_since: Option<DateTime<Utc>>,
    /// Only the days and hotkeys with a use, oldest first.
    pub days: Vec<HotkeyUseCount>,
}

/// Counts a use now, on a thread of its own: the callers handle the hotkeys
/// or the recording, and the next press must not wait for the database. A
/// use that can't be saved soon is not counted.
pub(crate) fn count(core: &Core, action: HotkeyUse) {
    let day = Local::now().date_naive();
    let core = core.clone();
    let counting = std::thread::Builder::new()
        .name("scribe-hotkey-uses".to_string())
        .spawn(move || save(&core, day, action));
    if let Err(error) = counting {
        log::warn!("Could not count a hotkey use: {error}");
    }
}

fn save(core: &Core, day: NaiveDate, action: HotkeyUse) {
    let saved = core.backend().db().and_then(|db| {
        if db.get_settings()?.keep_usage_stats {
            db.count_hotkey_use(day, action)?;
        }
        Ok(())
    });
    if let Err(error) = saved {
        log::warn!("Could not count a hotkey use: {}", error.message);
    }
}

/// [`count`], done when it returns.
#[cfg(test)]
pub(crate) fn count_now(core: &Core, action: HotkeyUse) {
    save(core, Local::now().date_naive(), action);
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::core::test_core::TestCore;

    #[test]
    fn a_use_is_saved_under_the_local_day() {
        let test = TestCore::new();
        count(&test.core, HotkeyUse::PasteLastTranscript);
        let saved = || {
            let db = test.core.backend().db().unwrap();
            db.hotkey_uses(NaiveDate::MIN).unwrap().days
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while saved().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let days = saved();
        assert_eq!(days.len(), 1, "{days:?}");
        assert_eq!(days[0].action, HotkeyUse::PasteLastTranscript);
        assert_eq!(days[0].uses, 1);
        let today = Local::now().date_naive();
        assert!((today - days[0].date).num_days() <= 1, "{days:?}");
    }
}
