//! The words of the user's projects: what each project is called and the
//! names it uses, read from a few small files and from file names, within
//! fixed limits.
//!
//! [`discover_projects`] finds the projects under a folder (a WSL folder seen
//! from Windows, such as `\\wsl.localhost\Ubuntu\home\me\projects`, works
//! like any other path). [`scan_project`] reads one into a
//! [`ProjectGlossary`]:
//!
//! - the folder's name and the repository name in `.git/config`;
//! - the `name` of `package.json` and of `Cargo.toml`'s `[package]`;
//! - from README.md, AGENTS.md and CLAUDE.md (the first
//!   [`ScanLimits::max_doc_bytes`] of each): the words of headings, code
//!   spans, and words that look like names (CamelCase, a capital inside,
//!   letters with digits, hyphenated);
//! - from source files: the identifiers, split into words (`getTrayBay` is
//!   get, Tray and Bay), most frequent first.
//!
//! Folders that hold dependencies or build output (`node_modules`, `target`,
//! `.git`, `dist`, `build` and the like) and every hidden folder are
//! skipped, symbolic links are not followed, and large or binary files are
//! left out. Entries are read in name order, so the same tree always gives
//! the same glossary.
//!
//! No file is ever written.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{is_code_word, is_common_term, is_common_word, normalize, term_parts};
use crate::text_replace::TextReplacement;

/// How much of a project tree a scan may read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanLimits {
    /// Folder levels below the root [`discover_projects`] looks for projects.
    pub discover_depth: usize,
    /// Projects [`discover_projects`] returns at most.
    pub max_projects: usize,
    /// Folder levels below a project's root its source files are read from.
    pub max_depth: usize,
    /// Directory entries looked at in one project, files and folders.
    pub max_entries: usize,
    /// Source files read in one project.
    pub max_source_files: usize,
    /// A source file larger than this is skipped (generated or bundled).
    pub max_file_bytes: u64,
    /// Bytes read from the source files of one project in all.
    pub max_total_bytes: u64,
    /// Bytes read from each of README.md, AGENTS.md and CLAUDE.md.
    pub max_doc_bytes: u64,
    /// Identifier words kept per project, most frequent first.
    pub max_identifier_terms: usize,
    /// Times an identifier word must appear to count.
    pub min_identifier_count: u32,
}

impl Default for ScanLimits {
    fn default() -> Self {
        Self {
            discover_depth: 3,
            max_projects: 200,
            max_depth: 8,
            max_entries: 20_000,
            max_source_files: 400,
            max_file_bytes: 256 * 1024,
            max_total_bytes: 4 * 1024 * 1024,
            max_doc_bytes: 64 * 1024,
            max_identifier_terms: 60,
            min_identifier_count: 2,
        }
    }
}

/// Where a term was found. The order is also the order of weight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TermSource {
    /// A word of the user's own custom words.
    UserWordList,
    /// What one of the user's replacements writes.
    UserReplacement,
    /// The project's folder or repository name.
    ProjectName,
    /// A package name (package.json, Cargo.toml).
    PackageName,
    /// A heading in README.md, AGENTS.md or CLAUDE.md.
    DocHeading,
    /// A code span or a name-like word in those files.
    DocTerm,
    /// A word of the identifiers in the project's source files.
    Identifier,
}

impl TermSource {
    /// How much one sighting from this source counts.
    pub fn weight(self) -> u32 {
        match self {
            TermSource::UserWordList => 40,
            TermSource::UserReplacement => 40,
            TermSource::ProjectName => 30,
            TermSource::PackageName => 20,
            TermSource::DocHeading => 4,
            TermSource::DocTerm => 3,
            TermSource::Identifier => 1,
        }
    }
}

/// One term with how often and where it was seen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlossaryTerm {
    /// The term as it is written (the commonest spelling seen; a spelling
    /// with capitals wins a tie, then the first in text order).
    pub term: String,
    /// [`normalize`]d: lower-case letters and digits, the identity of the
    /// term ("Pass-Env" and "pass-env" are one term).
    pub key: String,
    /// Times it was seen.
    pub count: u32,
    /// The sum of each sighting's [`TermSource::weight`]: the order terms
    /// are offered in.
    pub weight: u32,
    pub sources: BTreeSet<TermSource>,
    /// The projects it was seen in, by [`ProjectGlossary::name`]; empty for
    /// the user's own words, which belong to every project.
    pub projects: BTreeSet<String>,
    /// Every part is an everyday English word ([`is_common_term`]), so it
    /// is suggested only with project context.
    pub common: bool,
}

