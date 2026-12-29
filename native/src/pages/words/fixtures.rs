//! A fixture engine for the Words page's proofs and tests: settings and a
//! replacements.txt kept in memory, never the real ones, a clipboard and a
//! file picker that are only written down. A proof run (`--frame-proof`)
//! gets it instead of the real engine; every command it hears is written,
//! one per line, to its journal (`words-calls.txt` in the data folder), so a
//! proof can tell that a control reached the engine.
//!
//! The scenes are what the golden pictures (`tests/words_pictures.rs`), the
//! Windows look (`scripts/words.ps1 -Look`) and today's app beside them
//! (`gallery/web/words-scenes.mjs`, fed `scribe-words-fixtures`) show.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use scribe_core::{
    error::CommandError,
    models::PARAKEET_V3_ID,
    replacements_file::{AddReport, ReplacementsInfo},
    settings::AppSettings,
    text_replace::TextReplacement,
};

use super::engine::{
    Approved, Decided, Decision, Patch, Review, Waiting, WordsEngine, WordsSettings,
};
use crate::demo_text::not_in_demo;

#[cfg(not(target_arch = "wasm32"))]
pub mod reviews;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where the fixture's replacements.txt is said to be.
pub const PATH: &str = not_in_demo!(
    r"C:\Users\you\AppData\Roaming\com.natkins.scribe\replacements.txt",
    r"C:\Users\Maya\AppData\Roaming\com.natkins.scribe\replacements.txt",
);
/// The model the fixture's settings name when Parakeet is not in use.
pub const WHISPER_MODEL: &str = "small.en-q5_1";
/// What the fixture's file picker hands over.
pub const PICKED_FILE: &str = "# a list from a file\nget hub -> GitHub\nclawed -> Claude\n";

/// The custom words of the scenes: today's fixture list, and one over the
/// limit.
pub const HINT: &str = not_in_demo!(
    "Scribe, Tauri, whisper.cpp, Vulkan, n8builds, Appturnity",
    "Scribe, Tauri, whisper.cpp, Vulkan, n8builds",
);
pub const LONG_HINT: &str = not_in_demo!(
    "Scribe, Tauri, whisper.cpp, Vulkan, n8builds, Appturnity, Supabase, Cloudflare, wrangler, Durable Objects, Slint, Traybay, Pulse, Parakeet, Kubernetes, PostgreSQL, Playwright, TypeScript, Cargo, Clippy, rustfmt, WebView2, winit, Segoe UI, Lucide, Vite, Vitest, React, Tailwind, shadcn, Drizzle, Turbopack, Next.js, Vercel, GitHub Actions, Dependabot, release-kit, devguard, pass-env, PowerShell, WSL, Ubuntu, Claude Code, Codex, ChatGPT, Gemini, Solara, Appturnity Studio, Windows Hello",
    "Scribe, Tauri, whisper.cpp, Vulkan, n8builds, Supabase, Cloudflare, wrangler, Durable Objects, Slint, Traybay, Pulse, Parakeet, Kubernetes, PostgreSQL, Playwright, TypeScript, Cargo, Clippy, rustfmt, WebView2, winit, Segoe UI, Lucide, Vite, Vitest, React, Tailwind, shadcn, Drizzle, Turbopack, Next.js, Vercel, GitHub Actions, Dependabot, release-kit, devguard, pass-env, PowerShell, WSL, Ubuntu, Claude Code, Codex, ChatGPT, Gemini, Solara, Windows Hello",
);
/// What "Keep what fits" saves from [`LONG_HINT`] (the `busy` scene): the
/// words up to the last whole term within the limit. `words.ps1` requires
/// exactly this save.
pub const LONG_HINT_KEPT: &str = not_in_demo!(
    "Scribe, Tauri, whisper.cpp, Vulkan, n8builds, Appturnity, Supabase, Cloudflare, wrangler, Durable Objects, Slint, Traybay, Pulse, Parakeet, Kubernetes, PostgreSQL, Playwright, TypeScript, Cargo, Clippy, rustfmt, WebView2, winit, Segoe UI, Lucide, Vite, Vitest, React, Tailwind, shadcn, Drizzle, Turbopack, Next.js, Vercel, GitHub Actions, Dependabot, release-kit, devguard, pass-env, PowerShell, WSL, Ubuntu, Claude Code, Codex, ChatGPT, Gemini",
    "Scribe, Tauri, whisper.cpp, Vulkan, n8builds, Supabase, Cloudflare, wrangler, Durable Objects, Slint, Traybay, Pulse, Parakeet, Kubernetes, PostgreSQL, Playwright, TypeScript, Cargo, Clippy, rustfmt, WebView2, winit, Segoe UI, Lucide, Vite, Vitest, React, Tailwind, shadcn, Drizzle, Turbopack, Next.js, Vercel, GitHub Actions, Dependabot, release-kit, devguard, pass-env, PowerShell, WSL, Ubuntu, Claude Code, Codex, ChatGPT, Gemini, Solara",
);
/// The paste box's text in the `paste` scene: one already there, two new,
/// one not understood.
pub const PASTE: &str = "nate builds -> n8builds\nget hub => GitHub\nnot a pair\nview ex = Vue X";

