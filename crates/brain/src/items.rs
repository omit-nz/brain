//! The doors that give an AI or the person what a source's items say: the `measures` tool and the
//! items tied to a note. Every door reads, then asks `readable`, then caps, then counts, so an
//! item that is withheld is in no list and no count. Until hours' name filter exists no title,
//! gist or link of an item reaches any door: a fence's body is never an item's words.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use anyhow::{Context, anyhow};
use brain::fence::escape;
use brain_hours::{DirectoryClient, FILE, Hours};
use brain_index::items::{Held, Key, Point, trace_id};
use brain_index::people::{HeldNames, Scope, Verdict, held_names, may_record, names_in};
use brain_index::store::Store;
use brain_platform::screen::domain_rule_matches;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::mcp::{MORE_BYTES, REPLY_BYTES};

const DAYS: u32 = 7;
const MOST_DAYS: u32 = 365;

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct MeasuresArgs {
    /// The measure's name, as its source reports it.
    name: String,
    /// Dimensions a point must have, each a name and its value.
    dims: Option<BTreeMap<String, String>>,
    /// Keys the point's item must hold, each as kind:value: company, note, app, release or flag,
    /// as app:shop.
    about: Option<Vec<String>>,
    /// A dimension to group the points by, after their source.
    split_by: Option<String>,
    #[schemars(description = format!(
        "How many days back to read: {DAYS} unless given, at most {MOST_DAYS}."
    ))]
    days: Option<u32>,
}

/// Whether no one named in `texts` said no to their words reaching an AI. A decline that cannot
/// be read says no.
fn allowed<'a>(store: &Store, names: &HeldNames, texts: impl Iterator<Item = &'a str>) -> bool {
    let named: Vec<_> = texts.flat_map(|text| names_in(names, text)).collect();
    may_record(store, &named, Scope::Ai) == Verdict::Allow
}

/// The items of `held` no rule withholds: not `no_ai`, and with no one named in a text of theirs
/// (source, id, keys, title or gist) who said no to their words reaching an AI.
pub fn readable(store: &Store, names: &HeldNames, held: &[Held]) -> HashSet<i64> {
    held.iter()
        .filter(|h| !h.no_ai && allowed(store, names, h.texts()))
        .map(|h| h.item)
        .collect()
}

/// The item `h` as an AI reads it, with `body`, which a caller never makes of the item's words.
/// Self-closing when `body` is empty.
pub fn fence(h: &Held, body: &str) -> String {
    let about: Vec<String> = h
        .keys
        .iter()
        .map(|k| format!("{}:{}", k.kind(), k.value()))
        .collect();
    let at =
        h.at.map_or_else(|| "unknown".to_owned(), |at| at.to_string());
    let heard = h.last_revised.to_zoned(TimeZone::system()).date();
    let attrs = format!(
        " id=\"{}\" source=\"{}\" at=\"{}\" heard=\"{heard}\" about=\"{}\"",
        escape(&trace_id(&h.feed, &h.source_id)),
        escape(&h.feed),
        escape(&at),
        escape(&about.join(" "))
    );
    if body.is_empty() {
        format!("<item{attrs} />")
    } else {
        format!("<item{attrs}>{}</item>", escape(body))
    }
}

/// An `about` an agent gives, `kind:value`, as a record's key is read.
fn about_key(text: &str) -> anyhow::Result<Key> {
    text.split_once(':')
        .ok_or("it has no kind")
        .and_then(|(kind, value)| Key::read(kind, value))
        .map_err(|why| anyhow!("an about is kind:value, as app:shop; one given is not ({why})"))
}

/// The clients hours holds, or none when it holds no file or cannot read it: a company key then
/// ties by its exact value. Nothing is made.
fn directory(data: &Path) -> Vec<DirectoryClient> {
    if !data.join(FILE).is_file() {
        return Vec::new();
    }
    Hours::open(data)
        .and_then(|hours| hours.directory())
        .map(|directory| directory.clients)
        .unwrap_or_default()
}

