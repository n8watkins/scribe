//! The sidebar's settings search: every searchable setting with the page
//! that holds it and the words people might type for it, and the scoring
//! that ranks them. Plain data with no toolkit in it, tested on every
//! system; the tests read this app's pages, so a setting added to a page
//! and not here, or a result whose row is gone, fails the build. It began
//! as a copy of the Tauri app's `app/src/lib/settingsSearch.ts`, which may
//! differ.
#![forbid(unsafe_code)]

use crate::nav::Page;

/// One searchable setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The name shown in the results.
    pub label: &'static str,
    /// The page that holds it.
    pub page: Page,
    /// The row or panel to show on that page (a setting row's label or a
    /// panel's title), when it is not `label`.
    pub target: Option<&'static str>,
    /// Other words that find it.
    pub keywords: &'static str,
}

impl Entry {
    /// What the page shows when the search lands on it.
    pub fn target(&self) -> &'static str {
        self.target.unwrap_or(self.label)
    }
}

const fn e(label: &'static str, page: Page, keywords: &'static str) -> Entry {
    Entry {
        label,
        page,
        target: None,
        keywords,
    }
}

const fn t(label: &'static str, page: Page, target: &'static str, keywords: &'static str) -> Entry {
    Entry {
        label,
        page,
        target: Some(target),
        keywords,
    }
}

use Page::*;

