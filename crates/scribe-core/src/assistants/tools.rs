//! The tools (`docs/ASSISTANT-ACCESS.md`, section 3), without the pipe, so
//! they are tested on every system.
//!
//! The key, the levels, the limits and everything an answer says about the
//! history are read under one lock of the database, and each read goes
//! through an [`Access`], which can't see what the assistant may not read.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, Days, FixedOffset, NaiveDate, Offset, SecondsFormat, TimeZone, Utc};
use scribe_assistant_wire::{
    protocol_of, to_line, Access as Off, Call, Request, Response, ToolError, ABOUT,
    MAX_RESPONSE_BYTES, PROTOCOL,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use super::{
    access::{Note, Stop, Ticket},
    activity::{record, Afterwards},
    input::Input,
    store::{Access, Action, Assistant, Count, Entry, Kind, Level, Position, Search},
    suggestions::{Outcome, Proposal, MAX_HEARD, MAX_WRITTEN},
};
use crate::{
    core::Core,
    db::Database,
    diagnostics,
    error::CommandError,
    events::CoreEvent,
    hotkey_uses::{HotkeyUse, HotkeyUseCount},
    hotkeys,
    local_day::today_bounds,
    process_info::{self, ProcessMemory},
    settings::AppSettings,
    sync_history::SyncOutcome,
    text_replace::TextReplacement,
    transcript::TranscriptOrigin,
};

const MAX_WORDS: usize = 200;
const MAX_ENTRIES: u32 = 50;
const DEFAULT_ENTRIES: u32 = 10;
const MAX_NOTE_IDS: usize = 50;
/// Characters of text that `transcript_ids` may copy in all.
const MAX_COPIED: usize = 100_000;
const MAX_NOTE_TEXT: usize = 20_000;
const MAX_TITLE: usize = 100;
const MAX_REPLACEMENTS: usize = 500;
const PROPOSE: &str = "propose_replacements";
const MAX_SUGGESTIONS: usize = 20;
const MAX_REASON: usize = 200;
/// Entries that one suggestion can name.
const MAX_SEEN_IN: usize = 10;

/// Answers one request, when it is `now` on a computer in `zone`.
pub fn answer<Z: TimeZone>(
    core: &Core,
    request: &Request,
    now: DateTime<Utc>,
    zone: Z,
) -> Response {
    answer_while(core, request, now, &zone, &|| true).response
}

/// An answer, and whose it is once its key was found good.
pub(super) struct Answer {
    pub response: Response,
    pub ticket: Option<Ticket>,
}

/// The other end of a connection, for as long as its call runs.
pub(super) trait Caller {
    /// Whether it still waits for the answer.
    fn waits(&self) -> bool;
    /// What ends the connection at once, also in the middle of
    /// [`Self::send`].
    fn hang_up(&self) -> Stop;
    /// Returns when the answer was read, or can't be any more.
    fn send(&self, line: &[u8]);
}

/// Answers a request's line, unless the assistant is disconnected first: then
/// `caller` gets nothing.
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn answer_to<Z: TimeZone>(
    core: &Core,
    line: &[u8],
    now: DateTime<Utc>,
    zone: &Z,
    caller: &dyn Caller,
) {
    let (line, ticket) = answer_line(core, line, now, zone, &|| caller.waits());
    let memory = core.assistants().memory();
    let _writing = match ticket {
        Some(ticket) => match memory.begin_writing(&ticket, caller.hang_up()) {
            Some(writing) => Some(writing),
            None => return,
        },
        None => None,
    };
    caller.send(&line);
}

/// One line of the pipe answered with another.
#[cfg_attr(not(windows), allow(dead_code))]
fn answer_line<Z: TimeZone>(
    core: &Core,
    line: &[u8],
    now: DateTime<Utc>,
    zone: &Z,
    wanted: &dyn Fn() -> bool,
) -> (Vec<u8>, Option<Ticket>) {
    let answer = match protocol_of(line) {
        Some(PROTOCOL) => match serde_json::from_slice::<Request>(line) {
            Ok(request) => answer_while(core, &request, now, zone, wanted),
            Err(_) => unreadable(),
        },
        Some(_) => refused(ToolError::version()),
        None => unreadable(),
    };
    let line = to_line(&answer.response).unwrap_or_default();
    if (1..=MAX_RESPONSE_BYTES).contains(&line.len()) {
        return (line, answer.ticket);
    }
    log::warn!(
        "An answer to an assistant was too long to send ({} bytes)",
        line.len()
    );
    let failed = refused(ToolError::failed()).response;
    (to_line(&failed).unwrap_or_default(), answer.ticket)
}

fn unreadable() -> Answer {
    // Never the line itself: it can hold a key and dictated text.
    log::warn!("An assistant sent a request that Scribe can't read");
    refused(ToolError::failed())
}

pub(super) fn refused(error: ToolError) -> Answer {
    Answer {
        response: Response {
            protocol: PROTOCOL,
            result: Err(error),
        },
        ticket: None,
    }
}

/// [`answer`] for as long as `wanted` says so: a call whose assistant has
/// left stops before its next step, and saves nothing.
pub(super) fn answer_while<Z: TimeZone>(
    core: &Core,
    request: &Request,
    now: DateTime<Utc>,
    zone: &Z,
    wanted: &dyn Fn() -> bool,
) -> Answer {
    let mut ticket = None;
    let mut afterwards = Afterwards::default();
    let result = with_database(
        core,
        request,
        now,
        zone,
        wanted,
        &mut ticket,
        &mut afterwards,
    );
    // The database is free again from here on.
    afterwards.run(core);
    Answer {
        response: Response {
            protocol: PROTOCOL,
            result: result.and_then(|reply| reply.finish(core)),
        },
        ticket,
    }
}

type Fields = Map<String, Value>;

/// What a tool answers.
enum Reply {
    /// All of it.
    Ready(Value),
    /// The start of it, and the rest, which is not in the database.
    Unfinished(Fields, Rest),
}

enum Rest {
    Replacements,
    /// The warnings and errors of this day, or all there are.
    Problems(Option<NaiveDate>),
    Status(Box<AppSettings>),
}

fn with_database<Z: TimeZone>(
    core: &Core,
    request: &Request,
    now: DateTime<Utc>,
    zone: &Z,
    wanted: &dyn Fn() -> bool,
    ticket: &mut Option<Ticket>,
    afterwards: &mut Afterwards,
) -> Result<Reply, ToolError> {
    if request.protocol != PROTOCOL {
        return Err(ToolError::version());
    }
    if request.key.trim().is_empty() {
        return Err(ToolError::no_key());
    }
    let memory = core.assistants().memory();
    // Before the database is locked, because it can read the file.
    let rules = match &request.call {
        Call::Tool { name, .. } if name == PROPOSE => core.replacements().current().rows,
        _ => Vec::new(),
    };
    let db = core.backend().db().map_err(failed)?;
    if !wanted() {
        return Err(ToolError::busy());
    }
    let access = db
        .assistant_access(&request.key, now, zone.clone())
        .map_err(failed)?
        .ok_or_else(ToolError::not_connected)?;
    let assistant = access.assistant();
    *ticket = Some(memory.ticket(&assistant.id));
    if !memory.may_call(&assistant.id, now) {
        return Err(ToolError::too_many());
    }
    if assistant.first_seen_at.is_none() {
        afterwards.event(CoreEvent::AssistantsChanged);
    }
    let (tool, arguments) = match &request.call {
        Call::Hello { .. } => {
            db.assistant_was_seen(&assistant.id, now).map_err(failed)?;
            return Ok(Reply::Ready(json!({})));
        }
        Call::Tool { name, arguments } => (name, arguments),
    };
    db.assistant_was_used(&assistant.id, now).map_err(failed)?;
    if (assistant.dictations, assistant.notes) == (Level::Off, Level::Off) {
        return Err(ToolError::access_off(Off::Scribe));
    }
    let mut call = ToolCall {
        core,
        db: &db,
        access: &access,
        assistant,
        now,
        zone,
        wanted,
        afterwards,
    };
    match tool.as_str() {
        "search_transcripts" => call.search_transcripts(arguments),
        "save_note" => call.save_note(arguments),
        "get_scribe_info" => call.get_scribe_info(arguments),
        PROPOSE => call.propose_replacements(arguments, &rules),
        // The program knows the same tools, unless it is of another version.
        _ => Err(ToolError::version()),
    }
}

/// The reason goes to the log. It never holds what was read or searched for.
fn failed(error: CommandError) -> ToolError {
    log::warn!("An assistant's call failed: {}", error.message);
    ToolError::failed()
}

/// A tool call whose key is good, with the database locked.
struct ToolCall<'a, Z: TimeZone> {
    core: &'a Core,
    db: &'a Database,
    access: &'a Access<'a, Z>,
    assistant: &'a Assistant,
    now: DateTime<Utc>,
    zone: &'a Z,
    wanted: &'a dyn Fn() -> bool,
    afterwards: &'a mut Afterwards,
}

