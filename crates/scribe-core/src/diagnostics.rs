//! "Copy diagnostics" in About: a plain-text report a user can paste into a
//! bug report.
//!
//! It carries the app version, OS, a summary of settings, the current state,
//! recent warnings and errors and the end of the log. It never carries
//! transcript text, tokens or free-text settings: settings go through an
//! allow-list (free text is reduced to "set"/"empty" or a count), and every
//! line from the log has the home folder, the user name and anything shaped
//! like a token masked.

use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

use chrono::{NaiveDate, Utc};
use serde_json::Value;

use crate::{
    ai_address::{self, Place},
    backend::BackendState,
    core::Core,
    error::CommandError,
    host::Host,
    settings::AppSettings,
};

/// How much of the newest log file is read (its end).
const LOG_READ_BYTES: u64 = 256 * 1024;
/// Lines of log shown at the end of the report.
const LOG_TAIL_LINES: usize = 60;
/// Warning and error lines listed under "Recent problems".
const RECENT_PROBLEMS: usize = 12;

/// Settings copied as they are: switches, numbers, choices and hotkeys.
/// Anything not listed here (free text, paths, account names, colors) is left
/// out or summarized in `settings_summary`.
const SETTINGS_ALLOW_LIST: &[&str] = &[
    "defaultsVersion",
    "launchAtStartup",
    "minimizeToTray",
    "showFloatingPill",
    "pillDisplayMode",
    "dashboardHotkeyToggles",
    "notificationsEnabled",
    "soundsEnabled",
    "developerSettingsEnabled",
    "theme",
    "autoUpdateCheckEnabled",
    "autoInstallUpdates",
    "betaUpdates",
    "minRecordingMs",
    "maxRecordingMs",
    "recordingCeilingMs",
    "silenceTrimEnabled",
    "silenceAutoStopEnabled",
    "silenceAutoStopMs",
    "incrementalTranscriptionEnabled",
    "segmentPauseEnabled",
    "segmentPauseMs",
    "segmentMaxMs",
    "selectedModelId",
    "language",
    "translateToEnglish",
    "gpuAcceleration",
    "gpuDeviceIndex",
    "keepWhisperLoaded",
    "keepParakeetLoaded",
    "unloadModelAfterMinutes",
    "outputMode",
    "pasteMethod",
    "historyEnabled",
    "saveAudioClips",
    "historyRetentionDays",
    "notesRetentionDays",
    "historyAudioRetentionDays",
    "notesAudioRetentionDays",
    // Whether they are kept; what they hold is never in a report.
    "keepUsageStats",
    "notesAnalysisEnabled",
    "fillerSuppressionEnabled",
    "fillerPauseThresholdMs",
    "githubSyncEnabled",
    "githubSyncAllTranscripts",
    "hotkeys",
];

/// Why this session writes no log file, when the shell's logger could not
/// open it. Set once, at startup.
static LOGGING_FAILURE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Records that this session's log file could not be opened (the shell calls
/// it when `scribe_desktop::logging::init` fails), so the report says so
/// instead of passing the previous session's log off as this one's. Only the
/// first call counts.
pub fn record_logging_failure(error: &dyn std::fmt::Display) {
    let _ = LOGGING_FAILURE.set(error.to_string());
}

/// The failure [`record_logging_failure`] recorded, if any.
pub fn logging_failure() -> Option<&'static str> {
    LOGGING_FAILURE.get().map(String::as_str)
}

/// Builds the diagnostics report (the `collect_diagnostics` command).
pub fn collect(core: &Core) -> Result<String, CommandError> {
    collect_from(core.backend(), core.host().as_ref(), logging_failure())
}

