//! Scribe's log: the process-wide logger, writing the files
//! `tauri-plugin-log` 2.10.2 wrote, byte for byte, so diagnostics, "Open logs
//! folder", support and the end-to-end jobs find what they always found.
//!
//! What it keeps from the plugin as Scribe configured it (`app/src-tauri/
//! src/lib.rs` before Phase 2 step 1), with the plugin's source lines:
//!
//! - the folder is the app's log folder, `Paths::log_dir()` (Tauri's
//!   `app_log_dir()`, `TargetKind::LogDir`, plugin `lib.rs:827`-`:831`);
//! - the file is `<product name>.log` (`Scribe.log`, `Scribe Dev.log`):
//!   `file_name: None` takes the app's name and `with_extension("log")` adds
//!   the extension (`lib.rs:204`, `:835`);
//! - a line is `[YYYY-MM-DD][HH:MM:SS][LEVEL][target] message` in local time
//!   followed by `\n` on every system: the format `timezone_strategy` installs
//!   (`lib.rs:515`-`:523`, level before target) and fern's line separator
//!   (`lib.rs:841`). The same line goes to stdout;
//! - the file is appended to across launches (`FileOpenStrategy::Append`);
//! - a line that would take a non-empty file past 5,000,000 bytes first moves
//!   the file to `<name>_<YYYY-MM-DD>_<HH-MM-SS>.log`, or `<name>_<date>_<n>.log`
//!   with the first free `n` when that name is taken (`lib.rs:303`-`:329`,
//!   `:346`-`:349`), and a launch whose file is already at the limit does
//!   the same before its first line (`lib.rs:219`-`:224`);
//! - five moved files are kept, the oldest by name removed first, counting
//!   legacy `<name>_<date>.log.bak` files (`KeepSome(5)`, `lib.rs:242`-`:301`);
//! - Info, and Debug for Scribe's own crates (`app_lib`, `scribe_core`, and
//!   now `scribe_desktop`), matched on the target and its parent modules as
//!   fern does.
//!
//! What it adds: the logger starts first in the shell's `run()`, so lines from
//! before the window framework is set up (a panic, the single-copy guard)
//! reach the file; and a log file that cannot be opened no longer stops Scribe
//! from starting (the plugin failed the app's setup): the shell falls back to
//! stdout and says why. Once the file is open, removing old files and moving
//! a full file aside are best effort: a failure is written into the log as a
//! warning from `scribe_desktop::logging` instead of stopping the logger (a
//! full file that cannot be moved grows past the limit and the move is tried
//! again after another `max_file_size` bytes).

use std::{
    borrow::Cow,
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use chrono::NaiveDateTime;
use log::{LevelFilter, Log, Metadata, Record};

/// The size a log file may reach before it is moved aside: 5 MB, enough for
/// many sessions of dictation (the plugin's default of 40 KB churned through
/// a few minutes of logs).
pub const MAX_FILE_SIZE: u64 = 5_000_000;

/// How many moved-aside files are kept next to the current one.
pub const KEEP_ROTATED: usize = 5;

/// Scribe's own crates, logged at Debug; everything else at Info.
pub const DEBUG_TARGETS: [&str; 3] = ["app_lib", "scribe_core", "scribe_desktop"];

/// What the logger writes and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogConfig {
    /// The log file, or None for stdout only.
    pub file: Option<LogFile>,
    /// Whether every line also goes to stdout.
    pub stdout: bool,
    /// The level for targets not named in `levels`.
    pub level: LevelFilter,
    /// Levels for a target and its modules (`app_lib` covers
    /// `app_lib::commands`); the longest match wins.
    pub levels: Vec<(Cow<'static, str>, LevelFilter)>,
    /// See [`MAX_FILE_SIZE`].
    pub max_file_size: u64,
    /// See [`KEEP_ROTATED`].
    pub keep_rotated: usize,
}

/// A log file: `<dir>/<name>.log`, rotated as `<dir>/<name>_<date>.log`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogFile {
    /// The folder, created when missing.
    pub dir: PathBuf,
    /// The file's name without `.log`: the product name.
    pub name: String,
}

impl LogFile {
    /// The current log file's path.
    pub fn path(&self) -> PathBuf {
        // `with_extension`, as the plugin builds it (lib.rs:204).
        self.dir.join(&self.name).with_extension("log")
    }
}

impl LogConfig {
    /// Scribe's log: `<dir>/<name>.log` and stdout, Info, Debug for
    /// [`DEBUG_TARGETS`], rotated at [`MAX_FILE_SIZE`] keeping
    /// [`KEEP_ROTATED`]. `dir` is `Paths::log_dir()`, `name` the product name
    /// (`Scribe`, `Scribe Dev`).
    pub fn new(dir: impl Into<PathBuf>, name: impl Into<String>) -> Self {
        Self {
            file: Some(LogFile {
                dir: dir.into(),
                name: name.into(),
            }),
            ..Self::stdout_only()
        }
    }

    /// Scribe's levels to stdout, with no file: the fallback when the log
    /// file cannot be opened.
    pub fn stdout_only() -> Self {
        Self {
            file: None,
            stdout: true,
            level: LevelFilter::Info,
            levels: DEBUG_TARGETS
                .iter()
                .map(|target| (Cow::Borrowed(*target), LevelFilter::Debug))
                .collect(),
            max_file_size: MAX_FILE_SIZE,
            keep_rotated: KEEP_ROTATED,
        }
    }