impl<Z: TimeZone> ToolCall<'_, Z> {
    /// How every answer begins. `can_read` comes from the levels alone, never
    /// from what there is to read.
    fn fields(&self) -> Fields {
        let mut fields = Fields::new();
        fields.insert("about".into(), ABOUT.into());
        fields.insert(
            "can_read".into(),
            json!({
                "dictations": self.assistant.dictations.name(),
                "notes": self.assistant.notes.name(),
            }),
        );
        fields
    }

    fn local_day(&self, at: DateTime<Utc>) -> NaiveDate {
        at.with_timezone(self.zone).date_naive()
    }

    /// `at` on the clock of the place the recording was made, else of this
    /// PC.
    fn local(&self, at: DateTime<Utc>, offset_minutes: Option<i32>) -> DateTime<FixedOffset> {
        let offset = offset_minutes
            .and_then(|minutes| FixedOffset::east_opt(minutes.checked_mul(60)?))
            .unwrap_or_else(|| self.zone.offset_from_utc_datetime(&at.naive_utc()).fix());
        at.with_timezone(&offset)
    }

    fn time(&self, at: DateTime<Utc>, offset_minutes: Option<i32>) -> String {
        self.local(at, offset_minutes)
            .to_rfc3339_opts(SecondsFormat::Secs, false)
    }

    fn search_transcripts(&mut self, arguments: &Value) -> Result<Reply, ToolError> {
        const KINDS: [(&str, Kind); 3] = [
            ("spoken", Kind::Spoken),
            ("dictations", Kind::Dictations),
            ("notes", Kind::Notes),
        ];
        let input = Input::new(
            arguments,
            &["words", "from", "to", "kind", "limit", "cursor"],
        )?;
        let words = input.text("words", MAX_WORDS)?.map(str::trim);
        let mut search = Search {
            words: words.filter(|words| !words.is_empty()).map(str::to_string),
            from: input.day("from")?,
            to: input.day("to")?,
            kind: input.one_of("kind", &KINDS)?.unwrap_or_default(),
            limit: input
                .number("limit", 1, MAX_ENTRIES)?
                .unwrap_or(DEFAULT_ENTRIES),
            after: None,
        };
        let cursor = input.text("cursor", usize::MAX)?;
        match search.kind {
            Kind::Dictations if self.assistant.dictations == Level::Off => {
                return Err(ToolError::access_off(Off::Dictations));
            }
            Kind::Notes if self.assistant.notes == Level::Off => {
                return Err(ToolError::access_off(Off::Notes));
            }
            _ => {}
        }
        let filters = filters_of(self.assistant, &search);
        if let Some(cursor) = cursor {
            search.after = Some(Cursor::read(cursor, &filters)?);
        }

        let settings = self.db.get_settings().map_err(failed)?;
        let page = self.access.search(&search).map_err(failed)?;
        self.keep_what_was_read(&page.entries, &settings)?;

        let mut fields = self.fields();
        let history = if settings.history_enabled {
            "on"
        } else {
            "off"
        };
        fields.insert("history".into(), history.into());
        fields.insert("matching".into(), page.matching.into());
        let next = page.next.map(|position| Cursor::write(position, filters));
        fields.insert("next_cursor".into(), next.into());
        let entries = page.entries.iter().map(|entry| self.entry(entry));
        fields.insert("entries".into(), entries.collect());
        Ok(Reply::Ready(fields.into()))
    }

    fn entry(&self, entry: &Entry) -> Value {
        let kind = match (entry.origin, entry.is_note) {
            (Some(TranscriptOrigin::Combined), _) => "combined",
            (_, true) => "note",
            (_, false) => "dictation",
        };
        let time = |at| self.time(at, entry.utc_offset_minutes);
        json!({
            "id": entry.id,
            "kind": kind,
            "saved_by": entry.saved_by,
            "started_at": entry.started_at.map(time),
            "stopped_at": entry.stopped_at.map(time),
            "ready_at": time(entry.created_at),
            "recorded_text": entry.text,
            "continues": entry.continues,
        })
    }

    /// Puts a page in the activity list, before the assistant gets it.
    fn keep_what_was_read(
        &mut self,
        entries: &[Entry],
        settings: &AppSettings,
    ) -> Result<(), ToolError> {
        let mut read = Vec::new();
        for (is_note, action, name) in [
            (false, Action::ReadDictations, "dictations"),
            (true, Action::ReadNotes, "notes"),
        ] {
            let of_kind = entries.iter().filter(|entry| entry.is_note == is_note);
            let days: Vec<NaiveDate> = of_kind
                .map(|entry| self.local_day(entry.created_at))
                .collect();
            if days.is_empty() {
                continue;
            }
            let event = record(
                self.db,
                self.assistant,
                self.now,
                action,
                days.len() as u32,
                days.into_iter().min(),
                None,
            )
            .map_err(failed)?;
            self.afterwards.event(event);
            read.push(name);
        }
        let memory = self.core.assistants().memory();
        if !read.is_empty()
            && memory.begins_to_read(&self.assistant.id, self.now)
            && settings.notifications_enabled
        {
            self.afterwards
                .say_it_reads(self.assistant, &read.join(" and "));
        }
        Ok(())
    }

    fn save_note(&mut self, arguments: &Value) -> Result<Reply, ToolError> {
        let input = Input::new(arguments, &["transcript_ids", "text", "title"])?;
        let ids = input.texts("transcript_ids", 1..=MAX_NOTE_IDS)?;
        let text = input.text("text", MAX_NOTE_TEXT)?;
        let title = input.text("title", MAX_TITLE)?.map(str::trim);
        if title.is_some_and(|title| {
            title.is_empty() || title.contains(|c: char| c.is_control() || is_line_break(c))
        }) {
            return Err(ToolError::bad_input(
                "title",
                "must be one line of text of up to 100 characters",
            ));
        }
        if self.assistant.notes == Level::Off {
            return Err(ToolError::access_off(Off::Notes));
        }
        let body = match (ids, text) {
            (Some(ids), None) => self.copies(&ids)?,
            (None, Some(text)) if text.trim().is_empty() => {
                return Err(ToolError::bad_input("text", "must not be empty"));
            }
            (None, Some(text)) => text.to_string(),
            _ => {
                return Err(ToolError::bad_input(
                    "transcript_ids",
                    "give exactly one of transcript_ids and text",
                ));
            }
        };
        let content = match title {
            Some(title) => format!("{title}\n\n{body}"),
            None => body,
        };

        let memory = self.core.assistants().memory();
        let id = &self.assistant.id;
        let hash: [u8; 32] = Sha256::digest(&content).into();
        // The database is locked, so the same note can't be saved between
        // this question and its answer.
        if let Some(note) = memory.same_note(id, &hash, self.now) {
            return Ok(self.saved(&note, true));
        }
        if !memory.may_save_note(id, self.now) {
            return Err(ToolError::too_many());
        }
        if !(self.wanted)() {
            return Err(ToolError::busy());
        }
        let saved = self
            .access
            .save_note(&content)
            .map_err(failed)?
            .ok_or_else(|| ToolError::access_off(Off::Notes))?;
        let note = Note {
            content: hash,
            id: saved.note.id,
            saved_at: self.now,
            words: saved.note.word_count,
        };
        memory.saved_note(id, note.clone());
        self.afterwards.back_up_at(saved.backup_after);
        // The note is there now, so the assistant must hear of it even if
        // the list fails.
        match record(
            self.db,
            self.assistant,
            self.now,
            Action::SavedNote,
            0,
            None,
            Some(&note.id),
        ) {
            Ok(event) => self.afterwards.event(event),
            Err(error) => log::warn!(
                "A note an assistant saved is not in the activity list: {}",
                error.message
            ),
        }
        // Also when the settings can't be read: a note must not come unseen.
        if self
            .db
            .get_settings()
            .map_or(true, |settings| settings.notifications_enabled)
        {
            self.afterwards.say_it_saved_a_note(self.assistant);
        }
        Ok(self.saved(&note, false))
    }

    fn saved(&self, note: &Note, already_saved: bool) -> Reply {
        let mut fields = self.fields();
        fields.insert("note_id".into(), note.id.clone().into());
        fields.insert("saved_at".into(), self.time(note.saved_at, None).into());
        fields.insert("words".into(), note.words.into());
        fields.insert("already_saved".into(), already_saved.into());
        fields.insert(
            "message".into(),
            "Saved in Scribe. The user can undo it there.".into(),
        );
        Reply::Ready(fields.into())
    }

    /// Exact copies of the entries with these ids, oldest first, each under
    /// its local date and time.
    fn copies(&self, ids: &[&str]) -> Result<String, ToolError> {
        let mut entries = Vec::with_capacity(ids.len());
        let mut unreadable = Vec::new();
        for id in ids {
            match self.access.entry(id).map_err(failed)? {
                Some(entry) => entries.push(entry),
                None => unreadable.push(*id),
            }
        }
        if !unreadable.is_empty() {
            return Err(ToolError::not_found(&unreadable));
        }
        let characters: usize = entries.iter().map(|entry| entry.text.chars().count()).sum();
        if characters > MAX_COPIED {
            return Err(ToolError::bad_input(
                "transcript_ids",
                "too much text, the limit is 100,000 characters in all",
            ));
        }
        entries.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        let copies: Vec<String> = entries
            .iter()
            .map(|entry| {
                let began = entry.started_at.unwrap_or(entry.created_at);
                let began = self.local(began, entry.utc_offset_minutes);
                format!("{}\n{}", began.format("%Y-%m-%d %H:%M"), entry.text)
            })
            .collect();
        Ok(copies.join("\n\n"))
    }

    /// Suggests replacements to the user. The answer never says how many
    /// dictations one would change, nor anything else of the history.
    fn propose_replacements(
        &mut self,
        arguments: &Value,
        rules: &[TextReplacement],
    ) -> Result<Reply, ToolError> {
        let input = Input::new(arguments, &["suggestions"])?;
        let given = input.objects(
            "suggestions",
            &["heard", "written", "reason", "transcript_ids"],
            MAX_SUGGESTIONS,
        )?;
        let mut proposals = Vec::with_capacity(given.len());
        for one in &given {
            let reason = one.required_text("reason", MAX_REASON)?;
            if reason.trim().is_empty() {
                return Err(one.bad("reason", "must not be empty"));
            }
            proposals.push(Proposal {
                heard: one.required_text("heard", MAX_HEARD)?,
                written: one.required_text("written", MAX_WRITTEN)?,
                reason,
                transcript_ids: one
                    .texts("transcript_ids", 0..=MAX_SEEN_IN)?
                    .unwrap_or_default(),
            });
        }
        let mut unreadable = Vec::new();
        for id in proposals.iter().flat_map(|one| &one.transcript_ids) {
            if !unreadable.contains(id) && self.access.entry(id).map_err(failed)?.is_none() {
                unreadable.push(*id);
            }
        }
        if !unreadable.is_empty() {
            return Err(ToolError::not_found(&unreadable));
        }
        if !(self.wanted)() {
            return Err(ToolError::busy());
        }

        let sql = |error| failed(CommandError::database(error));
        let saving = self.db.conn.unchecked_transaction().map_err(sql)?;
        let mut results = Vec::with_capacity(proposals.len());
        let mut new = 0;
        for proposal in &proposals {
            let (outcome, is_new) = self
                .db
                .propose(
                    self.assistant,
                    self.sees_everything(),
                    proposal,
                    rules,
                    self.now,
                )
                .map_err(failed)?;
            new += u32::from(is_new);
            let mut result = json!({ "heard": proposal.heard, "result": outcome.name() });
            if let Outcome::Refused(why) = outcome {
                result["why"] = why.into();
            }
            results.push(result);
        }
        if new > 0 {
            let event = record(
                self.db,
                self.assistant,
                self.now,
                Action::Suggested,
                new,
                None,
                None,
            )
            .map_err(failed)?;
            let waiting = self.db.waiting_suggestions(None).map_err(failed)?;
            saving.commit().map_err(sql)?;
            self.afterwards.event(event);
            self.afterwards
                .event(CoreEvent::SuggestionsChanged { waiting });
            // Also when the settings can't be read, as for a note.
            if self
                .db
                .get_settings()
                .map_or(true, |settings| settings.notifications_enabled)
            {
                self.afterwards.say_it_suggested(self.assistant, new);
            }
        }
        let mut fields = self.fields();
        fields.insert("suggestions".into(), results.into());
        fields.insert(
            "message".into(),
            "The user can review this in Scribe, under Words.".into(),
        );
        Ok(Reply::Ready(fields.into()))
    }

    /// Whether it may read all dictations and all notes. What can be about
    /// either is told in full only then.
    fn sees_everything(&self) -> bool {
        (self.assistant.dictations, self.assistant.notes) == (Level::Everything, Level::Everything)
    }

    fn get_scribe_info(&self, arguments: &Value) -> Result<Reply, ToolError> {
        #[derive(Clone, Copy)]
        enum Subject {
            Words,
            Stats,
            Problems,
            Status,
            Backup,
        }
        const SUBJECTS: [(&str, Subject); 5] = [
            ("words", Subject::Words),
            ("stats", Subject::Stats),
            ("problems", Subject::Problems),
            ("status", Subject::Status),
            ("backup", Subject::Backup),
        ];
        let input = Input::new(arguments, &["subject"])?;
        let subject = input.required_one_of("subject", &SUBJECTS)?;
        let mut fields = self.fields();
        if let Some(name) = arguments.get("subject") {
            fields.insert("subject".into(), name.clone());
        }
        // Problems and backups can be of dictations and of notes, so an
        // assistant sees more than today's only when it may read all of both.
        let everything = self.sees_everything();
        match subject {
            Subject::Words => {
                let settings = self.db.get_settings().map_err(failed)?;
                fields.insert("custom_words".into(), settings.vocabulary_prompt.into());
                Ok(Reply::Unfinished(fields, Rest::Replacements))
            }
            Subject::Stats => {
                self.stats(&mut fields)?;
                Ok(Reply::Ready(fields.into()))
            }
            Subject::Problems => {
                let day = (!everything).then(|| self.local_day(self.now));
                Ok(Reply::Unfinished(fields, Rest::Problems(day)))
            }
            Subject::Status => {
                let settings = self.db.get_settings().map_err(failed)?;
                Ok(Reply::Unfinished(fields, Rest::Status(Box::new(settings))))
            }
            Subject::Backup => {
                self.backup(everything, &mut fields)?;
                Ok(Reply::Ready(fields.into()))
            }
        }
    }

    fn stats(&self, fields: &mut Fields) -> Result<(), ToolError> {
        let stats = self
            .access
            .stats()
            .map_err(failed)?
            .ok_or_else(|| ToolError::access_off(Off::Dictations))?;
        let today = self.local_day(self.now);
        let everything = self.assistant.dictations == Level::Everything;
        let first = if everything { NaiveDate::MIN } else { today };
        let mut uses = self.db.hotkey_uses(first).map_err(failed)?;
        if self.assistant.notes == Level::Off {
            // How often a note was taken or pasted is about notes.
            uses.days.retain(|used| {
                !matches!(
                    used.action,
                    HotkeyUse::NoteDictation | HotkeyUse::PasteLastNote
                )
            });
        }
        let span = |count: Count, days: &dyn Fn(&HotkeyUseCount) -> bool| {
            json!({
                "words": count.words,
                "dictations": count.dictations,
                "hotkey_uses": sum_of_uses(uses.days.iter().filter(|used| days(used))),
            })
        };
        fields.insert(
            "today".into(),
            span(stats.today, &|used| used.date == today),
        );
        if let Some(count) = stats.last_7_days {
            let first = today.checked_sub_days(Days::new(6)).unwrap_or(today);
            fields.insert(
                "last_7_days".into(),
                span(count, &|used| used.date >= first),
            );
        }
        if let Some(count) = stats.all_time {
            fields.insert("all_time".into(), span(count, &|_| true));
            // The day Scribe began to count is itself older than today.
            let since = uses.counted_since.map(|at| self.time(at, None));
            fields.insert("hotkey_uses_counted_since".into(), since.into());
        }
        Ok(())
    }

    fn backup(&self, everything: bool, fields: &mut Fields) -> Result<(), ToolError> {
        let last = self.db.get_github_sync_activity().map_err(failed)?;
        let worked = self
            .db
            .get_last_successful_github_sync()
            .map_err(failed)?
            // One made before Scribe kept the last success by itself.
            .or_else(|| {
                last.clone()
                    .filter(|last| last.outcome == SyncOutcome::Success)
            })
            .map(|worked| worked.completed_at);
        if !everything {
            let (from, to) = today_bounds(self.now, self.zone);
            let today = worked.is_some_and(|at| (from..to).contains(&at));
            fields.insert("succeeded_today".into(), today.into());
            return Ok(());
        }
        let settings = self.db.get_settings().map_err(failed)?;
        fields.insert("on".into(), settings.github_sync_enabled.into());
        fields.insert(
            "last_attempt".into(),
            last.as_ref()
                .map(|last| self.time(last.completed_at, None))
                .into(),
        );
        fields.insert(
            "last_attempt_succeeded".into(),
            last.map(|last| last.outcome == SyncOutcome::Success).into(),
        );
        fields.insert(
            "last_success".into(),
            worked.map(|at| self.time(at, None)).into(),
        );
        Ok(())
    }
}

