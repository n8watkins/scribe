//! How often each hotkey is used, per local day, kept on this PC only. It
//! holds an action, a date and a number: never what was said, nor where it
//! was pasted.
//!
//! A dictation counts once, under the hotkey that asked for its start: the
//! press or release that ends it does not, nor does a press that did nothing.
//! A desktop shortcut that runs `Scribe toggle` ([`crate::remote_command`])
//! counts as the hotkey it stands for. The tray and the window's buttons do
//! not count.

use chrono::{DateTime, Local, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use crate::{core::Core, dictation_worker::Intent};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyUse {
    /// Started a dictation with hold to talk.
    HoldToTalk,
    /// Started a dictation with the toggle.
    ToggleDictation,
    /// Started a note.
    NoteDictation,
    /// Started a spoken instruction for the selected text.
    TransformSelection,
    PasteLastTranscript,
    /// Dropped a recording.
    DiscardDictation,
    OpenDashboard,
}

impl HotkeyUse {
    /// What a hotkey's `intent` counts as when it did something.
    pub(crate) fn of(intent: Intent) -> Option<Self> {
        match intent {
            Intent::StartHold => Some(Self::HoldToTalk),
            Intent::Toggle => Some(Self::ToggleDictation),
            Intent::ToggleNote => Some(Self::NoteDictation),
            Intent::ToggleTransform => Some(Self::TransformSelection),
            Intent::PasteLast => Some(Self::PasteLastTranscript),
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

/// Counts a use on a thread of its own: a hotkey never waits for the
/// database.
pub(crate) fn count(core: &Core, action: HotkeyUse) {
    let day = Local::now().date_naive();
    let core = core.clone();
    std::thread::spawn(move || {
        let saved = core
            .backend()
            .db()
            .and_then(|db| db.count_hotkey_use(day, action));
        if let Err(error) = saved {
            log::warn!("Could not count a hotkey use: {}", error.message);
        }
    });
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::{core::test_core::TestCore, hotkeys::ActionTarget};

    #[test]
    fn a_hotkey_is_counted_in_the_database_and_the_tray_is_not() {
        let test = TestCore::new();
        // Nothing records, so a discard does nothing.
        test.core.submit(Intent::Cancel);
        crate::dictation_worker::submit(&test.core, Intent::PasteLast);
        test.core.submit(Intent::PasteLast);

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
    }
}
