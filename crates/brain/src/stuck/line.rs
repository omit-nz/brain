//! The stall line: what a raise says, in `due`, the brief and a stall's post.

use std::path::Path;

use brain_index::activity::{Activity, NeedRow, Stuck, WorkRow};
use brain_index::store::Updating;
use jiff::{SignedDuration, Timestamp};

use super::eval::{facts, item_of};
use super::limits;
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
    for (reason, key, _) in &s.holds {
        let (Some(reason), Some(row)) = (Reason::parse(reason), act.work(key)?) else {
            continue;
        };
        let replacer = match facts(act, &item_of(&row), None)?.replaced {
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

/// An item's owner as a raise names it. A private item names only a session owner, never a
/// party, as its key and names are kept back.
fn owner(h: &Hold, me: &str) -> String {
    match h.row.owner.as_deref() {
        None => me.to_string(),
        Some(o) if o.starts_with("session:") || !h.row.no_ai => session_name(o).to_string(),
        Some(_) => "its owner".to_string(),
    }
}

fn fill(text: &str, h: &Hold, me: &str) -> String {
    let owner = owner(h, me);
    let day = |t: Timestamp| t.strftime("%Y-%m-%d").to_string();
    text.replace("{owner}", &owner)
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
    match h.reason.rule().raised_to {
        To::Person => me.to_string(),
        To::Owner => owner(h, me),
        To::Next => match h.row.next.as_str() {
            "person" => me.to_string(),
            n => match n.strip_prefix("party:") {
                None => owner(h, me),
                Some(_) if h.row.no_ai => "the party it waits on".to_string(),
                Some(party) => party.to_string(),
            },
        },
    }
}

/// Whether a stall is the person's to act on.
pub fn persons(holds: &[Hold], me: &str) -> bool {
    holds.first().is_some_and(|h| who(h, me) == me)
}

/// The keys of `holds` as shown, as many as fit in `room` bytes after the first, then how many
/// more.
fn keys(holds: &[Hold], room: usize) -> String {
    let mut seen: Vec<&WorkRow> = Vec::new();
    for h in holds {
        if !seen.iter().any(|r| r.key == h.row.key) {
            seen.push(&h.row);
        }
    }
    let mut out = String::new();
    for (i, row) in seen.iter().enumerate() {
        let key = shown(row);
        let after = seen.len() - i - 1;
        let tail = if after > 0 {
            format!(", and {after} more").len()
        } else {
            0
        };
        if i > 0 && out.len() + 2 + key.len() + tail > room {
            out.push_str(&format!(", and {} more", seen.len() - i));
            return out;
        }
        if i > 0 {
            out.push_str(", ");
        }
        out.push_str(&key);
    }
    out
}

/// The holds with the stall's own reason first.
fn ordered(s: &Stuck, holds: &[Hold]) -> Vec<Hold> {
    let mut out = holds.to_vec();
    out.sort_by_key(|h| (h.reason.name() != s.reason, h.reason));
    out
}

/// What a stall's line is held to by cutting its key list, inside the Stuck part's cap of `due`
/// with room for how many more are stuck.
pub const LINE_BYTES: usize = 1_000;

/// The full line for one stall, its key list cut to fit `LINE_BYTES`.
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
    let mut rest = format!(
        "{}, still for {}; {usual}. {} to act: {}.",
        capital(&words(top, me)),
        span(waited),
        who(top, me),
        fill(top.reason.rule().action, top, me),
    );
    let also: Vec<String> = holds[1..].iter().map(|h| words(h, me)).collect();
    if !also.is_empty() {
        rest.push_str(&format!(" Also: {}.", also.join("; ")));
    }
    if let Some(why) = holds
        .iter()
        .filter(|h| !h.row.no_ai)
        .find_map(|h| h.row.why.clone())
    {
        rest.push_str(&format!(" Why: {why}."));
    }
    // Only the key list is cut, so the rest of the line is always said in full.
    let room = LINE_BYTES.saturating_sub("Stuck: . ".len() + rest.len());
    format!("Stuck: {}. {rest}", keys(&holds, room))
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
    match current(store, READ_BUSY)? {
        Some(act) => stalls_of(&act),
        None => Ok(Vec::new()),
    }
}

/// How long a reader waits for the store, and the marks of a hook, which has 250 ms in all: a
/// stall not marked this turn is said on the next.
const READ_BUSY: std::time::Duration = std::time::Duration::from_millis(50);

fn current(store: &Path, busy: std::time::Duration) -> anyhow::Result<Option<Activity>> {
    match Activity::open_current(store, busy) {
        Err(e) if e.is::<Updating>() => Ok(None),
        act => Ok(Some(act?)),
    }
}

fn stalls_of(act: &Activity) -> anyhow::Result<Vec<Shown>> {
    act.open_stuck()?
        .into_iter()
        .map(|s| {
            let holds = holds_of(act, &s)?;
            let usual = usual(act, &s, &holds)?;
            Ok((s, holds, usual))
        })
        .collect()
}

/// Marks the stall the brief leads with as said, and returns whether this call marked it: the
/// first of the open stalls in order, which the brief says first.
pub fn mark_leading(store: &Path, me: &str, now: Timestamp) -> anyhow::Result<bool> {
    let Some(act) = current(store, READ_BUSY)? else {
        return Ok(false);
    };
    let stalls = stalls_of(&act)?;
    // Only a stall not yet said is written: a turn with nothing new takes no write lock.
    let lead = in_order(&stalls, me)
        .first()
        .filter(|(s, ..)| s.shown.is_none())
        .map(|(s, ..)| s.id);
    Ok(match lead {
        Some(id) => !act.mark_stuck_shown(&[id], now)?.is_empty(),
        None => false,
    })
}

/// What a live session is told on its next turn: the stalls raised to the person that no session
/// has been told of, marked as told and said as one line, the first in full and a count of the
/// rest. Empty when there are none, or the store is behind.
pub fn live_line(store: &Path, me: &str, now: Timestamp) -> anyhow::Result<String> {
    let Some(act) = current(store, READ_BUSY)? else {
        return Ok(String::new());
    };
    let stalls = stalls_of(&act)?;
    let mine: Vec<&Shown> = in_order(&stalls, me)
        .into_iter()
        .filter(|(s, holds, _)| s.shown.is_none() && persons(&ordered(s, holds), me))
        .collect();
    let ids: Vec<i64> = mine.iter().map(|(s, ..)| s.id).collect();
    // Two turns racing for one stall: only the one whose update changed the row says it.
    let told = act.mark_stuck_shown(&ids, now)?;
    let mut said = mine.into_iter().filter(|(s, ..)| told.contains(&s.id));
    let Some((s, holds, usual)) = said.next() else {
        return Ok(String::new());
    };
    let mut line = stall_line(s, holds, *usual, me, now);
    let more = said.count();
    if more > 0 {
        line.push_str(&format!(" and {more} more stuck."));
    }
    Ok(line)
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
        "keys": keys(&holds, usize::MAX),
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
                keys(&holds, usize::MAX),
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
                .map(|h| (h.reason.name(), h.row.key.clone(), at))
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
            shown: None,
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
    fn a_no_ai_item_names_no_owner_or_party_but_its_session() {
        let mut owned = row("crm:42", Some("Jane Doe"), &[]);
        owned.no_ai = true;
        owned.next = "anyone".into();
        let mut waits = row("crm:43", None, &[]);
        waits.no_ai = true;
        waits.next = "party:acme".into();
        for (reason, r) in [("SetToMove", owned), ("PastDate", waits)] {
            let holds = vec![hold(reason, r)];
            let s = stall(1, reason, t(10), &holds);
            let shown = format!(
                "{} {}",
                stall_line(&s, &holds, None, "robin", t(12)),
                stall_json(&s, &holds, "robin")
            );
            assert!(
                !shown.contains("Jane") && !shown.contains("acme"),
                "{shown}"
            );
        }
        let (s, holds) = private();
        assert!(stall_line(&s, &holds, None, "robin", t(12)).contains("gym to act"));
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
    fn a_stall_of_many_long_keys_cuts_its_key_list_to_fit() {
        let name = "n".repeat(80);
        let holds: Vec<Hold> = (0..15)
            .map(|n| {
                hold(
                    "SetToMove",
                    row(&format!("{}{n}", "k".repeat(198)), None, &[&name]),
                )
            })
            .collect();
        let s = stall(1, "SetToMove", t(10), &holds);
        let line = stall_line(&s, &holds, None, "robin", t(12));
        assert!(line.len() <= LINE_BYTES, "{}", line.len());
        assert!(line.contains(" more. Set to move"), "{line}");
        let part = stuck_part(&[(s, holds, None)], "robin", LINE_BYTES, t(12));
        assert!(part.len() <= LINE_BYTES + 1, "{}", part.len());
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

    #[test]
    fn a_wait_is_said_in_its_largest_whole_unit() {
        let m = SignedDuration::from_mins;
        for (d, said) in [
            (m(-5), "0 min"),
            (m(59), "59 min"),
            (m(60), "1 h"),
            (m(48 * 60 - 1), "47 h"),
            (m(48 * 60), "2 d"),
            (m(50 * 60), "2 d"),
        ] {
            assert_eq!(span(d), said, "{d}");
        }
    }

    fn rows(n: usize) -> Vec<Hold> {
        (1..=n)
            .map(|i| hold("SetToMove", row(&format!("pr:{i}"), None, &[])))
            .collect()
    }

    /// Each key after the first is shown only while it, a ", " and the "and N more" its cut
    /// would need still fit in the room.
    #[test]
    fn keys_fit_the_room_exactly() {
        assert_eq!(keys(&rows(3), 22), "pr:1, pr:2, pr:3");
        assert_eq!(keys(&rows(3), 21), "pr:1, and 2 more");
        assert_eq!(keys(&rows(4), 28), "pr:1, pr:2, pr:3, pr:4");
        assert_eq!(keys(&rows(4), 27), "pr:1, pr:2, and 2 more");
        assert_eq!(keys(&rows(4), 22), "pr:1, pr:2, and 2 more");
        assert_eq!(keys(&rows(4), 21), "pr:1, and 3 more");
        // The first key is shown whatever the room.
        assert_eq!(keys(&rows(3), 0), "pr:1, and 2 more");
    }

    #[test]
    fn stuck_part_cuts_at_its_cap_to_the_byte() {
        let full = stuck_part(&three(), "robin", usize::MAX, t(12));
        let lines: Vec<&str> = full.lines().collect();
        let tail = "and 1 more stuck.\n".len();
        let need = lines[0].len() + 1 + lines[1].len() + 1 + tail;
        assert!(full.len() > need, "the third line must outgrow the tail");
        assert_eq!(
            stuck_part(&three(), "robin", need, t(12)),
            format!("{}\n{}\nand 1 more stuck.\n", lines[0], lines[1])
        );
        assert_eq!(
            stuck_part(&three(), "robin", need - 1, t(12)),
            format!("{}\nand 2 more stuck.\n", lines[0])
        );
        assert_eq!(stuck_part(&three(), "robin", full.len(), t(12)), full);
        assert_eq!(
            stuck_part(&three(), "robin", full.len() - 1, t(12)),
            format!("{}\n{}\nand 1 more stuck.\n", lines[0], lines[1])
        );
    }

    #[test]
    fn a_party_is_named_unless_it_is_private() {
        let mut r = row("quote:1", None, &[]);
        r.next = "party:acme".into();
        assert_eq!(who(&hold("PastDate", r.clone()), "robin"), "acme");
        r.no_ai = true;
        assert_eq!(who(&hold("PastDate", r), "robin"), "the party it waits on");
    }

    #[test]
    fn usual_reads_the_waits_of_the_top_holds_source() {
        let act = Activity::open_memory().unwrap();
        for n in 0..limits::LEARN_FROM {
            act.add_wait("SetToMove", "gh", &format!("pr:{n}"), "e", h(3), t(1))
                .unwrap();
        }
        let holds = vec![hold("SetToMove", row("pr:1", None, &[]))];
        let s = stall(1, "SetToMove", t(10), &holds);
        assert_eq!(usual(&act, &s, &holds).unwrap(), Some(h(3)));
        let mut other = holds.clone();
        other[0].row.source = "crm".into();
        assert_eq!(usual(&act, &s, &other).unwrap(), None);
    }
}