/// Unicode's own line and paragraph breaks, which are not control characters.
fn is_line_break(c: char) -> bool {
    matches!(c, '\u{2028}' | '\u{2029}')
}

fn sum_of_uses<'a>(uses: impl Iterator<Item = &'a HotkeyUseCount>) -> Value {
    let mut sum = Fields::new();
    for used in uses {
        let Ok(Value::String(name)) = serde_json::to_value(used.action) else {
            continue;
        };
        let before = sum.get(&name).and_then(Value::as_u64).unwrap_or(0);
        sum.insert(name, (before + u64::from(used.uses)).into());
    }
    sum.into()
}

impl Reply {
    /// The whole answer, with what is not in the database.
    fn finish(self, core: &Core) -> Result<Value, ToolError> {
        let (mut fields, rest) = match self {
            Self::Ready(answer) => return Ok(answer),
            Self::Unfinished(fields, rest) => (fields, rest),
        };
        match rest {
            Rest::Replacements => {
                let rows = core.replacements().current().rows;
                let shown = rows.iter().take(MAX_REPLACEMENTS);
                let shown = shown.map(|row| json!({"heard": row.from, "written": row.to}));
                fields.insert("replacements".into(), shown.collect());
                fields.insert("total".into(), rows.len().into());
            }
            Rest::Problems(day) => {
                let problems = diagnostics::problems(core.host().as_ref(), day);
                fields.insert("problems".into(), problems.into());
            }
            Rest::Status(settings) => status(core, &settings, &mut fields)?,
        }
        Ok(fields.into())
    }
}