/// `SETTINGS_INDEX`, in its order (which follows the sidebar).
pub const INDEX: &[Entry] = &[
    t(
        "Your stats",
        Home,
        "Your stats",
        "statistics words per minute wpm count today total speed",
    ),
    t(
        "Last transcript",
        Home,
        "Last transcript",
        "buffer paste again copy recent dictation",
    ),
    t(
        "Past dictations and notes",
        History,
        "History",
        "history transcripts search notes archive combine",
    ),
    t(
        "Stats",
        Stats,
        "Words by day",
        "statistics usage activity heat map calendar streak words per day time saved wpm year",
    ),
    e(
        "Where you paste",
        Stats,
        "statistics apps programs most used",
    ),
    e(
        "When you talk",
        Stats,
        "statistics hours time of day busiest",
    ),
    e(
        "Words Scribe fixes for you",
        Stats,
        "statistics replacements corrections count times",
    ),
    e(
        "Your records",
        Stats,
        "statistics most longest fastest best day",
    ),
    e(
        "Transcribe a file",
        TranscribeFile,
        "audio video recording mp3 wav mp4 meeting import upload",
    ),
    e(
        "After dictation",
        Dictation,
        "paste insert type output auto-insert copy clipboard save cursor",
    ),
    e(
        "Insert method",
        Dictation,
        "paste clipboard type out keystrokes restore terminal remote desktop",
    ),
    e(
        "Show floating pill",
        Dictation,
        "overlay indicator status bubble widget hide",
    ),
    e(
        "Pill style",
        Dictation,
        "pill display mode waveform visualizer dot live text",
    ),
    e(
        "Custom words",
        Words,
        "context hint vocabulary names jargon spelling dictionary prompt terms expect budget",
    ),
    e(
        "Replacements",
        Words,
        "replace substitute autocorrect say get dictionary find fix",
    ),
    e("Remove filler words", Words, "um uh er hmm filler cleanup"),
    e("Filler words", Words, "um uh er hmm list"),
    e(
        "Pause before removing (ms)",
        Words,
        "filler threshold milliseconds ms",
    ),
    e(
        "Microphone",
        Microphone,
        "mic input device headset level test record playback",
    ),
    e("Silence trim", Microphone, "quiet trim cut"),
    e(
        "Auto-stop on silence",
        Microphone,
        "hands-free stop pause end automatically",
    ),
    e(
        "Live transcription",
        Microphone,
        "real-time streaming incremental background",
    ),
    e(
        "Auto-stop pause (ms)",
        Microphone,
        "silence milliseconds ms timing advanced",
    ),
    e(
        "Split on pause",
        Microphone,
        "phrase segment sentence timing advanced",
    ),
    e(
        "Pause before splitting (ms)",
        Microphone,
        "phrase segment milliseconds ms timing advanced",
    ),
    e(
        "Longest phrase (ms)",
        Microphone,
        "phrase segment maximum length milliseconds ms timing advanced",
    ),
    e(
        "Shortest recording (ms)",
        Microphone,
        "minimum duration length too short milliseconds ms advanced",
    ),
    e(
        "Silence stops any recording after (ms)",
        Microphone,
        "maximum duration length long limit hold-to-talk stuck key minutes milliseconds ms advanced",
    ),
    e(
        "Hard stop (ms)",
        Microphone,
        "maximum duration length limit cap ceiling safety stuck key forgotten minutes milliseconds ms advanced",
    ),
    e(
        "Listen all day",
        Listening,
        "listening always on room record timeline turn off set up",
    ),
    e(
        "Start listening when Scribe starts",
        Listening,
        "launch startup automatically pause",
    ),
    t(
        "Microphone for listening",
        Listening,
        "Microphone",
        "mic input device room",
    ),
    e(
        "When I'm not using the PC",
        Listening,
        "listening away idle still here ask pause keep lock",
    ),
    e(
        "Show the listening mark",
        Listening,
        "listening dot icon on screen indicator floating hide",
    ),
    e(
        "Sound when the microphone opens",
        Listening,
        "listening beep chime tone mute",
    ),
    e(
        "Save audio",
        Listening,
        "listening recordings sound disk space keep",
    ),
    e(
        "Keep text and audio",
        Listening,
        "listening retention forever 30 days timeline",
    ),
    e(
        "When I delete in History",
        Listening,
        "listening timeline copy too also ask never always",
    ),
    t(
        "Delete all listening data",
        Listening,
        "All listening data",
        "erase remove clear timeline text recordings",
    ),
    e(
        "Models",
        ModelsLanguage,
        "whisper download speech model accuracy speed size",
    ),
    e(
        "Language",
        ModelsLanguage,
        "spoken multilingual english spanish french german auto-detect",
    ),
    e(
        "Translate to English",
        ModelsLanguage,
        "translation multilingual",
    ),
    e(
        "Use GPU acceleration",
        ModelsLanguage,
        "gpu graphics card vulkan speed fast cpu",
    ),
    e(
        "Keep the speech model loaded",
        ModelsLanguage,
        "memory ram graphics gpu vram commit unload loaded idle warm instant startup model engine",
    ),
    e(
        "Unload the model after",
        ModelsLanguage,
        "memory ram graphics gpu unload idle minutes timeout delay model engine",
    ),
    e(
        "Hotkeys",
        Hotkeys,
        "shortcut shortcuts keyboard keys bindings rebind reset",
    ),
    e("Hold to talk", Hotkeys, "push-to-talk hotkey shortcut ptt"),
    e(
        "Toggle dictation",
        Hotkeys,
        "start stop hands-free hotkey shortcut backquote tilde take a note paste audio voice wav",
    ),
    e(
        "Paste last transcript",
        Hotkeys,
        "paste again hotkey shortcut buffer",
    ),
    e(
        "Paste last audio",
        Hotkeys,
        "paste again recording voice wav file hotkey shortcut",
    ),
    e(
        "Paste last note",
        Hotkeys,
        "paste again notes hotkey shortcut",
    ),
    e(
        "Open Scribe",
        Hotkeys,
        "show window dashboard hotkey shortcut",
    ),
    e(
        "Discard recording",
        Hotkeys,
        "cancel abort hotkey shortcut escape",
    ),
    t(
        "Transform selection hotkey",
        Hotkeys,
        "Transform selection",
        "rewrite ai shortcut",
    ),
    e(
        "Use local AI",
        LocalAi,
        "ai llm lm studio ollama on off enable notes analysis transform summary",
    ),
    e(
        "Server address",
        LocalAi,
        "endpoint url port lm studio ollama openai",
    ),
    t("AI model", LocalAi, "Model", "llm local model name"),
    e(
        "Analysis prompt",
        LocalAi,
        "notes summary action items instruction",
    ),
    e(
        "Transform selection",
        LocalAi,
        "rewrite selected text edit ai instruction grammar translate",
    ),
    t(
        "GitHub account",
        GitHubBackup,
        "Connection",
        "sign in login connect disconnect sync backup",
    ),
    e("Repository", GitHubBackup, "repo github backup sync"),
    e("Back up notes", GitHubBackup, "sync notes github backup"),
    e(
        "Back up all transcripts",
        GitHubBackup,
        "sync history github backup",
    ),
    e(
        "Connected assistants",
        Assistants,
        "claude codex mcp ai assistant add setup key access disconnect dictations notes",
    ),
    t(
        "Assistant activity",
        Assistants,
        "Activity",
        "claude codex mcp ai log read saved notes undo suggestions review",
    ),
    e(
        "Keep history",
        YourData,
        "save history privacy transcripts off",
    ),
    t(
        "Keep dictations for",
        YourData,
        "Keep for",
        "transcript text retention delete days auto-delete cleanup privacy",
    ),
    t(
        "Keep notes for",
        YourData,
        "Keep for",
        "notes text retention delete days auto-delete cleanup",
    ),
    t(
        "Keep audio for",
        YourData,
        "Keep for",
        "recordings wav retention delete days auto-delete cleanup privacy space",
    ),
    e(
        "Save audio",
        YourData,
        "raw audio clips recordings privacy keep playback wav",
    ),
    e(
        "Keep usage stats",
        YourData,
        "statistics daily totals apps count words privacy telemetry off",
    ),
    t(
        "Folders on this device",
        YourData,
        "On this device",
        "folder location path logs models data directory local failed recordings audio text",
    ),
    t(
        "Space used",
        YourData,
        "On this device",
        "storage size disk drive free gigabytes megabytes gb mb",
    ),
    e(
        "Export to a file",
        YourData,
        "export download markdown csv json backup history transcripts",
    ),
    e(
        "Restore from a backup",
        YourData,
        "import restore json backup",
    ),
    t(
        "Delete data",
        YourData,
        "On this device",
        "delete clear erase wipe remove history buffer usage stats",
    ),
    e(
        "Color theme",
        Appearance,
        "theme dark light mode colors midnight pewter custom look",
    ),
    e(
        "Pill colors",
        Appearance,
        "floating pill color waveform note background",
    ),
    e(
        "Window size",
        Appearance,
        "default size resize window compact standard large preset",
    ),
    e(
        "Launch at startup",
        General,
        "boot windows start run open login autostart automatically sign in startup apps restart reboot tray",
    ),
    e("Minimize to tray", General, "tray system close background"),
    e(
        "Open Scribe hotkey hides it",
        General,
        "dashboard toggle minimize window hotkey shortcut",
    ),
    e("Notifications", General, "toasts alerts messages popups"),
    e(
        "Sounds",
        General,
        "tones beep audio cue chime mute silent quiet volume",
    ),
    e("Developer settings", General, "debug diagnostics advanced"),
    e(
        "Updates",
        General,
        "automatically check for updates install get beta versions version upgrade release",
    ),
    e(
        "Release notes",
        About,
        "what's new whats new changelog changes version history",
    ),
    t(
        "Copy diagnostics",
        About,
        "Diagnostics",
        "bug report support logs troubleshoot debug problem error",
    ),
];