/// The report for the engine `state` runs under `host`: the host names the
/// app (its flavour and its version, which Dev and test builds override, so
/// it can differ from this crate's), the home folder to mask and the log
/// folder. `logging_failure` is why this session has no log file, if so.
fn collect_from(
    state: &BackendState,
    host: &dyn Host,
    logging_failure: Option<&str>,
) -> Result<String, CommandError> {
    let version = host.app_version();
    let (settings, models) = {
        let db = state.db()?;
        (db.get_settings()?, db.list_model_records()?)
    };
    let snapshot = state.app_state()?.snapshot();
    let home = host.paths().home_dir();
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .ok();
    let redactor = Redactor::new(home, user.as_deref());
    let flavor = host.flavor();

    let mut out = String::new();
    let mut line = |text: String| {
        out.push_str(&text);
        out.push('\n');
    };

    line("Scribe diagnostics".to_string());
    line(format!(
        "Generated: {}",
        Utc::now().format("%Y-%m-%d %H:%M:%S UTC")
    ));
    line(format!(
        "App: {} {} ({})",
        flavor.display_name(),
        version,
        flavor.identifier()
    ));
    line(format!(
        "OS: {} ({} {})",
        os_description(),
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    line(format!("State: {:?}", snapshot.status));
    // Which path installed the last update (native or the plugin fallback),
    // so a fallback install is never silent.
    if let Some(update) = crate::updates::last_install_summary(host.paths().cache_dir()) {
        line(update);
    }
    if let Some(failure) = logging_failure {
        line(format!(
            "Logging failed: {}; file logging is off this session",
            redactor.apply(failure)
        ));
    }
    if let Some(error) = &snapshot.error {
        line(format!(
            "Current error: {:?}: {}",
            error.code,
            redactor.apply(&error.message)
        ));
    }

    line(String::new());
    line("Models:".to_string());
    if models.is_empty() {
        line("  none recorded".to_string());
    }
    for model in &models {
        line(format!("  {}: {:?}", model.id, model.status));
    }

    line(String::new());
    line("Settings:".to_string());
    for (key, value) in settings_summary(&settings) {
        line(format!("  {key}: {value}"));
    }

    let log = read_newest_log(host.paths().log_dir());
    let lines: Vec<String> = without_old_leaks(log.as_deref().unwrap_or(""))
        .iter()
        .map(|text| redactor.apply(text))
        .collect();

    // Without a log file this session, the newest file is an earlier
    // session's: label it so, never as the current log.
    let earlier = if logging_failure.is_some() {
        " (an earlier session's log; this session has none)"
    } else {
        ""
    };

    line(String::new());
    line(format!("Recent problems{earlier}:"));
    let problems = recent_problems(&lines, RECENT_PROBLEMS);
    if problems.is_empty() {
        line(if logging_failure.is_some() {
            "  none in that log".to_string()
        } else {
            "  none in the current log".to_string()
        });
    }
    for problem in problems {
        line(format!("  {problem}"));
    }

    line(String::new());
    line(format!("Log tail{earlier} (last {LOG_TAIL_LINES} lines):"));
    if log.is_none() {
        line("  no log file found".to_string());
    }
    for text in tail(&lines, LOG_TAIL_LINES) {
        line(format!("  {text}"));
    }

    Ok(out)
}

/// Settings as `(name, value)` pairs: allow-listed values as they are, and
/// free-text settings reduced to whether they are set or how many there are.
pub fn settings_summary(settings: &AppSettings) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    if let Ok(Value::Object(map)) = serde_json::to_value(settings) {
        for key in SETTINGS_ALLOW_LIST {
            if let Some(value) = map.get(*key) {
                pairs.push((key.to_string(), compact(value)));
            }
        }
    }
    let set_or_empty = |text: &str| {
        if text.trim().is_empty() {
            "empty"
        } else {
            "set"
        }
    };
    pairs.push((
        "selectedMic".into(),
        if settings.selected_mic_id.is_some() {
            "chosen device"
        } else {
            "default"
        }
        .into(),
    ));
    pairs.push((
        "vocabularyPrompt".into(),
        set_or_empty(&settings.vocabulary_prompt).into(),
    ));
    pairs.push((
        "textReplacements".into(),
        settings.text_replacements.len().to_string(),
    ));
    pairs.push((
        "fillerWords".into(),
        settings.filler_words.len().to_string(),
    ));
    pairs.push((
        "notesAnalysisEndpoint".into(),
        endpoint_kind(&settings.notes_analysis_endpoint).into(),
    ));
    pairs.push((
        "githubAccount".into(),
        if settings.github_account_login.trim().is_empty() {
            "not connected"
        } else {
            "connected"
        }
        .into(),
    ));
    pairs.push((
        "dataFolder".into(),
        if settings.data_dir.is_some() {
            "custom"
        } else {
            "default"
        }
        .into(),
    ));
    pairs
}

fn compact(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "none".to_string(),
        other => other.to_string(),
    }
}

