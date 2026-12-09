//! The rule table. Each row is a condition on an item and its facts, the moves that restart its
//! wait, how its limit is set and whom a raise goes to. A reason is a row, never a code path.

use std::collections::BTreeMap;

use jiff::{SignedDuration, Timestamp};

/// Who must act for an item to move.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    Owner,
    Person,
    Anyone,
    Party(String),
}

/// Why a piece of work is stuck, in the table's order: an earlier reason is the higher one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Reason {
    OwnerStopped,
    WaitsOnPerson,
    AskWent,
    SetToMove,
    PastDate,
    Replaced,
    AskedLongAgo,
    SourceSilent,
}

/// A kind of event that can move an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Move {
    Read,
    Progress,
    Close,
    Next,
    Owner,
    By,
    NeedNaming,
    Answer,
    Line,
}

/// When a row's wait starts: at a time of its own, or at the item's latest move of a kind the
/// row lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    At(Timestamp),
    Moves,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// Learned from past waits, never under the floor.
    Learned(SignedDuration),
    /// Raised at its start.
    At,
    Fixed(SignedDuration),
}

/// Whom a raise goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum To {
    Owner,
    Person,
    Next,
}

/// The table as data, for a replay outside the binary: each row's reason, how its limit is set,
/// whom it is raised to, its action and the moves that move it.
pub fn table_json(rules: &[Rule]) -> serde_json::Value {
    rules
        .iter()
        .map(|r| {
            let limit = match r.limit {
                Limit::Learned(d) => serde_json::json!({"kind": "learned", "secs": d.as_secs()}),
                Limit::Fixed(d) => serde_json::json!({"kind": "fixed", "secs": d.as_secs()}),
                Limit::At => serde_json::json!({"kind": "at"}),
            };
            serde_json::json!({
                "reason": r.reason.name(),
                "limit": limit,
                "raised_to": r.raised_to.name(),
                "action": r.action,
                "moved_by": r.moved_by.iter().map(|m| m.name()).collect::<Vec<_>>(),
            })
        })
        .collect()
}

impl Next {
    /// As the store keeps it: `owner`, `person`, `anyone` or `party:<name>`.
    pub fn name(&self) -> String {
        match self {
            Next::Owner => "owner".into(),
            Next::Person => "person".into(),
            Next::Anyone => "anyone".into(),
            Next::Party(p) => format!("party:{p}"),
        }
    }

    pub fn parse(s: &str) -> Option<Next> {
        match s {
            "owner" => Some(Next::Owner),
            "person" => Some(Next::Person),
            "anyone" => Some(Next::Anyone),
            _ => s.strip_prefix("party:").map(|p| Next::Party(p.into())),
        }
    }
}

impl Reason {
    /// As the store keeps it.
    pub fn name(self) -> String {
        format!("{self:?}")
    }

    pub fn parse(s: &str) -> Option<Reason> {
        RULES.iter().map(|r| r.reason).find(|r| r.name() == s)
    }

    pub fn rule(self) -> &'static Rule {
        self.rule_in(&RULES)
    }

    /// Its row in `rules`, the table an intake or tick was given.
    pub fn rule_in(self, rules: &[Rule]) -> &Rule {
        rules
            .iter()
            .find(|r| r.reason == self)
            .expect("every reason is a row")
    }
}

const MOVES: [Move; 9] = [
    Move::Read,
    Move::Progress,
    Move::Close,
    Move::Next,
    Move::Owner,
    Move::By,
    Move::NeedNaming,
    Move::Answer,
    Move::Line,
];

impl Move {
    pub fn name(self) -> String {
        format!("{self:?}")
    }

    pub fn parse(s: &str) -> Option<Move> {
        MOVES.into_iter().find(|m| m.name() == s)
    }
}

impl To {
    pub fn name(self) -> &'static str {
        match self {
            To::Owner => "owner",
            To::Person => "person",
            To::Next => "next",
        }
    }

    pub fn parse(s: &str) -> Option<To> {
        [To::Owner, To::Person, To::Next]
            .into_iter()
            .find(|t| t.name() == s)
    }
}

pub struct Rule {
    pub reason: Reason,
    pub when: fn(&Item, &Facts) -> Option<Start>,
    pub limit: Limit,
    pub moved_by: &'static [Move],
    pub raised_to: To,
    pub words: &'static str,
    pub action: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub key: String,
    pub source: String,
    pub open: bool,
    pub owner: Option<String>,
    pub next: Next,
    pub by: Option<Timestamp>,
    pub progress: Option<Timestamp>,
    /// The keys this item replaces, as a put names them; an item read from the store has none,
    /// its ties say what it replaces.
    pub replaces: Vec<String>,
    pub names: Vec<String>,
    pub why: Option<String>,
    pub no_ai: bool,
    pub first_seen: Timestamp,
    pub moves: BTreeMap<Move, Timestamp>,
}