/// How many results the list shows (`searchSettings`' `limit`).
pub const LIMIT: usize = 8;

/// The lowercased words of `text`, split on anything that is not a letter
/// or a digit.
fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// How well `query` matches `entry`, or 0 when it does not (`scoreEntry`):
/// every word of the query must start a word of the label, the keywords or
/// the page's name, and matches on the label rank above the others.
pub fn score(entry: &Entry, query: &str) -> u32 {
    let query_words = words(query);
    if query_words.is_empty() {
        return 0;
    }
    let label_words = words(entry.label);
    let mut other_words = words(entry.keywords);
    other_words.extend(words(entry.page.label()));
    let mut score = 0;
    for q in &query_words {
        score += if label_words.iter().any(|w| w == q) {
            30
        } else if label_words.iter().any(|w| w.starts_with(q.as_str())) {
            20
        } else if other_words.iter().any(|w| w == q) {
            12
        } else if other_words.iter().any(|w| w.starts_with(q.as_str())) {
            8
        } else {
            return 0;
        };
    }
    let label = entry.label.to_lowercase();
    let phrase = query.trim().to_lowercase();
    if label == phrase {
        score += 50;
    } else if label.starts_with(&phrase) {
        score += 25;
    }
    score
}

/// Words of an everyday request ("change my microphone", "turn off
/// sounds") that name no setting.
const FILLER: &[&str] = &[
    "a", "an", "and", "app", "at", "by", "can", "change", "disable", "do", "enable", "for", "from",
    "how", "i", "in", "is", "it", "make", "me", "my", "of", "off", "on", "please", "scribe", "set",
    "setting", "settings", "switch", "the", "to", "turn", "want", "when", "with",
];