/// "empty", "local" (this PC), "remote" or "not a web address", never the
/// address itself. By the same rule as the requests (`ai_address`).
fn endpoint_kind(endpoint: &str) -> &'static str {
    match ai_address::place(endpoint) {
        Place::Empty => "empty",
        Place::ThisPc => "local",
        Place::Elsewhere { .. } => "remote",
        Place::Unusable => "not a web address",
    }
}

/// What log lines of versions up to 0.21 could be followed by: dictated or
/// selected text, settings, a microphone's name or a repository's. The log
/// file outlives an update, so the report leaves the rest of those out.
const OLD_LEAKS: &[&str] = &[
    "Selection transform failed: ",
    "Stored settings could not be read as a whole (",
    "Ignoring corrupt GitHub sync activity: ",
    "Whisper transcription failed. ",
    "whisper-server returned HTTP ",
    "Could not parse whisper-server response. ",
    "scribe-parakeet said something unexpected. ",
    "(mic '",
    "Microphone '",
    "Selected microphone ",
    "still not connected; recording with ",
    "Automatic GitHub backup failed after ",
];

/// The log's lines without what older versions put in them (see
/// [`OLD_LEAKS`]), the lines such a text ran on to included.
fn without_old_leaks(log: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut leaving_out = false;
    for line in log.lines() {
        if starts_a_record(line) {
            leaving_out = false;
        } else if leaving_out {
            continue;
        }
        // whisper-cli's timed lines are the words it heard.
        let cut = OLD_LEAKS
            .iter()
            .filter_map(|mark| line.find(mark).map(|at| at + mark.len()))
            .chain(line.find("-->"))
            .min();
        if let Some(place) = old_panic_place(line) {
            leaving_out = true;
            lines.push(format!("{place}[left out]"));
        } else if let Some(cut) = cut {
            leaving_out = true;
            lines.push(format!("{}[left out]", &line[..cut]));
        } else {
            lines.push(line.to_string());
        }
    }
    lines
}

/// An older version's panic line up to its message, which could quote any
/// text: the thread and the place in the code stay. Newer lines say "on the
/// thread", and their message is cut before it is logged
/// (`scribe_desktop::logging::panic_text`).
fn old_panic_place(line: &str) -> Option<&str> {
    const MARK: &str = "PANIC on thread '";
    let thread = line.find(MARK)? + MARK.len();
    let end = line[thread..].find("' at ").and_then(|at| {
        let place = thread + at + "' at ".len();
        line[place..].find(": ").map(|end| place + end + ": ".len())
    });
    Some(&line[..end.unwrap_or(thread)])
}

/// Whether the logger began a record with this line ("[2026-12-22][...").
fn starts_a_record(line: &str) -> bool {
    let bytes = line.as_bytes();
    bytes.len() > 11
        && bytes[0] == b'['
        && bytes[1..5].iter().all(u8::is_ascii_digit)
        && bytes[5] == b'-'
        && bytes[11] == b']'
}