/// The client holding the longest domain that is `host` or above it, active or not.
fn client_of<'a>(clients: &'a [DirectoryClient], host: &str) -> Option<&'a str> {
    clients
        .iter()
        .flat_map(|c| c.domains.iter().map(move |domain| (domain, c)))
        .filter(|(domain, _)| domain_rule_matches(domain, host))
        .max_by_key(|(domain, _)| domain.len())
        .map(|(_, c)| c.id.as_str())
}

fn said(p: &Point) -> String {
    let dims: String = p.dims.iter().map(|(k, v)| format!(" {k}={v}")).collect();
    format!("{} {} {} over {}{dims}", p.name, p.value, p.unit, p.window)
}

/// The points of one measure of the last `days`, each its own `<item>`, grouped by source and then
/// by the `split_by` dimension, newest first. Two sources of one name are never summed.
///
/// A `company` in `about` is the client holding its domain in hours' directory, read once per call
/// and only for such a key; with no such client it is the key's exact value. Opening hours'
/// directory can migrate a file that is behind, so a company key is the one reading that may write
/// to hours.db; it never creates the file.
pub fn measures(
    store: &Store,
    data: &Path,
    a: &MeasuresArgs,
    now: Timestamp,
) -> anyhow::Result<String> {
    let given: Vec<Key> = a
        .about
        .iter()
        .flatten()
        .map(|k| about_key(k))
        .collect::<Result<_, _>>()?;
    let mut clients = None;
    let mut about = Vec::new();
    let mut wanted = Vec::new();
    for key in given {
        let client = match &key {
            Key::Company(host) => {
                let clients = clients.get_or_insert_with(|| directory(data));
                client_of(clients, host).map(str::to_owned)
            }
            _ => None,
        };
        match client {
            Some(id) => wanted.push(id),
            None => about.push(key),
        }
    }
    let clients = clients.unwrap_or_default();
    let days = a.days.unwrap_or(DAYS).min(MOST_DAYS);
    let since = now.checked_sub(SignedDuration::from_hours(i64::from(days) * 24))?;
    let dims = a.dims.clone().unwrap_or_default();
    let mut points = store.points(&a.name, &dims, &about, since)?;

    let items: Vec<i64> = points.iter().map(|p| p.item).collect();
    let held = store.held(&items)?;
    let names = held_names(store)?;
    let readable = readable(store, &names, &held);
    let of_clients: HashSet<i64> = held
        .iter()
        .filter(|h| {
            wanted.iter().map(String::as_str).all(|id| {
                h.keys.iter().any(
                    |k| matches!(k, Key::Company(host) if client_of(&clients, host) == Some(id)),
                )
            })
        })
        .map(|h| h.item)
        .collect();
    // A point whose own measure text names someone is left out alone: no other point says it.
    points.retain(|p| {
        readable.contains(&p.item)
            && of_clients.contains(&p.item)
            && allowed(store, &names, p.texts())
    });
    let held: HashMap<i64, &Held> = held.iter().map(|h| (h.item, h)).collect();

    let split = |p: &Point| {
        a.split_by
            .as_ref()
            .and_then(|by| p.dims.get(by))
            .cloned()
            .unwrap_or_default()
    };
    points.sort_by_cached_key(|p| {
        (
            p.feed.clone(),
            split(p),
            Reverse(p.end),
            p.item,
            p.dims.clone(),
        )
    });

    if points.is_empty() {
        let days = crate::cli::plural(days as usize, "day");
        return Ok(format!("No points of that name in the last {days}."));
    }
    let lines = points
        .iter()
        .map(|p| {
            let item = held.get(&p.item).context("a point's item is not held")?;
            Ok(fence(item, &said(p)))
        })
        .collect::<anyhow::Result<_>>()?;
    Ok(capped(lines))
}

