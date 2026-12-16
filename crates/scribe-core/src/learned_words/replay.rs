//! Replays a proposed rule over past transcripts before it is offered or
//! turned on: which transcripts it would change, and how, so a rule that
//! changes far more than the evidence for it can be refused ("end" to
//! "env" would rewrite every "the end").

use serde::{Deserialize, Serialize};

use super::rules::apply_rule;

/// One transcript the rule would change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayChange {
    pub id: String,
    pub before: String,
    pub after: String,
    /// Places the rule rewrote in it.
    pub hits: usize,
}

/// What a rule would do to a set of transcripts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayReport {
    /// Transcripts replayed.
    pub total: usize,
    /// The ones it changes, in the order given.
    pub changed: Vec<ReplayChange>,
    /// Places rewritten in all.
    pub hits: usize,
}

/// When a replay counts as too broad.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayPolicy {
    /// Changed transcripts allowed for each one of evidence.
    pub per_expected: usize,
    /// Changed transcripts allowed on top, whatever the evidence.
    pub slack: usize,
    /// The largest share of the replayed transcripts a rule may change.
    pub max_fraction: f64,
}

impl Default for ReplayPolicy {
    fn default() -> Self {
        Self {
            per_expected: 3,
            slack: 2,
            max_fraction: 0.2,
        }
    }
}

/// Whether a rule may go ahead.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "verdict")]
pub enum ReplayVerdict {
    /// It changes about what the evidence says it should.
    Accept,
    /// It changes more than `allowed` transcripts.
    TooBroad { changed: usize, allowed: usize },
}

impl ReplayReport {
    /// Checks the replay against the evidence: `expected` is the number of
    /// these transcripts the rule is meant to fix (where the near-miss was
    /// found or the user made the same edit). Refused when it changes more
    /// than `expected * per_expected + slack` transcripts, or more than
    /// `max_fraction` of them (with at least `slack` allowed either way).
    pub fn verdict(&self, expected: usize, policy: &ReplayPolicy) -> ReplayVerdict {
        let by_evidence = expected
            .saturating_mul(policy.per_expected)
            .saturating_add(policy.slack);
        let by_share =
            ((self.total as f64 * policy.max_fraction).floor() as usize).max(policy.slack);
        let allowed = by_evidence.min(by_share).max(expected);
        let changed = self.changed.len();
        if changed > allowed {
            ReplayVerdict::TooBroad { changed, allowed }
        } else {
            ReplayVerdict::Accept
        }
    }
}

/// Runs a rule (`from` to `to`, as [`apply_rule`] applies it) over
/// `transcripts`, given as `(id, text)`.
pub fn replay<'a>(
    from: &str,
    to: &str,
    whole_word: bool,
    case_preserving: bool,
    transcripts: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> ReplayReport {
    let mut report = ReplayReport {
        total: 0,
        changed: Vec::new(),
        hits: 0,
    };
    for (id, text) in transcripts {
        report.total += 1;
        let (after, hits) = apply_rule(text, from, to, whole_word, case_preserving);
        if hits > 0 && after != text {
            report.hits += hits;
            report.changed.push(ReplayChange {
                id: id.to_string(),
                before: text.to_string(),
                after,
                hits,
            });
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corpus() -> Vec<(String, String)> {
        let texts = [
            "run pass end before the build",
            "Pass end loads the keys. Then pass end again.",
            "we reached the end of the road",
            "the end",
            "pass the salt",
            "at the end of the day",
            "the end is near",
            "bend the end",
            "nothing here",
            "and in the end it worked",
        ];
        texts
            .iter()
            .enumerate()
            .map(|(i, text)| (format!("t{i}"), text.to_string()))
            .collect()
    }

    fn run(from: &str, to: &str) -> ReplayReport {
        let corpus = corpus();
        replay(
            from,
            to,
            true,
            true,
            corpus.iter().map(|(id, text)| (id.as_str(), text.as_str())),
        )
    }

    #[test]
    fn reports_what_a_rule_changes() {
        let report = run("pass end", "pass-env");
        assert_eq!(report.total, 10);
        assert_eq!(report.hits, 3);
        let ids: Vec<&str> = report
            .changed
            .iter()
            .map(|change| change.id.as_str())
            .collect();
        assert_eq!(ids, ["t0", "t1"]);
        assert_eq!(report.changed[0].before, "run pass end before the build");
        assert_eq!(report.changed[0].after, "run pass-env before the build");
        assert_eq!(
            report.changed[1].after,
            "Pass-env loads the keys. Then pass-env again."
        );
        assert_eq!(report.changed[1].hits, 2);
        assert_eq!(
            report.verdict(2, &ReplayPolicy::default()),
            ReplayVerdict::Accept
        );
    }

    #[test]
    fn refuses_a_rule_that_changes_far_more_than_expected() {
        // "end" -> "env": one transcript of evidence, eight changed.
        let report = run("end", "env");
        assert_eq!(report.changed.len(), 8);
        assert_eq!(
            report.verdict(1, &ReplayPolicy::default()),
            ReplayVerdict::TooBroad {
                changed: 8,
                allowed: 2
            }
        );
        // A lot of evidence still cannot pass the share cap.
        assert!(matches!(
            report.verdict(5, &ReplayPolicy::default()),
            ReplayVerdict::TooBroad { .. }
        ));
    }

    #[test]
    fn a_rule_that_changes_nothing_is_accepted() {
        let report = run("tray bay", "Traybay");
        assert!(report.changed.is_empty());
        assert_eq!(report.hits, 0);
        assert_eq!(
            report.verdict(0, &ReplayPolicy::default()),
            ReplayVerdict::Accept
        );
        let empty = replay("a", "b", true, true, std::iter::empty());
        assert_eq!(empty.total, 0);
    }

    #[test]
    fn same_text_rewrites_do_not_count() {
        // Writing the same word over itself changes nothing.
        let report = replay("end", "end", true, true, [("x", "the end")]);
        assert!(report.changed.is_empty());
    }
}