impl GlossaryTerm {
    /// Whether the user wrote this term themselves (custom words or a
    /// replacement), so it counts in every project.
    pub fn is_users_own(&self) -> bool {
        self.sources.contains(&TermSource::UserWordList)
            || self.sources.contains(&TermSource::UserReplacement)
    }
}

/// The terms of one project, heaviest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectGlossary {
    /// The project's folder name.
    pub name: String,
    pub root: PathBuf,
    pub terms: Vec<GlossaryTerm>,
}

/// Counts sightings of terms, then orders them.
#[derive(Default)]
struct Tally {
    terms: BTreeMap<String, TallyEntry>,
    order: usize,
}

/// The spellings of one term: spelling -> (times seen, first seen).
type Spellings = HashMap<String, (u32, usize)>;

struct TallyEntry {
    count: u32,
    weight: u32,
    sources: BTreeSet<TermSource>,
    spellings: Spellings,
}

impl Tally {
    fn add(&mut self, term: &str, source: TermSource) {
        self.add_times(term, source, 1);
    }

    fn add_times(&mut self, term: &str, source: TermSource, times: u32) {
        let term = term.trim();
        let key = normalize(term);
        if key.is_empty() || times == 0 {
            return;
        }
        self.order += 1;
        let order = self.order;
        let entry = self.terms.entry(key).or_insert_with(|| TallyEntry {
            count: 0,
            weight: 0,
            sources: BTreeSet::new(),
            spellings: HashMap::new(),
        });
        entry.count += times;
        entry.weight += source.weight() * times;
        entry.sources.insert(source);
        let spelling = entry
            .spellings
            .entry(term.to_string())
            .or_insert((0, order));
        spelling.0 += times;
    }

    fn into_terms(self, project: Option<&str>) -> Vec<GlossaryTerm> {
        let mut terms: Vec<GlossaryTerm> = self
            .terms
            .into_iter()
            .map(|(key, entry)| {
                let term = best_spelling(&entry.spellings);
                GlossaryTerm {
                    common: is_common_term(&term),
                    term,
                    key,
                    count: entry.count,
                    weight: entry.weight,
                    sources: entry.sources,
                    projects: project.map(str::to_string).into_iter().collect(),
                }
            })
            .collect();
        sort_terms(&mut terms);
        terms
    }
}

/// The spelling seen most; a tie goes to one with capitals (names are
/// written with them), then to the one seen first.
fn best_spelling(spellings: &Spellings) -> String {
    spellings
        .iter()
        .max_by(|(a, (a_count, a_first)), (b, (b_count, b_first))| {
            a_count
                .cmp(b_count)
                .then_with(|| has_upper(a).cmp(&has_upper(b)))
                .then_with(|| b_first.cmp(a_first))
        })
        .map(|(spelling, _)| spelling.clone())
        .unwrap_or_default()
}

fn has_upper(text: &str) -> bool {
    text.chars().any(char::is_uppercase)
}

/// Heaviest first, then by key, so equal trees give equal lists.
fn sort_terms(terms: &mut [GlossaryTerm]) {
    terms.sort_by(|a, b| b.weight.cmp(&a.weight).then_with(|| a.key.cmp(&b.key)));
}

/// Folders never read: dependencies, build output, caches, tools' state.
const SKIPPED_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    "vendor",
    "coverage",
    "bin",
    "obj",
    "__pycache__",
    "venv",
    "env",
    "site-packages",
    "Pods",
    "DerivedData",
    "gen",
    "generated",
];

/// The source file extensions whose identifiers are read.
const SOURCE_EXTENSIONS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "go", "slint", "svelte", "vue", "kt",
    "swift", "cs", "java", "c", "h", "cpp", "hpp", "rb", "php", "lua", "dart",
];

/// Files that make a folder a project.
const PROJECT_MARKERS: &[&str] = &[
    ".git",
    "package.json",
    "Cargo.toml",
    "pyproject.toml",
    "go.mod",
    "README.md",
    "AGENTS.md",
    "CLAUDE.md",
];

