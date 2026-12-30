//! What the Stats page and Home's heat map show, worked out from the daily
//! totals (`scribe_core::usage_stats`). No toolkit in it, no clock and no
//! database: what is read says which day it is.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use chrono::{Datelike, Duration, NaiveDate};
use scribe_core::hotkey_uses::HotkeyUse;
use scribe_core::usage_stats::{DayTotal, Kind, Sent, UsageStats};

use crate::pages::history::model::{format_count, format_number};

/// Words a minute typed by hand, what "Time saved" compares with: about what
/// the average person reaches in typing tests.
const TYPING_WPM: u64 = 40;
/// The weeks in the page's map, and in Home's.
pub const YEAR_WEEKS: usize = 53;
pub const HOME_WEEKS: usize = 28;
/// The apps with a bar of their own; the rest share one, "Other apps".
const APPS: usize = 6;
/// The replacements listed.
const FIXES: usize = 5;
/// The least a day needs to be the fastest: a few quick words are no speed.
const FASTEST_WORDS: u64 = 100;
const FASTEST_MS: u64 = 60_000;

/// The days the page's numbers are of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Range {
    Week,
    Month,
    #[default]
    Year,
    All,
}

impl Range {
    pub const ALL: [Range; 4] = [Range::Week, Range::Month, Range::Year, Range::All];

    pub fn label(self) -> &'static str {
        match self {
            Range::Week => "7 days",
            Range::Month => "30 days",
            Range::Year => "Year",
            Range::All => "All",
        }
    }

    /// The first day in it; today is the last.
    fn start(self, today: NaiveDate) -> NaiveDate {
        let days = match self {
            Range::Week => 7,
            Range::Month => 30,
            Range::Year => 365,
            Range::All => return NaiveDate::MIN,
        };
        today - Duration::days(days - 1)
    }
}

/// One day's dictations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Day {
    pub words: u64,
    pub dictations: u64,
    pub spoken_ms: u64,
}

pub type Days = BTreeMap<NaiveDate, Day>;

/// The days with a dictation.
pub fn days(totals: &[DayTotal]) -> Days {
    let mut days = Days::new();
    for total in totals {
        let mut day = Day::default();
        match total.kind {
            Kind::Words => day.words = total.amount,
            Kind::Dictations => day.dictations = total.amount,
            Kind::SpokenMs => day.spoken_ms = total.amount,
            _ => continue,
        }
        let sum: &mut Day = days.entry(total.day).or_default();
        sum.words += day.words;
        sum.dictations += day.dictations;
        sum.spoken_ms += day.spoken_ms;
    }
    days.retain(|_, day| day.dictations > 0);
    days
}

/// The days in a row with a dictation, up to today; today without one yet
/// does not end it.
fn streak(days: &Days, today: NaiveDate) -> u64 {
    let mut day = today;
    if !days.contains_key(&day) {
        day -= Duration::days(1);
    }
    let mut length = 0;
    while days.contains_key(&day) {
        length += 1;
        day -= Duration::days(1);
    }
    length
}

/// "6-day streak"; nothing for a day alone.
pub fn streak_text(days: &Days, today: NaiveDate) -> String {
    match streak(days, today) {
        0 | 1 => String::new(),
        length => format!("{}-day streak", format_number(length)),
    }
}

fn longest_streak(days: &Days, from: NaiveDate) -> u64 {
    let (mut longest, mut length) = (0, 0);
    let mut last: Option<NaiveDate> = None;
    for day in days.range(from..).map(|(day, _)| *day) {
        let follows = last.is_some_and(|last| day - last == Duration::days(1));
        length = if follows { length + 1 } else { 1 };
        longest = longest.max(length);
        last = Some(day);
    }
    longest
}

// ---- the map of the days ---------------------------------------------------