fn row(from: &str, to: &str) -> TextReplacement {
    TextReplacement {
        from: from.into(),
        to: to.into(),
    }
}

/// The fixture's six replacements.
pub fn rows() -> Vec<TextReplacement> {
    vec![
        row("nate builds", "n8builds"),
        row("clawed", "Claude"),
        row("super base", "Supabase"),
        row("t hub", "T-Hub"),
        row("scribe app", "Scribe"),
        not_in_demo!(
            row("my email", "me@example.com"),
            row("my site", "n8builds.dev"),
        ),
    ]
}

/// The settings of the scenes: the engine's filler defaults, a Whisper
/// model, the fixture's list.
pub fn settings() -> WordsSettings {
    WordsSettings {
        vocabulary: HINT.into(),
        ..WordsSettings::default()
    }
}

/// The engine's settings holding `settings`, as a `SettingsChanged` event
/// brings them.
pub fn app_settings(settings: &WordsSettings) -> AppSettings {
    AppSettings {
        vocabulary_prompt: settings.vocabulary.clone(),
        filler_suppression_enabled: settings.filler_on,
        filler_words: settings.filler_words.clone(),
        filler_pause_threshold_ms: settings.pause_ms,
        selected_model_id: Some(if settings.parakeet {
            PARAKEET_V3_ID.into()
        } else {
            WHISPER_MODEL.into()
        }),
        ..AppSettings::default()
    }
}

/// One state the pictures show.
#[derive(Clone, Debug)]
pub struct Scene {
    pub name: &'static str,
    /// The window's size, in logical pixels.
    pub size: (u32, u32),
    pub settings: WordsSettings,
    pub info: ReplacementsInfo,
    /// The paste box open with this text.
    pub paste: Option<&'static str>,
    /// The Advanced disclosure open.
    pub advanced: bool,
    /// The format guide's dialog open.
    pub format: bool,
    /// What assistants suggest and what was decided.
    pub review: Review,
    /// The suggestions ticked, by id.
    pub ticked: &'static [&'static str],
    /// The suggestions whose examples are shown, by id.
    pub examples: &'static [&'static str],
    /// The decided ones open.
    pub decided: bool,
}

/// The scenes, in the order the pictures draw them: `default` (the
/// fixture as it opens), `busy` (custom words over the limit, filler removal
/// on with Advanced open, two skipped lines, nine replacements), `parakeet`
/// (Parakeet in use, an empty file), `paste` (the paste box with its
/// preview), `format` (the guide's dialog), and `default` in the Compact
/// window (`compact`, 960 x 660) and one column (`narrow`, 860 x 660).
///
/// Then the Suggestions card, which none of those has: one waiting
/// (`suggested`), seven with two ticked (`suggestions`), every warning on
/// the longest texts there can be (`warnings`), a suggestion's examples
/// (`examples`), only decided ones (`decided`), and the longest texts in one
/// column (`suggested-narrow`).
pub const SCENES: [&str; 13] = [
    "default",
    "busy",
    "parakeet",
    "paste",
    "format",
    "compact",
    "narrow",
    "suggested",
    "suggestions",
    "warnings",
    "examples",
    "decided",
    "suggested-narrow",
];

/// `reviews`' own in the app; none in the web demo, which has no
/// suggestions.
macro_rules! review {
    ($name:ident) => {
        not_in_demo!(reviews::$name(), Review::default())
    };
}