fn status(core: &Core, settings: &AppSettings, fields: &mut Fields) -> Result<(), ToolError> {
    let engine = core.warm_transcriber().status();
    let scribe = std::process::id();
    let own = process_info::memory(scribe).map(|memory| ProcessMemory {
        gpu_bytes: process_info::gpu_memory_bytes(scribe),
        ..memory
    });
    let hotkeys = hotkeys::status(core, &settings.hotkeys).map_err(failed)?;
    // One that is off on purpose doesn't fail to work.
    let hotkeys = hotkeys
        .bindings
        .iter()
        .filter(|binding| binding.disabled_reason.is_none())
        .map(|binding| json!({"hotkey": binding.action.event_name(), "works": binding.registered}));
    fields.insert("version".into(), core.host().app_version().into());
    fields.insert(
        "model".into(),
        json!({
            "name": engine.model_name,
            "state": engine.state,
            "memory": engine.memory.map(memory_of),
        }),
    );
    fields.insert("scribe_memory".into(), own.map(memory_of).into());
    fields.insert("hotkeys".into(), hotkeys.collect());
    Ok(())
}

fn memory_of(memory: ProcessMemory) -> Value {
    json!({"memory_bytes": memory.ram_bytes, "graphics_memory_bytes": memory.gpu_bytes})
}