/// The lines that fit in a reply, with room kept for the line that says how many were left out.
fn capped(mut lines: Vec<String>) -> String {
    let mut size = 0;
    let fit = lines
        .iter()
        .take_while(|line| {
            size += line.len() + 1;
            size <= REPLY_BYTES - MORE_BYTES
        })
        .count();
    let left = lines.len() - fit;
    lines.truncate(fit);
    match left {
        0 => {}
        1 => lines.push("and 1 more point not shown".to_owned()),
        n => lines.push(format!("and {n} more points not shown")),
    }
    lines.join("\n")
}

/// The items tied to the note `note` that are readable, as fences with no body, newest first and
/// those with no date last.
pub fn tied(store: &Store, note: &Uuid) -> anyhow::Result<Vec<String>> {
    let mut held = store.items_tied_to_note(note)?;
    let readable = readable(store, &held_names(store)?, &held);
    held.retain(|h| readable.contains(&h.item));
    held.sort_by_key(|h| (Reverse(h.at), h.feed.clone(), h.source_id.clone()));
    Ok(held.iter().map(|h| fence(h, "")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(sizes: &[usize]) -> Vec<String> {
        sizes.iter().map(|n| "x".repeat(*n)).collect()
    }

    /// The 32nd line would fit in the reply but not with the line that counts what is left out.
    #[test]
    fn a_line_in_the_room_kept_for_the_count_is_counted_not_shown() {
        let mut sizes = vec![999; 31];
        sizes.extend([989, 50]);
        let said = capped(lines(&sizes));
        assert!(said.ends_with("\nand 2 more points not shown"), "{said}");
        assert_eq!(said.matches('x').count(), 31 * 999);
    }

    /// Every size is tried, so some reply lands just under each limit.
    #[test]
    fn the_count_line_is_inside_the_reply_for_every_line_size() {
        for size in 400..700 {
            let said = capped(lines(&vec![size; 100]));
            assert!(said.len() <= REPLY_BYTES, "{size}: {}", said.len());
            assert!(said.contains(" more points not shown"), "{size}");
        }
    }

    #[test]
    fn the_first_line_too_long_for_the_reply_ends_the_list() {
        let said = capped(lines(&[10, REPLY_BYTES, 10]));
        assert_eq!(
            said,
            format!("{}\nand 2 more points not shown", "x".repeat(10))
        );
    }

    #[test]
    fn one_left_out_is_said_in_the_singular_and_none_is_not_said() {
        let said = capped(lines(&[REPLY_BYTES - MORE_BYTES - 1, 10]));
        assert!(said.ends_with("\nand 1 more point not shown"), "{said}");
        let said = capped(lines(&[REPLY_BYTES - MORE_BYTES - 1]));
        assert!(!said.contains("not shown"), "{said}");
    }

    fn held(feed: &str, source_id: &str) -> Held {
        Held {
            item: 1,
            feed: feed.to_owned(),
            source_id: source_id.to_owned(),
            at: None,
            last_revised: Timestamp::UNIX_EPOCH,
            keys: vec![Key::App("a\"<b".to_owned())],
            no_ai: false,
            title: None,
            gist: None,
        }
    }

    /// What a source says reaches an attribute only escaped, whatever the attribute is.
    #[test]
    fn every_attribute_and_the_body_are_escaped() {
        let said = fence(&held("f\"<", "i&>"), "b\"<");
        assert!(said.contains("source=\"f&quot;&lt;\""), "{said}");
        assert!(
            said.contains("id=\"item:f&quot;&lt;:i&amp;&gt;\""),
            "{said}"
        );
        assert!(said.contains("about=\"app:a&quot;&lt;b\""), "{said}");
        assert!(said.ends_with(">b&quot;&lt;</item>"), "{said}");
        assert!(said.contains("at=\"unknown\""), "{said}");
    }

    #[test]
    fn a_fence_with_no_body_closes_itself() {
        assert!(fence(&held("f", "i"), "").ends_with(" />"));
    }
}