pub fn scene(name: &str) -> Option<Scene> {
    let info = |rows: Vec<TextReplacement>, skipped: Vec<usize>| ReplacementsInfo {
        path: PATH.into(),
        rows,
        skipped_lines: skipped,
    };
    // With the one the suggestions' scenes say was approved.
    let approved = info(
        [rows(), vec![row("hazel would", "Hazelwood")]].concat(),
        Vec::new(),
    );
    let base = Scene {
        name: "default",
        size: (1120, 760),
        settings: settings(),
        info: info(rows(), Vec::new()),
        paste: None,
        advanced: false,
        format: false,
        review: Review::default(),
        ticked: &[],
        examples: &[],
        decided: false,
    };
    Some(match name {
        "default" => base,
        "busy" => {
            let mut more = rows();
            more.extend([
                row("get hub", "GitHub"),
                row("tory", "Tauri"),
                row("view ex", "Vue X"),
            ]);
            Scene {
                name: "busy",
                settings: WordsSettings {
                    vocabulary: LONG_HINT.into(),
                    filler_on: true,
                    ..settings()
                },
                info: info(more, vec![4, 11]),
                advanced: true,
                ..base
            }
        }
        "parakeet" => Scene {
            name: "parakeet",
            settings: WordsSettings {
                parakeet: true,
                ..settings()
            },
            info: info(Vec::new(), Vec::new()),
            ..base
        },
        "paste" => Scene {
            name: "paste",
            paste: Some(PASTE),
            ..base
        },
        "format" => Scene {
            name: "format",
            format: true,
            ..base
        },
        "compact" => Scene {
            name: "compact",
            size: (960, 660),
            ..base
        },
        "narrow" => Scene {
            name: "narrow",
            size: (860, 660),
            ..base
        },
        "suggested" => Scene {
            name: "suggested",
            review: review!(one),
            ..base
        },
        // Tall enough for all of the card.
        "suggestions" => Scene {
            name: "suggestions",
            size: (1120, 1000),
            info: approved,
            review: review!(many),
            ticked: &["s-larkspur", "s-fig"],
            ..base
        },
        "warnings" => Scene {
            name: "warnings",
            size: (1120, 1000),
            review: review!(warnings),
            ..base
        },
        "examples" => Scene {
            name: "examples",
            review: review!(one),
            ticked: &["s-larkspur"],
            examples: &["s-larkspur"],
            ..base
        },
        "decided" => Scene {
            name: "decided",
            size: (1120, 1000),
            info: approved,
            review: review!(decisions),
            decided: true,
            ..base
        },
        "suggested-narrow" => Scene {
            name: "suggested-narrow",
            size: (860, 1000),
            review: review!(warnings),
            examples: &["s-long"],
            ..base
        },
        _ => return None,
    })
}

/// The scenes as today's frontend takes them (`words-scenes.mjs`): the
/// settings in its names, the file as `get_replacements` answers.
pub fn scenes_json() -> serde_json::Value {
    let scenes: Vec<serde_json::Value> = SCENES
        .iter()
        .filter_map(|name| scene(name))
        .map(|s| {
            serde_json::json!({
                "name": s.name,
                "size": [s.size.0, s.size.1],
                "paste": s.paste,
                "advanced": s.advanced,
                "format": s.format,
                "settings": {
                    "vocabularyPrompt": s.settings.vocabulary,
                    "fillerSuppressionEnabled": s.settings.filler_on,
                    "fillerWords": s.settings.filler_words,
                    "fillerPauseThresholdMs": s.settings.pause_ms,
                    "selectedModelId": if s.settings.parakeet { PARAKEET_V3_ID } else { WHISPER_MODEL },
                },
                "replacements": s.info,
            })
        })
        .collect();
    serde_json::json!({ "scenes": scenes })
}

pub struct FixtureWords {
    settings: Mutex<WordsSettings>,
    info: Mutex<ReplacementsInfo>,
    /// The next command fails with this message (a proof of the error
    /// lines).
    fail_next: Mutex<Option<String>>,
    /// What the picker hands over; `None` is a canceled picker.
    picked: Mutex<Option<String>>,
    /// The picker stays open until this hears what it hands over
    /// ([`FixtureWords::hold_picker`]).
    held: Mutex<Option<std::sync::mpsc::Receiver<Option<String>>>>,
    calls: Mutex<Vec<String>>,
    journal: Option<PathBuf>,
    review: Mutex<Review>,
    /// The suggestions can't be read, with this message.
    review_fails: Mutex<Option<String>>,
    /// How often they were read.
    reviews: AtomicUsize,
    /// The next approval stops after so many, with this message.
    approve_stops: Mutex<Option<(usize, String)>>,
}

