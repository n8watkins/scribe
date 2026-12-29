//! One day's Markdown file in the GitHub backup, and how what is on this
//! computer is put together with what the backup already holds.
//!
//! The backup outlives this computer's history. Dictations go from here by
//! age, with "Clear history", with a lost database or a new computer, and
//! none of that may take them out of the backup. So a day's file is never
//! simply replaced by the entries still here ([`merge`]):
//!
//! 1. Every entry here is written, as it reads now.
//! 2. An entry only the backup has stays, as it is there.
//! 3. Except one the person deleted or edited here, one at a time: that
//!    version leaves the backup at the next sync ([`Removed`]).
//!
//! The files have no ids (they are made to be read), so an entry is told by
//! its time and its words. Both sides go through the same reading
//! ([`parse`]), so whatever an entry's text looks like, one that is here is
//! found again in the file it was written to, and a file never grows by
//! being synced twice.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// An entry the person deleted here, or the words an edit replaced, for the
/// next sync to take out of the backup. Its text is not kept: only a hash.
///
/// Scribe up to 0.22.0 reads and writes the first four fields only, and drops
/// the others when it changes the list.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Removed {
    /// The day's file, `2026-06-12`.
    pub day: String,
    /// In the notes' files, or in the dictations'.
    pub note: bool,
    /// The entry's time as the file writes it, `3:51 PM`.
    pub time: String,
    hash: String,
    /// Where else it can be: the same moment in the other time zones a backup
    /// may have been written in, the likelier first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    also: Vec<Place>,
    /// The repositories it is still to be taken out of; none named is every
    /// one this computer backed up to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repos: Vec<String>,
}

/// A day's file and a time in it, as in [`Removed`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Place {
    pub day: String,
    pub time: String,
}

impl Removed {
    fn places(&self) -> impl Iterator<Item = (&str, &str)> {
        let first = (self.day.as_str(), self.time.as_str());
        let also = self.also.iter();
        std::iter::once(first).chain(also.map(|place| (place.day.as_str(), place.time.as_str())))
    }

    /// The days whose files can hold it.
    pub fn days(&self) -> impl Iterator<Item = &str> {
        self.places().map(|(day, _)| day)
    }

    /// The same, only in the files of these days. `None` when it is in none.
    pub fn only_on(&self, wanted: impl Fn(&str) -> bool) -> Option<Self> {
        let mut places = self.places().filter(|(day, _)| wanted(day));
        let (day, time) = places.next()?;
        Some(Self {
            day: day.to_string(),
            time: time.to_string(),
            also: places
                .map(|(day, time)| Place {
                    day: day.to_string(),
                    time: time.to_string(),
                })
                .collect(),
            ..self.clone()
        })
    }
}

/// An entry as a file holds it: its time line and what is under it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    time: String,
    body: String,
}

impl Entry {
    /// The entry's own words: a note's summary, added or made again later,
    /// does not make it another note.
    fn words(&self, note: bool) -> &str {
        if !note {
            return &self.body;
        }
        let mut words = self.body.as_str();
        while let Some((before, last)) = words.rsplit_once('\n') {
            if !last.starts_with('>') {
                break;
            }
            words = before;
        }
        // Only quoted lines with a blank one before them are a summary.
        match words.strip_suffix('\n') {
            Some(text) if words.len() < self.body.len() => text,
            _ => &self.body,
        }
    }