/// The settings that match `query`, best first, at most [`LIMIT`]; ties
/// keep the index's order (`searchSettings`). When nothing matches every
/// word, the filler words are left out and the rest searched again, so a
/// search that finds something as typed is never changed by them. Settings
/// on a page the sidebar does not show are left out, so a result always
/// lands somewhere (today's index has none on the Developer page).
pub fn search(query: &str, developer: bool) -> Vec<&'static Entry> {
    search_on(query, |page| crate::nav::shown(page, developer))
}

/// The same in a test copy with `--unfinished-pages`, which also finds the
/// settings on the pages still being built.
pub fn search_with_unfinished(query: &str, developer: bool) -> Vec<&'static Entry> {
    search_on(query, |page| {
        crate::nav::shown_with_unfinished(page, developer)
    })
}

/// The search among the settings of the pages that `shown` has.
fn search_on(query: &str, shown: impl Fn(Page) -> bool) -> Vec<&'static Entry> {
    let hits = search_exactly(query, &shown);
    if !hits.is_empty() {
        return hits;
    }
    let all = words(query);
    let named: Vec<&str> = all
        .iter()
        .map(String::as_str)
        .filter(|word| !FILLER.contains(word))
        .collect();
    if named.len() == all.len() {
        return hits;
    }
    search_exactly(&named.join(" "), &shown)
}