impl FixtureWords {
    /// The `default` scene.
    pub fn new(journal: Option<PathBuf>) -> Self {
        let scene = scene("default").expect("the default scene");
        Self {
            settings: Mutex::new(scene.settings),
            info: Mutex::new(scene.info),
            fail_next: Mutex::new(None),
            picked: Mutex::new(Some(PICKED_FILE.into())),
            held: Mutex::new(None),
            calls: Mutex::new(Vec::new()),
            journal,
            review: Mutex::new(scene.review),
            review_fails: Mutex::new(None),
            reviews: AtomicUsize::new(0),
            approve_stops: Mutex::new(None),
        }
    }

    /// The settings, the file and the suggestions of `scene`.
    pub fn set_scene(&self, scene: &Scene) {
        *lock(&self.settings) = scene.settings.clone();
        *lock(&self.info) = scene.info.clone();
        self.set_review(scene.review.clone());
    }

    pub fn set_review(&self, review: Review) {
        *lock(&self.review) = review;
    }

    /// An assistant suggests one more. Answers how many wait.
    pub fn suggest(&self, waiting: Waiting) -> u32 {
        let mut review = lock(&self.review);
        review.waiting.insert(0, waiting);
        review.waiting.len() as u32
    }

    /// From now on the suggestions can't be read, or can again.
    pub fn fail_review(&self, message: Option<&str>) {
        *lock(&self.review_fails) = message.map(str::to_string);
    }

    /// How often the suggestions were read.
    pub fn reviews(&self) -> usize {
        self.reviews.load(Ordering::SeqCst)
    }

    /// The next approval makes the first `count` rules, then fails.
    pub fn approve_only(&self, count: usize, message: &str) {
        *lock(&self.approve_stops) = Some((count, message.to_string()));
    }

    pub fn set_settings(&self, settings: WordsSettings) {
        *lock(&self.settings) = settings;
    }

    pub fn stored(&self) -> WordsSettings {
        lock(&self.settings).clone()
    }

    pub fn set_info(&self, info: ReplacementsInfo) {
        *lock(&self.info) = info;
    }

    pub fn info(&self) -> ReplacementsInfo {
        lock(&self.info).clone()
    }

    /// The next command fails with `message`.
    pub fn fail_next(&self, message: &str) {
        *lock(&self.fail_next) = Some(message.to_string());
    }

    /// What the picker hands over next.
    pub fn set_picked(&self, text: Option<&str>) {
        *lock(&self.picked) = text.map(str::to_string);
    }

    /// The next picker stays open, as a person leaves it open, until the
    /// returned sender hands over a file's text or `None` (canceled).
    pub fn hold_picker(&self) -> std::sync::mpsc::Sender<Option<String>> {
        let (send, receive) = std::sync::mpsc::channel();
        *lock(&self.held) = Some(receive);
        send
    }

    /// Moves a suggestion to the top of the decided ones, and answers its
    /// pair.
    fn decide(&self, id: &str, decision: Decision) -> Option<TextReplacement> {
        let mut review = lock(&self.review);
        let decided = if let Some(at) = review.waiting.iter().position(|w| w.id == id) {
            let waiting = review.waiting.remove(at);
            Decided {
                id: waiting.id,
                heard: waiting.heard,
                written: waiting.written,
                from: Some(waiting.from),
                decision,
                is_rule: false,
            }
        } else {
            let at = review.decided.iter().position(|d| d.id == id)?;
            review.decided.remove(at)
        };
        let rule = row(&decided.heard, &decided.written);
        review.decided.insert(
            0,
            Decided {
                decision,
                is_rule: decision == Decision::Approved,
                ..decided
            },
        );
        Some(rule)
    }

    pub fn calls(&self) -> Vec<String> {
        lock(&self.calls).clone()
    }

    fn record(&self, call: String) -> Result<(), CommandError> {
        log::info!("Fixture words engine: {call}");
        // The page's thread, the picker's and Copy all's record at once:
        // each line goes to the journal whole, in one write, under the same
        // lock as the list, so two calls never share a line.
        let mut calls = lock(&self.calls);
        if let Some(path) = &self.journal {
            let line = format!("{call}\n");
            let written = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| file.write_all(line.as_bytes()));
            if let Err(error) = written {
                log::warn!(
                    "The fixture words engine could not write {}: {error}",
                    path.display()
                );
            }
        }
        calls.push(call);
        drop(calls);
        match lock(&self.fail_next).take() {
            Some(message) => Err(CommandError::new("fixture_failure", message)),
            None => Ok(()),
        }
    }
}