/// One day in the map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeatCell {
    /// 0 for no dictation, 1 to 4 for its words.
    pub level: u8,
    /// Before the days the page's numbers are of.
    pub faded: bool,
    /// "Tue, Dec 29: 1,204 words, 12 dictations, 8 min".
    pub text: String,
}

/// A month's name, over the first week that starts in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeatMonth {
    pub week: usize,
    pub name: String,
}

/// The days up to today, a week to a column, Sunday at the top.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeatMap {
    pub weeks: usize,
    /// Week by week; the last one is today.
    pub cells: Vec<HeatCell>,
    pub months: Vec<HeatMonth>,
}

impl HeatMap {
    /// A digit a day, as the window's map takes them: its level, and 5 more
    /// when it is faded.
    pub fn shades(&self) -> String {
        self.cells
            .iter()
            .map(|cell| char::from(b'0' + cell.level + if cell.faded { 5 } else { 0 }))
            .collect()
    }
}

/// The outline of every day of one shade as an SVG path: rounded squares
/// `side` wide, `pitch` apart, each on whole pixels of a screen with `dot`
/// pixels to the unit (`at` in `ui/pages/stats/heat_map.slint`).
pub fn squares(shades: &str, shade: u8, pitch: f32, side: f32, dot: f32) -> String {
    let at = |n: usize| (n as f32 * pitch * dot - 0.01).round() / dot;
    let r = side * 0.2;
    let line = side - 2.0 * r;
    let square = format!(
        "h{line}a{r} {r} 0 0 1 {r} {r}v{line}a{r} {r} 0 0 1 -{r} {r}\
         h-{line}a{r} {r} 0 0 1 -{r} -{r}v-{line}a{r} {r} 0 0 1 {r} -{r}z"
    );
    let mut path = String::new();
    for (day, _) in shades
        .bytes()
        .enumerate()
        .filter(|(_, s)| *s == b'0' + shade)
    {
        path += &format!("M{} {}{square}", at(day / 7) + r, at(day % 7));
    }
    path
}

/// The words that make a day one of the brightest: nine in ten of the days
/// have at most this many, so one marathon does not darken all the others.
fn busy(words: impl Iterator<Item = u64>) -> u64 {
    let mut words: Vec<u64> = words.collect();
    words.sort_unstable();
    let nine_in_ten = (words.len() * 9).div_ceil(10);
    let busy = nine_in_ten.checked_sub(1).map(|index| words[index]);
    busy.unwrap_or(0).max(1)
}

fn level(day: &Day, busy: u64) -> u8 {
    match (day.words * 4).div_ceil(busy) {
        0 | 1 => 1,
        2 => 2,
        3 => 3,
        _ => 4,
    }
}

/// The last `weeks` weeks, this one included; the days before `from` faded.
pub fn heat_map(days: &Days, today: NaiveDate, weeks: usize, from: NaiveDate) -> HeatMap {
    let sunday = today - Duration::days(today.weekday().num_days_from_sunday().into());
    let first = sunday - Duration::weeks(weeks as i64 - 1);
    let busy = busy(days.range(first..=today).map(|(_, day)| day.words));
    let cells = first
        .iter_days()
        .take_while(|date| *date <= today)
        .map(|date| {
            let day = days.get(&date);
            HeatCell {
                level: day.map_or(0, |day| level(day, busy)),
                faded: date < from,
                text: day_text(date, day, today),
            }
        })
        .collect();
    let mut months: Vec<HeatMonth> = Vec::new();
    let mut last = None;
    for (week, date) in first.iter_weeks().take(weeks).enumerate() {
        if last == Some(date.month()) {
            continue;
        }
        last = Some(date.month());
        // Two names need three weeks between them; the one that has less is
        // the month cut off at the left.
        if months.last().is_some_and(|month| week - month.week < 3) {
            months.pop();
        }
        // Over the last week alone there is no room for one.
        if week + 1 < weeks {
            months.push(HeatMonth {
                week,
                name: date.format("%b").to_string(),
            });
        }
    }
    HeatMap {
        weeks,
        cells,
        months,
    }
}