    fn hash(&self, note: bool) -> String {
        let digest = Sha256::digest(self.words(note).as_bytes());
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// Minutes since midnight.
    fn minutes(&self) -> u32 {
        minutes(&self.time).unwrap_or(0)
    }
}

/// `3:51 PM` in minutes since midnight; `None` for anything else.
fn minutes(time: &str) -> Option<u32> {
    let (clock, half) = time.split_once(' ')?;
    let (hour, minute) = clock.split_once(':')?;
    let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
    if minute.len() != 2 || hour.len() > 2 || !digits(minute) || !digits(hour) {
        return None;
    }
    let (hour, minute): (u32, u32) = (hour.parse().ok()?, minute.parse().ok()?);
    if !(1..=12).contains(&hour) || minute > 59 {
        return None;
    }
    let half = match half {
        "AM" => 0,
        "PM" => 12 * 60,
        _ => return None,
    };
    Some(hour % 12 * 60 + minute + half)
}

/// A file: what is above its first entry (the heading), and its entries.
#[derive(Debug, Default)]
struct DayFile {
    top: String,
    entries: Vec<Entry>,
}

fn parse(text: &str) -> DayFile {
    let mut top: Vec<&str> = Vec::new();
    let mut entries: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in text.lines() {
        let time = line
            .strip_prefix("**")
            .and_then(|rest| rest.strip_suffix("**"))
            .filter(|time| minutes(time).is_some());
        match (time, entries.last_mut()) {
            (Some(time), _) => entries.push((time, Vec::new())),
            (None, Some((_, body))) => body.push(line),
            (None, None) => top.push(line),
        }
    }
    DayFile {
        top: top.join("\n").trim().to_string(),
        entries: entries
            .into_iter()
            .map(|(time, body)| Entry {
                time: time.to_string(),
                body: body.join("\n").trim().to_string(),
            })
            .collect(),
    }
}

fn render(top: &str, entries: &[Entry]) -> String {
    let mut out = format!("{top}\n\n");
    for entry in entries {
        out.push_str(&format!("**{}**\n\n{}\n\n", entry.time, entry.body));
    }
    out
}

/// What an entry written as `rendered` leaves behind when it is deleted here
/// (more than one when its text holds a time line itself). `first` is where
/// the files have it, and `also` where else they can.
pub fn removed(first: &Place, also: &[Place], note: bool, rendered: &str) -> Vec<Removed> {
    parse(rendered)
        .entries
        .iter()
        .enumerate()
        .map(|(at, entry)| {
            // Only the entry's own time line is another in another time zone.
            let time_in = |place: &Place| match at {
                0 => place.time.clone(),
                _ => entry.time.clone(),
            };
            Removed {
                day: first.day.clone(),
                note,
                time: time_in(first),
                hash: entry.hash(note),
                also: also
                    .iter()
                    .map(|place| Place {
                        day: place.day.clone(),
                        time: time_in(place),
                    })
                    .collect(),
                repos: Vec::new(),
            }
        })
        .collect()
}

/// The day's file to write: `here`, the entries on this computer as a file
/// of their own, together with what only `there`, the backup's file, has,
/// less what was `removed` here and can be in this file. In the order of the
/// day. `None` when there is nothing to write: no entry here, and nothing to
/// take out there.
pub fn merge(here: &str, there: Option<&str>, removed: &[Removed], note: bool) -> Option<String> {
    let Some(there) = there.map(parse) else {
        return (!here.is_empty()).then(|| here.to_string());
    };
    let here = parse(here);
    let mut only_there = there.entries;
    // Entries here are matched by time and words first, then by words alone
    // (the computer's time zone changed since the file was written). What was
    // removed goes in between: another entry here with the same words must
    // not be taken for it, and be written again beside it.
    let mut unmatched = Vec::new();
    for entry in &here.entries {
        let same = only_there
            .iter()
            .position(|other| other.time == entry.time && other.words(note) == entry.words(note));
        match same {
            Some(at) => {
                only_there.remove(at);
            }
            None => unmatched.push(entry),
        }
    }
    let mut taken_out = false;
    for gone in removed {
        // One entry at most, in the likeliest place that has it.
        let at = gone.places().find_map(|(_, time)| {
            only_there
                .iter()
                .position(|other| other.time == time && other.hash(note) == gone.hash)
        });
        if let Some(at) = at {
            only_there.remove(at);
            taken_out = true;
        }
    }
    for entry in unmatched {
        if let Some(at) = only_there
            .iter()
            .position(|other| other.words(note) == entry.words(note))
        {
            only_there.remove(at);
        }
    }
    if here.entries.is_empty() && !taken_out {
        return None;
    }
    let top = if there.top.is_empty() {
        here.top
    } else {
        there.top
    };
    // Entries here that passed their window were the day's first ones, so
    // at the same minute what only the backup has comes first.
    let mut entries = only_there;
    entries.extend(here.entries);
    entries.sort_by_key(Entry::minutes);
    Some(render(&top, &entries))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(day: &str, time: &str) -> Place {
        Place {
            day: day.into(),
            time: time.into(),
        }
    }

    fn file(entries: &[(&str, &str)]) -> String {
        let entries: Vec<Entry> = entries
            .iter()
            .map(|(time, body)| Entry {
                time: time.to_string(),
                body: body.to_string(),
            })
            .collect();
        render("# June 12, 2026", &entries)
    }

    #[test]
    fn what_only_the_backup_has_stays() {
        let there = file(&[
            ("9:00 AM", "first"),
            ("12:05 PM", "noon"),
            ("3:51 PM", "last"),
        ]);
        let here = file(&[("3:51 PM", "last"), ("4:00 PM", "new")]);
        let merged = merge(&here, Some(&there), &[], false).unwrap();
        assert_eq!(
            merged,
            file(&[
                ("9:00 AM", "first"),
                ("12:05 PM", "noon"),
                ("3:51 PM", "last"),
                ("4:00 PM", "new"),
            ])
        );
        // Synced again, nothing is doubled.
        assert_eq!(merge(&here, Some(&merged), &[], false).unwrap(), merged);
    }

    #[test]
    fn a_deleted_entry_leaves_and_an_identical_one_stays() {
        let there = file(&[("9:00 AM", "yes"), ("9:30 AM", "yes"), ("9:40 AM", "no")]);
        let at = place("2026-06-12", "9:30 AM");
        let gone = removed(&at, &[], false, &file(&[("9:30 AM", "yes")]));
        // The day's other entries are still here ...
        assert_eq!(
            merge(
                &file(&[("9:00 AM", "yes"), ("9:40 AM", "no")]),
                Some(&there),
                &gone,
                false
            )
            .unwrap(),
            file(&[("9:00 AM", "yes"), ("9:40 AM", "no")])
        );
        // ... or none is: the file loses that entry only.
        assert_eq!(
            merge("", Some(&there), &gone, false).unwrap(),
            file(&[("9:00 AM", "yes"), ("9:40 AM", "no")])
        );
        // Already gone there, or no file: nothing to write.
        let without = file(&[("9:00 AM", "yes")]);
        assert_eq!(merge("", Some(&without), &gone, false), None);
        assert_eq!(merge("", None, &gone, false), None);
    }

    /// Text that looks like the file's own layout is still found again: the
    /// file does not grow, and deleting it takes all of it out.
    #[test]
    fn a_text_that_looks_like_an_entry_is_still_one_entry() {
        let text = "I said\n**3:00 PM**\n> quoted\n# Not a heading";
        let here = file(&[("2:00 PM", text)]);
        let once = merge(&here, None, &[], false).unwrap();
        assert_eq!(once, here, "a new file is written as it is");
        let twice = merge(&here, Some(&once), &[], false).unwrap();
        assert_eq!(parse(&twice).entries, parse(&once).entries);
        assert_eq!(merge(&here, Some(&twice), &[], false).unwrap(), twice);
        let other = file(&[("1:00 PM", "other"), ("2:00 PM", text)]);
        assert_eq!(
            merge(
                "",
                Some(&other),
                &removed(&place("2026-06-12", "2:00 PM"), &[], false, &here),
                false
            )
            .unwrap(),
            file(&[("1:00 PM", "other")])
        );
        // Written in another time zone, only its own time line differs.
        let there = other.replace("2:00 PM", "5:00 PM");
        let also = [place("2026-06-12", "5:00 PM")];
        let gone = removed(&place("2026-06-12", "2:00 PM"), &also, false, &here);
        assert_eq!(
            merge("", Some(&there), &gone, false).unwrap(),
            file(&[("1:00 PM", "other")])
        );
    }

    /// Both places hold the same words: only the likelier one is the entry.
    #[test]
    fn a_removed_entry_takes_one_line_of_a_file_at_most() {
        let there = file(&[("9:00 AM", "yes"), ("12:00 PM", "yes")]);
        let also = [
            place("2026-06-12", "9:00 AM"),
            place("2026-06-13", "9:00 AM"),
        ];
        let at = place("2026-06-12", "12:00 PM");
        let gone = removed(&at, &also, false, &file(&[("12:00 PM", "yes")]));
        assert_eq!(
            merge("", Some(&there), &gone, false).unwrap(),
            file(&[("9:00 AM", "yes")])
        );
        assert_eq!(
            gone[0].days().collect::<Vec<_>>(),
            ["2026-06-12", "2026-06-12", "2026-06-13"]
        );
        let next_day = gone[0].only_on(|day| day == "2026-06-13").unwrap();
        assert_eq!((&*next_day.time, next_day.also.len()), ("9:00 AM", 0));
        assert_eq!(gone[0].only_on(|_| false), None);
    }

    /// The PC moved three hours: the entry still here must not be taken for
    /// the deleted one, whose words it shares.
    #[test]
    fn a_deleted_entry_goes_though_another_here_has_its_words() {
        let there = file(&[("6:00 AM", "yes"), ("9:00 AM", "yes")]);
        let also = [place("2026-06-12", "6:00 AM")];
        let deleted = file(&[("9:00 AM", "yes")]);
        // In the new zone the deleted one is at 9:00 AM, as the other was.
        let gone = removed(&place("2026-06-12", "9:00 AM"), &also, false, &deleted);
        let here = file(&[("12:00 PM", "yes")]);
        assert_eq!(merge(&here, Some(&there), &gone, false).unwrap(), here);
    }

    /// What Scribe 0.22.0 stored is read, and what it can use looks the same.
    #[test]
    fn the_stored_form_is_the_one_scribe_0_22_0_reads() {
        let text = r#"{"day":"2026-06-12","note":true,"time":"3:51 PM","hash":"ab"}"#;
        let old: Removed = serde_json::from_str(text).unwrap();
        assert!(old.also.is_empty() && old.repos.is_empty());
        assert_eq!(serde_json::to_string(&old).unwrap(), text);
        // Its own struct, which skips what it does not know.
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Before {
            day: String,
            note: bool,
            time: String,
            hash: String,
        }
        let new = Removed {
            also: vec![place("2026-06-13", "1:51 AM")],
            repos: vec!["alice/notes".into()],
            ..old.clone()
        };
        let read: Before = serde_json::from_str(&serde_json::to_string(&new).unwrap()).unwrap();
        assert_eq!(
            (read.day, read.note, read.time, read.hash),
            (old.day, old.note, old.time, old.hash)
        );
    }

    #[test]
    fn a_summary_made_later_does_not_double_the_note() {
        let there = file(&[("9:00 AM", "buy milk"), ("9:10 AM", "call Sam\n\n> old")]);
        let here = file(&[
            ("9:00 AM", "buy milk\n\n> errands\n> and more"),
            ("9:10 AM", "call Sam\n\n> new"),
        ]);
        assert_eq!(merge(&here, Some(&there), &[], true).unwrap(), here);
        // A dictation has no summary: other words are another entry.
        assert_eq!(
            parse(&merge(&here, Some(&there), &[], false).unwrap())
                .entries
                .len(),
            4
        );
    }

    #[test]
    fn another_time_zone_or_line_ends_do_not_double_an_entry() {
        let there = file(&[("9:00 AM", "one"), ("10:00 AM", "two\nlines")]);
        let here = file(&[("11:00 AM", "one"), ("12:00 PM", "two\nlines")]);
        assert_eq!(merge(&here, Some(&there), &[], false).unwrap(), here);
        let windows = here.replace('\n', "\r\n");
        assert_eq!(merge(&here, Some(&windows), &[], false).unwrap(), here);
    }

    #[test]
    fn times_are_read_strictly() {
        assert_eq!(minutes("12:00 AM"), Some(0));
        assert_eq!(minutes("12:05 PM"), Some(725));
        assert_eq!(minutes("3:51 PM"), Some(951));
        for other in ["15:51 PM", "3:5 PM", "3:51", "3:51 pm", "bold", "+3:51 PM"] {
            assert_eq!(minutes(other), None, "{other}");
        }
    }
}