    /// This config with no file, the rest unchanged.
    pub fn without_file(self) -> Self {
        Self { file: None, ..self }
    }

    /// The most detailed level any target logs at, for `log::set_max_level`.
    fn max_level(&self) -> LevelFilter {
        self.levels
            .iter()
            .map(|(_, level)| *level)
            .fold(self.level, Ord::max)
    }

    /// The level for `target`: its own, else its nearest parent module's
    /// (`a::b::c`, then `a::b`, then `a`), else the default (fern's
    /// `find_module`).
    fn level_for(&self, target: &str) -> LevelFilter {
        let mut module = target;
        loop {
            if let Some((_, level)) = self.levels.iter().find(|(name, _)| name == module) {
                return *level;
            }
            match module.rfind("::") {
                Some(at) => module = &module[..at],
                None => return self.level,
            }
        }
    }
}

/// Why the logger did not start.
#[derive(Debug)]
pub enum LogError {
    /// Another logger is already the process's logger (`init` ran twice).
    AlreadyInstalled,
    /// The log folder or file could not be created or opened. No logger was
    /// installed; [`LogConfig::without_file`] still can be.
    File { path: PathBuf, source: io::Error },
}

impl fmt::Display for LogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LogError::AlreadyInstalled => write!(f, "A logger is already installed"),
            LogError::File { path, source } => {
                write!(
                    f,
                    "Could not open the log file {}: {}",
                    path.display(),
                    source
                )
            }
        }
    }
}

impl std::error::Error for LogError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            LogError::AlreadyInstalled => None,
            LogError::File { source, .. } => Some(source),
        }
    }
}

/// Kept by the shell for the life of the process. Every line is written and
/// flushed as it is logged, so dropping it (or never dropping it, when the
/// event loop exits the process) loses nothing; dropping it flushes stdout.
#[must_use = "the guard names the log file and flushes stdout when dropped"]
pub struct LogGuard {
    logger: Arc<Logger>,
}

impl LogGuard {
    /// The current log file, or None when logging to stdout only.
    pub fn file_path(&self) -> Option<&Path> {
        self.logger.file_path.as_deref()
    }
}

impl Drop for LogGuard {
    fn drop(&mut self) {
        self.logger.flush();
    }
}

impl fmt::Debug for LogGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LogGuard")
            .field("file_path", &self.file_path())
            .finish()
    }
}

/// Starts the process's logger: opens (and if due rotates) the log file,
/// then installs the logger for the `log` crate. Call it first, before
/// anything logs; the process can have only one.
pub fn init(config: LogConfig) -> Result<LogGuard, LogError> {
    let max_level = config.max_level();
    let logger = Arc::new(Logger::open(config, local_now)?);
    log::set_boxed_logger(Box::new(Shared(logger.clone())))
        .map_err(|_| LogError::AlreadyInstalled)?;
    log::set_max_level(max_level);
    Ok(LogGuard { logger })
}

/// The installed logger: the guard keeps a second handle on it.
struct Shared(Arc<Logger>);

impl Log for Shared {
    fn enabled(&self, metadata: &Metadata) -> bool {
        self.0.enabled(metadata)
    }

    fn log(&self, record: &Record) {
        self.0.log(record)
    }

    fn flush(&self) {
        self.0.flush()
    }
}

/// The time a line is stamped with.
type Clock = fn() -> NaiveDateTime;

/// The user's local time, so log lines line up with the clock they saw a
/// problem on (`TimezoneStrategy::UseLocal`).
fn local_now() -> NaiveDateTime {
    chrono::Local::now().naive_local()
}

/// Where the copy of each line for a console goes: stdout, or a buffer in
/// tests.
type Console = Mutex<Box<dyn Write + Send>>;

/// Formats and writes the lines.
struct Logger {
    config: LogConfig,
    file_path: Option<PathBuf>,
    file: Option<Mutex<RotatingFile>>,
    console: Option<Console>,
    clock: Clock,
}

impl Logger {
    fn open(config: LogConfig, clock: Clock) -> Result<Self, LogError> {
        let file = match &config.file {
            Some(file) => Some(
                RotatingFile::open(file, config.max_file_size, config.keep_rotated, clock)
                    .map_err(|source| LogError::File {
                        path: file.path(),
                        source,
                    })?,
            ),
            None => None,
        };
        Ok(Self {
            file_path: config.file.as_ref().map(LogFile::path),
            file: file.map(Mutex::new),
            console: config
                .stdout
                .then(|| Mutex::new(Box::new(io::stdout()) as Box<dyn Write + Send>)),
            config,
            clock,
        })
    }
}

/// A panic's message for the log. A fixed message is whole. A made-up one is
/// cut where it starts to quote a value: a failed `unwrap` prints the error
/// and a bad text index prints the text itself, which can be dictated. A
/// list is a value too: a `FromUtf8Error` prints the text's bytes. (Text
/// put in a panic without quotes would pass, so no panic may do that.)
pub fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(fixed) = payload.downcast_ref::<&'static str>() {
        return (*fixed).to_string();
    }
    let Some(message) = payload.downcast_ref::<String>() else {
        return "<non-string panic payload>".to_string();
    };
    const UNWRAP: &str = "called `Result::unwrap()` on an `Err` value";
    let start = if message.starts_with(UNWRAP) {
        UNWRAP.len()
    } else {
        0
    };
    let quote = ["\"", "`", " '", "["]
        .iter()
        .filter_map(|quote| message[start..].find(quote))
        .min();
    match quote {
        Some(at) => format!(
            "{} [the rest is left out]",
            message[..start + at].trim_end()
        ),
        None => message.clone(),
    }
}