fn day_text(date: NaiveDate, day: Option<&Day>, today: NaiveDate) -> String {
    let name = format!("{}, {}", date.format("%a"), date_text(date, today));
    let Some(day) = day else {
        return format!("{name}: no dictations");
    };
    let words = format_count(day.words, "word");
    let dictations = format_count(day.dictations, "dictation");
    let mut text = format!("{name}: {words}, {dictations}");
    if day.spoken_ms > 0 {
        text += &format!(", {}", time_text(day.spoken_ms));
    }
    text
}

/// "Nov 18", with the year when it is not this one.
fn date_text(date: NaiveDate, today: NaiveDate) -> String {
    let format = if date.year() == today.year() {
        "%b %-d"
    } else {
        "%b %-d, %Y"
    };
    date.format(format).to_string()
}

/// A day's time: "40 s", "8 min", "2 h 5 min".
fn time_text(ms: u64) -> String {
    let seconds = (ms + 500) / 1000;
    if seconds < 60 {
        return format!("{} s", seconds.max(1));
    }
    let minutes = (seconds + 30) / 60;
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

/// One recording's time, to the second: "11 min 4 s".
fn recording_text(ms: u64) -> String {
    let seconds = (ms + 500) / 1000;
    match (seconds / 60, seconds % 60) {
        (0, seconds) => format!("{} s", seconds.max(1)),
        (minutes, 0) => format!("{minutes} min"),
        (minutes, seconds) => format!("{minutes} min {seconds} s"),
    }
}

// ---- the page --------------------------------------------------------------

/// What the page reads: the totals, and what to call the names in them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Read {
    /// The day it was read on.
    pub today: NaiveDate,
    /// The day Scribe began to count as it happens; what it knows of the
    /// days before comes from History.
    pub since: Option<NaiveDate>,
    pub stats: UsageStats,
    /// The replacements there are, by `usage_stats::replacement_key`: from
    /// and to.
    pub rules: HashMap<String, (String, String)>,
    /// What to call a speech model, by its id.
    pub models: HashMap<String, String>,
    /// The hotkey that pastes the last transcript ("Ctrl+Alt+V"); empty for
    /// none.
    pub paste_again: String,
}

/// A number and the small words after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    pub label: &'static str,
    pub value: String,
    pub unit: String,
}

/// A row with a bar: how much of the whole it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub label: String,
    /// Of the longest bar, 0 to 1.
    pub length: f32,
    pub percent: String,
    /// Several in one ("Other apps").
    pub rest: bool,
}

/// A replacement and how often it was used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fix {
    pub from: String,
    pub to: String,
    pub times: String,
}

/// A name and its value ("Most words in a day", "4,812, on Nov 18").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    pub value: String,
}

/// The page with something to show, for one [`Range`].
#[derive(Clone, Debug, PartialEq)]
pub struct Numbers {
    pub tiles: Vec<Tile>,
    pub map: HeatMap,
    pub map_hint: &'static str,
    pub apps: Vec<Bar>,
    /// Said in place of the bars when there are none.
    pub apps_empty: &'static str,
    pub sent: Vec<Bar>,
    /// Pasted again, canceled.
    pub counts: Vec<Row>,
    /// From midnight, of the busiest hour, 0 to 1.
    pub hours: Vec<f32>,
    pub busiest: Option<usize>,
    pub busiest_text: String,
    pub fixes: Vec<Fix>,
    pub fixes_empty: &'static str,
    /// "from Dec 29", for what Scribe doesn't know of the days before: the
    /// apps and the replacements. Empty when it knows all of them.
    pub from: String,
    pub records: Vec<Row>,
}

/// What the page is.
#[derive(Clone, Debug, PartialEq)]
pub enum View {
    /// Off, and nothing from before.
    Off,
    /// On, with nothing dictated yet.
    New,
    /// `off`: these are from before it was turned off.
    Numbers { off: bool, numbers: Box<Numbers> },
}