/// The documents whose headings and terms are read.
const DOC_FILES: &[&str] = &["README.md", "AGENTS.md", "CLAUDE.md"];

fn skipped_dir(name: &str) -> bool {
    name.starts_with('.') || SKIPPED_DIRS.contains(&name)
}

fn is_project(dir: &Path) -> bool {
    PROJECT_MARKERS
        .iter()
        .any(|marker| fs::symlink_metadata(dir.join(marker)).is_ok())
}

/// The folders (not symbolic links) in `dir`, in name order.
fn child_dirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| !skipped_dir(&entry.file_name().to_string_lossy()))
        .map(|entry| entry.path())
        .collect();
    dirs.sort();
    dirs
}

/// The projects in each of `roots`: a root that is itself a project (it has
/// `.git`, `package.json`, `Cargo.toml`, `pyproject.toml`, `go.mod`, a
/// README.md, AGENTS.md or CLAUDE.md) is one; otherwise its folders are
/// searched, at most [`ScanLimits::discover_depth`] levels down, and a
/// project's own folders are not searched again. In the order found, each
/// once, at most [`ScanLimits::max_projects`].
pub fn discover_projects(roots: &[PathBuf], limits: &ScanLimits) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for root in roots {
        let mut level = vec![root.clone()];
        for depth in 0..=limits.discover_depth {
            let mut next = Vec::new();
            for dir in level {
                if found.len() >= limits.max_projects {
                    return found;
                }
                if is_project(&dir) {
                    if !found.contains(&dir) {
                        found.push(dir);
                    }
                } else if depth < limits.discover_depth {
                    next.extend(child_dirs(&dir));
                }
            }
            level = next;
        }
    }
    found
}

/// Reads at most `limit` bytes of `path` as text (lossy), or `None` when it
/// cannot be read or looks binary (a NUL byte).
fn read_capped(path: &Path, limit: u64) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes).ok()?;
    if bytes.contains(&0) {
        return None;
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Reads one project folder into its glossary. Never fails: what cannot be
/// read is left out.
pub fn scan_project(root: &Path, limits: &ScanLimits) -> ProjectGlossary {
    let name = root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.to_string_lossy().into_owned());
    let mut tally = Tally::default();

    add_name(&mut tally, &name, TermSource::ProjectName);
    if let Some(repo) = repository_name(root) {
        if normalize(&repo) != normalize(&name) {
            add_name(&mut tally, &repo, TermSource::ProjectName);
        }
    }
    for package in package_names(root, limits) {
        add_name(&mut tally, &package, TermSource::PackageName);
    }
    for doc in DOC_FILES {
        if let Some(text) = read_capped(&root.join(doc), limits.max_doc_bytes) {
            doc_terms(&text, &mut tally);
        }
    }
    for (word, count) in identifier_words(root, limits) {
        tally.add_times(&word, TermSource::Identifier, count);
    }

    ProjectGlossary {
        terms: tally.into_terms(Some(&name)),
        name,
        root: root.to_path_buf(),
    }
}

/// A project or package name counts whole ("pass-env") and, when it is
/// made of parts, by each part of four letters or more that is not an
/// everyday word ("scribe" of "scribe-app", not "env" of "pass-env").
fn add_name(tally: &mut Tally, name: &str, source: TermSource) {
    if !plausible_term(name) {
        return;
    }
    tally.add(name, source);
    let parts: Vec<&str> = term_parts(name).collect();
    if parts.len() > 1 {
        for part in parts {
            if part.chars().count() >= 4
                && plausible_term(part)
                && !is_common_word(part)
                && !is_code_word(part)
            {
                tally.add(part, TermSource::DocTerm);
            }
        }
    }
}

/// The repository name in `.git/config`'s first `url = ` line (the last
/// part of the URL, without `.git`).
fn repository_name(root: &Path) -> Option<String> {
    let config = read_capped(&root.join(".git").join("config"), 16 * 1024)?;
    let url = config.lines().find_map(|line| {
        let line = line.trim();
        line.strip_prefix("url")
            .map(str::trim_start)
            .and_then(|rest| rest.strip_prefix('='))
            .map(str::trim)
    })?;
    let last = url.trim_end_matches('/').rsplit(['/', ':']).next()?;
    let name = last.strip_suffix(".git").unwrap_or(last);
    (!name.is_empty()).then(|| name.to_string())
}

