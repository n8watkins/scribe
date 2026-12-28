//! The computer's local days as spans of UTC, which every stored time is in.
//! One rule for all that counts or filters by day (Home's numbers, History's
//! dates): an entry belongs to the local day its `created_at` falls on.
//!
//! Only the time zone's offset at an instant is asked for, never what a wall
//! clock time stands for: when the clocks change, a midnight can come twice
//! or not at all. The web demo compiles this file too (`native/web-demo`), so
//! it needs nothing but `chrono`.

use chrono::{DateTime, Days, NaiveDate, NaiveTime, Offset, TimeDelta, TimeZone, Utc};

/// Today in `zone` when it is `now`: its first instant, and the first of the
/// next day, which is no longer today. A day the clocks change on is 23 or
/// 25 hours long.
pub fn today_bounds<Tz: TimeZone>(now: DateTime<Utc>, zone: &Tz) -> (DateTime<Utc>, DateTime<Utc>) {
    let today = now.with_timezone(zone).date_naive();
    let tomorrow = today.checked_add_days(Days::new(1));
    (
        day_start(today, zone).unwrap_or(DateTime::<Utc>::MIN_UTC),
        tomorrow
            .and_then(|day| day_start(day, zone))
            .unwrap_or(DateTime::<Utc>::MAX_UTC),
    )
}

/// The first instant of `date` in `zone`: midnight, or, where the clocks skip
/// midnight, the first moment there is after it. `None` only at the ends of
/// the calendar.
pub fn day_start<Tz: TimeZone>(date: NaiveDate, zone: &Tz) -> Option<DateTime<Utc>> {
    let midnight = date.and_time(NaiveTime::MIN);
    // No zone is a whole day from UTC, so the day begins between these two.
    let mut before = midnight.checked_sub_days(Days::new(1))?;
    let mut begun = midnight.checked_add_days(Days::new(1))?;
    while begun - before > TimeDelta::seconds(1) {
        let middle = before + TimeDelta::seconds((begun - before).num_seconds() / 2);
        let offset = zone.offset_from_utc_datetime(&middle).fix();
        if middle
            .checked_add_offset(offset)
            .is_some_and(|local| local >= midnight)
        {
            begun = middle;
        } else {
            before = middle;
        }
    }
    Some(begun.and_utc())
}