/// What the page shows of `read` for `range`.
pub fn view(read: &Read, range: Range) -> View {
    let (stats, today) = (&read.stats, read.today);
    let days = days(&stats.totals);
    let Some(first) = days.keys().next().copied() else {
        return if stats.on { View::New } else { View::Off };
    };
    let from = range.start(today);
    let since = read.since.filter(|since| *since > from.max(first));

    let faded_before = match range {
        Range::Week | Range::Month => from,
        Range::Year | Range::All => NaiveDate::MIN,
    };
    let a_year_ago = Range::Year.start(today);
    let map_hint = if range == Range::All && first < a_year_ago {
        "The last year. Point at a day for its numbers"
    } else {
        "Point at a day for its numbers"
    };

    let apps = apps(stats, from);
    let apps_empty = if stats.app_names.is_empty() {
        "The apps you paste into show up here."
    } else {
        "Nothing was pasted into an app in this time."
    };
    let fixes_empty = if read.rules.is_empty() {
        "Replacements you add on the Words page are counted here."
    } else {
        "No replacement was used in this time."
    };
    let (hours, busiest) = hours(&stats.totals, from);
    View::Numbers {
        off: !stats.on,
        numbers: Box::new(Numbers {
            tiles: tiles(&days, from),
            map: heat_map(&days, today, YEAR_WEEKS, faded_before),
            map_hint,
            apps,
            apps_empty,
            sent: sent(&stats.totals, from),
            counts: counts(read, from),
            hours,
            busiest,
            busiest_text: busiest.map_or_else(
                || "Nothing dictated in this time".into(),
                |hour| format!("Busiest at {}", hour_text(hour)),
            ),
            fixes: fixes(read, from),
            fixes_empty,
            from: since.map_or_else(String::new, |since| {
                format!("from {}", date_text(since, today))
            }),
            records: records(read, &days, from),
        }),
    }
}

/// The amounts of a kind from a day on, by their names.
fn by_name(totals: &[DayTotal], kind: Kind, from: NaiveDate) -> BTreeMap<&str, u64> {
    let mut sums = BTreeMap::new();
    for total in totals {
        if total.kind == kind && total.day >= from && total.amount > 0 {
            *sums.entry(total.name.as_str()).or_default() += total.amount;
        }
    }
    sums
}

/// The most first; equal amounts by name.
fn most_first<K: Ord>(sums: impl IntoIterator<Item = (K, u64)>) -> Vec<(K, u64)> {
    let mut sums: Vec<(K, u64)> = sums.into_iter().collect();
    sums.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    sums
}

fn percent(part: u64, whole: u64) -> String {
    if part == 0 {
        return "0%".into();
    }
    match (part * 200 + whole) / (whole * 2) {
        0 => "<1%".into(),
        // Not all of it while another has some.
        100 if part < whole => "99%".into(),
        percent => format!("{percent}%"),
    }
}

fn bars(rows: Vec<(String, u64)>) -> Vec<Bar> {
    let whole: u64 = rows.iter().map(|row| row.1).sum();
    let longest = rows.iter().map(|row| row.1).max().unwrap_or(0).max(1);
    rows.into_iter()
        .map(|(label, amount)| Bar {
            label,
            length: amount as f32 / longest as f32,
            percent: percent(amount, whole),
            rest: false,
        })
        .collect()
}

fn apps(stats: &UsageStats, from: NaiveDate) -> Vec<Bar> {
    // Two programs can have one name (PowerShell's two).
    let mut names: BTreeMap<&str, u64> = BTreeMap::new();
    for (exe, amount) in by_name(&stats.totals, Kind::App, from) {
        let name = stats.app_names.get(exe).map_or(exe, String::as_str);
        *names.entry(name).or_default() += amount;
    }
    let mut apps = most_first(names);
    let rest: u64 = if apps.len() > APPS + 1 {
        apps.split_off(APPS).iter().map(|app| app.1).sum()
    } else {
        0
    };
    let mut rows: Vec<(String, u64)> = apps
        .into_iter()
        .map(|(name, amount)| (name.into(), amount))
        .collect();
    if rest > 0 {
        rows.push(("Other apps".into(), rest));
    }
    let mut bars = bars(rows);
    if let Some(last) = bars.last_mut() {
        last.rest = rest > 0;
    }
    bars
}

