//! "Keep usage stats": totals per local day of what was dictated, for the
//! user alone. They stay when History is cleared or expires, and they never
//! leave this computer: not to the GitHub backup, a diagnostics report, the
//! log or an assistant (the tests at the end hold each of them to it).
//!
//! What is stored is a number under a day, a kind ([`Kind`]) and a name: the
//! hour, the model, the file name of a program (`app_names` has what people
//! call it), or a hash of the phrase a replacement listens for. Never what was
//! said, a window's title, a path or an address.
//!
//! With the switch off nothing is counted, looked up or remembered for later.
//! What a person pastes again or cancels by hotkey is in [`crate::hotkey_uses`],
//! under the same switch and the same delete.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
};

use chrono::{DateTime, FixedOffset, Local, NaiveDate, NaiveDateTime, TimeZone, Timelike, Utc};
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};

use crate::{
    backend::BackendState,
    core::Core,
    db::{optional_date, run_in_transaction, Database, HOTKEY_USES_SINCE_KEY},
    deleted_text::TextRemoved,
    error::CommandError,
    hotkey_uses::HotkeyUses,
    output::{OutputAction, OutputResult, StopTarget},
    replacements_file::heard_key,
    settings::AppSettings,
    text_replace::TextReplacement,
    transcript::Transcript,
};

/// Since when it is counted as it happens (RFC 3339), written by migration 7
/// and again by a delete. What History still has from before is filled in once.
const SINCE_KEY: &str = "usage_stats_since";
/// There once the days before [`SINCE_KEY`] were filled in, or never will be.
const FILLED_KEY: &str = "usage_stats_filled";
/// The longest name an app gets.
const MAX_APP_NAME: usize = 40;

/// What an amount counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Words,
    /// Dictations and notes.
    Dictations,
    /// How long was spoken, in milliseconds.
    SpokenMs,
    /// How long Scribe took to write it, in milliseconds.
    ProcessingMs,
    /// The longest recording of the day, in milliseconds: the one amount that
    /// is not a sum.
    LongestMs,
    /// Dictations by the hour of the day ("0" to "23").
    Hour,
    /// What went out, by [`Sent`].
    Sent,
    /// Dictations by the speech model that wrote them.
    Model,
    /// Dictations by the program they were pasted into.
    App,
    /// What a replacement changed, by [`replacement_key`].
    Replacement,
}

impl Kind {
    const ALL: [Self; 10] = [
        Self::Words,
        Self::Dictations,
        Self::SpokenMs,
        Self::ProcessingMs,
        Self::LongestMs,
        Self::Hour,
        Self::Sent,
        Self::Model,
        Self::App,
        Self::Replacement,
    ];

    fn stored(self) -> &'static str {
        match self {
            Self::Words => "words",
            Self::Dictations => "dictations",
            Self::SpokenMs => "spoken_ms",
            Self::ProcessingMs => "processing_ms",
            Self::LongestMs => "longest_ms",
            Self::Hour => "hour",
            Self::Sent => "sent",
            Self::Model => "model",
            Self::App => "app",
            Self::Replacement => "replacement",
        }
    }

    fn read(stored: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.stored() == stored)
    }
}

/// What a dictation went out as, when it was made. Making a note of it later
/// changes nothing here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    Text,
    Audio,
    Note,
    Transform,
}

impl Sent {
    /// The name it is counted under.
    pub fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Audio => "audio",
            Self::Note => "note",
            Self::Transform => "transform",
        }
    }
}

/// One stored number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayTotal {
    pub day: NaiveDate,
    pub kind: Kind,
    /// "" for the kinds that are one number a day.
    pub name: String,
    pub amount: u64,
}

/// All there is, for the page to add up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageStats {
    /// The switch.
    pub on: bool,
    /// Nothing is known of the apps and the replacements before it.
    pub since: Option<DateTime<Utc>>,
    /// Oldest first.
    pub totals: Vec<DayTotal>,
    /// What to call each program, by the name it is counted under.
    pub app_names: HashMap<String, String>,
    pub hotkeys: HotkeyUses,
}

/// What a map of the days needs: the words, the dictations and the time
/// spoken, and nothing while the switch is off.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DictatedDays {
    pub on: bool,
    /// Oldest first.
    pub totals: Vec<DayTotal>,
}

/// Amounts being added up, before they are stored.
#[derive(Debug, Default)]
struct Totals(BTreeMap<(NaiveDate, Kind, String), u64>);