/// A day's bound as text to compare the stored `created_at` with: `>=` for
/// the first instant of a span, `<` for the first after it.
///
/// `created_at` is written by `to_rfc3339` in UTC, with no fraction of a
/// second or with 3, 6 or 9 digits of one (`2026-12-28T08:00:00+00:00`,
/// `2026-12-28T08:00:00.123+00:00`). A bound that ends at the second sorts
/// before each of them and after all of the second before; one with a
/// fraction or a zone of its own (`...08:00:00.000Z`) sorts after some
/// entries of its own first second.
pub fn created_at_bound(instant: DateTime<Utc>) -> String {
    instant.format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// Time zones for tests, so none depends on the machine's.
#[cfg(test)]
pub(crate) mod test_zones {
    use chrono::{
        DateTime, FixedOffset, MappedLocalTime, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc,
    };

    /// A zone whose clocks change: its offset at first, and each change with
    /// the offset from then on.
    #[derive(Clone, Debug)]
    pub struct Clocks {
        first: FixedOffset,
        changes: Vec<(NaiveDateTime, FixedOffset)>,
    }

    /// `minutes` east of UTC.
    pub fn east(minutes: i32) -> FixedOffset {
        FixedOffset::east_opt(minutes * 60).unwrap()
    }

    pub fn utc(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    fn clocks(first: i32, changes: &[(&str, i32)]) -> Clocks {
        Clocks {
            first: east(first * 60),
            changes: changes
                .iter()
                .map(|(at, hours)| (utc(at).naive_utc(), east(hours * 60)))
                .collect(),
        }
    }

    /// The US west coast in 2026: 2:00 becomes 3:00 on March 8, and 2:00
    /// becomes 1:00 on November 1.
    pub fn pacific() -> Clocks {
        clocks(
            -8,
            &[("2026-03-08T10:00:00Z", -7), ("2026-11-01T09:00:00Z", -8)],
        )
    }

    /// Chile in 2026: midnight becomes 23:00 again as April 4 ends, and
    /// midnight becomes 1:00 as September 6 begins.
    pub fn santiago() -> Clocks {
        clocks(
            -3,
            &[("2026-04-05T03:00:00Z", -4), ("2026-09-06T04:00:00Z", -3)],
        )
    }

    /// Samoa in 2011: December 30 never came.
    pub fn apia() -> Clocks {
        clocks(-10, &[("2011-12-30T10:00:00Z", 14)])
    }

    impl TimeZone for Clocks {
        type Offset = FixedOffset;

        fn from_offset(offset: &FixedOffset) -> Self {
            Self {
                first: *offset,
                changes: Vec::new(),
            }
        }

        fn offset_from_local_date(&self, _: &NaiveDate) -> MappedLocalTime<FixedOffset> {
            unimplemented!("the rule asks only for the offset at an instant")
        }

        fn offset_from_local_datetime(&self, _: &NaiveDateTime) -> MappedLocalTime<FixedOffset> {
            unimplemented!("the rule asks only for the offset at an instant")
        }

        fn offset_from_utc_date(&self, date: &NaiveDate) -> FixedOffset {
            self.offset_from_utc_datetime(&date.and_time(NaiveTime::MIN))
        }

        fn offset_from_utc_datetime(&self, at: &NaiveDateTime) -> FixedOffset {
            self.changes
                .iter()
                .rev()
                .find(|(change, _)| at >= change)
                .map_or(self.first, |(_, offset)| *offset)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_zones::{apia, east, pacific, santiago, utc};
    use super::*;

    fn bounds<Tz: TimeZone>(now: &str, zone: &Tz) -> (String, String) {
        let (from, to) = today_bounds(utc(now), zone);
        (created_at_bound(from), created_at_bound(to))
    }

    fn pair(from: &str, to: &str) -> (String, String) {
        (from.into(), to.into())
    }

    #[test]
    fn today_is_the_local_day_on_both_sides_of_utc() {
        // 15:59 and 16:01 at UTC-8, on either side of midnight UTC.
        let west = pair("2026-12-28T08:00:00", "2026-12-29T08:00:00");
        assert_eq!(bounds("2026-12-28T23:59:00Z", &east(-8 * 60)), west);
        assert_eq!(bounds("2026-12-29T00:01:00Z", &east(-8 * 60)), west);
        // 08:00 at UTC+9 is still yesterday in UTC.
        assert_eq!(
            bounds("2026-12-27T23:00:00Z", &east(9 * 60)),
            pair("2026-12-27T15:00:00", "2026-12-28T15:00:00")
        );
        assert_eq!(
            bounds("2026-12-27T20:00:00Z", &east(5 * 60 + 30)),
            pair("2026-12-27T18:30:00", "2026-12-28T18:30:00")
        );
        assert_eq!(
            bounds("2026-12-28T12:00:00Z", &Utc),
            pair("2026-12-28T00:00:00", "2026-12-29T00:00:00")
        );
    }

    /// The day begins at midnight itself and ends just before the next.
    #[test]
    fn today_holds_its_first_instant_and_not_its_last_bound() {
        let zone = east(-8 * 60);
        let (from, to) = today_bounds(utc("2026-12-28T20:00:00Z"), &zone);
        assert_eq!(today_bounds(from, &zone), (from, to));
        let last = to - TimeDelta::nanoseconds(1);
        assert_eq!(today_bounds(last, &zone), (from, to));
        assert_eq!(today_bounds(to, &zone).0, to);
    }

    #[test]
    fn days_the_clocks_change_on_are_23_and_25_hours_long() {
        // 23 hours: at noon, after the change, and before it, at 1:00.
        let spring = pair("2026-03-08T08:00:00", "2026-03-09T07:00:00");
        assert_eq!(bounds("2026-03-08T19:00:00Z", &pacific()), spring);
        assert_eq!(bounds("2026-03-08T09:00:00Z", &pacific()), spring);
        // 25 hours: the first 1:30 and the second.
        let fall = pair("2026-11-01T07:00:00", "2026-11-02T08:00:00");
        assert_eq!(bounds("2026-11-01T08:30:00Z", &pacific()), fall);
        assert_eq!(bounds("2026-11-01T09:30:00Z", &pacific()), fall);
    }

    #[test]
    fn a_day_with_no_midnight_begins_at_its_first_moment() {
        // September 6 begins at 1:00, so it is 23 hours long, and the day
        // before it ends where it begins.
        assert_eq!(
            bounds("2026-09-06T15:00:00Z", &santiago()),
            pair("2026-09-06T04:00:00", "2026-09-07T03:00:00")
        );
        assert_eq!(
            bounds("2026-09-06T03:59:59Z", &santiago()),
            pair("2026-09-05T04:00:00", "2026-09-06T04:00:00")
        );
    }

    #[test]
    fn an_hour_repeated_before_midnight_stays_in_its_day() {
        let long = pair("2026-04-04T03:00:00", "2026-04-05T04:00:00");
        // The first 23:30 of April 4 and the second.
        assert_eq!(bounds("2026-04-05T02:30:00Z", &santiago()), long);
        assert_eq!(bounds("2026-04-05T03:30:00Z", &santiago()), long);
    }

    #[test]
    fn a_day_that_never_came_takes_no_time() {
        let zone = apia();
        assert_eq!(
            bounds("2011-12-30T09:00:00Z", &zone),
            pair("2011-12-29T10:00:00", "2011-12-30T10:00:00")
        );
        let day = |day| NaiveDate::from_ymd_opt(2011, 12, day).unwrap();
        assert_eq!(day_start(day(30), &zone), day_start(day(31), &zone));
    }

    /// Every hour of a year of clock changes is in one day only, and it is
    /// the day the clock on the wall shows.
    #[test]
    fn days_follow_each_other_without_a_gap() {
        for zone in [pacific(), santiago()] {
            let mut at = utc("2026-01-01T12:00:00Z");
            let (mut from, mut to) = today_bounds(at, &zone);
            while at < utc("2026-12-31T12:00:00Z") {
                assert!(from <= at && at < to, "{at}");
                at += TimeDelta::minutes(30);
                let next = today_bounds(at, &zone);
                if next.0 != from {
                    assert_eq!(next.0, to, "{at}");
                }
                (from, to) = next;
            }
        }
    }

    #[test]
    fn the_calendars_ends_are_no_panic() {
        assert_eq!(day_start(NaiveDate::MAX, &east(-60)), None);
        assert_eq!(day_start(NaiveDate::MIN, &east(60)), None);
    }

    /// The bound sorts where it belongs beside every form a time is stored
    /// in.
    #[test]
    fn a_bound_sorts_right_beside_every_stored_form() {
        let bound = utc("2026-12-28T08:00:00Z");
        let text = created_at_bound(bound);
        for after in [0, 1, 500_000, 1_000_000, 1_000_000_000] {
            let stored = (bound + TimeDelta::nanoseconds(after)).to_rfc3339();
            assert!(stored >= text, "{stored}");
        }
        for before in [1, 1_000, 1_000_000, 1_000_000_000] {
            let stored = (bound - TimeDelta::nanoseconds(before)).to_rfc3339();
            assert!(stored < text, "{stored}");
        }
    }
}