fn sent(totals: &[DayTotal], from: NaiveDate) -> Vec<Bar> {
    let sent = by_name(totals, Kind::Sent, from);
    let kinds = [
        ("Text", Sent::Text),
        ("Audio", Sent::Audio),
        ("Notes", Sent::Note),
        ("Transforms", Sent::Transform),
    ];
    let amount = |kind: Sent| sent.get(kind.name()).copied().unwrap_or(0);
    bars(
        kinds
            .map(|(label, kind)| (label.into(), amount(kind)))
            .into(),
    )
}

fn counts(read: &Read, from: NaiveDate) -> Vec<Row> {
    let uses = |action: HotkeyUse| {
        let days = read.stats.hotkeys.days.iter();
        let days = days.filter(|day| day.action == action && day.date >= from);
        format_number(days.map(|day| u64::from(day.uses)).sum())
    };
    let pasted_again = if read.paste_again.is_empty() {
        "Pasted again".into()
    } else {
        format!("Pasted again with {}", read.paste_again)
    };
    vec![
        Row {
            label: pasted_again,
            value: uses(HotkeyUse::PasteLastTranscript),
        },
        Row {
            label: "Canceled".into(),
            value: uses(HotkeyUse::DiscardDictation),
        },
    ]
}

fn hours(totals: &[DayTotal], from: NaiveDate) -> (Vec<f32>, Option<usize>) {
    let mut hours = [0u64; 24];
    for (name, amount) in by_name(totals, Kind::Hour, from) {
        let hour = name.parse::<usize>().ok();
        if let Some(sum) = hour.and_then(|hour| hours.get_mut(hour)) {
            *sum += amount;
        }
    }
    let most = hours.into_iter().max().unwrap_or(0).max(1);
    let busiest = hours.iter().position(|sum| *sum == most);
    let shares = hours.map(|sum| sum as f32 / most as f32);
    (shares.into(), busiest)
}

fn hour_text(hour: usize) -> String {
    match hour {
        0 => "12 AM".into(),
        1..12 => format!("{hour} AM"),
        12 => "12 PM".into(),
        _ => format!("{} PM", hour - 12),
    }
}

fn fixes(read: &Read, from: NaiveDate) -> Vec<Fix> {
    let used = by_name(&read.stats.totals, Kind::Replacement, from);
    let used = used
        .into_iter()
        .filter_map(|(key, times)| Some((read.rules.get(key)?, times)));
    most_first(used)
        .into_iter()
        .take(FIXES)
        .map(|((from, to), times)| Fix {
            from: from.clone(),
            to: to.clone(),
            times: format_count(times, "time"),
        })
        .collect()
}

/// Words a minute; `None` for a day whose recordings have no length.
fn speed(day: &Day) -> Option<u64> {
    (day.spoken_ms > 0).then(|| (day.words * 60_000 + day.spoken_ms / 2) / day.spoken_ms)
}

fn plural(count: u64, unit: &str) -> String {
    if count == 1 {
        unit.into()
    } else {
        format!("{unit}s")
    }
}

