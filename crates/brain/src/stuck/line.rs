//! The stall line: what a raise says, in `due`, the brief and a stall's post.

use std::path::Path;

use brain_index::activity::{Activity, NeedRow, Stuck, WorkRow};
use brain_index::store::Updating;
use jiff::{SignedDuration, Timestamp};

use super::eval::facts;
use super::limits;
use super::piece;
use super::rules::{Reason, To};

/// One `(reason, key)` a stall holds, with what its words need.
#[derive(Clone, Debug, PartialEq)]
pub struct Hold {
    pub reason: Reason,
    pub row: WorkRow,
    pub need: Option<NeedRow>,
    pub replacer: Option<WorkRow>,
}

pub fn holds_of(act: &Activity, s: &Stuck) -> anyhow::Result<Vec<Hold>> {
    let mut out = Vec::new();
    for (reason, key) in &s.holds {
        let (Some(reason), Some(row)) = (Reason::parse(reason), act.work(key)?) else {
            continue;
        };
        let replacer = match facts(act, &piece::item(act, &row)?, None)?.replaced {
            Some((_, by)) => act.work(&by)?,
            None => None,
        };
        out.push(Hold {
            reason,
            need: act.need(key)?,
            row,
            replacer,
        });
    }
    Ok(out)
}

/// A key as a raise shows it: with its first name, or as a private item from its source.
fn shown(row: &WorkRow) -> String {
    if row.no_ai {
        return format!("a private item from {}", row.source);
    }
    match row.names.first() {
        Some(name) => format!("{} ({name})", row.key),
        None => row.key.clone(),
    }
}

/// A wait in the largest whole unit: minutes, hours or days.
pub fn span(d: SignedDuration) -> String {
    let mins = d.as_mins().max(0);
    match mins {
        m if m < 60 => format!("{m} min"),
        m if m < 48 * 60 => format!("{} h", m / 60),
        m => format!("{} d", m / (24 * 60)),
    }
}

fn session_name(owner: &str) -> &str {
    owner.strip_prefix("session:").unwrap_or(owner)
}

fn words(h: &Hold, me: &str) -> String {
    let r = h.reason.rule();
    fill(r.words, h, me)
}

fn fill(text: &str, h: &Hold, me: &str) -> String {
    let owner = h.row.owner.as_deref().map(session_name).unwrap_or(me);
    let day = |t: Timestamp| t.strftime("%Y-%m-%d").to_string();
    text.replace("{owner}", owner)
        .replace("{me}", me)
        .replace("{by}", &h.row.by.map(day).unwrap_or_default())
        .replace(
            "{replacer}",
            &h.replacer.as_ref().map(shown).unwrap_or_default(),
        )
        .replace(
            "{said}",
            &h.need
                .as_ref()
                .and_then(|n| n.said)
                .map(day)
                .unwrap_or_default(),
        )
        .replace("{source}", &h.row.source)
}

/// Who must act on `h`, as its row's `raised_to` says.
fn who(h: &Hold, me: &str) -> String {
    let owner = || {
        h.row
            .owner
            .as_deref()
            .map(session_name)
            .unwrap_or(me)
            .to_string()
    };
    match h.reason.rule().raised_to {
        To::Person => me.to_string(),
        To::Owner => owner(),
        To::Next => match h.row.next.as_str() {
            "person" => me.to_string(),
            n => n.strip_prefix("party:").map_or_else(owner, str::to_string),
        },
    }
}

/// Whether a stall is the person's to act on.
pub fn persons(holds: &[Hold], me: &str) -> bool {
    holds.first().is_some_and(|h| who(h, me) == me)
}

fn keys(holds: &[Hold]) -> String {
    let mut seen: Vec<&WorkRow> = Vec::new();
    for h in holds {
        if !seen.iter().any(|r| r.key == h.row.key) {
            seen.push(&h.row);
        }
    }
    seen.into_iter().map(shown).collect::<Vec<_>>().join(", ")
}

/// The holds with the stall's own reason first.
fn ordered(s: &Stuck, holds: &[Hold]) -> Vec<Hold> {
    let mut out = holds.to_vec();
    out.sort_by_key(|h| (h.reason.name() != s.reason, h.reason));
    out
}