/// `package.json`'s `name` (without an `@scope/`) and `productName`, and
/// `Cargo.toml`'s `[package]` name.
fn package_names(root: &Path, limits: &ScanLimits) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(text) = read_capped(&root.join("package.json"), limits.max_doc_bytes) {
        if let Ok(serde_json::Value::Object(package)) = serde_json::from_str(&text) {
            for field in ["name", "productName"] {
                if let Some(name) = package.get(field).and_then(|value| value.as_str()) {
                    let name = name.rsplit('/').next().unwrap_or(name);
                    names.push(name.to_string());
                }
            }
        }
    }
    if let Some(text) = read_capped(&root.join("Cargo.toml"), limits.max_doc_bytes) {
        let mut in_package = false;
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                in_package = line == "[package]";
            } else if in_package {
                if let Some(value) = line
                    .strip_prefix("name")
                    .map(str::trim_start)
                    .and_then(|rest| rest.strip_prefix('='))
                {
                    names.push(value.trim().trim_matches('"').to_string());
                }
            }
        }
    }
    names.dedup();
    names
}

/// Whether `text` can be a term at all: 2 to 40 characters, a letter in it,
/// no spaces or slashes, and not a version, a URL or a hash.
fn plausible_term(text: &str) -> bool {
    let length = text.chars().count();
    if !(2..=40).contains(&length) || !text.chars().any(char::is_alphabetic) {
        return false;
    }
    if text.contains(char::is_whitespace) || text.contains(['/', '\\', ':', '@', '=']) {
        return false;
    }
    let lower = text.to_lowercase();
    // v1, v0.21.0
    if lower.starts_with('v') && lower[1..].chars().all(|c| c.is_ascii_digit() || c == '.') {
        return false;
    }
    // A hash or an id.
    if length >= 12 && text.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return false;
    }
    true
}

/// Whether a word written in prose looks like a name or a piece of code:
/// a capital after its first letter (GitHub, WebSocket, n8Tray), letters
/// and digits (n8builds), or parts joined by `-`, `_` or `.` (pass-env,
/// whisper.cpp).
fn name_like(word: &str) -> bool {
    let has_letter = word.chars().any(char::is_alphabetic);
    let inner_capital =
        word.chars().skip(1).any(char::is_uppercase) && word.chars().any(char::is_lowercase);
    let letters_and_digits = has_letter && word.chars().any(|c| c.is_ascii_digit());
    let joined = word.contains(['-', '_', '.'])
        && term_parts(word).count() > 1
        && !word.ends_with(['-', '_', '.']);
    has_letter && (inner_capital || letters_and_digits || joined)
}

/// The terms of a Markdown document: heading words, code spans and
/// name-like words.
fn doc_terms(text: &str, tally: &mut Tally) {
    let mut in_fence = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let heading = trimmed.starts_with('#');
        // Code spans first, then the rest of the line without them.
        let mut prose = String::with_capacity(line.len());
        for (index, piece) in line.split('`').enumerate() {
            if index % 2 == 1 {
                let span = piece.trim();
                if plausible_term(span) && !is_code_word(span) && !is_common_word(span) {
                    tally.add(span, TermSource::DocTerm);
                }
            } else {
                prose.push_str(piece);
                prose.push(' ');
            }
        }
        // A capital at the start of a sentence says nothing, so a plain
        // capitalized word counts only inside one.
        let mut sentence_start = true;
        for raw in prose.split_whitespace() {
            let starts_sentence = sentence_start;
            sentence_start = raw.ends_with(['.', '!', '?', ':']);
            let word = raw.trim_matches(|c: char| !c.is_alphanumeric());
            if raw.starts_with("http") || !plausible_term(word) {
                continue;
            }
            if is_common_term(word) || is_code_word(word) {
                continue;
            }
            if heading {
                if word.chars().count() >= 3 {
                    tally.add(word, TermSource::DocHeading);
                }
            } else if name_like(word) || (!starts_sentence && word.starts_with(char::is_uppercase))
            {
                tally.add(word, TermSource::DocTerm);
            }
        }
    }
}