impl Totals {
    fn add(&mut self, day: NaiveDate, kind: Kind, name: impl Into<String>, amount: u64) {
        if amount == 0 {
            return;
        }
        let total = self.0.entry((day, kind, name.into())).or_default();
        *total = if kind == Kind::LongestMs {
            amount.max(*total)
        } else {
            total.saturating_add(amount)
        };
    }

    fn add_entry(&mut self, entry: Entry) {
        let day = entry.at.date();
        let spoken = entry.spoken_ms.unwrap_or(0).into();
        self.add(day, Kind::Words, "", entry.words.into());
        self.add(day, Kind::Dictations, "", 1);
        self.add(day, Kind::SpokenMs, "", spoken);
        self.add(day, Kind::LongestMs, "", spoken);
        let processing = entry.processing_ms.unwrap_or(0).into();
        self.add(day, Kind::ProcessingMs, "", processing);
        self.add(day, Kind::Hour, entry.at.hour().to_string(), 1);
        if let Some(model) = entry.model.filter(|model| !model.is_empty()) {
            self.add(day, Kind::Model, model, 1);
        }
        if let Some(sent) = entry.sent {
            self.add(day, Kind::Sent, sent.name(), 1);
        }
    }

    fn store(self, conn: &Connection) -> rusqlite::Result<()> {
        let mut add = conn.prepare_cached(
            "INSERT INTO daily_totals (day, kind, name, amount) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(day, kind, name) DO UPDATE SET amount =
                CASE kind WHEN 'longest_ms' THEN MAX(amount, excluded.amount)
                          ELSE amount + excluded.amount END",
        )?;
        for ((day, kind, name), amount) in self.0 {
            let amount = i64::try_from(amount).unwrap_or(i64::MAX);
            add.execute(params![day.to_string(), kind.stored(), name, amount])?;
        }
        Ok(())
    }
}

/// What is counted of one dictation or note.
struct Entry {
    /// When it was made, on the clock of the PC then.
    at: NaiveDateTime,
    words: u32,
    spoken_ms: Option<u32>,
    processing_ms: Option<u32>,
    model: Option<String>,
    sent: Option<Sent>,
}

/// `at` on the clock of the PC when it was: by the offset stored with it, or
/// by `zone` for an entry that has none.
fn on_the_clock<Tz: TimeZone>(
    at: DateTime<Utc>,
    offset_minutes: Option<i32>,
    zone: &Tz,
) -> NaiveDateTime {
    offset_minutes
        .and_then(|minutes| FixedOffset::east_opt(minutes.checked_mul(60)?))
        .map_or_else(
            || at.with_timezone(zone).naive_local(),
            |offset| at.with_timezone(&offset).naive_local(),
        )
}