/// The settings that match every word of `query`.
fn search_exactly(query: &str, shown: &impl Fn(Page) -> bool) -> Vec<&'static Entry> {
    let mut hits: Vec<(u32, usize, &'static Entry)> = INDEX
        .iter()
        .enumerate()
        .filter(|(_, entry)| shown(entry.page))
        .map(|(position, entry)| (score(entry, query), position, entry))
        .filter(|(score, _, _)| *score > 0)
        .collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    hits.into_iter()
        .take(LIMIT)
        .map(|(_, _, entry)| entry)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The files that draw a page, from this package's folder: its own, and
    /// the names its model gives its rows.
    fn page_files(page: Page) -> &'static [&'static str] {
        match page {
            Home => &["ui/pages/home.slint"],
            History => &["ui/pages/history.slint"],
            Timeline => &["ui/pages/timeline.slint"],
            Stats => &["ui/pages/stats.slint"],
            TranscribeFile => &["ui/pages/transcribe.slint"],
            Dictation => &["ui/pages/dictation_page.slint"],
            Words => &["ui/pages/words.slint"],
            Microphone => &["ui/pages/microphone.slint"],
            Listening => &["ui/pages/listening.slint"],
            ModelsLanguage => &["ui/pages/models.slint"],
            Hotkeys => &["ui/pages/hotkeys.slint", "src/pages/hotkeys/model.rs"],
            LocalAi => &["ui/pages/local_ai.slint"],
            GitHubBackup => &["ui/pages/github_backup.slint"],
            Assistants => &["ui/pages/assistants.slint"],
            YourData => &["ui/pages/your_data.slint"],
            Appearance => &["ui/pages/appearance.slint"],
            // Its Updates card is the update screens'.
            General => &["ui/pages/general.slint", "ui/update/panel.slint"],
            Developer => &["ui/pages/developer.slint"],
            About => &["ui/pages/about.slint"],
        }
    }

    /// The lines of a page's files that are not comments.
    fn page_source(page: Page) -> String {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut source = String::new();
        for file in page_files(page) {
            let text = std::fs::read_to_string(folder.join(file))
                .unwrap_or_else(|e| panic!("cannot read {file}: {e}"));
            for line in text.lines().filter(|l| !l.trim_start().starts_with("//")) {
                source.push_str(line);
                source.push('\n');
            }
        }
        source
    }

    /// Every result leads to a place that is there: the row or card it names
    /// is drawn on the page it opens.
    #[test]
    fn every_result_leads_to_a_place_on_its_page() {
        for entry in INDEX {
            assert!(
                page_source(entry.page).contains(&format!("\"{}\"", entry.target())),
                "\"{}\" leads to \"{}\", which the {} page does not have",
                entry.label,
                entry.target(),
                entry.page.label()
            );
        }
    }

    /// The names of a page's settings: the first `label` of each setting row
    /// (`SettingRow`, `SettingBlock` and the pages' own rows built on them).
    fn setting_names(page: Page) -> Vec<String> {
        let source = page_source(page);
        let mut names = Vec::new();
        let mut in_row = false;
        for line in source.lines().map(str::trim) {
            if ["Row {", "Setting {", "SettingBlock {"]
                .iter()
                .any(|end| line.ends_with(end))
                && !line.starts_with("component ")
                && !line.starts_with("export ")
            {
                in_row = true;
            } else if in_row
                && let Some(name) = line
                    .strip_prefix("label: \"")
                    .and_then(|rest| rest.strip_suffix("\";"))
            {
                names.push(name.to_string());
                in_row = false;
            }
        }
        if page == Hotkeys {
            use crate::pages::hotkeys::model::{actions, label};
            names.extend(actions().map(|action| label(action).to_string()));
        }
        names
    }

    /// Rows that show something and set nothing, and what the Assistants
    /// page's dialog asks.
    const NOT_SETTINGS: [&str; 2] = ["Connected account", "Which assistant?"];

    /// Every setting is found by typing its name, on the page that has it.
    /// The Developer page's rows are left out: it is for working on Scribe.
    /// So are an unfinished page's, until users see the page.
    #[test]
    fn every_setting_is_found_by_its_name() {
        let mut count = 0;
        let mut missed = Vec::new();
        for page in Page::ALL
            .into_iter()
            .filter(|p| crate::nav::shown(*p, false))
        {
            for name in setting_names(page) {
                if NOT_SETTINGS.contains(&name.as_str()) {
                    continue;
                }
                if !search(&name, false).iter().any(|entry| entry.page == page) {
                    missed.push(format!("{} > {name}", page.label()));
                }
                count += 1;
            }
        }
        assert!(
            missed.is_empty(),
            "the search does not find these settings by name: {missed:?}"
        );
        // The rows are read from the pages' files: far fewer means the
        // reading broke, not that the settings went.
        assert!(count >= 40, "only {count} settings were read");
    }

    /// No search leads to a page still being built, whatever is typed.
    #[test]
    fn an_unfinished_page_is_never_found() {
        let queries = INDEX.iter().map(|entry| entry.label);
        for query in queries.chain(["timeline", "listening", "what was said", "gap"]) {
            for developer in [false, true] {
                assert!(
                    !search(query, developer)
                        .iter()
                        .any(|entry| crate::nav::unfinished(entry.page)),
                    "{query:?}"
                );
            }
        }
    }

    /// A test copy with the unfinished pages finds each setting of Listening
    /// by its name, and everything a user finds as well.
    #[test]
    fn a_test_copy_finds_the_settings_of_listening() {
        let names = setting_names(Listening);
        assert!(names.len() >= 10, "only {names:?} were read");
        for name in names {
            assert!(
                search_with_unfinished(&name, false)
                    .iter()
                    .any(|entry| entry.page == Listening),
                "{name:?}"
            );
        }
        for (query, wanted) in [
            ("listen", "Listen all day"),
            ("listening microphone", "Microphone for listening"),
            ("delete listening", "Delete all listening data"),
        ] {
            let hits = search_with_unfinished(query, false);
            assert_eq!(
                hits.first().map(|entry| entry.label),
                Some(wanted),
                "{query:?}"
            );
        }
        let launch = search_with_unfinished("launch at startup", false);
        assert_eq!(launch[0].label, "Launch at startup");
    }

    /// The Assistants page is found by its name and by the names of what
    /// connects there, first among the results.
    #[test]
    fn assistants_are_found_by_their_names() {
        for query in [
            "assistants",
            "assistant",
            "Claude",
            "Codex",
            "MCP",
            "connect claude",
            "disconnect claude",
        ] {
            let hits = search(query, false);
            assert_eq!(
                hits.first().map(|entry| entry.page),
                Some(Assistants),
                "{query:?}"
            );
        }
    }

    fn labels(query: &str) -> Vec<&'static str> {
        search(query, false)
            .iter()
            .map(|entry| entry.label)
            .collect()
    }

    #[test]
    fn the_best_match_comes_first() {
        assert_eq!(labels("launch at startup")[0], "Launch at startup");
        assert_eq!(labels("LANGUAGE")[0], "Language");
        assert_eq!(labels("trans ret"), ["Keep dictations for"]);
        assert!(labels("gpu").contains(&"Use GPU acceleration"));
        for wanted in ["After dictation", "Insert method"] {
            assert!(labels("clipboard").contains(&wanted));
        }
        for wanted in ["After dictation", "Paste last transcript"] {
            assert!(labels("paste").contains(&wanted));
        }
        assert_eq!(
            labels("retention"),
            ["Keep dictations for", "Keep notes for", "Keep audio for"]
        );
        assert_eq!(labels("audio retention"), ["Keep audio for"]);
        assert_eq!(labels("disk space")[0], "Space used");
        for wanted in ["Delete data", "Keep dictations for", "Keep notes for"] {
            assert!(labels("delete").contains(&wanted));
        }
        assert!(labels("dark").contains(&"Color theme"));
        assert!(labels("ollama").contains(&"Use local AI"));
        for query in ["hotkey", "shortcut"] {
            assert!(labels(query).contains(&"Hold to talk"));
            assert!(labels(query).contains(&"Toggle dictation"));
        }
        assert_eq!(labels("shortcut")[0], "Hotkeys");
        assert_eq!(labels("version"), ["Updates", "Release notes"]);
        assert!(labels("retention zebra").is_empty());
        assert_eq!(labels("notes retention"), ["Keep notes for"]);
        assert!(labels("").is_empty());
        assert!(labels("   ").is_empty());
        assert!(labels("--").is_empty());
        assert_eq!(labels("e").len(), LIMIT);
        assert_eq!(search("minimize", false)[0].page, Page::General);
        assert_eq!(search("diagnostics", false)[0].target(), "Diagnostics");
    }

    /// What people type when they do not know a setting's name.
    #[test]
    fn everyday_phrases_find_their_setting() {
        for (query, wanted) in [
            ("dark mode", "Color theme"),
            ("light mode", "Color theme"),
            ("change theme", "Color theme"),
            ("start with windows", "Launch at startup"),
            ("run at login", "Launch at startup"),
            ("run at startup", "Launch at startup"),
            ("open Scribe at login", "Launch at startup"),
            ("start scribe with windows", "Launch at startup"),
            ("change microphone", "Microphone"),
            ("how do I change my microphone?", "Microphone"),
            ("change hotkey", "Hotkeys"),
            ("change the hotkeys", "Hotkeys"),
            ("take a note", "Toggle dictation"),
            ("paste audio", "Paste last audio"),
            ("mute", "Sounds"),
            ("turn off sounds", "Sounds"),
            ("turn off notifications", "Notifications"),
            ("hide the pill", "Show floating pill"),
            ("export history", "Export to a file"),
            ("change language", "Language"),
            ("check for updates", "Updates"),
        ] {
            assert_eq!(labels(query).first(), Some(&wanted), "{query:?}");
        }
        // Filler alone, or with a word nothing has, still finds nothing.
        assert!(labels("turn off zebra").is_empty());
        assert!(labels("please").is_empty());
    }

    #[test]
    fn every_word_must_match() {
        let entry = INDEX
            .iter()
            .find(|e| e.label == "Minimize to tray")
            .unwrap();
        assert!(score(entry, "minimize tray") > score(entry, "tray"));
        assert_eq!(score(entry, "minimize nothing"), 0);
        // The exact label ranks above a label that only starts with it.
        let mic = INDEX.iter().find(|e| e.label == "Microphone").unwrap();
        assert_eq!(score(mic, "microphone"), 30 + 50);
        assert_eq!(score(mic, "micro"), 20 + 25);
    }
}