/// A need's own values, as its file states them.
#[derive(Clone, Debug, PartialEq)]
pub struct Need {
    pub status: String,
    pub closed_by: Option<String>,
    pub closed_at: Option<Timestamp>,
    pub said: Option<Timestamp>,
    pub review_start: Timestamp,
}

/// What the store knows about an item beyond its own fields.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub owner_read: Option<Timestamp>,
    /// A need tied to it, itself included, is open.
    pub asked: bool,
    /// No tied need is open and another closed: the latest close.
    pub ask_went: Option<Timestamp>,
    /// The earliest `replaces` tie from an open item, with that item's key.
    pub replaced: Option<(Timestamp, String)>,
    pub need: Option<Need>,
    /// A need item ties an open item other than itself.
    pub ties_open: bool,
}

const HOUR: SignedDuration = SignedDuration::from_hours(1);

pub static RULES: [Rule; 8] = [
    Rule {
        reason: Reason::OwnerStopped,
        when: |item, _| {
            item.owner
                .as_deref()
                .is_some_and(|o| o.starts_with("session:"))
                .then_some(Start::Moves)
        },
        limit: Limit::Learned(HOUR.checked_mul(2).unwrap()),
        moved_by: &[Move::Read, Move::Owner, Move::Progress, Move::Close],
        raised_to: To::Owner,
        words: "its owner {owner} stopped reading",
        action: "restart {owner} or hand it on",
    },
    Rule {
        reason: Reason::WaitsOnPerson,
        when: |item, facts| {
            (item.next == Next::Person && !facts.asked && facts.ask_went.is_none())
                .then_some(Start::Moves)
        },
        limit: Limit::Learned(HOUR),
        moved_by: &[Move::NeedNaming, Move::Progress, Move::Close],
        raised_to: To::Person,
        words: "waits on {me}, and nobody asked",
        action: "say what happens next",
    },
    Rule {
        reason: Reason::AskWent,
        when: |_, facts| facts.ask_went.map(Start::At),
        limit: Limit::Fixed(SignedDuration::ZERO),
        moved_by: &[Move::Close, Move::NeedNaming],
        raised_to: To::Person,
        words: "its ask closed while it stayed open",
        action: "ask again or close it",
    },
    Rule {
        reason: Reason::SetToMove,
        when: |item, _| (item.next == Next::Anyone).then_some(Start::Moves),
        limit: Limit::Learned(HOUR.checked_mul(6).unwrap()),
        moved_by: &[Move::Progress, Move::Next, Move::Close],
        raised_to: To::Owner,
        words: "set to move and has not",
        action: "look at why it has not moved",
    },
    Rule {
        reason: Reason::PastDate,
        when: |item, _| item.by.map(Start::At),
        limit: Limit::At,
        moved_by: &[Move::Close, Move::By],
        raised_to: To::Next,
        words: "its date {by} has passed",
        action: "close it or set a new date",
    },
    Rule {
        reason: Reason::Replaced,
        when: |_, facts| facts.replaced.as_ref().map(|(at, _)| Start::At(*at)),
        limit: Limit::Learned(HOUR.checked_mul(24).unwrap()),
        moved_by: &[Move::Close],
        raised_to: To::Owner,
        words: "replaced by {replacer}, still open",
        action: "close it",
    },
    Rule {
        reason: Reason::AskedLongAgo,
        when: |_, facts| {
            facts
                .need
                .as_ref()
                .filter(|n| n.status == "open" && !facts.ties_open)
                .map(|n| Start::At(n.review_start))
        },
        limit: Limit::At,
        moved_by: &[Move::Answer, Move::Close, Move::By],
        raised_to: To::Person,
        words: "asked {said}, unanswered",
        action: "answer it or let it go",
    },
    Rule {
        reason: Reason::SourceSilent,
        when: |item, _| item.key.starts_with("source:").then_some(Start::Moves),
        limit: Limit::Fixed(HOUR.checked_mul(3).unwrap()),
        moved_by: &[Move::Line],
        raised_to: To::Person,
        words: "{source} has sent nothing",
        action: "check the source",
    },
];

/// Each row of `rules` whose condition holds on the open `item`, with its start.
pub fn held<'r>(rules: &'r [Rule], item: &Item, facts: &Facts) -> Vec<(&'r Rule, Timestamp)> {
    if !item.open {
        return Vec::new();
    }
    rules
        .iter()
        .filter_map(|rule| {
            let start = match (rule.when)(item, facts)? {
                Start::At(at) => at,
                Start::Moves => moved_at(rule, item, facts),
            };
            Some((rule, start))
        })
        .collect()
}