fn same_heard(a: &TextReplacement, b: &TextReplacement) -> bool {
    a.from.trim().to_lowercase() == b.from.trim().to_lowercase()
}

impl WordsEngine for FixtureWords {
    fn settings(&self) -> Result<WordsSettings, CommandError> {
        self.record("settings".into())?;
        Ok(self.stored())
    }

    fn patch(&self, patch: &Patch) -> Result<WordsSettings, CommandError> {
        self.record(patch.journal())?;
        let mut settings = lock(&self.settings);
        *settings = settings.with(patch);
        Ok(settings.clone())
    }

    fn replacements(&self) -> Result<ReplacementsInfo, CommandError> {
        self.record("replacements".into())?;
        Ok(self.info())
    }

    /// As the engine appends (`append_rows`): a heard phrase already there
    /// is a duplicate.
    fn add(&self, rows: &[TextReplacement]) -> Result<AddReport, CommandError> {
        let said: Vec<String> = rows
            .iter()
            .map(|r| format!("{} -> {}", r.from, r.to))
            .collect();
        self.record(format!("add {}", said.join(" | ")))?;
        let mut info = lock(&self.info);
        let (mut added, mut duplicates) = (0, 0);
        for row in rows {
            if row.from.trim().is_empty() || row.to.trim().is_empty() {
                continue;
            }
            if info.rows.iter().any(|have| same_heard(have, row)) {
                duplicates += 1;
            } else {
                info.rows.push(row.clone());
                added += 1;
            }
        }
        Ok(AddReport {
            added,
            duplicates,
            info: info.clone(),
        })
    }

    fn remove(&self, row: &TextReplacement) -> Result<ReplacementsInfo, CommandError> {
        self.record(format!("remove {} -> {}", row.from, row.to))?;
        let mut info = lock(&self.info);
        if let Some(at) = info
            .rows
            .iter()
            .position(|have| same_heard(have, row) && have.to.trim() == row.to.trim())
        {
            info.rows.remove(at);
            for decided in &mut lock(&self.review).decided {
                if decided.heard.eq_ignore_ascii_case(row.from.trim()) {
                    decided.is_rule = false;
                }
            }
        }
        Ok(info.clone())
    }

    fn review(&self) -> Result<Review, CommandError> {
        self.reviews.fetch_add(1, Ordering::SeqCst);
        match lock(&self.review_fails).as_ref() {
            Some(message) => Err(CommandError::new("fixture_failure", message)),
            None => Ok(lock(&self.review).clone()),
        }
    }

    /// As the engine: one by one, a rule for the same phrase is changed,
    /// and those before an error stay rules.
    fn approve(&self, ids: &[String]) -> Result<Approved, CommandError> {
        self.record(format!("approve {}", ids.join(" ")))?;
        let stops = lock(&self.approve_stops).take();
        let mut info = lock(&self.info);
        let mut added = 0;
        for id in ids {
            if let Some((count, message)) = &stops
                && added as usize == *count
            {
                return Err(CommandError::new("fixture_failure", message));
            }
            let Some(rule) = self.decide(id, Decision::Approved) else {
                return Err(CommandError::new("not_found", "No such suggestion."));
            };
            match info.rows.iter_mut().find(|have| same_heard(have, &rule)) {
                Some(have) => *have = rule,
                None => info.rows.push(rule),
            }
            added += 1;
        }
        Ok(Approved {
            added,
            info: info.clone(),
        })
    }

    fn turn_down(&self, ids: &[String]) -> Result<(), CommandError> {
        self.record(format!("turn-down {}", ids.join(" ")))?;
        for id in ids {
            self.decide(id, Decision::TurnedDown);
        }
        Ok(())
    }

    fn open_file(&self) -> Result<(), CommandError> {
        self.record("open-file".into())
    }

    fn open_guide(&self) -> Result<(), CommandError> {
        self.record(format!("open {}", super::engine::GUIDE_URL))
    }

    fn copy_text(&self, text: &str) -> Result<(), CommandError> {
        self.record(format!("copy {}", text.replace('\n', " | ")))
    }

    fn pick_list_file(&self, _parent: Option<isize>) -> Result<Option<String>, CommandError> {
        self.record("pick-file".into())?;
        let held = lock(&self.held).take();
        if let Some(held) = held {
            return Ok(held.recv().unwrap_or(None));
        }
        Ok(lock(&self.picked).clone())
    }
}
