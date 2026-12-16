//! A learned rule: "when the transcript says `from`, write `to`", with how
//! sure Scribe is of it.
//!
//! A rule starts **suggested**. The user accepting it makes it **active**
//! (only active rules rewrite dictation); dismissing it makes it
//! **dismissed**, and a dismissed rule never comes back: suggesting the
//! same rule again finds the dismissed one and leaves it alone. Every time
//! an active rule rewrites a dictation is a **hit**; the user keeping the
//! result is an **accept**, undoing it an **undo**, and the second undo
//! turns the rule **off**. Only the user turns a rule back on
//! ([`RuleEvent::Activate`]), which starts its undos again from zero.
//!
//! [`LearnedRule::apply`] rewrites text the way an active rule does: whole
//! words only (unless the rule says otherwise), any case, keeping the case
//! the speaker's sentence had.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Undos that turn a rule off.
pub const UNDOS_TO_TURN_OFF: u32 = 2;

/// Where a rule applies.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "project")]
pub enum RuleScope {
    /// Every dictation.
    Global,
    /// Dictations for one project, by [`super::ProjectGlossary::name`].
    Project(String),
}

impl RuleScope {
    /// The value stored in the database's `scope` column: empty for global.
    pub fn as_column(&self) -> &str {
        match self {
            RuleScope::Global => "",
            RuleScope::Project(name) => name,
        }
    }

    pub fn from_column(value: &str) -> Self {
        if value.is_empty() {
            RuleScope::Global
        } else {
            RuleScope::Project(value.to_string())
        }
    }

    /// Whether a rule with this scope applies while `project` is active.
    pub fn applies_to(&self, project: Option<&str>) -> bool {
        match self {
            RuleScope::Global => true,
            RuleScope::Project(name) => project == Some(name.as_str()),
        }
    }
}

/// Where a rule is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RuleState {
    /// Offered to the user, not applied.
    Suggested,
    /// Applied to dictation.
    Active,
    /// Turned down by the user; never offered again.
    Dismissed,
    /// Undone twice (or turned off by the user); not applied.
    Off,
}

impl RuleState {
    pub fn as_str(self) -> &'static str {
        match self {
            RuleState::Suggested => "suggested",
            RuleState::Active => "active",
            RuleState::Dismissed => "dismissed",
            RuleState::Off => "off",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "suggested" => RuleState::Suggested,
            "active" => RuleState::Active,
            "dismissed" => RuleState::Dismissed,
            "off" => RuleState::Off,
            _ => return None,
        })
    }
}

/// What happened to a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RuleEvent {
    /// The user accepted the suggestion, or kept a dictation the rule
    /// rewrote. A suggested rule becomes active.
    Accept,
    /// The user turned the suggestion down. Final for a suggested rule; an
    /// active one is turned off instead.
    Dismiss,
    /// The rule rewrote a dictation (active rules only).
    Hit,
    /// The user undid what the rule wrote. The second undo turns it off.
    Undo,
    /// The user turned the rule on by hand, from any state.
    Activate,
    /// The user turned the rule off by hand.
    TurnOff,
}

/// A rule to suggest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewRule {
    pub from: String,
    pub to: String,
    pub scope: RuleScope,
    pub whole_word: bool,
    pub case_preserving: bool,
    /// The near-miss score that suggested it, if any.
    pub score: Option<f32>,
}

impl NewRule {
    /// A whole-word, case-preserving rule.
    pub fn new(from: &str, to: &str, scope: RuleScope) -> Self {
        Self {
            from: from.trim().to_string(),
            to: to.trim().to_string(),
            scope,
            whole_word: true,
            case_preserving: true,
            score: None,
        }
    }
}

/// A rule as stored, with its counts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LearnedRule {
    pub id: i64,
    pub from: String,
    pub to: String,
    pub scope: RuleScope,
    pub whole_word: bool,
    pub case_preserving: bool,
    pub state: RuleState,
    pub hits: u32,
    pub accepts: u32,
    pub undos: u32,
    pub score: Option<f32>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// The form a rule's `from` is looked up by: lower case, runs of spaces as