/// One log line, with its line end: `[2026-11-30][17:31:12][INFO][app_lib]
/// Scribe setup complete\n`.
fn format_line(now: NaiveDateTime, record: &Record) -> String {
    format!(
        "{}[{}][{}] {}\n",
        now.format("[%Y-%m-%d][%H:%M:%S]"),
        record.level(),
        record.target(),
        record.args()
    )
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= self.config.level_for(metadata.target())
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        // Formatted before any lock is taken: a message whose formatting
        // logs must not wait on the lock its own line holds.
        let line = format_line((self.clock)(), record);
        if let Some(file) = &self.file {
            let mut file = file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Err(error) = file.write_line(line.as_bytes()) {
                // Where fern reported a failed write (log_impl.rs:883).
                let _ = writeln!(
                    io::stderr(),
                    "Could not write to the log file {}: {}\n\tattempted to log: {}",
                    file.path.display(),
                    error,
                    line.trim_end()
                );
            }
        }
        if let Some(console) = &self.console {
            // A process with no console (the Windows app) has nowhere to
            // write; that is not an error worth reporting.
            let mut console = console
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let _ = console.write_all(line.as_bytes());
        }
    }

    fn flush(&self) {
        if let Some(console) = &self.console {
            let mut console = console
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let _ = console.flush();
        }
    }
}

/// The target of the lines the logger writes about its own file.
const SELF_TARGET: &str = "scribe_desktop::logging";

/// The log file, moved aside when it would grow past its limit: the plugin's
/// `RotatingFile` with `KeepSome`, as Scribe configured it.
///
/// Unlike the plugin, everything after the current file is open is best
/// effort: an old file that cannot be removed, or a full file that cannot be
/// moved aside, is reported in the log itself and never stops logging.
struct RotatingFile {
    dir: PathBuf,
    name: String,
    path: PathBuf,
    max_size: u64,
    keep: usize,
    clock: Clock,
    current_size: u64,
    inner: Option<File>,
    /// After a failed move aside: the size at which to try again, so a file
    /// that cannot be moved is retried once per `max_size` bytes, not on
    /// every line.
    retry_rotation_at: Option<u64>,
    /// Problems with the files themselves, written as warning lines before
    /// the next line.
    notes: Vec<String>,
}

impl RotatingFile {
    /// Creates the folder when missing, opens the file for appending, moves
    /// it aside if it is already at the limit, and removes moved files beyond
    /// `keep` (plugin `lib.rs:195`-`:230`, `:813`-`:816`). Only creating the
    /// folder and opening the file can fail; a problem after that (an old
    /// file another program holds, a move that fails) becomes the first line
    /// of the log.
    fn open(file: &LogFile, max_size: u64, keep: usize, clock: Clock) -> io::Result<Self> {
        fs::create_dir_all(&file.dir)?;
        let mut rotating = Self {
            dir: file.dir.clone(),
            name: file.name.clone(),
            path: file.path(),
            max_size,
            keep,
            clock,
            current_size: 0,
            inner: None,
            retry_rotation_at: None,
            notes: Vec::new(),
        };
        rotating.open_file()?;
        if rotating.current_size >= rotating.max_size {
            rotating.rotate()?;
        }
        rotating.remove_old_files(rotating.keep);
        // Best effort: if the notes cannot be written, the next line retries.
        let _ = rotating.write_notes();
        Ok(rotating)
    }