/// The full line for one stall.
pub fn stall_line(
    s: &Stuck,
    holds: &[Hold],
    usual: Option<SignedDuration>,
    me: &str,
    now: Timestamp,
) -> String {
    let holds = ordered(s, holds);
    let Some(top) = holds.first() else {
        return String::new();
    };
    let waited = s.waited + now.duration_since(s.at);
    let usual = match usual {
        Some(u) => format!("usually moves within {}", span(u)),
        None => "no usual wait known yet".to_string(),
    };
    let mut line = format!(
        "Stuck: {}. {}, still for {}; {usual}. {} to act: {}.",
        keys(&holds),
        capital(&words(top, me)),
        span(waited),
        who(top, me),
        fill(top.reason.rule().action, top, me),
    );
    let also: Vec<String> = holds[1..].iter().map(|h| words(h, me)).collect();
    if !also.is_empty() {
        line.push_str(&format!(" Also: {}.", also.join("; ")));
    }
    if let Some(why) = holds
        .iter()
        .filter(|h| !h.row.no_ai)
        .find_map(|h| h.row.why.clone())
    {
        line.push_str(&format!(" Why: {why}."));
    }
    line
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// An open stall as `due` and the brief show it: its holds and its usual wait.
pub type Shown = (Stuck, Vec<Hold>, Option<SignedDuration>);

/// How long a stall's reason usually takes to move for the source of its top hold.
pub fn usual(act: &Activity, s: &Stuck, holds: &[Hold]) -> anyhow::Result<Option<SignedDuration>> {
    let source = holds
        .iter()
        .find(|h| h.reason.name() == s.reason)
        .map(|h| h.row.source.as_str())
        .unwrap_or_default();
    Ok(limits::usual(&act.waits(
        &s.reason,
        source,
        limits::SEEN,
    )?))
}

/// The open stalls in the store at `store`, read as it is: none on a store this brain has not
/// made or migrated, so a reader never migrates (D22).
pub fn open_stalls(store: &Path) -> anyhow::Result<Vec<Shown>> {
    let busy = std::time::Duration::from_millis(brain_index::db::BUSY_MS);
    let act = match Activity::open_current(store, busy) {
        Err(e) if e.is::<Updating>() => return Ok(Vec::new()),
        act => act?,
    };
    act.open_stuck()?
        .into_iter()
        .map(|s| {
            let holds = holds_of(&act, &s)?;
            let usual = usual(&act, &s, &holds)?;
            Ok((s, holds, usual))
        })
        .collect()
}

/// The person's own stalls first, then the oldest.
pub fn in_order<'a>(stalls: &'a [Shown], me: &str) -> Vec<&'a Shown> {
    let mut order: Vec<&Shown> = stalls.iter().collect();
    order.sort_by_key(|(s, holds, _)| (!persons(&ordered(s, holds), me), s.at, s.id));
    order
}

/// A stall as `due --json` lists it: never a `no_ai` item's key, names or `why`.
pub fn stall_json(s: &Stuck, holds: &[Hold], me: &str) -> serde_json::Value {
    let holds = ordered(s, holds);
    let top = holds.first();
    serde_json::json!({
        "keys": keys(&holds),
        "reason": s.reason,
        "since": (s.at - s.waited).to_string(),
        "raised_to": top.map(|h| who(h, me)),
        "action": top.map(|h| fill(h.reason.rule().action, h, me)),
    })
}