/// The words of the identifiers in the project's source files, with how
/// often each appears, most frequent first, at most
/// [`ScanLimits::max_identifier_terms`].
fn identifier_words(root: &Path, limits: &ScanLimits) -> Vec<(String, u32)> {
    // Lower-case word -> (count, spelling counts).
    let mut words: HashMap<String, (u32, Spellings)> = HashMap::new();
    let mut order = 0usize;
    let mut files = 0usize;
    let mut entries = 0usize;
    let mut total_bytes = 0u64;

    let mut level = vec![root.to_path_buf()];
    'walk: for _depth in 0..=limits.max_depth {
        let mut next = Vec::new();
        for dir in level {
            let Ok(read) = fs::read_dir(&dir) else {
                continue;
            };
            let mut children: Vec<fs::DirEntry> = read.filter_map(Result::ok).collect();
            children.sort_by_key(|entry| entry.file_name());
            for entry in children {
                entries += 1;
                if entries > limits.max_entries {
                    break 'walk;
                }
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let name = entry.file_name().to_string_lossy().into_owned();
                if kind.is_dir() {
                    if !skipped_dir(&name) {
                        next.push(entry.path());
                    }
                    continue;
                }
                if !kind.is_file() || !is_source_file(&name) {
                    continue;
                }
                let Ok(metadata) = entry.metadata() else {
                    continue;
                };
                if metadata.len() > limits.max_file_bytes {
                    continue;
                }
                if files >= limits.max_source_files || total_bytes >= limits.max_total_bytes {
                    break 'walk;
                }
                let budget = limits.max_total_bytes - total_bytes;
                let Some(text) = read_capped(&entry.path(), metadata.len().min(budget)) else {
                    continue;
                };
                files += 1;
                total_bytes += text.len() as u64;
                for identifier in identifiers(&text) {
                    for part in split_identifier(identifier) {
                        let lower = part.to_lowercase();
                        if lower.chars().count() < 4
                            || !part.chars().any(char::is_alphabetic)
                            || is_common_word(&lower)
                            || is_code_word(&lower)
                        {
                            continue;
                        }
                        order += 1;
                        let entry = words.entry(lower).or_default();
                        entry.0 += 1;
                        entry.1.entry(part.to_string()).or_insert((0, order)).0 += 1;
                    }
                }
            }
        }
        level = next;
        if level.is_empty() {
            break;
        }
    }

    let mut counted: Vec<(String, u32)> = words
        .into_iter()
        .filter(|(_, (count, _))| *count >= limits.min_identifier_count)
        .map(|(_, (count, spellings))| (best_spelling(&spellings), count))
        .collect();
    counted.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
    });
    counted.truncate(limits.max_identifier_terms);
    counted
}

fn is_source_file(name: &str) -> bool {
    let lower = name.to_lowercase();
    if lower.ends_with(".min.js") || lower.ends_with(".d.ts") {
        return false;
    }
    Path::new(&lower)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| SOURCE_EXTENSIONS.contains(&ext))
}

/// The identifiers in source text: runs of ASCII letters, digits and `_`
/// that start with a letter or `_`. String contents and comments count
/// too, which is what a project's words look like in practice.
fn identifiers(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|word| word.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_'))
}

/// The words of one identifier: split at `_` and where case changes
/// (`getHTTPResponse` is get, HTTP, Response; `n8builds` stays whole).
fn split_identifier(identifier: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    for piece in identifier.split('_').filter(|piece| !piece.is_empty()) {
        let chars: Vec<(usize, char)> = piece.char_indices().collect();
        let mut start = 0;
        for i in 1..chars.len() {
            let (at, c) = chars[i];
            let prev = chars[i - 1].1;
            let next = chars.get(i + 1).map(|(_, next)| *next);
            let lower_to_upper = c.is_ascii_uppercase() && !prev.is_ascii_uppercase();
            // "HTTPResponse": a new word starts at the R.
            let acronym_end = c.is_ascii_uppercase()
                && prev.is_ascii_uppercase()
                && next.is_some_and(|next| next.is_ascii_lowercase());
            if lower_to_upper || acronym_end {
                parts.push(&piece[start..at]);
                start = at;
            }
        }
        parts.push(&piece[start..]);
    }
    parts
}