/// one. Two rules with the same scope, key and `to` are the same rule.
pub fn rule_key(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

impl LearnedRule {
    /// Applies `event` and reports whether anything changed. Counts change
    /// only where the event means something for the state: a hit counts
    /// only on an active rule, an undo only on an active one.
    pub fn apply_event(&mut self, event: RuleEvent) -> bool {
        let before = (self.state, self.hits, self.accepts, self.undos);
        match (event, self.state) {
            (RuleEvent::Accept, RuleState::Suggested) => {
                self.accepts += 1;
                self.state = RuleState::Active;
            }
            (RuleEvent::Accept, RuleState::Active) => self.accepts += 1,
            (RuleEvent::Accept, RuleState::Dismissed | RuleState::Off) => {}
            (RuleEvent::Dismiss, RuleState::Suggested) => self.state = RuleState::Dismissed,
            (RuleEvent::Dismiss, RuleState::Active) => self.state = RuleState::Off,
            (RuleEvent::Dismiss, RuleState::Dismissed | RuleState::Off) => {}
            (RuleEvent::Hit, RuleState::Active) => self.hits += 1,
            (RuleEvent::Hit, _) => {}
            (RuleEvent::Undo, RuleState::Active) => {
                self.undos += 1;
                if self.undos >= UNDOS_TO_TURN_OFF {
                    self.state = RuleState::Off;
                }
            }
            (RuleEvent::Undo, _) => {}
            (RuleEvent::Activate, _) => {
                self.state = RuleState::Active;
                self.undos = 0;
            }
            (RuleEvent::TurnOff, RuleState::Active | RuleState::Suggested) => {
                self.state = RuleState::Off;
            }
            (RuleEvent::TurnOff, _) => {}
        }
        before != (self.state, self.hits, self.accepts, self.undos)
    }

    /// How sure Scribe is of the rule, 0 to 1: accepts for, undos against
    /// (each weighing three accepts), starting from an even 0.5.
    pub fn confidence(&self) -> f32 {
        let accepts = self.accepts as f32;
        let undos = self.undos as f32;
        (accepts + 1.0) / (accepts + 3.0 * undos + 2.0)
    }

    /// `text` as this rule rewrites it, and how many places it rewrote.
    /// Applies whatever the rule's state; callers apply only active rules.
    pub fn apply(&self, text: &str) -> (String, usize) {
        apply_rule(
            text,
            &self.from,
            &self.to,
            self.whole_word,
            self.case_preserving,
        )
    }
}

/// Rewrites every match of `from` in `text` as `to`. `from` matches in any
/// case, with any run of spaces where it has one; with `whole_word` only
/// where neither neighbor is a letter or digit. With `case_preserving`, a
/// match written all in capitals gets `to` in capitals, and one starting
/// with a capital (a sentence start) gets `to` with its first letter
/// capitalized; otherwise `to` is written as given.
pub fn apply_rule(
    text: &str,
    from: &str,
    to: &str,
    whole_word: bool,
    case_preserving: bool,
) -> (String, usize) {
    let pattern: Vec<char> = rule_key(from).chars().collect();
    if pattern.is_empty() {
        return (text.to_string(), 0);
    }
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = String::with_capacity(text.len());
    let mut hits = 0;
    let mut i = 0;
    while i < chars.len() {
        if let Some(end) = match_at(&chars, i, &pattern) {
            let before_ok = !whole_word || i == 0 || !chars[i - 1].1.is_alphanumeric();
            let after_ok = !whole_word || end >= chars.len() || !chars[end].1.is_alphanumeric();
            if before_ok && after_ok {
                let start_byte = chars[i].0;
                let end_byte = chars.get(end).map_or(text.len(), |(at, _)| *at);
                let matched = &text[start_byte..end_byte];
                if case_preserving {
                    out.push_str(&match_case(matched, to));
                } else {
                    out.push_str(to);
                }
                hits += 1;
                i = end;
                continue;
            }
        }
        out.push(chars[i].1);
        i += 1;
    }
    (out, hits)
}

/// The char index just past a match of `pattern` (lower case, single
/// spaces) at `start`, where a space in the pattern matches any run of
/// white space.
fn match_at(chars: &[(usize, char)], start: usize, pattern: &[char]) -> Option<usize> {
    let mut i = start;
    for &want in pattern {
        if want == ' ' {
            if !chars.get(i).is_some_and(|(_, c)| c.is_whitespace()) {
                return None;
            }
            while chars.get(i).is_some_and(|(_, c)| c.is_whitespace()) {
                i += 1;
            }
        } else {
            let (_, have) = chars.get(i)?;
            if have.is_whitespace() || !have.to_lowercase().eq(want.to_lowercase()) {
                return None;
            }
            i += 1;
        }
    }
    Some(i)
}

fn match_case(matched: &str, to: &str) -> String {
    let letters: Vec<char> = matched.chars().filter(|c| c.is_alphabetic()).collect();
    let all_caps = letters.len() > 1 && letters.iter().all(|c| c.is_uppercase());
    if all_caps {
        return to.to_uppercase();
    }
    let starts_capital = matched.chars().next().is_some_and(char::is_uppercase);
    if starts_capital {
        let mut chars = to.chars();
        if let Some(first) = chars.next() {
            return first.to_uppercase().chain(chars).collect();
        }
    }
    to.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(from: &str, to: &str) -> LearnedRule {
        LearnedRule {
            id: 1,
            from: from.into(),
            to: to.into(),
            scope: RuleScope::Global,
            whole_word: true,
            case_preserving: true,
            state: RuleState::Suggested,
            hits: 0,
            accepts: 0,
            undos: 0,
            score: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    #[test]
    fn accepting_activates_and_two_undos_turn_off() {
        let mut rule = rule("pass end", "pass-env");
        assert!(
            !rule.apply_event(RuleEvent::Hit),
            "a suggestion has no hits"
        );
        assert!(rule.apply_event(RuleEvent::Accept));
        assert_eq!(rule.state, RuleState::Active);
        assert_eq!(rule.accepts, 1);
        assert!(rule.apply_event(RuleEvent::Hit));
        assert!(rule.apply_event(RuleEvent::Undo));
        assert_eq!((rule.state, rule.undos), (RuleState::Active, 1));
        assert!(rule.apply_event(RuleEvent::Hit));
        assert!(rule.apply_event(RuleEvent::Undo));
        assert_eq!((rule.state, rule.undos, rule.hits), (RuleState::Off, 2, 2));
        // Off: no more hits, undos or accepts count.
        assert!(!rule.apply_event(RuleEvent::Hit));
        assert!(!rule.apply_event(RuleEvent::Undo));
        assert!(!rule.apply_event(RuleEvent::Accept));
        // Only the user turns it back on, with a clean slate of undos.
        assert!(rule.apply_event(RuleEvent::Activate));
        assert_eq!((rule.state, rule.undos), (RuleState::Active, 0));
        assert!(rule.apply_event(RuleEvent::TurnOff));
        assert_eq!(rule.state, RuleState::Off);
    }

    #[test]
    fn dismissed_is_final_unless_the_user_turns_it_on() {
        let mut rule = rule("tray bay", "Traybay");
        assert!(rule.apply_event(RuleEvent::Dismiss));
        assert_eq!(rule.state, RuleState::Dismissed);
        for event in [
            RuleEvent::Accept,
            RuleEvent::Dismiss,
            RuleEvent::Hit,
            RuleEvent::Undo,
            RuleEvent::TurnOff,
        ] {
            assert!(!rule.apply_event(event), "{event:?}");
            assert_eq!(rule.state, RuleState::Dismissed);
        }
        // Dismissing an active rule turns it off.
        let mut active = self::rule("a", "b");
        active.apply_event(RuleEvent::Accept);
        active.apply_event(RuleEvent::Dismiss);
        assert_eq!(active.state, RuleState::Off);
    }

    #[test]
    fn confidence_grows_with_accepts_and_falls_with_undos() {
        let mut rule = rule("a", "b");
        assert_eq!(rule.confidence(), 0.5);
        rule.accepts = 8;
        assert!(rule.confidence() > 0.89);
        rule.undos = 1;
        let after_undo = rule.confidence();
        assert!(after_undo < 0.75 && after_undo > 0.5, "{after_undo}");
    }

    #[test]
    fn applies_whole_words_and_keeps_case() {
        let rule = rule("pass end", "pass-env");
        assert_eq!(
            rule.apply("Run pass end. Pass end again, PASS END! passenders stay."),
            (
                "Run pass-env. Pass-env again, PASS-ENV! passenders stay.".to_string(),
                3
            )
        );
        assert_eq!(rule.apply("pass   end"), ("pass-env".to_string(), 1));
        assert_eq!(rule.apply("pass\nend"), ("pass-env".to_string(), 1));
        assert_eq!(rule.apply("bypass end"), ("bypass end".to_string(), 0));

        let brand = self::rule("tray bay", "Traybay");
        assert_eq!(
            brand.apply("open tray bay"),
            ("open Traybay".to_string(), 1)
        );

        let inside = LearnedRule {
            whole_word: false,
            ..self::rule("colour", "color")
        };
        assert_eq!(inside.apply("colours"), ("colors".to_string(), 1));

        let exact = LearnedRule {
            case_preserving: false,
            ..self::rule("nate bills", "n8builds")
        };
        assert_eq!(exact.apply("Nate bills"), ("n8builds".to_string(), 1));
        assert_eq!(self::rule("  ", "x").apply("a  b"), ("a  b".to_string(), 0));
    }

    #[test]
    fn applies_to_text_with_wide_characters() {
        let rule = rule("café", "Cafe");
        assert_eq!(rule.apply("Ünï CAFÉ ü"), ("Ünï CAFE ü".to_string(), 1));
    }

    #[test]
    fn scopes_and_states_round_trip() {
        assert_eq!(RuleScope::from_column(""), RuleScope::Global);
        assert_eq!(
            RuleScope::from_column("pass-env"),
            RuleScope::Project("pass-env".into())
        );
        assert_eq!(RuleScope::Project("x".into()).as_column(), "x");
        assert!(RuleScope::Global.applies_to(None));
        assert!(RuleScope::Project("x".into()).applies_to(Some("x")));
        assert!(!RuleScope::Project("x".into()).applies_to(None));
        for state in [
            RuleState::Suggested,
            RuleState::Active,
            RuleState::Dismissed,
            RuleState::Off,
        ] {
            assert_eq!(RuleState::parse(state.as_str()), Some(state));
        }
        assert_eq!(RuleState::parse("other"), None);
        assert_eq!(rule_key("  Pass   End "), "pass end");
    }
}