/// The Stuck part of `due`: in order, the first in full, the rest one line each while they fit
/// in `cap` bytes, then how many more.
pub fn stuck_part(stalls: &[Shown], me: &str, cap: usize, now: Timestamp) -> String {
    let order = in_order(stalls, me);
    let mut out = String::new();
    for (i, (s, holds, usual)) in order.iter().enumerate() {
        let line = if i == 0 {
            stall_line(s, holds, *usual, me, now)
        } else {
            let holds = ordered(s, holds);
            format!(
                "{}: {}.",
                keys(&holds),
                holds.first().map(|h| words(h, me)).unwrap_or_default()
            )
        };
        let more = format!("and {} more stuck.\n", order.len() - i);
        let rest_after = order.len() - i - 1;
        let tail = if rest_after > 0 {
            format!("and {rest_after} more stuck.\n").len()
        } else {
            0
        };
        if i > 0 && out.len() + line.len() + 1 + tail > cap {
            out.push_str(&more);
            return out;
        }
        out.push_str(&line);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(hours: i64) -> Timestamp {
        "2026-12-01T00:00:00Z".parse::<Timestamp>().unwrap() + SignedDuration::from_hours(hours)
    }

    fn h(n: i64) -> SignedDuration {
        SignedDuration::from_hours(n)
    }

    fn row(key: &str, owner: Option<&str>, names: &[&str]) -> WorkRow {
        WorkRow {
            key: key.into(),
            source: "gh".into(),
            open: true,
            owner: owner.map(Into::into),
            next: "owner".into(),
            by: None,
            progress: None,
            why: None,
            no_ai: false,
            first_seen: t(0),
            last_event: None,
            last_event_at: None,
            anchor: key.into(),
            stuck_at: None,
            moves: Vec::new(),
            names: names.iter().map(|n| n.to_string()).collect(),
        }
    }

    fn stall(id: i64, reason: &str, at: Timestamp, holds: &[Hold]) -> Stuck {
        Stuck {
            id,
            at,
            anchor: holds[0].row.key.clone(),
            reason: reason.into(),
            holds: holds
                .iter()
                .map(|h| (h.reason.name(), h.row.key.clone()))
                .collect(),
            raised_to: "owner".into(),
            action: String::new(),
            limit: h(2),
            waited: h(3),
            posting: None,
            posted: None,
            recheck_at: None,
            rechecks: 0,
            cleared: None,
            cleared_by: None,
        }
    }

    fn hold(reason: &str, row: WorkRow) -> Hold {
        Hold {
            reason: Reason::parse(reason).unwrap(),
            row,
            need: None,
            replacer: None,
        }
    }

    fn owner_stopped(r: WorkRow) -> (Stuck, Vec<Hold>) {
        let holds = vec![hold("OwnerStopped", r)];
        (stall(1, "OwnerStopped", t(10), &holds), holds)
    }

    #[test]
    fn a_stall_line_says_keys_words_waited_usual_who_and_action() {
        let (s, holds) = owner_stopped(row("pr:1", Some("session:gym"), &["#1"]));
        assert_eq!(
            stall_line(&s, &holds, Some(h(2)), "robin", t(12)),
            "Stuck: pr:1 (#1). Its owner gym stopped reading, still for 5 h; usually moves \
             within 2 h. gym to act: restart gym or hand it on."
        );
    }

    #[test]
    fn a_raise_with_no_usual_says_none_known_yet() {
        let (s, holds) = owner_stopped(row("pr:1", Some("session:gym"), &[]));
        let line = stall_line(&s, &holds, None, "robin", t(12));
        assert!(
            line.contains("still for 5 h; no usual wait known yet. gym to act"),
            "{line}"
        );
    }

    #[test]
    fn a_raise_shows_why() {
        let mut r = row("pr:1", Some("session:gym"), &[]);
        r.why = Some("conflicts with main".into());
        let (s, holds) = owner_stopped(r);
        assert!(
            stall_line(&s, &holds, None, "robin", t(12)).ends_with(" Why: conflicts with main.")
        );
    }

    fn private() -> (Stuck, Vec<Hold>) {
        let mut r = row("pr:1", Some("session:gym"), &["#1"]);
        r.why = Some("a secret".into());
        r.no_ai = true;
        owner_stopped(r)
    }

    #[test]
    fn a_no_ai_item_is_named_only_as_private() {
        let (s, holds) = private();
        let line = stall_line(&s, &holds, None, "robin", t(12));
        assert!(
            line.starts_with("Stuck: a private item from gh. "),
            "{line}"
        );
        assert!(!line.contains("pr:1"), "{line}");
    }

    #[test]
    fn a_no_ai_raise_shows_no_why() {
        let (s, holds) = private();
        assert!(!stall_line(&s, &holds, None, "robin", t(12)).contains("secret"));
    }

    #[test]
    fn a_no_ai_item_shows_no_names() {
        let (s, holds) = private();
        assert!(!stall_line(&s, &holds, None, "robin", t(12)).contains("#1"));
    }

    #[test]
    fn a_replaced_line_names_the_replacer() {
        let mut held = hold("Replaced", row("pr:1", Some("session:gym"), &[]));
        held.replacer = Some(row("pr:2", None, &["#2"]));
        let s = stall(1, "Replaced", t(10), std::slice::from_ref(&held));
        let line = stall_line(&s, &[held], None, "robin", t(12));
        assert!(line.contains("Replaced by pr:2 (#2), still open"), "{line}");
        assert!(line.contains("gym to act: close it."), "{line}");
    }

    #[test]
    fn a_no_ai_replacer_is_named_privately() {
        let mut held = hold("Replaced", row("pr:1", None, &[]));
        let mut by = row("pr:2", None, &["#2"]);
        by.no_ai = true;
        held.replacer = Some(by);
        let s = stall(1, "Replaced", t(10), std::slice::from_ref(&held));
        let line = stall_line(&s, &[held], None, "robin", t(12));
        assert!(
            line.contains("Replaced by a private item from gh, still open"),
            "{line}"
        );
    }

    #[test]
    fn an_asked_long_ago_line_says_when() {
        let mut held = hold("AskedLongAgo", row("need:gst", None, &[]));
        held.need = Some(NeedRow {
            key: "need:gst".into(),
            status: "open".into(),
            closed_by: None,
            closed_at: None,
            said: Some("2026-11-28T00:00:00Z".parse().unwrap()),
            review_start: t(0),
            text: String::new(),
        });
        let s = stall(1, "AskedLongAgo", t(10), std::slice::from_ref(&held));
        let line = stall_line(&s, &[held], None, "robin", t(12));
        assert!(line.contains("Asked 2026-11-28, unanswered"), "{line}");
        assert!(
            line.contains("robin to act: answer it or let it go."),
            "{line}"
        );
    }

    #[test]
    fn a_line_lists_the_other_reasons() {
        let mut dated = row("pr:2", None, &[]);
        dated.by = Some(t(5));
        let holds = vec![
            hold("PastDate", dated),
            hold("OwnerStopped", row("pr:1", Some("session:gym"), &[])),
        ];
        let s = stall(1, "OwnerStopped", t(10), &holds);
        let line = stall_line(&s, &holds, None, "robin", t(12));
        assert!(
            line.starts_with("Stuck: pr:1, pr:2. Its owner gym stopped"),
            "{line}"
        );
        assert!(
            line.ends_with(" Also: its date 2026-12-01 has passed."),
            "{line}"
        );
    }

    #[test]
    fn waited_is_worked_out_from_now() {
        let (s, holds) = owner_stopped(row("pr:1", Some("session:gym"), &[]));
        let line = stall_line(&s, &holds, None, "robin", t(10) + h(48));
        assert!(line.contains("still for 2 d;"), "{line}");
    }

    fn three() -> Vec<(Stuck, Vec<Hold>, Option<SignedDuration>)> {
        let a = vec![hold("OwnerStopped", row("pr:a", Some("session:gym"), &[]))];
        let mut waits = row("pr:b", None, &[]);
        waits.next = "person".into();
        let b = vec![hold("WaitsOnPerson", waits)];
        let c = vec![hold("OwnerStopped", row("pr:c", Some("session:cfo"), &[]))];
        vec![
            (stall(1, "OwnerStopped", t(1), &a), a, None),
            (stall(2, "WaitsOnPerson", t(5), &b), b, None),
            (stall(3, "OwnerStopped", t(0), &c), c, None),
        ]
    }

    #[test]
    fn stuck_part_lists_the_persons_own_first_then_by_age() {
        let part = stuck_part(&three(), "robin", 10_000, t(12));
        let lines: Vec<&str> = part.lines().collect();
        assert!(
            lines[0].starts_with("Stuck: pr:b. Waits on robin, and nobody asked"),
            "{part}"
        );
        assert_eq!(
            lines[1..],
            [
                "pr:c: its owner cfo stopped reading.",
                "pr:a: its owner gym stopped reading."
            ]
        );
    }

    #[test]
    fn stuck_part_stays_within_its_cap_and_counts_the_rest() {
        let full = stuck_part(&three(), "robin", 10_000, t(12));
        let first = full.lines().next().unwrap().len();
        let part = stuck_part(&three(), "robin", first + 5, t(12));
        assert_eq!(part.lines().nth(1), Some("and 2 more stuck."), "{part}");
        assert!(part.len() <= first + 5 + "and 2 more stuck.\n".len());
        let two = stuck_part(&three(), "robin", first + 1 + 38 + 18, t(12));
        assert!(two.ends_with("and 1 more stuck.\n"), "{two}");
    }
}