/// Every project's terms and the user's own words in one list, for the
/// near-miss finder and the word list builder.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Glossary {
    /// Heaviest first.
    pub terms: Vec<GlossaryTerm>,
}

impl Glossary {
    /// Merges the projects' terms (a term in several projects is one term,
    /// its counts added) with the user's own words: the terms of their
    /// custom words (`vocabulary_prompt`) and what their replacements write.
    pub fn build(
        projects: &[ProjectGlossary],
        vocabulary_prompt: &str,
        replacements: &[TextReplacement],
    ) -> Self {
        let mut merged: BTreeMap<String, GlossaryTerm> = BTreeMap::new();
        let mut add = |term: GlossaryTerm| match merged.get_mut(&term.key) {
            Some(existing) => {
                // The user's own spelling wins.
                if term.is_users_own() {
                    existing.term = term.term;
                }
                existing.count += term.count;
                existing.weight += term.weight;
                existing.sources.extend(term.sources);
                existing.projects.extend(term.projects);
            }
            None => {
                merged.insert(term.key.clone(), term);
            }
        };

        let mut users = Tally::default();
        for term in user_terms(vocabulary_prompt) {
            users.add(&term, TermSource::UserWordList);
        }
        for replacement in replacements {
            let to = replacement.to.trim();
            if !to.is_empty() && to.chars().count() <= 40 {
                users.add(to, TermSource::UserReplacement);
            }
        }
        for project in projects {
            for term in &project.terms {
                add(term.clone());
            }
        }
        for term in users.into_terms(None) {
            add(term);
        }

        let mut terms: Vec<GlossaryTerm> = merged.into_values().collect();
        sort_terms(&mut terms);
        Self { terms }
    }

    /// The term with this [`normalize`]d key.
    pub fn get(&self, key: &str) -> Option<&GlossaryTerm> {
        self.terms.iter().find(|term| term.key == key)
    }
}

/// The prefix "Write it as a sentence" puts before the terms
/// ([`crate::prompt_budget::hint_as_sentence`]).
const SENTENCE_PREFIX: &str = "My notes mention ";