/// How much longer typing the words would have taken than saying them.
fn saved(day: &Day) -> (String, String) {
    let typing_ms = day.words * 60_000 / TYPING_WPM;
    let minutes = (typing_ms.saturating_sub(day.spoken_ms) + 30_000) / 60_000;
    let (value, unit) = if minutes < 60 {
        (minutes.to_string(), plural(minutes, "minute"))
    } else if minutes < 600 {
        // A tenth of an hour is six minutes.
        let tenths = (minutes + 3) / 6;
        match (tenths / 10, tenths % 10) {
            (hours, 0) => (hours.to_string(), plural(hours, "hour")),
            (hours, tenth) => (format!("{hours}.{tenth}"), "hours".into()),
        }
    } else {
        (format_number((minutes + 30) / 60), "hours".into())
    };
    (value, format!("{unit}, estimate"))
}

fn tiles(days: &Days, from: NaiveDate) -> Vec<Tile> {
    let mut sum = Day::default();
    for (_, day) in days.range(from..) {
        sum.words += day.words;
        sum.dictations += day.dictations;
        sum.spoken_ms += day.spoken_ms;
    }
    let (saved, saved_unit) = saved(&sum);
    let (speed, speed_unit) = match speed(&sum) {
        Some(speed) => (format_number(speed), "wpm"),
        None => ("-".into(), ""),
    };
    let streak = longest_streak(days, from);
    let tile = |label, value, unit: String| Tile { label, value, unit };
    vec![
        tile("Words", format_number(sum.words), String::new()),
        tile("Dictations", format_number(sum.dictations), String::new()),
        tile("Time saved", saved, saved_unit),
        tile("Speaking speed", speed, speed_unit.into()),
        tile(
            "Longest streak",
            format_number(streak),
            plural(streak, "day"),
        ),
    ]
}

/// The first day with the most of something.
fn best(
    days: &Days,
    from: NaiveDate,
    of: impl Fn(&Day) -> Option<u64>,
) -> Option<(u64, NaiveDate)> {
    let mut best: Option<(u64, NaiveDate)> = None;
    for (date, day) in days.range(from..) {
        let amount = of(day).unwrap_or(0);
        if amount > best.map_or(0, |(most, _)| most) {
            best = Some((amount, *date));
        }
    }
    best
}

fn records(read: &Read, days: &Days, from: NaiveDate) -> Vec<Row> {
    let on = |best: Option<(u64, NaiveDate)>, unit: &str| {
        let (amount, date) = best?;
        let (amount, date) = (format_number(amount), date_text(date, read.today));
        Some(format!("{amount}{unit}, on {date}"))
    };
    let totals = &read.stats.totals;
    let longest = totals
        .iter()
        .filter(|total| total.kind == Kind::LongestMs && total.day >= from)
        .map(|total| total.amount)
        .max();
    let fastest = best(days, from, |day| {
        let enough = day.words >= FASTEST_WORDS && day.spoken_ms >= FASTEST_MS;
        speed(day).filter(|_| enough)
    });
    let models = most_first(by_name(totals, Kind::Model, from));
    let model = models.first().map(|(id, _)| {
        let name = read.models.get(*id);
        name.map_or(*id, String::as_str).to_string()
    });
    let rows = [
        (
            "Most words in a day",
            on(best(days, from, |day| Some(day.words)), ""),
        ),
        (
            "Longest dictation",
            longest.filter(|ms| *ms > 0).map(recording_text),
        ),
        ("Fastest day", on(fastest, " wpm")),
        (
            "Most dictations in a day",
            on(best(days, from, |day| Some(day.dictations)), ""),
        ),
        ("Most used model", model),
    ];
    rows.map(|(label, value)| Row {
        label: label.into(),
        value: value.unwrap_or_else(|| "-".into()),
    })
    .into()
}

/// The page's state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatsModel {
    /// Shared, not copied: a year is thousands of numbers.
    pub read: Option<Arc<Read>>,
    pub range: Range,
    /// "Turn on" was clicked and is not stored yet.
    pub turning_on: bool,
    pub error: Option<String>,
}

impl StatsModel {
    /// Nothing until the first read has ended.
    pub fn view(&self) -> Option<View> {
        self.read.as_deref().map(|read| view(read, self.range))
    }
}
