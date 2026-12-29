//! The time zones the backup's files were written in. A file is named, and
//! its entries are timed, by the PC's zone at the time of the backup, and the
//! PC can be in another one when an entry is deleted. The files say nothing
//! about it, so this computer remembers the zones it backed up in, and an
//! entry deleted here is looked for where each of them puts it.

use chrono::{DateTime, Datelike, Local, Offset, TimeZone, Utc};
use serde::{Deserialize, Serialize};

use crate::transcript::Transcript;

/// The PC's offset from UTC at `at`, in minutes, by the zone it is in now.
fn local_at(at: DateTime<Utc>) -> i32 {
    at.with_timezone(&Local).offset().fix().local_minus_utc() / 60
}

/// A time zone, told by its offsets in minutes on January 1 and July 1. That
/// is as much as is needed: no name, which each system has its own for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Zone(i32, i32);

impl Zone {
    /// The one the PC is in now.
    pub(crate) fn here() -> Self {
        let year = Utc::now().year();
        let on = |month| {
            let noon = Utc.with_ymd_and_hms(year, month, 1, 12, 0, 0);
            noon.single().map(local_at).unwrap_or_default()
        };
        Self(on(1), on(7))
    }

    #[cfg(test)]
    pub(crate) fn new(january: i32, july: i32) -> Self {
        Self(january, july)
    }

    /// Its offsets at `at`, the likelier first: two in the months in which
    /// the clocks change somewhere, and exactly the one when the PC is there.
    fn offsets_at(self, at: DateTime<Utc>) -> Vec<i32> {
        if self == Self::here() {
            return vec![local_at(at)];
        }
        match at.month() {
            12 | 1 | 2 => vec![self.0],
            5..=8 => vec![self.1],
            4 | 9 | 10 => vec![self.1, self.0],
            _ => vec![self.0, self.1],
        }
    }
}

/// What is known about the zones an entry's file may have been written in.
#[derive(Debug, Default)]
pub struct ZonesSeen {
    /// Those backed up in, the last one last.
    pub backed_up_in: Vec<Zone>,
    /// The offsets the entries here were recorded at, with a time each.
    pub recorded_at: Vec<(i32, DateTime<Utc>)>,
}

impl ZonesSeen {
    /// The offsets `item`'s time may have been written with, the likeliest
    /// first. Only ones there is a sign of: the same words said an hour or a
    /// day apart are two entries, so none is guessed.
    pub(super) fn offsets_of(&self, item: &Transcript) -> Vec<i32> {
        let at = item.created_at;
        let last_first = self.backed_up_in.iter().rev();
        let mut offsets: Vec<i32> = last_first.flat_map(|zone| zone.offsets_at(at)).collect();
        offsets.push(local_at(at));
        match item.utc_offset_minutes {
            Some(own) => offsets.push(own),
            // One from before Scribe noted it (database version 5): the PC
            // was where the others were recorded.
            None => {
                for &(offset, then) in &self.recorded_at {
                    if offset == local_at(then) {
                        continue;
                    }
                    // Summer time there most likely begins as it does here.
                    offsets.push(offset + local_at(at) - local_at(then));
                    offsets.push(offset);
                }
            }
        }
        let mut seen = Vec::new();
        offsets.retain(|offset| {
            let new = !seen.contains(offset);
            seen.push(*offset);
            new
        });
        offsets
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    fn entry(created_at: &str, offset: Option<i32>) -> Transcript {
        let mut entry = Transcript::new_last_buffer("words", None, None, None).unwrap();
        entry.created_at = at(created_at);
        entry.utc_offset_minutes = offset;
        entry
    }

    #[test]
    fn only_zones_there_is_a_sign_of_are_looked_in() {
        let (summer, winter) = ("2026-07-10T12:00:00Z", "2026-01-10T12:00:00Z");
        let here = |time: &str| local_at(at(time));
        let away = |time: &str| here(time) - 165;
        // Never anywhere else: one place, summer and winter.
        let stayed = ZonesSeen {
            backed_up_in: vec![Zone::here()],
            recorded_at: vec![(here(summer), at(summer)), (here(winter), at(winter))],
        };
        for time in [summer, winter] {
            for offset in [None, Some(here(time))] {
                assert_eq!(stayed.offsets_of(&entry(time, offset)), [here(time)]);
            }
        }
        // Where it was recorded, also when nothing else is known.
        let nothing = ZonesSeen::default();
        assert_eq!(
            nothing.offsets_of(&entry(summer, Some(away(summer)))),
            [here(summer), away(summer)]
        );
        // The last zone backed up in comes first.
        let moved = ZonesSeen {
            backed_up_in: vec![Zone::here(), Zone::new(-485, -425)],
            recorded_at: Vec::new(),
        };
        assert_eq!(moved.offsets_of(&entry(winter, None)), [-485, here(winter)]);
        assert_eq!(moved.offsets_of(&entry(summer, None)), [-425, here(summer)]);
        let march = "2026-03-20T12:00:00Z";
        assert_eq!(
            moved.offsets_of(&entry(march, None)),
            [-485, -425, here(march)]
        );
        // An old entry goes by the others, one with its own offset does not.
        let others = ZonesSeen {
            backed_up_in: Vec::new(),
            recorded_at: vec![(away(winter), at(winter))],
        };
        let offsets = others.offsets_of(&entry(summer, None));
        assert_eq!(offsets[..2], [here(summer), away(summer)]);
        assert!(offsets[2..].iter().all(|offset| *offset == away(winter)));
        assert_eq!(
            others.offsets_of(&entry(summer, Some(here(summer)))),
            [here(summer)]
        );
    }
}