/// The terms of the user's custom words, as the Words page splits them
/// ([`crate::prompt_budget::hint_terms`]), also when they were written as a
/// sentence.
pub fn user_terms(vocabulary_prompt: &str) -> Vec<String> {
    let text = vocabulary_prompt.trim();
    let text = text.strip_prefix(SENTENCE_PREFIX).unwrap_or(text);
    crate::prompt_budget::hint_terms(text)
        .into_iter()
        .filter(|term| term.chars().count() <= 40)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// A projects folder with two projects (one a level deeper, in a
    /// category folder) and the folders a scan must skip.
    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let traybay = root.join("desktop").join("traybay");
        write(&traybay.join("Cargo.toml"), "[package]\nname = \"traybay-core\"\nversion = \"0.1.0\"\n\n[dependencies]\nname = \"not-this\"\n");
        write(
            &traybay.join(".git").join("config"),
            "[remote \"origin\"]\n\turl = git@github.com:someone/Traybay.git\n",
        );
        write(
            &traybay.join("README.md"),
            "# Traybay Slint shell\n\nKeep your tray tidy with Traybay. Built with Slint and `pass-env`.\nSee https://example.com/docs and v0.21.0.\n\n```\nignored_inside_fence FenceWord\n```\n",
        );
        write(
            &traybay.join("src").join("main.rs"),
            "fn tray_bay_icon() { let trayBayWindow = TrayBayWindow::new(); slint_render(trayBayWindow); }\nfn other() { tray_bay_icon(); slint_render(1); }\n",
        );
        // Skipped: dependencies, build output, hidden folders, large files.
        write(
            &traybay.join("node_modules").join("dep").join("index.js"),
            "const leftpadSecret = leftpadSecret + leftpadSecret;",
        );
        write(
            &traybay.join("target").join("gen.rs"),
            "fn targetonly() { targetonly(); }",
        );
        write(
            &traybay.join(".cache").join("x.rs"),
            "fn hiddenword() { hiddenword(); }",
        );
        write(
            &traybay.join("src").join("big.rs"),
            &"fn hugeword() {}\n".repeat(20_000),
        );
        fs::write(traybay.join("src").join("blob.rs"), b"binword\0binword").unwrap();

        let pass_env = root.join("pass-env");
        write(
            &pass_env.join("package.json"),
            r#"{"name": "@n8/pass-env", "productName": "PassEnv", "version": "1.0.0"}"#,
        );
        write(
            &pass_env.join("AGENTS.md"),
            "## Hushkey vault\n\nRun `pass-env run`. Uses GitHub and n8builds.\n",
        );
        // Not a project: no marker, nothing below it.
        write(&root.join("notes").join("todo.txt"), "nothing");
        dir
    }

    fn term<'a>(glossary: &'a ProjectGlossary, key: &str) -> Option<&'a GlossaryTerm> {
        glossary.terms.iter().find(|term| term.key == key)
    }

    #[test]
    fn discovers_projects_in_name_order_and_stops_at_a_project() {
        let dir = fixture();
        let projects = discover_projects(&[dir.path().to_path_buf()], &ScanLimits::default());
        assert_eq!(
            projects,
            vec![
                dir.path().join("pass-env"),
                dir.path().join("desktop").join("traybay"),
            ]
        );

        // A root that is a project is the only one.
        let one = discover_projects(&[dir.path().join("pass-env")], &ScanLimits::default());
        assert_eq!(one, vec![dir.path().join("pass-env")]);

        let capped = ScanLimits {
            max_projects: 1,
            ..ScanLimits::default()
        };
        assert_eq!(
            discover_projects(&[dir.path().to_path_buf()], &capped).len(),
            1
        );
        let shallow = ScanLimits {
            discover_depth: 1,
            ..ScanLimits::default()
        };
        assert_eq!(
            discover_projects(&[dir.path().to_path_buf()], &shallow),
            vec![dir.path().join("pass-env")]
        );
    }

    #[test]
    fn scans_names_docs_and_identifiers() {
        let dir = fixture();
        let glossary = scan_project(
            &dir.path().join("desktop").join("traybay"),
            &ScanLimits::default(),
        );
        assert_eq!(glossary.name, "traybay");

        let traybay = term(&glossary, "traybay").expect("traybay");
        // Folder name, repository name, README words, and identifier parts
        // TrayBay -> Tray + Bay are everyday words, so no "traybay" from code.
        assert!(traybay.sources.contains(&TermSource::ProjectName));
        assert!(traybay.sources.contains(&TermSource::DocHeading));
        assert!(traybay.sources.contains(&TermSource::DocTerm));
        // The README writes it with a capital.
        assert_eq!(traybay.term, "Traybay");
        assert!(!traybay.common);
        assert_eq!(traybay.projects, BTreeSet::from(["traybay".to_string()]));

        let package = term(&glossary, "traybaycore").expect("package name");
        assert!(package.sources.contains(&TermSource::PackageName));
        assert!(
            term(&glossary, "notthis").is_none(),
            "only [package]'s name"
        );

        assert!(term(&glossary, "slint").is_some());
        assert!(term(&glossary, "passenv").is_some(), "code span");
        // Identifier words: slint_render appears 4 times (twice each in two
        // functions), "render" is long enough and not an everyday word.
        let render = term(&glossary, "render").expect("identifier word");
        assert!(render.sources.contains(&TermSource::Identifier));

        for skipped in [
            "leftpadsecret",
            "targetonly",
            "hiddenword",
            "hugeword",
            "binword",
            "fenceword",
            "ignoredinsidefence",
            "examplecom",
            "v0210",
        ] {
            assert!(
                term(&glossary, skipped).is_none(),
                "{skipped} must be skipped"
            );
        }
        // Everyday words never become terms, nor does a capital at the
        // start of a sentence.
        assert!(term(&glossary, "tray").is_none());
        assert!(term(&glossary, "keep").is_none());
        assert!(term(&glossary, "built").is_none());
    }

    #[test]
    fn scans_package_json_and_agents() {
        let dir = fixture();
        let glossary = scan_project(&dir.path().join("pass-env"), &ScanLimits::default());
        let pass_env = term(&glossary, "passenv").expect("pass-env");
        assert!(pass_env.sources.contains(&TermSource::ProjectName));
        assert!(pass_env.sources.contains(&TermSource::PackageName));
        // Folder name, package name and productName.
        assert_eq!(pass_env.count, 3);
        assert_eq!(pass_env.term, "pass-env");
        assert!(term(&glossary, "hushkey").is_some());
        assert!(term(&glossary, "github").is_some());
        assert!(term(&glossary, "n8builds").is_some());
        // "Uses" starts a sentence; "env" is too short to count alone.
        assert!(term(&glossary, "uses").is_none());
        assert!(term(&glossary, "env").is_none());
        // The project's name comes first.
        assert_eq!(glossary.terms[0].key, "passenv");
    }

    #[test]
    fn scans_are_deterministic_and_bounded() {
        let dir = fixture();
        let root = dir.path().join("desktop").join("traybay");
        let first = scan_project(&root, &ScanLimits::default());
        let second = scan_project(&root, &ScanLimits::default());
        assert_eq!(first, second);

        let no_source = ScanLimits {
            max_source_files: 0,
            ..ScanLimits::default()
        };
        let glossary = scan_project(&root, &no_source);
        assert!(term(&glossary, "render").is_none());
        assert!(term(&glossary, "traybay").is_some());
    }

    #[test]
    fn identifiers_split_into_words() {
        assert_eq!(
            split_identifier("getHTTPResponse"),
            ["get", "HTTP", "Response"]
        );
        assert_eq!(split_identifier("tray_bay_icon"), ["tray", "bay", "icon"]);
        assert_eq!(split_identifier("TrayBayWindow"), ["Tray", "Bay", "Window"]);
        assert_eq!(split_identifier("n8builds"), ["n8builds"]);
        assert_eq!(split_identifier("__init__"), ["init"]);
    }

    #[test]
    fn name_like_words() {
        for word in ["GitHub", "n8builds", "pass-env", "whisper.cpp", "WebSocket"] {
            assert!(name_like(word), "{word}");
        }
        for word in ["Hello", "plain", "end.", "x-"] {
            assert!(!name_like(word), "{word}");
        }
    }

    #[test]
    fn glossary_merges_projects_with_the_users_words() {
        let dir = fixture();
        let projects: Vec<ProjectGlossary> =
            discover_projects(&[dir.path().to_path_buf()], &ScanLimits::default())
                .iter()
                .map(|root| scan_project(root, &ScanLimits::default()))
                .collect();
        let replacements = vec![TextReplacement {
            from: "nate bills".into(),
            to: "n8builds".into(),
        }];
        let glossary = Glossary::build(
            &projects,
            "My notes mention Scribe, PASS-ENV and Comms Hub.",
            &replacements,
        );

        // In both projects: one term, both projects, the user's spelling.
        let pass_env = glossary.get("passenv").unwrap();
        assert_eq!(pass_env.term, "PASS-ENV");
        assert!(pass_env.projects.contains("pass-env"));
        assert!(pass_env.projects.contains("traybay"));
        assert!(pass_env.is_users_own());

        let n8builds = glossary.get("n8builds").unwrap();
        assert!(n8builds.sources.contains(&TermSource::UserReplacement));
        assert!(glossary.get("commshub").is_some());
        let scribe = glossary.get("scribe").unwrap();
        assert!(scribe.projects.is_empty());
        // Heaviest first.
        assert!(glossary
            .terms
            .windows(2)
            .all(|pair| pair[0].weight >= pair[1].weight));
    }

    #[test]
    fn user_terms_read_lists_and_sentences() {
        assert_eq!(
            user_terms("Scribe, Traybay; n8builds"),
            ["Scribe", "Traybay", "n8builds"]
        );
        assert_eq!(
            user_terms("My notes mention Scribe, Traybay and n8builds."),
            ["Scribe", "Traybay", "n8builds"]
        );
        assert!(user_terms("  ").is_empty());
    }

    #[test]
    fn plausible_terms() {
        assert!(plausible_term("pass-env"));
        assert!(!plausible_term("v0.21.0"));
        assert!(!plausible_term("81659b4c0ffee"));
        assert!(!plausible_term("https://x"));
        assert!(!plausible_term("a"));
        assert!(!plausible_term("123"));
    }
}