/// The name a replacement is counted under: a hash, so that the phrase is not
/// kept here, not even until the count of a deleted rule goes.
pub fn replacement_key(from: &str) -> String {
    let hash = Sha256::digest(heard_key(from).as_bytes());
    hash[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A dictation on its way out, and what there is to count of it. Off, it
/// looks at nothing and holds nothing.
pub(crate) struct Finishing {
    on: bool,
    replaced: Vec<(String, u64)>,
    app: Option<PathBuf>,
    sent: Option<Sent>,
}

impl Finishing {
    pub(crate) fn new(settings: &AppSettings) -> Self {
        Self {
            on: settings.keep_usage_stats,
            replaced: Vec::new(),
            app: None,
            sent: None,
        }
    }

    /// [`crate::text_replace::apply`], counting what it changes.
    pub(crate) fn replace(&mut self, text: &str, rows: &[TextReplacement]) -> String {
        if !self.on {
            return crate::text_replace::apply(text, rows);
        }
        crate::text_replace::apply_counting(text, rows, |row, times| {
            self.replaced
                .push((replacement_key(&row.from), times as u64));
        })
    }

    /// Which program the paste will go to. Before the output, which takes the
    /// target.
    pub(crate) fn before_output(&mut self, state: &BackendState) {
        if !self.on {
            return;
        }
        if let Some(StopTarget::App(target)) = state.paste_target() {
            let program = crate::process_info::identity(target.process_id);
            self.app = program.map(|identity| identity.exe);
        }
    }

    /// What became of the output.
    pub(crate) fn after_output(&mut self, outcome: &Result<Option<OutputResult>, CommandError>) {
        let result = match outcome {
            Ok(Some(result)) if self.on && (result.pasted || result.copied) => result,
            _ => {
                self.app = None;
                return;
            }
        };
        self.sent = Some(if result.action == OutputAction::PasteAudio {
            Sent::Audio
        } else {
            Sent::Text
        });
        if !result.pasted {
            self.app = None;
        }
    }

    /// Counts the dictation, and answers the program it was pasted into, for
    /// [`name_app`]. A count that can't be saved soon is lost: the dictation's
    /// own save waits for it.
    pub(crate) fn count(self, core: &Core, transcript: &Transcript) -> Option<PathBuf> {
        if !self.on {
            return None;
        }
        let day = on_the_clock(transcript.created_at, transcript.utc_offset_minutes, &Local);
        let mut totals = Totals::default();
        totals.add_entry(Entry {
            at: day,
            words: transcript.word_count,
            spoken_ms: transcript.duration_ms,
            processing_ms: transcript.transcription_latency_ms,
            model: transcript.model_id.clone(),
            sent: if transcript.is_note {
                Some(Sent::Note)
            } else {
                self.sent
            },
        });
        for (key, times) in self.replaced {
            totals.add(day.date(), Kind::Replacement, key, times);
        }
        if let Some(exe) = self.app.as_deref().and_then(exe_name) {
            totals.add(day.date(), Kind::App, exe, 1);
        }
        let rules = current_rules(core);
        let counted = core
            .backend()
            .db()
            .and_then(|db| db.count_usage(totals, rules.as_ref()));
        if let Err(error) = counted {
            log::warn!("Could not count a dictation: {}", error.message);
            return None;
        }
        self.app
    }
}

/// Stores what to call `app` the first time it is pasted into. Its file is
/// read for that, with the database free and the dictation saved.
pub(crate) fn name_app(state: &BackendState, app: Option<PathBuf>) {
    let Some((path, exe)) = app.and_then(|path| exe_name(&path).map(|exe| (path, exe))) else {
        return;
    };
    let name = || -> Result<(), CommandError> {
        if state.db()?.has_app_name(&exe)? {
            return Ok(());
        }
        let name = friendly_name(&exe, &path, crate::platform::file_description);
        state.db()?.save_app_name(&exe, &name)
    };
    if let Err(error) = name() {
        log::warn!("Could not store the name of an app: {}", error.message);
    }
}

/// A transform that changed the selected text: only that there was one. What
/// was said is an instruction, not text the person wrote.
pub(crate) fn count_transform(state: &BackendState, settings: &AppSettings) {
    if !settings.keep_usage_stats {
        return;
    }
    let mut totals = Totals::default();
    let today = Local::now().date_naive();
    totals.add(today, Kind::Sent, Sent::Transform.name(), 1);
    let counted = state.db().and_then(|db| db.count_usage(totals, None));
    if let Err(error) = counted {
        log::warn!("Could not count a transform: {}", error.message);
    }
}

/// The keys of the replacements there are; `None` when the file can't be read
/// now, which says nothing about them.
fn current_rules(core: &Core) -> Option<HashSet<String>> {
    let rows = core.replacements().current().rows;
    if core.replacements().problem().is_some() {
        return None;
    }
    Some(rows.iter().map(|row| replacement_key(&row.from)).collect())
}

/// The file name of a program, as it is counted: Windows does not tell its
/// upper case from its lower.
fn exe_name(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    (!name.is_empty()).then_some(name)
}

/// What to call the program: what people do, else the name it gives itself,
/// else its file name.
fn friendly_name(
    exe: &str,
    path: &Path,
    description: impl FnOnce(&Path) -> Option<String>,
) -> String {
    let known = match exe {
        "chrome.exe" => "Chrome",
        "cmd.exe" => "Command Prompt",
        "code.exe" => "VS Code",
        "devenv.exe" => "Visual Studio",
        "excel.exe" => "Excel",
        "explorer.exe" => "File Explorer",
        "firefox.exe" => "Firefox",
        "ms-teams.exe" => "Teams",
        "msedge.exe" => "Edge",
        "notepad.exe" => "Notepad",
        "olk.exe" | "outlook.exe" => "Outlook",
        "onenote.exe" => "OneNote",
        "powerpnt.exe" => "PowerPoint",
        "powershell.exe" | "pwsh.exe" => "PowerShell",
        "windowsterminal.exe" => "Terminal",
        "winword.exe" => "Word",
        _ => "",
    };
    if !known.is_empty() {
        return known.into();
    }
    if let Some(name) = description(path) {
        let name = name.trim();
        // A program can write anything there; a path or a whole sentence is
        // not a name.
        let is_name = !name.is_empty()
            && name.chars().count() <= MAX_APP_NAME
            && !name
                .chars()
                .any(|c| c.is_control() || matches!(c, '\\' | '/' | ':'));
        if is_name {
            return name.into();
        }
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    stem.chars().take(MAX_APP_NAME).collect()
}

/// Everything there is, for the page. Blocks; call it off the main thread.
pub fn read(core: &Core) -> Result<UsageStats, CommandError> {
    let rules = current_rules(core);
    let db = core.backend().db()?;
    // Usually done at the start; the page can be faster than that.
    db.fill_usage_from_history(&Local)?;
    if let Some(rules) = &rules {
        db.forget_replacements_but(rules)?;
    }
    db.usage_stats()
}

/// [`DictatedDays`], for Home, which reads them again after each dictation.
/// Blocks; call it off the main thread.
pub fn read_days(core: &Core) -> Result<DictatedDays, CommandError> {
    let db = core.backend().db()?;
    if !db.get_settings()?.keep_usage_stats {
        return Ok(DictatedDays::default());
    }
    db.fill_usage_from_history(&Local)?;
    let totals = db
        .daily_totals(&[Kind::Words, Kind::Dictations, Kind::SpokenMs])
        .map_err(CommandError::database)?;
    Ok(DictatedDays { on: true, totals })
}

/// Adds the days before Scribe counted from what History still has, once. It
/// tells nothing of the apps and the replacements of those days, and a
/// dictation that went out as audio counts as text. Blocks; call it off the
/// main thread.
pub fn fill_from_history(state: &BackendState) -> Result<(), CommandError> {
    state.db()?.fill_usage_from_history(&Local)
}

/// "Delete usage stats": all of it, the hotkey uses too. Counting begins anew,
/// if it is on, and the days before are not filled in from History again.
/// Blocks; call it off the main thread.
pub fn delete_all(state: &BackendState) -> Result<(), CommandError> {
    let db = state.db()?;
    db.delete_usage_stats(Utc::now())?;
    db.clean_up_after(TextRemoved::OnRequest);
    Ok(())
}

impl Database {
    fn has_app_name(&self, exe: &str) -> Result<bool, CommandError> {
        self.conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM app_names WHERE exe = ?1)",
                [exe],
                |row| row.get(0),
            )
            .map_err(CommandError::database)
    }

    /// Only for an app that is counted: a delete can have come first.
    fn save_app_name(&self, exe: &str, name: &str) -> Result<(), CommandError> {
        self.without_long_wait(|conn| {
            conn.execute(
                "INSERT OR IGNORE INTO app_names (exe, name) SELECT ?1, ?2 WHERE EXISTS
                    (SELECT 1 FROM daily_totals WHERE kind = 'app' AND name = ?1)",
                [exe, name],
            )
            .map_err(CommandError::database)
        })?;
        Ok(())
    }

    /// Adds `totals`, unless the switch was turned off meanwhile. `rules` are
    /// the replacements there still are.
    fn count_usage(
        &self,
        totals: Totals,
        rules: Option<&HashSet<String>>,
    ) -> Result<(), CommandError> {
        if !self.get_settings()?.keep_usage_stats {
            return Ok(());
        }
        self.without_long_wait(|conn| {
            run_in_transaction(conn, |tx| {
                totals.store(tx)?;
                match rules {
                    Some(rules) => forget_replacements_but(tx, rules),
                    None => Ok(()),
                }
            })
        })
    }

    fn forget_replacements_but(&self, rules: &HashSet<String>) -> Result<(), CommandError> {
        forget_replacements_but(&self.conn, rules).map_err(CommandError::database)
    }

    pub(crate) fn fill_usage_from_history<Tz: TimeZone>(
        &self,
        zone: &Tz,
    ) -> Result<(), CommandError> {
        if self.get_setting_value(FILLED_KEY)?.is_some() {
            return Ok(());
        }
        let since = self.usage_stats_since()?;
        // Off, those days are never filled in: what was made while it was off
        // must not turn up when it is turned on.
        let on = self.get_settings()?.keep_usage_stats;
        run_in_transaction(&self.conn, |tx| {
            // Read again now that no one else can write.
            let filled: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM settings WHERE key = ?1)",
                [FILLED_KEY],
                |row| row.get(0),
            )?;
            if filled {
                return Ok(());
            }
            if let Some(since) = since.filter(|_| on) {
                history_before(tx, since, zone)?.store(tx)?;
            }
            mark_filled(tx)
        })
    }

    fn usage_stats_since(&self) -> Result<Option<DateTime<Utc>>, CommandError> {
        Ok(optional_date(self.get_setting_value(SINCE_KEY)?))
    }

    fn usage_stats(&self) -> Result<UsageStats, CommandError> {
        let rows = |sql: &str| -> rusqlite::Result<Vec<(String, String)>> {
            self.conn
                .prepare(sql)?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect()
        };
        let app_names = rows("SELECT exe, name FROM app_names").map_err(CommandError::database)?;
        Ok(UsageStats {
            on: self.get_settings()?.keep_usage_stats,
            since: self.usage_stats_since()?,
            totals: self
                .daily_totals(&Kind::ALL)
                .map_err(CommandError::database)?,
            app_names: app_names.into_iter().collect(),
            hotkeys: self.hotkey_uses(NaiveDate::MIN)?,
        })
    }

    /// The totals of these `kinds`; what a newer version may have stored of
    /// another is not this one's to show.
    fn daily_totals(&self, kinds: &[Kind]) -> rusqlite::Result<Vec<DayTotal>> {
        let kinds: Vec<String> = kinds
            .iter()
            .map(|kind| format!("'{}'", kind.stored()))
            .collect();
        let mut statement = self.conn.prepare(&format!(
            "SELECT day, kind, name, amount FROM daily_totals WHERE kind IN ({})
             ORDER BY day, kind, name",
            kinds.join(", ")
        ))?;
        let rows = statement.query_map([], |row| {
            let (day, kind): (String, String) = (row.get(0)?, row.get(1)?);
            let amount: i64 = row.get(3)?;
            let read = day.parse().ok().zip(Kind::read(&kind));
            Ok(read
                .map(|(day, kind)| (day, kind, amount))
                .zip(row.get(2).ok()))
        })?;
        let mut totals = Vec::new();
        for row in rows {
            if let Some(((day, kind, amount), name)) = row? {
                totals.push(DayTotal {
                    day,
                    kind,
                    name,
                    amount: amount.try_into().unwrap_or(0),
                });
            }
        }
        Ok(totals)
    }

    fn delete_usage_stats(&self, now: DateTime<Utc>) -> Result<(), CommandError> {
        run_in_transaction(&self.conn, |tx| {
            tx.execute_batch(
                "DELETE FROM daily_totals; DELETE FROM app_names; DELETE FROM hotkey_uses;",
            )?;
            tx.execute(
                "UPDATE settings SET value = ?1, updated_at = ?1 WHERE key IN (?2, ?3)",
                [&now.to_rfc3339(), SINCE_KEY, HOTKEY_USES_SINCE_KEY],
            )?;
            mark_filled(tx)?;
            crate::deleted_text::mark(tx)
        })
    }
}

