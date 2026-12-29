//! The suggestions of the fixture's scenes. Every name and sentence is
//! invented, and the warnings are the engine's own sentences. The web demo
//! has none of this.

use scribe_core::assistants::suggestions::Warning;

use super::super::engine::{Decided, Decision, Review, Waiting};

const CLAUDE: &str = "Claude Code";
const CODEX: &str = "Codex";

/// The longest phrase, text and reason the engine takes (100, 200 and 200
/// characters), and the longest name of an assistant (60).
pub const LONG_HEARD: &str = "please send it to maya at my studio on larkspur street number twelve right behind the old bakery now";
pub const LONG_WRITTEN: &str = "Maya Lindqvist, Larkspur Studio, 12 Larkspur Street, second floor, maya@larkspur.test, https://larkspur.test/visit/the-second-floor-and-ring-twice-because-the-first-bells-have-been-broken-since-spring";
pub const LONG_REASON: &str = "The contact page of the project has this address, and the last four letters you dictated all needed the same correction by hand, so one replacement would save you from typing it again every single day";
pub const LONG_NAME: &str = "Claude Code on the workshop computer beside the green window";

fn waiting(id: &str, heard: &str, written: &str, from: &str, reason: &str) -> Waiting {
    Waiting {
        id: id.into(),
        heard: heard.into(),
        written: written.into(),
        from: from.into(),
        reason: Some(reason.into()),
        count: true,
        of: 500,
        ..Waiting::default()
    }
}

fn warned(warnings: &[Warning], waiting: Waiting) -> Waiting {
    Waiting {
        count: !warnings.iter().any(|warning| {
            matches!(
                warning,
                Warning::ChangesRule { .. } | Warning::ManyEntries { .. }
            )
        }),
        warnings: warnings.iter().map(Warning::text).collect(),
        ..waiting
    }
}

fn seen(changed: u32, examples: &[(&str, &str)], waiting: Waiting) -> Waiting {
    Waiting {
        changed,
        examples: examples
            .iter()
            .map(|(before, after)| (before.to_string(), after.to_string()))
            .collect(),
        ..waiting
    }
}

fn decided(
    id: &str,
    (heard, written): (&str, &str),
    from: Option<&str>,
    decision: Decision,
    is_rule: bool,
) -> Decided {
    Decided {
        id: id.into(),
        heard: heard.into(),
        written: written.into(),
        from: from.map(str::to_string),
        decision,
        is_rule,
    }
}

fn larkspur() -> Waiting {
    seen(
        7,
        &[
            (
                "Open the lark spur repo and run the tests.",
                "Open the Larkspur repo and run the tests.",
            ),
            (
                "Tell Maya that lark spur is ready for review.",
                "Tell Maya that Larkspur is ready for review.",
            ),
            (
                "...and after lunch we look at the lark spur page together, because the header still jumps when...",
                "...and after lunch we look at the Larkspur page together, because the header still jumps when...",
            ),
        ],
        waiting(
            "s-larkspur",
            "lark spur",
            "Larkspur",
            CLAUDE,
            "The project's package and domain are named Larkspur.",
        ),
    )
}

fn main_street() -> Waiting {
    warned(
        &[Warning::Number],
        waiting(
            "s-street",
            "main street",
            "12 Main Street",
            CLAUDE,
            "The address in the project's contact page.",
        ),
    )
}

pub fn one() -> Review {
    Review {
        waiting: vec![larkspur()],
        decided: Vec::new(),
    }
}

pub fn many() -> Review {
    let simple = |id, heard, written, from, reason, changed| {
        seen(
            changed,
            &[("One place it was said.", "One place it was written.")],
            waiting(id, heard, written, from, reason),
        )
    };
    Review {
        waiting: vec![
            larkspur(),
            main_street(),
            simple(
                "s-fig",
                "fig jam board",
                "FigJam board",
                CODEX,
                "The design notes call it FigJam.",
                3,
            ),
            simple(
                "s-otter",
                "otter mill",
                "Ottermill",
                CODEX,
                "The client's name in the invoice folder.",
                11,
            ),
            simple(
                "s-linden",
                "linden quest",
                "Lindqvist",
                CLAUDE,
                "Maya's last name in the project's authors.",
                2,
            ),
            simple(
                "s-toast",
                "toast rack",
                "ToastRack",
                CLAUDE,
                "The name of the component in the code.",
                1,
            ),
            simple(
                "s-pine",
                "pine cone db",
                "PineconeDB",
                CODEX,
                "The database this project uses.",
                4,
            ),
        ],
        decided: vec![
            decided(
                "s-hazel",
                ("hazel would", "Hazelwood"),
                Some(CLAUDE),
                Decision::Approved,
                true,
            ),
            decided(
                "s-form",
                ("form", "Form"),
                Some(CODEX),
                Decision::TurnedDown,
                false,
            ),
        ],
    }
}

pub fn warnings() -> Review {
    Review {
        waiting: vec![
            seen(
                36,
                &[(
                    "...please send it to maya at my studio on larkspur street number twelve right behind the old bakery now...",
                    "...Maya Lindqvist, Larkspur Studio, 12 Larkspur Street, second floor, maya@larkspur.test, https://larkspur.test/visit/the-second-floor...",
                )],
                warned(
                    &[
                        Warning::Email,
                        Warning::Link,
                        Warning::Number,
                        Warning::Chain {
                            result: "Maya Lindqvist, Larkspur Studio".into(),
                        },
                        Warning::ManyEntries {
                            changed: 36,
                            of: 500,
                        },
                    ],
                    waiting("s-long", LONG_HEARD, LONG_WRITTEN, LONG_NAME, LONG_REASON),
                ),
            ),
            warned(
                &[Warning::ChangesRule {
                    heard: "super base".into(),
                    old: "Supabase".into(),
                }],
                waiting(
                    "s-base",
                    "super base",
                    "Superbase",
                    CODEX,
                    "The band's name on the poster.",
                ),
            ),
        ],
        decided: Vec::new(),
    }
}

pub fn decisions() -> Review {
    let claude = Some(CLAUDE);
    Review {
        waiting: Vec::new(),
        decided: vec![
            decided(
                "s-willow",
                ("will oh", "Willow"),
                claude,
                Decision::Off,
                false,
            ),
            decided(
                "s-hazel",
                ("hazel would", "Hazelwood"),
                claude,
                Decision::Approved,
                true,
            ),
            decided(
                "s-own",
                ("clawed", "Claude"),
                None,
                Decision::Approved,
                true,
            ),
            decided(
                "s-form",
                ("form", "Form"),
                Some(CODEX),
                Decision::TurnedDown,
                false,
            ),
            decided(
                "s-gone",
                ("otter mill", "Ottermill"),
                Some(CODEX),
                Decision::Approved,
                false,
            ),
            decided(
                "s-again",
                ("t hub", "T-Hub"),
                claude,
                Decision::TurnedDown,
                true,
            ),
            decided(
                "s-long",
                (LONG_HEARD, LONG_WRITTEN),
                Some(LONG_NAME),
                Decision::Off,
                false,
            ),
        ],
    }
}

/// One that comes in while the page is open.
pub fn newcomer() -> Waiting {
    seen(
        2,
        &[("Ask rose berry about it.", "Ask Roseberry about it.")],
        waiting(
            "s-rose",
            "rose berry",
            "Roseberry",
            CODEX,
            "The team's name in the readme.",
        ),
    )
}