/// `next_cursor`: where a page ended and what was searched for. It holds no
/// permission: each page is read with the levels of its own moment.
#[derive(Serialize, Deserialize)]
struct Cursor {
    v: u32,
    /// The last entry's time, as stored, and its id.
    t: String,
    i: String,
    /// How many of its characters were given, when that was not all of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    c: Option<usize>,
    /// The hash of the filters.
    f: String,
}

impl Cursor {
    const VERSION: u32 = 1;

    fn write(position: Position, filters: String) -> Value {
        let cursor = Self {
            v: Self::VERSION,
            t: position.created_at,
            i: position.id,
            c: position.characters,
            f: filters,
        };
        let json = serde_json::to_vec(&cursor).unwrap_or_default();
        URL_SAFE_NO_PAD.encode(json).into()
    }

    fn read(text: &str, filters: &str) -> Result<Position, ToolError> {
        URL_SAFE_NO_PAD
            .decode(text)
            .ok()
            .and_then(|json| serde_json::from_slice::<Self>(&json).ok())
            .filter(|cursor| cursor.v == Self::VERSION && cursor.f == filters)
            .map(|cursor| Position {
                created_at: cursor.t,
                id: cursor.i,
                characters: cursor.c,
            })
            .ok_or_else(ToolError::bad_cursor)
    }
}

/// A hash of what is searched for and by whom. The page's length is not part
/// of it.
fn filters_of(assistant: &Assistant, search: &Search) -> String {
    let filters = json!([
        assistant.id,
        search.words,
        search.from,
        search.to,
        format!("{:?}", search.kind),
    ]);
    let hash = Sha256::digest(filters.to_string());
    URL_SAFE_NO_PAD.encode(&hash[..12])
}