/// The last `count` warning or error lines, oldest first.
pub fn recent_problems(lines: &[String], count: usize) -> Vec<String> {
    let problems: Vec<String> = lines
        .iter()
        .filter(|line| line.contains("[WARN]") || line.contains("[ERROR]"))
        .cloned()
        .collect();
    tail(&problems, count).to_vec()
}

/// The last warnings and errors for an assistant, redacted as in the report:
/// those of the local day `day`, or of the whole log. The log's times are the
/// PC's.
pub(crate) fn problems(host: &dyn Host, day: Option<NaiveDate>) -> Vec<String> {
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .ok();
    let redactor = Redactor::new(host.paths().home_dir(), user.as_deref());
    let log = read_newest_log(host.paths().log_dir()).unwrap_or_default();
    let day = day.map(|day| format!("[{day}]"));
    let lines: Vec<String> = without_old_leaks(&log)
        .iter()
        .filter(|line| day.as_ref().is_none_or(|day| line.starts_with(day)))
        .map(|line| redactor.apply(line))
        .collect();
    recent_problems(&lines, RECENT_PROBLEMS)
}

fn tail<T>(items: &[T], count: usize) -> &[T] {
    &items[items.len().saturating_sub(count)..]
}

/// The end of the most recently written `.log` file in the app's log folder.
/// Public for the shell's logger (`scribe_desktop::logging`), whose test
/// checks that this finds the file it writes.
pub fn read_newest_log(dir: &Path) -> Option<String> {
    let newest = newest_log_file(dir)?;
    let mut file = fs::File::open(newest).ok()?;
    let length = file.metadata().ok()?.len();
    let start = length.saturating_sub(LOG_READ_BYTES);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    // Starting mid-file leaves a partial first line; drop it.
    Some(if start > 0 {
        text.split_once('\n')
            .map(|(_, rest)| rest.to_string())
            .unwrap_or_default()
    } else {
        text
    })
}

fn newest_log_file(dir: &Path) -> Option<PathBuf> {
    fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "log"))
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .max_by_key(|(modified, _)| *modified)
        .map(|(_, path)| path)
}

/// Masks the user's home folder and name, logins in addresses and anything shaped like a token.
pub struct Redactor {
    homes: Vec<String>,
    user: Option<String>,
}

const TOKEN_PREFIXES: &[&str] = &[
    "github_pat_",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "Bearer ",
    "bearer ",
    "token=",
    "access_token=",
];

impl Redactor {
    pub fn new(home: Option<&Path>, user: Option<&str>) -> Self {
        let mut homes = Vec::new();
        if let Some(home) = home.map(|path| path.to_string_lossy().to_string()) {
            let home = home.trim_end_matches(['/', '\\']).to_string();
            if home.len() > 3 {
                homes.push(home.replace('\\', "/"));
                homes.push(home.replace('/', "\\"));
                homes.push(home.replace('\\', "\\\\"));
                homes.sort_by_key(|path| std::cmp::Reverse(path.len()));
                homes.dedup();
            }
        }
        let user = user
            .map(str::trim)
            .filter(|name| name.chars().count() >= 3)
            .map(str::to_string);
        Self { homes, user }
    }

    pub fn apply(&self, text: &str) -> String {
        let mut text = text.to_string();
        for home in &self.homes {
            text = replace_ignore_ascii_case(&text, home, "~");
        }
        if let Some(user) = &self.user {
            text = replace_ignore_ascii_case(&text, user, "<user>");
        }
        mask_tokens(&mask_logins(&text))
    }
}