    fn open_file(&mut self) -> io::Result<()> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        self.current_size = file.metadata()?.len();
        self.inner = Some(file);
        Ok(())
    }

    /// Writes one whole line, moving the file aside first when the line
    /// would take a non-empty file past the limit (plugin `lib.rs:338`-`:358`).
    fn write_line(&mut self, line: &[u8]) -> io::Result<()> {
        if self.inner.is_none() {
            self.open_file()?;
        }
        let due = self.current_size != 0
            && self.current_size + line.len() as u64 > self.max_size
            && self
                .retry_rotation_at
                .is_none_or(|retry_at| self.current_size >= retry_at);
        if due {
            self.rotate()?;
        }
        self.write_notes()?;
        self.append(line)
    }

    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        if let Some(file) = self.inner.as_mut() {
            file.write_all(bytes)?;
            self.current_size += bytes.len() as u64;
            file.flush()?;
        }
        Ok(())
    }

    /// Writes the pending notes as warning lines from this module.
    fn write_notes(&mut self) -> io::Result<()> {
        if self.notes.is_empty() {
            return Ok(());
        }
        let notes = std::mem::take(&mut self.notes);
        let mut text = String::new();
        for note in &notes {
            text.push_str(&format_line(
                (self.clock)(),
                &Record::builder()
                    .level(log::Level::Warn)
                    .target(SELF_TARGET)
                    .args(format_args!("{note}"))
                    .build(),
            ));
        }
        let written = self.append(text.as_bytes());
        if written.is_err() {
            self.notes = notes;
        }
        written
    }

    /// Moves the current file aside, keeping `keep` moved files in all, and
    /// opens a new one (plugin `lib.rs:242`-`:264`). Removing old files is
    /// best effort; when the move itself fails, the current file is kept and
    /// grows past the limit until it has taken another `max_size` bytes, when
    /// the move is tried again.
    fn rotate(&mut self) -> io::Result<()> {
        if let Some(mut file) = self.inner.take() {
            let _ = file.flush();
        }
        if self.path.exists() {
            // Room for the one about to be moved.
            self.remove_old_files(self.keep.saturating_sub(1));
            if let Err(error) = self.rename_file_to_dated() {
                self.open_file()?;
                self.notes.push(format!(
                    "Could not move the full log file {} aside, so it grows past {} bytes for now: {}",
                    self.path.display(),
                    self.max_size,
                    error
                ));
                // Written now, so the back-off below counts only later lines.
                let _ = self.write_notes();
                self.retry_rotation_at = Some(self.current_size.saturating_add(self.max_size));
                return Ok(());
            }
        }
        self.retry_rotation_at = None;
        self.open_file()
    }

    /// Removes the oldest moved files (by the date in their name) until
    /// `keep` remain; the current file never counts (plugin `lib.rs:268`-`:301`).
    /// Best effort: a file already gone (another copy of Scribe removed it
    /// first) is fine, any other failure becomes a note and the rest are
    /// still removed.
    fn remove_old_files(&mut self, keep: usize) {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) => {
                self.notes.push(format!(
                    "Could not list the log folder {} to remove old logs: {}",
                    self.dir.display(),
                    error
                ));
                return;
            }
        };
        let current = format!("{}.log", self.name);
        let mut files = entries
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                let file_name = path.file_name()?.to_string_lossy().into_owned();
                if file_name == current {
                    return None;
                }
                let rest = file_name.strip_prefix(&self.name)?.strip_prefix('_')?;
                // Legacy `.log.bak` files count too, so the cap holds for them.
                let date = rest
                    .strip_suffix(".log")
                    .or_else(|| rest.strip_suffix(".log.bak"))?;
                Some((path, date.to_string()))
            })
            .collect::<Vec<_>>();
        files.sort_by(|a, b| a.1.cmp(&b.1));
        let excess = files.len().saturating_sub(keep);
        for (path, _) in files.iter().take(excess) {
            self.remove_old_file(path);
        }
    }

    /// Removes one old file; one already gone is fine.
    fn remove_old_file(&mut self, path: &Path) {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => self.notes.push(format!(
                "Could not remove the old log file {}: {}",
                path.display(),
                error
            )),
        }
    }

    /// `<name>_<YYYY-MM-DD>_<HH-MM-SS>.log`, or `<name>_<date>_<n>.log` with
    /// the first free `n` when two rotations fall in the same second (plugin
    /// `lib.rs:303`-`:329`).
    fn rename_file_to_dated(&self) -> io::Result<()> {
        let date = (self.clock)().format("%Y-%m-%d_%H-%M-%S").to_string();
        let mut to = self.dir.join(format!("{}_{}.log", self.name, date));
        if to.is_file() {
            let mut n = 1u32;
            loop {
                let candidate = self.dir.join(format!("{}_{}_{}.log", self.name, date, n));
                if !candidate.exists() {
                    to = candidate;
                    break;
                }
                n += 1;
            }
        }
        fs::rename(&self.path, &to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use std::sync::atomic::{AtomicI64, Ordering};

    fn at(seconds_after: i64) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 11, 30)
            .unwrap()
            .and_hms_opt(17, 31, 12)
            .unwrap()
            + chrono::Duration::seconds(seconds_after)
    }

    fn fixed_clock() -> NaiveDateTime {
        at(0)
    }

    /// A clock that moves one second per reading, shared by the tests that
    /// use it (only the order of its readings matters to them).
    static TICKS: AtomicI64 = AtomicI64::new(0);
    fn ticking_clock() -> NaiveDateTime {
        at(TICKS.fetch_add(1, Ordering::SeqCst))
    }

    fn logger(dir: &Path, name: &str, max: u64, clock: Clock) -> Logger {
        let config = LogConfig {
            stdout: false,
            max_file_size: max,
            ..LogConfig::new(dir, name)
        };
        Logger::open(config, clock).unwrap()
    }

    fn log_at(logger: &Logger, level: log::Level, target: &str, message: &str) {
        logger.log(
            &Record::builder()
                .level(level)
                .target(target)
                .args(format_args!("{message}"))
                .build(),
        );
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn rotated(dir: &Path, name: &str) -> Vec<String> {
        names(dir)
            .into_iter()
            .filter(|file| file != &format!("{name}.log"))
            .collect()
    }

    /// `<name>_YYYY-MM-DD_HH-MM-SS.log`, with an optional `_<n>` suffix.
    fn is_rotated_name(file: &str, name: &str) -> bool {
        let Some(rest) = file
            .strip_prefix(name)
            .and_then(|rest| rest.strip_prefix('_'))
            .and_then(|rest| rest.strip_suffix(".log"))
        else {
            return false;
        };
        let (date, suffix) = rest.split_at(rest.len().min(19));
        NaiveDateTime::parse_from_str(date, "%Y-%m-%d_%H-%M-%S").is_ok()
            && date.len() == 19
            && (suffix.is_empty()
                || suffix
                    .strip_prefix('_')
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
    }

    /// The file is named after the product, as `TargetKind::LogDir { file_name:
    /// None }` names it, for both flavours.
    #[test]
    fn the_file_is_named_after_the_product() {
        let dir = tempfile::tempdir().unwrap();
        for product in ["Scribe", "Scribe Dev"] {
            let logger = logger(dir.path(), product, MAX_FILE_SIZE, fixed_clock);
            log_at(&logger, log::Level::Info, "app_lib", "hello");
            assert_eq!(
                logger.file_path.as_deref(),
                Some(dir.path().join(format!("{product}.log")).as_path())
            );
        }
        assert_eq!(names(dir.path()), vec!["Scribe Dev.log", "Scribe.log"]);
    }

    /// The exact line `tauri-plugin-log` 2.10.2 wrote with Scribe's settings,
    /// copied from the Windows end-to-end job's `Scribe Dev.log` (run
    /// 46473575445, main at 10f8d81): date, time, level, then target, and a
    /// bare `\n`.
    #[test]
    fn a_line_matches_the_plugins() {
        let dir = tempfile::tempdir().unwrap();
        let logger = logger(dir.path(), "Scribe Dev", MAX_FILE_SIZE, fixed_clock);
        log_at(
            &logger,
            log::Level::Info,
            "app_lib",
            "Scribe setup complete",
        );
        log_at(
            &logger,
            log::Level::Warn,
            "scribe_core::test_audio",
            "E2E test audio is on",
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("Scribe Dev.log")).unwrap(),
            "[2026-11-30][17:31:12][INFO][app_lib] Scribe setup complete\n\
             [2026-11-30][17:31:12][WARN][scribe_core::test_audio] E2E test audio is on\n"
        );
    }

    /// Single-digit fields are zero-padded, every level reads as the plugin's
    /// (fern prints `log::Level`'s own names).
    #[test]
    fn every_field_is_padded_and_every_level_named() {
        let morning = NaiveDate::from_ymd_opt(2027, 1, 2)
            .unwrap()
            .and_hms_opt(3, 4, 5)
            .unwrap();
        for (level, name) in [
            (log::Level::Error, "ERROR"),
            (log::Level::Warn, "WARN"),
            (log::Level::Info, "INFO"),
            (log::Level::Debug, "DEBUG"),
            (log::Level::Trace, "TRACE"),
        ] {
            let line = format_line(
                morning,
                &Record::builder()
                    .level(level)
                    .target("scribe_core::db")
                    .args(format_args!("a {}", 1))
                    .build(),
            );
            assert_eq!(
                line,
                format!("[2027-01-02][03:04:05][{name}][scribe_core::db] a 1\n")
            );
        }
    }

    /// Info for everything, Debug for Scribe's crates and their modules, and
    /// nothing that merely starts with a crate's name.
    #[test]
    fn levels_follow_the_target_and_its_parents() {
        let config = LogConfig::new("unused", "Scribe");
        assert_eq!(config.max_level(), LevelFilter::Debug);
        for (target, level) in [
            ("app_lib", LevelFilter::Debug),
            ("app_lib::commands::data", LevelFilter::Debug),
            ("scribe_core", LevelFilter::Debug),
            ("scribe_core::state_server", LevelFilter::Debug),
            ("scribe_desktop::logging", LevelFilter::Debug),
            ("scribe_core_extra", LevelFilter::Info),
            ("tauri", LevelFilter::Info),
            ("tauri_plugin_updater", LevelFilter::Info),
            ("reqwest::connect", LevelFilter::Info),
        ] {
            assert_eq!(config.level_for(target), level, "{target}");
        }
        let dir = tempfile::tempdir().unwrap();
        let logger = logger(dir.path(), "Scribe", MAX_FILE_SIZE, fixed_clock);
        log_at(&logger, log::Level::Debug, "scribe_core::db", "kept");
        log_at(&logger, log::Level::Debug, "tauri::manager", "dropped");
        log_at(&logger, log::Level::Trace, "app_lib", "dropped");
        log_at(&logger, log::Level::Info, "tauri::manager", "kept too");
        let text = fs::read_to_string(dir.path().join("Scribe.log")).unwrap();
        assert!(text.contains("[DEBUG][scribe_core::db] kept\n"), "{text}");
        assert!(text.contains("[INFO][tauri::manager] kept too\n"), "{text}");
        assert!(!text.contains("dropped"), "{text}");
    }

    /// The log folder is created when it does not exist yet, nested folders
    /// included (first launch).
    #[test]
    fn a_missing_log_folder_is_created() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("com.natkins.scribe.dev").join("logs");
        let logger = logger(&dir, "Scribe Dev", MAX_FILE_SIZE, fixed_clock);
        log_at(&logger, log::Level::Info, "app_lib", "first launch");
        assert!(fs::read_to_string(dir.join("Scribe Dev.log"))
            .unwrap()
            .ends_with("[INFO][app_lib] first launch\n"));
    }

    /// A folder that cannot be created is an error naming the file, and
    /// installs nothing.
    #[test]
    fn an_unusable_log_folder_is_an_error() {
        let root = tempfile::tempdir().unwrap();
        let blocker = root.path().join("not-a-folder");
        fs::write(&blocker, b"").unwrap();
        let config = LogConfig::new(blocker.join("logs"), "Scribe");
        match Logger::open(config, fixed_clock) {
            Err(LogError::File { path, .. }) => {
                assert_eq!(path, blocker.join("logs").join("Scribe.log"))
            }
            other => panic!("expected a file error, got {:?}", other.err()),
        }
    }

    /// A later launch appends to the same file.
    #[test]
    fn a_later_launch_appends() {
        let dir = tempfile::tempdir().unwrap();
        for launch in ["first", "second"] {
            let logger = logger(dir.path(), "Scribe", MAX_FILE_SIZE, fixed_clock);
            log_at(&logger, log::Level::Info, "app_lib", launch);
        }
        assert_eq!(
            fs::read_to_string(dir.path().join("Scribe.log")).unwrap(),
            "[2026-11-30][17:31:12][INFO][app_lib] first\n\
             [2026-11-30][17:31:12][INFO][app_lib] second\n"
        );
    }

    /// A line that would take the file past the limit goes into a new file;
    /// the old one is renamed after the time, whole lines only.
    #[test]
    fn the_file_rotates_at_the_size_limit() {
        let dir = tempfile::tempdir().unwrap();
        let line_length = "[2026-11-30][17:31:12][INFO][app_lib] 0123456789\n".len() as u64;
        // Room for exactly two lines.
        let logger = logger(dir.path(), "Scribe", 2 * line_length, fixed_clock);
        for _ in 0..2 {
            log_at(&logger, log::Level::Info, "app_lib", "0123456789");
        }
        assert_eq!(names(dir.path()), vec!["Scribe.log"]);
        log_at(&logger, log::Level::Info, "app_lib", "0123456789");
        assert_eq!(
            names(dir.path()),
            vec!["Scribe.log", "Scribe_2026-11-30_17-31-12.log"]
        );
        assert_eq!(
            fs::metadata(dir.path().join("Scribe_2026-11-30_17-31-12.log"))
                .unwrap()
                .len(),
            2 * line_length
        );
        assert_eq!(
            fs::metadata(dir.path().join("Scribe.log")).unwrap().len(),
            line_length
        );
    }

    /// A single line longer than the limit still goes into an empty file
    /// whole, as the plugin's does (no rotation of an empty file).
    #[test]
    fn a_long_line_is_never_split() {
        let dir = tempfile::tempdir().unwrap();
        let logger = logger(dir.path(), "Scribe", 10, fixed_clock);
        log_at(
            &logger,
            log::Level::Info,
            "app_lib",
            "far longer than ten bytes",
        );
        assert_eq!(names(dir.path()), vec!["Scribe.log"]);
        log_at(&logger, log::Level::Info, "app_lib", "next");
        assert_eq!(rotated(dir.path(), "Scribe").len(), 1);
        assert!(fs::read_to_string(dir.path().join("Scribe.log"))
            .unwrap()
            .ends_with("] next\n"));
    }

    /// Two rotations in the same second never overwrite: the second takes
    /// `_1`, the third `_2`.
    #[test]
    fn same_second_rotations_take_a_suffix() {
        let dir = tempfile::tempdir().unwrap();
        let logger = logger(dir.path(), "Scribe", 1, fixed_clock);
        for message in ["a", "b", "c", "d"] {
            log_at(&logger, log::Level::Info, "app_lib", message);
        }
        assert_eq!(
            names(dir.path()),
            vec![
                "Scribe.log",
                "Scribe_2026-11-30_17-31-12.log",
                "Scribe_2026-11-30_17-31-12_1.log",
                "Scribe_2026-11-30_17-31-12_2.log",
            ]
        );
        assert!(
            fs::read_to_string(dir.path().join("Scribe_2026-11-30_17-31-12.log"))
                .unwrap()
                .ends_with("] a\n")
        );
        assert!(
            fs::read_to_string(dir.path().join("Scribe_2026-11-30_17-31-12_2.log"))
                .unwrap()
                .ends_with("] c\n")
        );
    }

    /// However many rotations, exactly five moved files are kept next to the
    /// current one, the newest five, all named in the plugin's pattern.
    #[test]
    fn exactly_five_rotated_files_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let logger = logger(dir.path(), "Scribe Dev", 1, ticking_clock);
        let lines: Vec<String> = (0..12).map(|n| format!("line {n:02}")).collect();
        for line in &lines {
            log_at(&logger, log::Level::Info, "app_lib", line);
        }
        let kept = rotated(dir.path(), "Scribe Dev");
        assert_eq!(kept.len(), KEEP_ROTATED, "{kept:?}");
        for file in &kept {
            assert!(is_rotated_name(file, "Scribe Dev"), "{file}");
        }
        // The current file holds the last line; the kept ones the five before.
        let mut kept_lines: Vec<String> = kept
            .iter()
            .map(|file| fs::read_to_string(dir.path().join(file)).unwrap())
            .collect();
        kept_lines.sort();
        for (text, n) in kept_lines.iter().zip(6..11) {
            assert!(text.ends_with(&format!("] line {n:02}\n")), "{text}");
        }
        assert!(fs::read_to_string(dir.path().join("Scribe Dev.log"))
            .unwrap()
            .ends_with("] line 11\n"));
    }

    /// A launch whose file is already at the limit moves it aside before
    /// its first line, and trims moved files beyond five, counting legacy
    /// `.log.bak` files, oldest first.
    #[test]
    fn a_launch_rotates_a_full_file_and_trims_old_ones() {
        let dir = tempfile::tempdir().unwrap();
        let old = [
            "Scribe_2026-10-01_00-00-00.log",
            "Scribe_2026-10-02_00-00-00.log.bak",
            "Scribe_2026-10-03_00-00-00.log",
            "Scribe_2026-10-04_00-00-00.log",
            "Scribe_2026-10-05_00-00-00.log",
            "Scribe_2026-10-06_00-00-00_1.log",
            "Scribe_2026-10-07_00-00-00.log",
        ];
        for file in old {
            fs::write(dir.path().join(file), b"old\n").unwrap();
        }
        // Other files in the folder are never touched.
        fs::write(dir.path().join("Scribe Dev.log"), b"other flavour\n").unwrap();
        fs::write(dir.path().join("notes.txt"), b"keep\n").unwrap();
        fs::write(dir.path().join("Scribe.log"), vec![b'x'; 100]).unwrap();
        let logger = logger(dir.path(), "Scribe", 100, fixed_clock);
        log_at(&logger, log::Level::Info, "app_lib", "after the launch");
        assert_eq!(
            names(dir.path()),
            vec![
                "Scribe Dev.log",
                "Scribe.log",
                "Scribe_2026-10-04_00-00-00.log",
                "Scribe_2026-10-05_00-00-00.log",
                "Scribe_2026-10-06_00-00-00_1.log",
                "Scribe_2026-10-07_00-00-00.log",
                "Scribe_2026-11-30_17-31-12.log",
                "notes.txt",
            ]
        );
        assert_eq!(
            fs::read(dir.path().join("Scribe_2026-11-30_17-31-12.log")).unwrap(),
            vec![b'x'; 100]
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("Scribe.log")).unwrap(),
            "[2026-11-30][17:31:12][INFO][app_lib] after the launch\n"
        );
    }

    /// The plugin's own test of the legacy `.log.bak` count
    /// (`remove_old_files_counts_log_bak_files`, plugin `lib.rs:954`).
    #[test]
    fn legacy_bak_files_count_toward_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "repro.log",
            "repro_2026-10-14_12-38-13.log",
            "repro_2026-10-14_12-38-14.log.bak",
            "repro_2026-10-14_12-38-19.log",
        ] {
            fs::write(dir.path().join(name), b"x").unwrap();
        }
        let file = LogFile {
            dir: dir.path().to_path_buf(),
            name: "repro".into(),
        };
        let mut rotating = RotatingFile::open(&file, u64::MAX, 2, fixed_clock).unwrap();
        rotating.remove_old_files(2);
        assert!(rotating.notes.is_empty(), "{:?}", rotating.notes);
        assert_eq!(
            names(dir.path()),
            vec![
                "repro.log",
                "repro_2026-10-14_12-38-14.log.bak",
                "repro_2026-10-14_12-38-19.log"
            ]
        );
    }

    /// Lines from many threads at once each arrive whole.
    #[test]
    fn lines_from_many_threads_stay_whole() {
        let dir = tempfile::tempdir().unwrap();
        let logger = Arc::new(logger(dir.path(), "Scribe", MAX_FILE_SIZE, fixed_clock));
        let threads: Vec<_> = (0..8)
            .map(|thread| {
                let logger = logger.clone();
                std::thread::spawn(move || {
                    for n in 0..200 {
                        log_at(
                            &logger,
                            log::Level::Info,
                            "app_lib",
                            &format!("thread {thread} line {n}"),
                        );
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        let text = fs::read_to_string(dir.path().join("Scribe.log")).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 8 * 200);
        for line in lines {
            assert!(
                line.starts_with("[2026-11-30][17:31:12][INFO][app_lib] thread "),
                "{line}"
            );
        }
    }

    /// The values copied from Scribe's plugin setup, pinned with literals:
    /// `.max_file_size(5_000_000)` and `RotationStrategy::KeepSome(5)`
    /// (app/src-tauri/src/lib.rs before this step, read by tauri-plugin-log
    /// 2.10.2 at `lib.rs:542`-`:545` and `:225`-`:226`, `:251`-`:255`), Info
    /// with Debug for `app_lib` and `scribe_core`, the log folder and the
    /// product name, and stdout (`TargetKind::LogDir`, `TargetKind::Stdout`).
    #[test]
    fn scribes_settings_are_the_plugins() {
        let config = LogConfig::new("logs", "Scribe Dev");
        assert_eq!(config.max_file_size, 5_000_000);
        assert_eq!(config.keep_rotated, 5);
        assert_eq!(config.level, LevelFilter::Info);
        assert_eq!(config.level_for("app_lib"), LevelFilter::Debug);
        assert_eq!(config.level_for("scribe_core"), LevelFilter::Debug);
        assert!(config.stdout);
        assert_eq!(
            config.file,
            Some(LogFile {
                dir: PathBuf::from("logs"),
                name: "Scribe Dev".into()
            })
        );
        assert_eq!(
            config.file.unwrap().path(),
            Path::new("logs").join("Scribe Dev.log")
        );
    }

    /// A shared buffer standing in for stdout.
    #[derive(Clone, Default)]
    struct Buffer(Arc<Mutex<Vec<u8>>>);

    impl Write for Buffer {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// stdout gets exactly the lines the file gets.
    #[test]
    fn stdout_gets_the_same_lines() {
        let dir = tempfile::tempdir().unwrap();
        let mut logger = logger(dir.path(), "Scribe", MAX_FILE_SIZE, fixed_clock);
        let console = Buffer::default();
        logger.console = Some(Mutex::new(Box::new(console.clone())));
        log_at(
            &logger,
            log::Level::Info,
            "app_lib",
            "Scribe setup complete",
        );
        log_at(&logger, log::Level::Debug, "tauri", "dropped");
        log_at(&logger, log::Level::Error, "scribe_core::db", "broken");
        let file = fs::read(dir.path().join("Scribe.log")).unwrap();
        assert_eq!(*console.0.lock().unwrap(), file);
        assert_eq!(
            String::from_utf8(file).unwrap(),
            "[2026-11-30][17:31:12][INFO][app_lib] Scribe setup complete\n\
             [2026-11-30][17:31:12][ERROR][scribe_core::db] broken\n"
        );
    }

    /// At launch, an old file that cannot be removed (a folder stands in for
    /// one another program holds) does not stop the logger: the others are
    /// still removed and the problem is the first line of the log.
    #[test]
    fn an_old_file_that_cannot_be_removed_is_reported_not_fatal() {
        let dir = tempfile::tempdir().unwrap();
        let stuck = dir.path().join("Scribe_2026-10-01_00-00-00.log");
        fs::create_dir(&stuck).unwrap();
        for day in 2..=7 {
            fs::write(
                dir.path()
                    .join(format!("Scribe_2026-10-0{day}_00-00-00.log")),
                b"old\n",
            )
            .unwrap();
        }
        let logger = logger(dir.path(), "Scribe", MAX_FILE_SIZE, fixed_clock);
        log_at(&logger, log::Level::Info, "app_lib", "still logging");
        assert!(stuck.is_dir());
        // The oldest regular file went too, to keep the count at five.
        assert!(!dir.path().join("Scribe_2026-10-02_00-00-00.log").exists());
        assert!(dir.path().join("Scribe_2026-10-03_00-00-00.log").exists());
        let text = fs::read_to_string(dir.path().join("Scribe.log")).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert!(
            lines[0].starts_with(
                "[2026-11-30][17:31:12][WARN][scribe_desktop::logging] Could not remove the old log file "
            ),
            "{text}"
        );
        assert!(
            lines[0].contains("Scribe_2026-10-01_00-00-00.log"),
            "{text}"
        );
        assert_eq!(
            lines[1],
            "[2026-11-30][17:31:12][INFO][app_lib] still logging"
        );
    }

    /// An old file that is already gone (another copy of Scribe removed it
    /// first) is not a problem.
    #[test]
    fn an_old_file_already_gone_is_fine() {
        let dir = tempfile::tempdir().unwrap();
        let file = LogFile {
            dir: dir.path().to_path_buf(),
            name: "Scribe".into(),
        };
        let mut rotating = RotatingFile::open(&file, MAX_FILE_SIZE, 5, fixed_clock).unwrap();
        rotating.remove_old_file(&dir.path().join("Scribe_2026-10-01_00-00-00.log"));
        assert!(rotating.notes.is_empty(), "{:?}", rotating.notes);
        assert_eq!(fs::read(dir.path().join("Scribe.log")).unwrap(), b"");
    }

    /// A full file that cannot be moved aside (a folder holds its new name)
    /// keeps taking lines past the limit, says so once, retries only after
    /// another limit's worth of bytes, and rotates once the way is clear.
    #[test]
    fn a_failed_move_backs_off_and_recovers() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("Scribe_2026-11-30_17-31-12.log");
        fs::create_dir(&blocker).unwrap();
        let line_length = "[2026-11-30][17:31:12][INFO][app_lib] line 00\n".len() as u64;
        let logger = logger(dir.path(), "Scribe", 4 * line_length, fixed_clock);
        for n in 0..10 {
            log_at(
                &logger,
                log::Level::Info,
                "app_lib",
                &format!("line {n:02}"),
            );
        }
        let text = fs::read_to_string(dir.path().join("Scribe.log")).unwrap();
        for n in 0..10 {
            assert!(text.contains(&format!("] line {n:02}\n")), "{text}");
        }
        // Line 04 fails the move; the next try waits for four more lines
        // (04 to 07), so line 08 tries again, and nothing else does.
        assert_eq!(
            text.matches("Could not move the full log file").count(),
            2,
            "{text}"
        );
        let warning = text.find("Could not move").unwrap();
        assert!(text[..warning].ends_with("[WARN][scribe_desktop::logging] "));
        assert!(text[warning..].contains("\n[2026-11-30][17:31:12][INFO][app_lib] line 04\n"));
        assert!(blocker.is_dir());

        fs::remove_dir(&blocker).unwrap();
        for n in 10..20 {
            log_at(
                &logger,
                log::Level::Info,
                "app_lib",
                &format!("line {n:02}"),
            );
        }
        assert!(
            dir.path().join("Scribe_2026-11-30_17-31-12.log").is_file(),
            "{:?}",
            names(dir.path())
        );
        assert!(fs::read_to_string(dir.path().join("Scribe.log"))
            .unwrap()
            .ends_with("] line 19\n"));
    }

    #[test]
    fn a_panics_message_does_not_quote_text() {
        let of = |panics: fn()| {
            let payload = std::panic::catch_unwind(panics).unwrap_err();
            panic_text(payload.as_ref())
        };
        assert_eq!(of(|| panic!("the \"fixed\" words")), "the \"fixed\" words");
        let count = of(|| panic!("{} of them", std::hint::black_box(3)));
        assert_eq!(count, "3 of them");
        let cut = of(|| {
            let text = std::hint::black_box("na\u{ef}ve dictated words");
            let _ = &text[..std::hint::black_box(3)];
        });
        assert!(cut.contains("3") && !cut.contains("dictated"), "{cut}");
        let error = of(|| {
            std::hint::black_box(Err::<(), _>("dictated words")).unwrap();
        });
        assert!(error.contains("`Err` value"), "{error}");
        assert!(!error.contains("dictated"), "{error}");
        let bytes = of(|| {
            String::from_utf8(std::hint::black_box(vec![100, 105, 255])).unwrap();
        });
        assert!(bytes.contains("FromUtf8Error"), "{bytes}");
        assert!(!bytes.contains("105"), "{bytes}");
    }
}