/// Each row of `rules` whose condition holds on the open `item`, with the time it is due: its
/// start plus its limit. `limit` gives a learned row's current limit.
pub fn evaluate(
    rules: &[Rule],
    item: &Item,
    facts: &Facts,
    limit: impl Fn(Reason) -> SignedDuration,
) -> Vec<(Reason, Timestamp)> {
    held(rules, item, facts)
        .into_iter()
        .map(|(rule, start)| {
            let wait = match rule.limit {
                Limit::Learned(_) => limit(rule.reason),
                Limit::At => SignedDuration::ZERO,
                Limit::Fixed(d) => d,
            };
            (rule.reason, start + wait)
        })
        .collect()
}

/// The latest of the item's first sight and its moves of the kinds `rule` lists, the owner's
/// last read counted as a read.
fn moved_at(rule: &Rule, item: &Item, facts: &Facts) -> Timestamp {
    let read = facts
        .owner_read
        .filter(|_| rule.moved_by.contains(&Move::Read));
    rule.moved_by
        .iter()
        .filter_map(|m| item.moves.get(m).copied())
        .chain(read)
        .fold(item.first_seen, Timestamp::max)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;

    fn t(hours: i64) -> Timestamp {
        "2026-12-01T00:00:00Z".parse::<Timestamp>().unwrap() + SignedDuration::from_hours(hours)
    }

    fn item(key: &str, next: Next) -> Item {
        Item {
            key: key.into(),
            source: "brain".into(),
            open: true,
            owner: None,
            next,
            by: None,
            progress: None,
            replaces: Vec::new(),
            names: Vec::new(),
            why: None,
            no_ai: false,
            first_seen: t(0),
            moves: BTreeMap::new(),
        }
    }

    fn learned(_: Reason) -> SignedDuration {
        SignedDuration::from_hours(10)
    }

    fn need(review_start: Timestamp) -> Need {
        Need {
            status: "open".into(),
            closed_by: None,
            closed_at: None,
            said: Some(t(0)),
            review_start,
        }
    }

    #[test]
    fn each_row_raises_at_its_start_plus_limit() {
        let mut owner = item("x", Next::Owner);
        owner.owner = Some("session:a".into());
        owner.moves.insert(Move::Progress, t(1));
        let owner_facts = Facts {
            owner_read: Some(t(2)),
            ..Facts::default()
        };

        let mut person = item("x", Next::Person);
        person.moves.insert(Move::NeedNaming, t(3));

        let mut anyone = item("x", Next::Anyone);
        anyone.moves.insert(Move::Next, t(4));
        anyone.moves.insert(Move::By, t(20));

        let mut dated = item("x", Next::Owner);
        dated.by = Some(t(30));

        let mut source = item("source:mail", Next::Owner);
        source.moves.insert(Move::Line, t(7));

        let asked = Facts {
            asked: true,
            need: Some(need(t(48))),
            ..Facts::default()
        };
        let cases = [
            (owner, owner_facts, Reason::OwnerStopped, t(12)),
            (person, Facts::default(), Reason::WaitsOnPerson, t(13)),
            (
                item("x", Next::Owner),
                Facts {
                    ask_went: Some(t(5)),
                    ..Facts::default()
                },
                Reason::AskWent,
                t(5),
            ),
            (anyone, Facts::default(), Reason::SetToMove, t(14)),
            (dated, Facts::default(), Reason::PastDate, t(30)),
            (
                item("x", Next::Owner),
                Facts {
                    replaced: Some((t(6), "y".into())),
                    ..Facts::default()
                },
                Reason::Replaced,
                t(16),
            ),
            (
                item("need:x", Next::Person),
                asked,
                Reason::AskedLongAgo,
                t(48),
            ),
            (source, Facts::default(), Reason::SourceSilent, t(10)),
        ];
        for (mut it, facts, reason, due) in cases {
            assert_eq!(
                evaluate(&RULES, &it, &facts, learned),
                [(reason, due)],
                "{reason:?}"
            );
            it.open = false;
            assert_eq!(
                evaluate(&RULES, &it, &facts, learned),
                [],
                "{reason:?} closed"
            );
        }
    }

    #[test]
    fn an_item_whose_ask_went_is_not_also_unasked() {
        let facts = Facts {
            ask_went: Some(t(5)),
            ..Facts::default()
        };
        let got = evaluate(&RULES, &item("x", Next::Person), &facts, learned);
        assert_eq!(got, [(Reason::AskWent, t(5))]);
    }

    #[test]
    fn a_need_that_ties_an_open_item_is_left_to_ask_went() {
        let facts = Facts {
            asked: true,
            need: Some(need(t(48))),
            ties_open: true,
            ..Facts::default()
        };
        assert_eq!(
            evaluate(&RULES, &item("need:x", Next::Person), &facts, learned),
            []
        );
    }

    #[test]
    fn names_read_back() {
        for r in RULES.iter().map(|r| r.reason) {
            assert_eq!(Reason::parse(&r.name()), Some(r));
        }
        for m in MOVES {
            assert_eq!(Move::parse(&m.name()), Some(m));
        }
        for n in [
            Next::Owner,
            Next::Person,
            Next::Anyone,
            Next::Party("acme".into()),
        ] {
            assert_eq!(Next::parse(&n.name()), Some(n));
        }
        assert_eq!(Next::parse("nobody"), None);
    }

    #[test]
    fn the_table_holds_the_spec_numbers() {
        let h = SignedDuration::from_hours;
        let limits: Vec<(Reason, Limit)> = RULES.iter().map(|r| (r.reason, r.limit)).collect();
        assert_eq!(
            limits,
            [
                (Reason::OwnerStopped, Limit::Learned(h(2))),
                (Reason::WaitsOnPerson, Limit::Learned(h(1))),
                (Reason::AskWent, Limit::Fixed(h(0))),
                (Reason::SetToMove, Limit::Learned(h(6))),
                (Reason::PastDate, Limit::At),
                (Reason::Replaced, Limit::Learned(h(24))),
                (Reason::AskedLongAgo, Limit::At),
                (Reason::SourceSilent, Limit::Fixed(h(3))),
            ]
        );
        assert_eq!(super::super::limits::CEILING, h(24 * 7));
    }

    #[test]
    fn a_by_change_does_not_restart_set_to_move() {
        let mut it = item("x", Next::Anyone);
        it.moves.insert(Move::By, t(5));
        assert_eq!(
            evaluate(&RULES, &it, &Facts::default(), learned),
            [(Reason::SetToMove, t(10))]
        );
        it.moves.insert(Move::Next, t(5));
        assert_eq!(
            evaluate(&RULES, &it, &Facts::default(), learned),
            [(Reason::SetToMove, t(15))]
        );
    }

    #[test]
    fn an_owner_change_restarts_owner_stopped() {
        let mut it = item("x", Next::Owner);
        it.owner = Some("session:a".into());
        it.moves.insert(Move::Next, t(5));
        assert_eq!(
            evaluate(&RULES, &it, &Facts::default(), learned),
            [(Reason::OwnerStopped, t(10))]
        );
        it.moves.insert(Move::Owner, t(5));
        assert_eq!(
            evaluate(&RULES, &it, &Facts::default(), learned),
            [(Reason::OwnerStopped, t(15))]
        );
    }

    /// Whether `code` outside its test module names a reason's variant.
    fn names_a_reason(code: &str) -> bool {
        let code = code.split("#[cfg(test)]").next().unwrap_or_default();
        code.match_indices("Reason::")
            .any(|(at, w)| code[at + w.len()..].starts_with(|c: char| c.is_ascii_uppercase()))
    }

    #[test]
    fn every_reason_is_a_row_and_evaluate_names_none() {
        let reasons: Vec<Reason> = RULES.iter().map(|r| r.reason).collect();
        let mut sorted = reasons.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(reasons, sorted, "one row per reason, in the table's order");
        // A reason the table leaves out fails to compile here.
        let _ = |r: Reason| match r {
            Reason::OwnerStopped
            | Reason::WaitsOnPerson
            | Reason::AskWent
            | Reason::SetToMove
            | Reason::PastDate
            | Reason::Replaced
            | Reason::AskedLongAgo
            | Reason::SourceSilent => (),
        };
        assert_eq!(reasons.len(), 8);

        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        assert!(files.len() > 10);
        for (path, code) in files {
            if path.ends_with("stuck/rules.rs") {
                continue;
            }
            assert!(
                !names_a_reason(&code),
                "{} matches on a reason",
                path.display()
            );
        }
        assert!(names_a_reason(
            "match r { Reason::OwnerStopped => 1, _ => 0 }"
        ));
        assert!(!names_a_reason(
            "fn f() {}\n#[cfg(test)]\nmod t { Reason::AskWent }"
        ));
        assert!(!names_a_reason("let r = Reason::parse(s);"));
    }

    fn rust_files(dir: &Path, out: &mut Vec<(std::path::PathBuf, String)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                rust_files(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push((path.clone(), fs::read_to_string(&path).unwrap()));
            }
        }
    }
}
