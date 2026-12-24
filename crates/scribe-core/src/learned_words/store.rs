//! The learned rules in the app's database (table `learned_rules`, added by
//! `migrations/005_learned_words.sql`), and the transcripts the engine
//! learns from.
//!
//! A rule is identified by its scope, its `from` (any case, spaces
//! collapsed: [`rule_key`]) and its `to`. Suggesting a rule that is already
//! stored, in any state, returns the stored one untouched: that is how a
//! dismissed rule never comes back and an off rule stays off.

use chrono::{DateTime, Utc};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::rules::{rule_key, LearnedRule, NewRule, RuleEvent, RuleScope, RuleState};
use crate::db::Database;
use crate::error::CommandError;

const RULE_COLUMNS: &str = "id, from_text, to_text, scope, whole_word, case_preserving, state, \
                            hits, accepts, undos, score, created_at, updated_at";

/// A transcript the user edited: what was dictated and what it says now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditedTranscript {
    pub id: String,
    pub original_text: String,
    pub text: String,
}

fn parse_date(value: String) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(&value)
        .map(|date| date.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now())
}

fn rule_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<LearnedRule> {
    let state: String = row.get(6)?;
    Ok(LearnedRule {
        id: row.get(0)?,
        from: row.get(1)?,
        to: row.get(2)?,
        scope: RuleScope::from_column(&row.get::<_, String>(3)?),
        whole_word: row.get(4)?,
        case_preserving: row.get(5)?,
        // A state this build does not know (a newer Scribe wrote it) is
        // treated as off: never applied, never offered.
        state: RuleState::parse(&state).unwrap_or(RuleState::Off),
        hits: row.get(7)?,
        accepts: row.get(8)?,
        undos: row.get(9)?,
        score: row.get::<_, Option<f64>>(10)?.map(|score| score as f32),
        created_at: parse_date(row.get(11)?),
        updated_at: parse_date(row.get(12)?),
    })
}

fn invalid_rule(message: &str) -> CommandError {
    CommandError::new("invalid_learned_rule", message)
}

fn rule_not_found(id: i64) -> CommandError {
    CommandError::new(
        "learned_rule_not_found",
        format!("Learned rule {id} was not found."),
    )
}