fn mark_filled(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO settings (key, value, updated_at) VALUES (?1, 'true', ?2)",
        [FILLED_KEY, &Utc::now().to_rfc3339()],
    )?;
    Ok(())
}

/// Drops what replacements that are gone changed.
fn forget_replacements_but(conn: &Connection, rules: &HashSet<String>) -> rusqlite::Result<()> {
    let counted: Vec<String> = conn
        .prepare_cached("SELECT DISTINCT name FROM daily_totals WHERE kind = 'replacement'")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    for gone in counted.iter().filter(|key| !rules.contains(*key)) {
        conn.execute(
            "DELETE FROM daily_totals WHERE kind = 'replacement' AND name = ?1",
            [gone],
        )?;
    }
    Ok(())
}

/// The totals of the dictations and notes made before `since`: the person's
/// own, each once. An entry joined from others or saved by an assistant is
/// neither; one from before Scribe stored that is known by its recording.
fn history_before<Tz: TimeZone>(
    conn: &Connection,
    since: DateTime<Utc>,
    zone: &Tz,
) -> rusqlite::Result<Totals> {
    let mut statement = conn.prepare(
        "SELECT created_at, utc_offset_minutes, word_count, duration_ms,
                transcription_latency_ms, model_id, COALESCE(is_note, 0), output_mode
         FROM transcripts
         WHERE origin = 'spoken' OR (origin IS NULL AND duration_ms IS NOT NULL)",
    )?;
    let mut rows = statement.query([])?;
    let mut totals = Totals::default();
    while let Some(row) = rows.next()? {
        let created_at: String = row.get(0)?;
        let Some(created_at) = optional_date(Some(created_at)).filter(|at| *at < since) else {
            continue;
        };
        let note: bool = row.get(6)?;
        let output_mode: Option<String> = row.get(7)?;
        totals.add_entry(Entry {
            at: on_the_clock(created_at, row.get(1)?, zone),
            words: row.get(2)?,
            spoken_ms: row.get(3)?,
            processing_ms: row.get(4)?,
            model: row.get(5)?,
            sent: match output_mode.as_deref() {
                _ if note => Some(Sent::Note),
                None | Some("save_only") => None,
                Some(_) => Some(Sent::Text),
            },
        });
    }
    Ok(totals)
}

#[cfg(test)]
pub(crate) mod tests;