/// Masks the user name and password in web addresses
/// ("http://[redacted]@host"). A password can hold anything, spaces and
/// slashes included, so all from a line's first "://" to its last "@" goes,
/// even when that takes harmless words with it.
fn mask_logins(text: &str) -> String {
    text.split('\n')
        .map(|line| {
            let start = line.find("://").map(|at| at + 3);
            match (start, line.rfind('@')) {
                (Some(start), Some(at)) if at >= start => {
                    format!("{}[redacted]{}", &line[..start], &line[at..])
                }
                _ => line.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn replace_ignore_ascii_case(text: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() {
        return text.to_string();
    }
    let lower_text = text.to_ascii_lowercase();
    let lower_needle = needle.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for (index, _) in lower_text.match_indices(&lower_needle) {
        if index < last {
            continue;
        }
        out.push_str(&text[last..index]);
        out.push_str(replacement);
        last = index + needle.len();
    }
    out.push_str(&text[last..]);
    out
}

fn mask_tokens(text: &str) -> String {
    let mut out = text.to_string();
    for prefix in TOKEN_PREFIXES {
        let mut result = String::with_capacity(out.len());
        let mut rest = out.as_str();
        while let Some(index) = rest.find(prefix) {
            let after = index + prefix.len();
            let secret_len = rest[after..]
                .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
                .unwrap_or(rest.len() - after);
            result.push_str(&rest[..after]);
            if secret_len > 0 {
                result.push_str("[redacted]");
            }
            rest = &rest[after + secret_len..];
        }
        result.push_str(rest);
        out = result;
    }
    out
}

/// A human-readable OS name and version.
fn os_description() -> String {
    #[cfg(windows)]
    {
        let mut command = std::process::Command::new("cmd");
        command.args(["/d", "/c", "ver"]);
        crate::whisper::suppress_console_window(&mut command);
        if let Ok(output) = command.output() {
            let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !text.is_empty() {
                return text;
            }
        }
        "Windows".to_string()
    }
    #[cfg(not(windows))]
    {
        fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|text| {
                text.lines()
                    .find_map(|line| line.strip_prefix("PRETTY_NAME="))
                    .map(|name| name.trim_matches('"').to_string())
            })
            .unwrap_or_else(|| std::env::consts::OS.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_summary_leaves_out_free_text_and_accounts() {
        let settings = AppSettings {
            vocabulary_prompt: "Secret Project Falcon".into(),
            github_account_login: "someone".into(),
            github_repo: "someone/private-notes".into(),
            notes_analysis_endpoint: "http://10.0.0.5:1234/v1".into(),
            notes_analysis_prompt: "Summarize my diary".into(),
            data_dir: Some("C:\\Users\\someone\\Scribe".into()),
            ..Default::default()
        };
        let text = settings_summary(&settings)
            .into_iter()
            .map(|(key, value)| format!("{key}: {value}"))
            .collect::<Vec<_>>()
            .join("\n");
        for secret in ["Falcon", "someone", "private-notes", "10.0.0.5", "diary"] {
            assert!(!text.contains(secret), "{secret} leaked into:\n{text}");
        }
        assert!(text.contains("vocabularyPrompt: set"));
        assert!(text.contains("githubAccount: connected"));
        assert!(text.contains("notesAnalysisEndpoint: remote"));
        assert!(text.contains("dataFolder: custom"));
        assert!(text.contains("selectedModelId: small.en-q5_1"));
        assert!(text.contains("hotkeys: {"));
    }

    #[test]
    fn endpoint_kind_only_says_local_or_remote() {
        assert_eq!(endpoint_kind(""), "empty");
        assert_eq!(endpoint_kind("http://localhost:1234/v1"), "local");
        assert_eq!(endpoint_kind("http://127.0.0.1:11434"), "local");
        assert_eq!(endpoint_kind("http://[::1]:8080"), "local");
        assert_eq!(endpoint_kind("https://api.example.com/v1"), "remote");
        // Names that only start like this PC, and a login that does.
        assert_eq!(endpoint_kind("http://localhost.example.com"), "remote");
        assert_eq!(endpoint_kind("http://127.example.com"), "remote");
        assert_eq!(endpoint_kind("http://localhost@example.com"), "remote");
        assert_eq!(endpoint_kind("http://dana:pw@localhost:1234"), "local");
        assert_eq!(endpoint_kind("localhost:1234"), "not a web address");
    }

    /// A log written before an update still holds what older versions put
    /// there; the report does not.
    #[test]
    fn what_older_versions_logged_is_left_out() {
        let log = "\
[2026-12-01][10:00:00][INFO][scribe_core] Recording started: session 1 (mic 'Dana secret headset', 48000 Hz)
[2026-12-01][10:00:01][WARN][scribe_core] Selection transform failed: The LLM server returned HTTP 422. {\"input\":
  \"secret selection\"
[secret, too]
[2026-12-01][10:00:02][ERROR][scribe_core] Stored settings could not be read as a whole (secret). Raw value: {secret}
[2026-12-01][10:00:03][WARN][scribe_core] Automatic GitHub backup failed after syncing 0 item(s) into 0 file(s): secret/secret
[2026-12-01][10:00:04][ERROR][scribe_core] Whisper transcription failed. secret words
more secret words
[2026-12-01][10:00:04][INFO][scribe_core] whisper: [00:00:00.000 --> 00:00:03.000]  secret words
[2026-12-01][10:00:04][ERROR][scribe_core] Whisper transcription failed: device lost
[2026-12-01][10:00:05][WARN][scribe_core] Selected microphone Some(\"secret\") is not connected; recording with secret
[2026-12-01][10:00:06][INFO][scribe_core] Selection transform failed (note_analysis_failed)
[2026-12-01][10:00:06][ERROR][scribe] PANIC on thread 'main' at native/src/a.rs:3:7: byte index 3 is inside 's' of `secret
secret`
[2026-12-01][10:00:06][ERROR][scribe] PANIC on thread 'main' at C:\\src\\a.rs:3:7: secret, not quoted
[2026-12-01][10:00:06][ERROR][scribe] PANIC on the thread 'main' at native/src/a.rs:3:7: a new one
[2026-12-01][10:00:07][INFO][scribe_core] all well";
        let lines = without_old_leaks(log);
        let text = lines.join("\n");
        assert!(!text.contains("secret"), "{text}");
        assert!(text.contains("Recording started: session 1 (mic '[left out]"));
        assert!(text.contains("Selection transform failed (note_analysis_failed)"));
        assert!(text.contains("device lost") && text.ends_with("all well"));
        assert!(text.contains("PANIC on thread 'main' at native/src/a.rs:3:7: [left out]"));
        assert!(text.contains("PANIC on thread 'main' at C:\\src\\a.rs:3:7: [left out]"));
        assert!(text.contains("PANIC on the thread 'main' at native/src/a.rs:3:7: a new one"));
        assert_eq!(lines.len(), 13, "{text}");
    }

    #[test]
    fn logins_in_addresses_are_masked() {
        let redactor = Redactor::new(None, None);
        for login in [
            "dana:pw",
            "dana",
            "dana:my pass'word",
            "dana:a/b\"c@d",
            "d:x://y",
        ] {
            assert_eq!(
                redactor.apply(&format!(
                    "asked http://{login}@host:1/v1\nthen https://host/v1"
                )),
                "asked http://[redacted]@host:1/v1\nthen https://host/v1"
            );
        }
        assert_eq!(redactor.apply("dana@host"), "dana@host");
    }

    #[test]
    fn redactor_masks_home_user_and_tokens() {
        let redactor = Redactor::new(Some(Path::new("C:\\Users\\Natha")), Some("natha"));
        let line = "[ERROR] Could not open C:\\Users\\natha\\AppData\\x.wav for natha with ghp_abcDEF123456 and Bearer xyz.123";
        let masked = redactor.apply(line);
        assert_eq!(
            masked,
            "[ERROR] Could not open ~\\AppData\\x.wav for <user> with ghp_[redacted] and Bearer [redacted]"
        );
        let forward = redactor.apply("path C:/Users/Natha/.scribe/control.json");
        assert_eq!(forward, "path ~/.scribe/control.json");
    }

    #[test]
    fn short_user_names_are_not_masked_everywhere() {
        let redactor = Redactor::new(None, Some("al"));
        assert_eq!(redactor.apply("all ok"), "all ok");
    }

    #[test]
    fn recent_problems_keeps_the_last_warnings_and_errors() {
        let lines: Vec<String> = ["[INFO] a", "[WARN] b", "[ERROR] c", "[INFO] d", "[WARN] e"]
            .iter()
            .map(|line| line.to_string())
            .collect();
        assert_eq!(recent_problems(&lines, 2), vec!["[ERROR] c", "[WARN] e"]);
    }

    /// The report names the host's flavour and the host's version, and reads
    /// the newest log in the host's log folder with the home folder masked.
    #[test]
    fn the_report_follows_the_hosts_flavour_and_folders() {
        use crate::{
            data_hygiene::DataDirs,
            db::Database,
            host::{Flavor, RecordingHost},
            paths::Paths,
        };

        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home").join("someone-home");
        let logs = root.path().join("logs");
        fs::create_dir_all(&logs).unwrap();
        fs::write(
            logs.join("Scribe Dev.log"),
            format!(
                "[INFO] started\n[WARN] Could not read {}\n\
                 [2026-12-01][10:00:01][WARN][scribe_core] Selection transform failed: osprey-text\n\
                 osprey-text\n",
                home.join("clip.wav").display()
            ),
        )
        .unwrap();
        let host = RecordingHost::new(
            Paths::from_parts(
                root.path().join("data"),
                root.path().join("cache"),
                logs,
                None,
                Some(home.clone()),
            ),
            Flavor::Dev,
        )
        // A Dev build's version, which differs from this crate's.
        .with_app_version("0.16.4-123");
        let state = BackendState::new(
            Database::in_memory().unwrap(),
            root.path().join("cache").join("recordings"),
            DataDirs {
                data_dir: root.path().join("data"),
                cache_dir: root.path().join("cache"),
            },
        );

        let report = collect_from(&state, &host, None).unwrap();

        assert!(
            report.contains("App: Scribe Dev 0.16.4-123 (com.natkins.scribe.dev)"),
            "{report}"
        );
        // Reading the version and the folders is all it asks of the host.
        assert!(host.calls().is_empty());
        assert!(host.events().is_empty());
        assert!(report.contains("  [WARN] Could not read ~"), "{report}");
        assert!(report.contains("  [INFO] started"), "{report}");
        assert!(!report.contains("someone-home"), "{report}");
        // What an older version logged is left out of both lists.
        assert!(!report.contains("osprey"), "{report}");
        assert_eq!(
            report
                .matches("Selection transform failed: [left out]")
                .count(),
            2,
            "{report}"
        );
        assert!(!report.contains("no log file found"), "{report}");
        assert!(!report.contains("Logging failed"), "{report}");
        assert!(report.contains("\nRecent problems:\n"), "{report}");

        // When this session's log file could not be opened, the report says
        // so, masked, and labels the file it finds as an earlier session's.
        let failure = format!(
            "Could not open the log file {}: Access is denied.",
            home.join("logs").join("Scribe Dev.log").display()
        );
        let report = collect_from(&state, &host, Some(&failure)).unwrap();
        assert!(
            report.contains("\nLogging failed: Could not open the log file ~"),
            "{report}"
        );
        assert!(
            report.contains("Access is denied.; file logging is off this session\n"),
            "{report}"
        );
        assert!(!report.contains("someone-home"), "{report}");
        assert!(
            report
                .contains("\nRecent problems (an earlier session's log; this session has none):\n"),
            "{report}"
        );
        assert!(
            report.contains("\nLog tail (an earlier session's log; this session has none) (last"),
            "{report}"
        );
    }

    /// Only the first recorded failure counts.
    #[test]
    fn the_first_logging_failure_is_kept() {
        record_logging_failure(&"first");
        record_logging_failure(&"second");
        assert_eq!(logging_failure(), Some("first"));
    }
}