impl Database {
    /// Stores `rule` as a suggestion, or returns the stored rule with the
    /// same scope, `from` and `to`, in whatever state it is.
    pub fn suggest_learned_rule(&self, rule: &NewRule) -> Result<LearnedRule, CommandError> {
        let from = rule.from.trim();
        let to = rule.to.trim();
        if from.is_empty() || to.is_empty() {
            return Err(invalid_rule("A learned rule needs both words."));
        }
        if from == to {
            return Err(invalid_rule("A learned rule must change the text."));
        }
        let key = rule_key(from);
        let now = Utc::now().to_rfc3339();
        let conn = self.connection();
        conn.execute(
            "INSERT INTO learned_rules (
                from_text, from_key, to_text, scope, whole_word, case_preserving,
                state, score, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)
             ON CONFLICT(scope, from_key, to_text) DO NOTHING",
            params![
                from,
                key,
                to,
                rule.scope.as_column(),
                rule.whole_word,
                rule.case_preserving,
                RuleState::Suggested.as_str(),
                rule.score.map(f64::from),
                now,
            ],
        )
        .map_err(CommandError::database)?;
        conn.query_row(
            &format!(
                "SELECT {RULE_COLUMNS} FROM learned_rules
                 WHERE scope = ?1 AND from_key = ?2 AND to_text = ?3"
            ),
            params![rule.scope.as_column(), key, to],
            rule_from_row,
        )
        .map_err(CommandError::database)
    }

    pub fn learned_rule(&self, id: i64) -> Result<Option<LearnedRule>, CommandError> {
        self.connection()
            .query_row(
                &format!("SELECT {RULE_COLUMNS} FROM learned_rules WHERE id = ?1"),
                [id],
                rule_from_row,
            )
            .optional()
            .map_err(CommandError::database)
    }

    /// Every stored rule, or those in `state`, oldest first.
    pub fn learned_rules(
        &self,
        state: Option<RuleState>,
    ) -> Result<Vec<LearnedRule>, CommandError> {
        let conn = self.connection();
        let mut statement = conn
            .prepare(&format!(
                "SELECT {RULE_COLUMNS} FROM learned_rules
                 WHERE ?1 IS NULL OR state = ?1
                 ORDER BY id"
            ))
            .map_err(CommandError::database)?;
        let rows = statement
            .query_map([state.map(RuleState::as_str)], rule_from_row)
            .map_err(CommandError::database)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(CommandError::database)
    }

    /// The active rules that apply while `project` is active: the global
    /// ones and that project's, the project's first (they are the more
    /// specific), then oldest first.
    pub fn active_learned_rules(
        &self,
        project: Option<&str>,
    ) -> Result<Vec<LearnedRule>, CommandError> {
        let mut rules: Vec<LearnedRule> = self
            .learned_rules(Some(RuleState::Active))?
            .into_iter()
            .filter(|rule| rule.scope.applies_to(project))
            .collect();
        rules.sort_by_key(|rule| (rule.scope == RuleScope::Global, rule.id));
        Ok(rules)
    }

    /// Records what happened to a rule ([`LearnedRule::apply_event`]) and
    /// returns it as stored now.
    pub fn record_learned_rule_event(
        &self,
        id: i64,
        event: RuleEvent,
    ) -> Result<LearnedRule, CommandError> {
        let conn = self.connection();
        let transaction = conn
            .unchecked_transaction()
            .map_err(CommandError::database)?;
        let mut rule = transaction
            .query_row(
                &format!("SELECT {RULE_COLUMNS} FROM learned_rules WHERE id = ?1"),
                [id],
                rule_from_row,
            )
            .optional()
            .map_err(CommandError::database)?
            .ok_or_else(|| rule_not_found(id))?;
        if rule.apply_event(event) {
            rule.updated_at = Utc::now();
            transaction
                .execute(
                    "UPDATE learned_rules
                     SET state = ?2, hits = ?3, accepts = ?4, undos = ?5, updated_at = ?6
                     WHERE id = ?1",
                    params![
                        id,
                        rule.state.as_str(),
                        rule.hits,
                        rule.accepts,
                        rule.undos,
                        rule.updated_at.to_rfc3339(),
                    ],
                )
                .map_err(CommandError::database)?;
        }
        transaction.commit().map_err(CommandError::database)?;
        Ok(rule)
    }

    /// The newest `limit` transcripts and notes as `(id, text)`, for
    /// [`replay()`](super::replay()).
    pub fn replay_corpus(&self, limit: u32) -> Result<Vec<(String, String)>, CommandError> {
        let conn = self.connection();
        let mut statement = conn
            .prepare("SELECT id, text FROM transcripts ORDER BY created_at DESC LIMIT ?1")
            .map_err(CommandError::database)?;
        let rows = statement
            .query_map([limit], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(CommandError::database)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(CommandError::database)
    }

    /// The newest `limit` transcripts the user edited, with what was
    /// dictated: the corrections the engine learns from.
    pub fn edited_transcripts(&self, limit: u32) -> Result<Vec<EditedTranscript>, CommandError> {
        let conn = self.connection();
        let mut statement = conn
            .prepare(
                "SELECT id, original_text, text FROM transcripts
                 WHERE original_text IS NOT NULL
                 ORDER BY created_at DESC LIMIT ?1",
            )
            .map_err(CommandError::database)?;
        let rows = statement
            .query_map([limit], |row| {
                Ok(EditedTranscript {
                    id: row.get(0)?,
                    original_text: row.get(1)?,
                    text: row.get(2)?,
                })
            })
            .map_err(CommandError::database)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(CommandError::database)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::learned_words::replay::{replay, ReplayPolicy, ReplayVerdict};
    use crate::transcript::Transcript;

    fn db() -> Database {
        Database::in_memory().unwrap()
    }

    fn save(db: &Database, text: &str) -> Transcript {
        let transcript = Transcript::new_last_buffer(text, None, None, None).unwrap();
        db.save_last_transcript(&transcript).unwrap();
        transcript
    }

    #[test]
    fn suggesting_stores_once_and_dismissed_never_returns() {
        let db = db();
        let scope = RuleScope::Project("pass-env".into());
        let mut new = NewRule::new("pass end", "pass-env", scope.clone());
        new.score = Some(0.82);
        let rule = db.suggest_learned_rule(&new).unwrap();
        assert_eq!(rule.state, RuleState::Suggested);
        assert_eq!(rule.scope, scope);
        assert!(rule.whole_word && rule.case_preserving);
        assert!((rule.score.unwrap() - 0.82).abs() < 1e-6);

        // The same rule (any case, any spacing) is the same row.
        let again = db
            .suggest_learned_rule(&NewRule::new("Pass  End", "pass-env", scope.clone()))
            .unwrap();
        assert_eq!(again.id, rule.id);
        assert_eq!(again.from, "pass end");

        let dismissed = db
            .record_learned_rule_event(rule.id, RuleEvent::Dismiss)
            .unwrap();
        assert_eq!(dismissed.state, RuleState::Dismissed);
        let suggested_again = db.suggest_learned_rule(&new).unwrap();
        assert_eq!(suggested_again.id, rule.id);
        assert_eq!(suggested_again.state, RuleState::Dismissed);
        assert_eq!(db.learned_rules(None).unwrap().len(), 1);

        // Another scope or another `to` is another rule.
        let global = db
            .suggest_learned_rule(&NewRule::new("pass end", "pass-env", RuleScope::Global))
            .unwrap();
        assert_ne!(global.id, rule.id);
        assert_eq!(db.learned_rules(None).unwrap().len(), 2);
        assert_eq!(
            db.learned_rules(Some(RuleState::Suggested)).unwrap().len(),
            1
        );
    }

    #[test]
    fn events_move_a_rule_through_its_states_and_persist() {
        let db = db();
        let rule = db
            .suggest_learned_rule(&NewRule::new("tray bay", "Traybay", RuleScope::Global))
            .unwrap();
        db.record_learned_rule_event(rule.id, RuleEvent::Accept)
            .unwrap();
        for _ in 0..3 {
            db.record_learned_rule_event(rule.id, RuleEvent::Hit)
                .unwrap();
        }
        db.record_learned_rule_event(rule.id, RuleEvent::Undo)
            .unwrap();
        let stored = db.learned_rule(rule.id).unwrap().unwrap();
        assert_eq!(
            (stored.state, stored.hits, stored.accepts, stored.undos),
            (RuleState::Active, 3, 1, 1)
        );
        assert!(stored.updated_at >= stored.created_at);

        let off = db
            .record_learned_rule_event(rule.id, RuleEvent::Undo)
            .unwrap();
        assert_eq!((off.state, off.undos), (RuleState::Off, 2));
        assert!(db.active_learned_rules(None).unwrap().is_empty());
        // Suggesting it again leaves it off.
        let again = db
            .suggest_learned_rule(&NewRule::new("tray bay", "Traybay", RuleScope::Global))
            .unwrap();
        assert_eq!(again.state, RuleState::Off);

        let on = db
            .record_learned_rule_event(rule.id, RuleEvent::Activate)
            .unwrap();
        assert_eq!((on.state, on.undos), (RuleState::Active, 0));

        assert!(db.record_learned_rule_event(999, RuleEvent::Hit).is_err());
        assert!(db.learned_rule(999).unwrap().is_none());
    }

    #[test]
    fn active_rules_follow_the_project() {
        let db = db();
        let global = db
            .suggest_learned_rule(&NewRule::new("nate bills", "n8builds", RuleScope::Global))
            .unwrap();
        let project = db
            .suggest_learned_rule(&NewRule::new(
                "pass end",
                "pass-env",
                RuleScope::Project("pass-env".into()),
            ))
            .unwrap();
        let _suggested = db
            .suggest_learned_rule(&NewRule::new("tray bay", "Traybay", RuleScope::Global))
            .unwrap();
        for id in [global.id, project.id] {
            db.record_learned_rule_event(id, RuleEvent::Accept).unwrap();
        }

        let ids = |rules: Vec<LearnedRule>| rules.iter().map(|rule| rule.id).collect::<Vec<_>>();
        assert_eq!(ids(db.active_learned_rules(None).unwrap()), [global.id]);
        assert_eq!(
            ids(db.active_learned_rules(Some("pass-env")).unwrap()),
            [project.id, global.id]
        );
        assert_eq!(
            ids(db.active_learned_rules(Some("other")).unwrap()),
            [global.id]
        );
    }

    #[test]
    fn rules_must_change_something() {
        let db = db();
        assert!(db
            .suggest_learned_rule(&NewRule::new(" ", "x", RuleScope::Global))
            .is_err());
        assert!(db
            .suggest_learned_rule(&NewRule::new("x", "", RuleScope::Global))
            .is_err());
        assert!(db
            .suggest_learned_rule(&NewRule::new("same", "same", RuleScope::Global))
            .is_err());
        // A case fix is a change.
        assert!(db
            .suggest_learned_rule(&NewRule::new("traybay", "Traybay", RuleScope::Global))
            .is_ok());
    }

    #[test]
    fn edits_and_history_feed_replay() {
        let db = db();
        let edited = save(&db, "run pass end first");
        save(&db, "the end of the road");
        save(&db, "pass end again");
        db.update_transcript(&edited.id, "run pass-env first")
            .unwrap();

        let edits = db.edited_transcripts(10).unwrap();
        assert_eq!(
            edits,
            vec![EditedTranscript {
                id: edited.id.clone(),
                original_text: "run pass end first".into(),
                text: "run pass-env first".into(),
            }]
        );

        let corpus = db.replay_corpus(100).unwrap();
        assert_eq!(corpus.len(), 3);
        let report = replay(
            "pass end",
            "pass-env",
            true,
            true,
            corpus.iter().map(|(id, text)| (id.as_str(), text.as_str())),
        );
        // The edited one already says pass-env; the other still has it.
        assert_eq!(report.changed.len(), 1);
        assert_eq!(
            report.verdict(1, &ReplayPolicy::default()),
            ReplayVerdict::Accept
        );
        assert_eq!(db.replay_corpus(1).unwrap().len(), 1);
    }

    #[test]
    fn an_unknown_state_reads_as_off() {
        let db = db();
        let rule = db
            .suggest_learned_rule(&NewRule::new("a b", "ab", RuleScope::Global))
            .unwrap();
        db.connection()
            .execute(
                "UPDATE learned_rules SET state = 'paused' WHERE id = ?1",
                [rule.id],
            )
            .unwrap();
        assert_eq!(
            db.learned_rule(rule.id).unwrap().unwrap().state,
            RuleState::Off
        );
    }
}
