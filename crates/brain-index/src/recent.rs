//! How a note's own dates and declarations change a search: a question that asks for the latest is
//! ordered by when each note was written, and a note another corrects or supersedes says so.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use jiff::civil::Date;
use rusqlite::Connection;

use crate::Hit;

const LATEST_OF: [&str; 5] = ["decision", "ruling", "note", "change", "update"];

/// Whether `text` asks for the latest decision, ruling, note, change or update, and what it asks
/// about: the words after the first "on", "about" or "for" that follows, or with none of those
/// every word that follows, if any are left.
pub(crate) fn latest(text: &str) -> Option<Option<String>> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let plain: Vec<String> = words
        .iter()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .collect();
    let after = (0..plain.len()).find_map(|i| {
        let from = match plain[i].as_str() {
            "latest" | "newest" => i + 1,
            "recent" if i > 0 && plain[i - 1] == "most" => i + 1,
            _ => return None,
        };
        (from..plain.len().min(from + 3))
            .find(|&j| {
                let word = plain[j].strip_suffix('s').unwrap_or(&plain[j]);
                LATEST_OF.contains(&word)
            })
            .map(|j| j + 1)
    })?;
    let from = (after..plain.len())
        .find(|&i| matches!(plain[i].as_str(), "on" | "about" | "for"))
        .map_or(after, |i| i + 1);
    Some(Some(words[from..].join(" ")).filter(|t| !t.is_empty()))
}

const WEEKDAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

/// Whether `text` asks about a time gone: it names a date, a month it was in, a weekday, or says
/// "yesterday", "ago", "last week", "used to" and the like. Anything else asks about now.
pub(crate) fn about_past(text: &str) -> bool {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| {
            let w = w.to_lowercase();
            let w = w.trim_end_matches("'s").trim_end_matches("\u{2019}s");
            w.trim_matches(|c: char| !c.is_alphanumeric()).to_owned()
        })
        .collect();
    let at = |i: usize| words.get(i).map_or("", String::as_str);
    let then = |w: &str| WEEKDAYS.contains(&w) || brain_note::is_month(w);
    brain_note::first_date(text).is_some()
        || (0..words.len()).any(|i| match (at(i), at(i + 1)) {
            ("yesterday" | "ago" | "previously" | "originally", _) => true,
            ("in" | "of" | "since", next) => brain_note::is_month(next),
            ("last", next) => matches!(next, "week" | "month" | "year" | "time") || then(next),
            ("used", "to") | ("was", "it") | ("were", "they") => true,
            (w, _) => WEEKDAYS.contains(&w),
        })
}

/// The first of a note's candidate dates that has come.
pub(crate) fn said(candidates: Option<&str>, today: Date) -> Option<Date> {
    candidates?
        .split(' ')
        .filter_map(|d| d.parse().ok())
        .find(|d| *d <= today)
}

/// Orders the dated hits by when they were written, newest first, in the places dated hits already
/// hold; an undated hit keeps its place. Hits arrive in score order and the sort is stable, so
/// score breaks equal dates.
pub(crate) fn newest_first(hits: &mut [Hit]) {
    let places: Vec<usize> = (0..hits.len())
        .filter(|&i| hits[i].said.is_some())
        .collect();
    let mut dated: Vec<Hit> = places.iter().map(|&i| hits[i].clone()).collect();
    dated.sort_by_key(|hit| std::cmp::Reverse(hit.said));
    for (place, hit) in places.into_iter().zip(dated) {
        hits[place] = hit;
    }
}

/// When a note was written, then its v7 id for two of one millisecond. brain's id says when it was
/// minted, which a copy or a move leaves alone (an import mints one as it copies); a note without
/// one has its file's time. `file_ns` is the earlier of when its file was made and last written:
/// brain rewrites a file keeping its time, which on Linux makes it a new one.
fn written(id: Option<&str>, file_ns: i64) -> (i64, Option<uuid::Uuid>) {
    let minted = id
        .and_then(|id| uuid::Uuid::parse_str(id).ok())
        .filter(|id| id.get_version_num() == 7)
        .and_then(|id| {
            let (secs, nanos) = id.get_timestamp()?.to_unix();
            let ms = secs as i64 * 1_000 + i64::from(nanos) / 1_000_000;
            Some((ms, Some(id)))
        });
    minted.unwrap_or((file_ns / 1_000_000, None))
}

/// What `written`, one line of a `supersedes:` declaration, can name a note by: the whole line,
/// and when it is a link (`[[x]]`, or the `[x]` the flow list parser leaves of an unquoted one)
/// the name in it with any `|alias` or `#heading` taken off, both lowercased.
pub(crate) fn supersedes_keys(written: &str) -> (String, Option<String>) {
    let written = written.trim();
    let link = written
        .strip_prefix('[')
        .and_then(|w| w.strip_suffix(']'))
        .map(|link| {
            let link = link
                .strip_prefix('[')
                .and_then(|l| l.strip_suffix(']'))
                .unwrap_or(link);
            link.split(['|', '#'])
                .next()
                .unwrap_or(link)
                .trim()
                .to_lowercase()
        });
    (written.to_lowercase(), link)
}

/// One note as far as a declaration can name it.
#[cfg(test)]
pub(crate) struct Named {
    pub path: String,
    pub id: Option<String>,
    pub said: Option<Date>,
    pub corrects: Option<String>,
    pub supersedes: Option<String>,
    /// Whether the search's view holds it.
    pub seen: bool,
    pub file_ns: i64,
}

/// The note a name answers to: one that two notes answer to names neither.
#[cfg(test)]
fn only(found: &[usize]) -> Option<usize> {
    match found {
        [one] => Some(*one),
        _ => None,
    }
}

/// Which note each overtaken note is overtaken by, by path, from every note read at once: the
/// reading the targeted one is held to.
#[cfg(test)]
pub(crate) fn overtakers(notes: &[Named]) -> HashMap<&str, &str> {
    let mut exact: HashMap<String, Vec<usize>> = HashMap::new();
    let mut files: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, n) in notes.iter().enumerate() {
        for name in [Some(&n.path), n.id.as_ref()].into_iter().flatten() {
            exact.entry(name.to_lowercase()).or_default().push(i);
        }
        let path = Path::new(&n.path);
        for name in [path.file_name(), path.file_stem()].into_iter().flatten() {
            let name = name.to_string_lossy().to_lowercase();
            files.entry(name).or_default().push(i);
        }
    }
    let id_or_path = |name: &str| only(exact.get(&name.to_lowercase())?);
    // An id or a path first: a note at the vault root has its file name as its path.
    let named = |key: &str| only(exact.get(key).or_else(|| files.get(key))?);
    let superseded = |line: &str| {
        let (name, link) = supersedes_keys(line);
        named(&name).or_else(|| named(&link?))
    };
    let mut declared: HashSet<(usize, usize)> = HashSet::new();
    for (over, n) in notes.iter().enumerate() {
        // A correction is by construction the later note, whatever the two dates say.
        if let Some(target) = n.corrects.as_deref().and_then(id_or_path) {
            declared.insert((over, target));
        }
        for target in n
            .supersedes
            .iter()
            .flat_map(|s| s.lines())
            .filter_map(superseded)
        {
            let earlier = matches!((n.said, notes[target].said), (Some(a), Some(b)) if a < b);
            if !earlier {
                declared.insert((over, target));
            }
        }
    }
    let mut marks: HashMap<usize, usize> = HashMap::new();
    for &(over, target) in &declared {
        // A pair naming each other marks neither, and so does a note naming itself.
        let mutual = declared.contains(&(target, over));
        if mutual || !(notes[over].seen && notes[target].seen) {
            continue;
        }
        // Of one day's notes the later written wins, then by path.
        let rank = |i: usize| {
            let n = &notes[i];
            (n.said, written(n.id.as_deref(), n.file_ns), &n.path)
        };
        let held = marks.entry(target).or_insert(over);
        if rank(over) > rank(*held) {
            *held = over;
        }
    }
    marks
        .into_iter()
        .map(|(target, over)| (notes[target].path.as_str(), notes[over].path.as_str()))
        .collect()
}

/// A note that declares, or that a declaration names.
pub(crate) struct DeclNode {
    pub path: String,
    pub id: Option<String>,
    pub told_said: Option<String>,
    pub file_ns: i64,
}

/// Which notes declare which others, whatever the day and whichever view: each edge is the
/// declaring note, the note it names, and whether it corrects rather than supersedes it.
#[derive(Default)]
pub(crate) struct DeclarationGraph {
    pub nodes: Vec<DeclNode>,
    pub edges: Vec<(usize, usize, bool)>,
}

/// Which note each overtaken note is overtaken by, by path, on `today`: the newest of those that
/// declare it. A mark stands only when `seen`, which says for each node whether the view holds
/// it, holds both its notes.
pub(crate) fn resolve_overtakers<'a>(
    graph: &'a DeclarationGraph,
    today: Date,
    seen: &[bool],
) -> HashMap<&'a str, &'a str> {
    let nodes = &graph.nodes;
    let said_on: Vec<Option<Date>> = nodes
        .iter()
        .map(|n| said(n.told_said.as_deref(), today))
        .collect();
    // A correction is by construction the later note, whatever the two dates say.
    let declared: HashSet<(usize, usize)> = graph
        .edges
        .iter()
        .filter(|&&(over, target, corrects)| {
            let earlier = matches!((said_on[over], said_on[target]), (Some(a), Some(b)) if a < b);
            corrects || !earlier
        })
        .map(|&(over, target, _)| (over, target))
        .collect();
    let mut marks: HashMap<usize, usize> = HashMap::new();
    for &(over, target) in &declared {
        // A pair naming each other marks neither, and so does a note naming itself.
        let mutual = declared.contains(&(target, over));
        if mutual || !(seen[over] && seen[target]) {
            continue;
        }
        // Of one day's notes the later written wins, then by path.
        let rank = |i: usize| {
            let n = &nodes[i];
            (said_on[i], written(n.id.as_deref(), n.file_ns), &n.path)
        };
        let held = marks.entry(target).or_insert(over);
        if rank(over) > rank(*held) {
            *held = over;
        }
    }
    marks
        .into_iter()
        .map(|(target, over)| (nodes[target].path.as_str(), nodes[over].path.as_str()))
        .collect()
}

/// The columns of a note as a node.
const NODE: &str = "n.path, n.frontmatter_id, n.told_said,
                    MIN(COALESCE(NULLIF(n.birth_ns, 0), n.mtime_ns), n.mtime_ns)";

fn node(r: &rusqlite::Row<'_>) -> rusqlite::Result<DeclNode> {
    Ok(DeclNode {
        path: r.get(0)?,
        id: r.get(1)?,
        told_said: r.get(2)?,
        file_ns: r.get(3)?,
    })
}

/// The note or notes a name answers to: a second one makes it ambiguous, so none is kept.
struct Holders {
    path: String,
    many: bool,
}

/// The one note a name answers to, if it answers to one.
fn sole(held: Option<&Holders>) -> Option<&str> {
    held.filter(|h| !h.many).map(|h| h.path.as_str())
}

fn hold(holders: &mut HashMap<String, Holders>, name: &str, path: &str) {
    match holders.get_mut(name) {
        Some(held) => held.many = true,
        None => {
            holders.insert(
                name.to_owned(),
                Holders {
                    path: path.to_owned(),
                    many: false,
                },
            );
        }
    }
}

// Run once by the next `load_declarations` on this thread, between its scan of the notes and its
// read of the notes they name: where a test commits another connection's write.
#[cfg(test)]
thread_local! {
    static BETWEEN_READS: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn test_between_declaration_reads(hook: Box<dyn FnOnce()>) {
    BETWEEN_READS.with(|h| *h.borrow_mut() = Some(hook));
}

/// `name` lowercased into `into`, without a new string for the plain ASCII a path mostly is.
pub(crate) fn lower_into(into: &mut String, name: &str) {
    into.clear();
    if name.is_ascii() {
        into.push_str(name);
        into.make_ascii_lowercase();
    } else {
        into.push_str(&name.to_lowercase());
    }
}

/// What a note that declares names, in the lowercase the names are held by.
struct Declared {
    corrects: Option<String>,
    supersedes: Vec<(String, Option<String>)>,
}

/// The notes that declare, and those they name, read from `known` and nothing else: a declaration
/// is resolved over every note, so a name means the same in each view, but only the names a
/// declaration uses are looked for.
pub(crate) fn load_declarations(conn: &Connection) -> anyhow::Result<DeclarationGraph> {
    // One snapshot: a note deleted between the reads would leave an edge with no node.
    let tx = conn.unchecked_transaction()?;
    let conn = &*tx;
    let mut st = conn.prepare_cached(&format!(
        "SELECT {NODE}, n.corrects, n.supersedes FROM known n
         WHERE n.corrects IS NOT NULL OR n.supersedes IS NOT NULL"
    ))?;
    let mut graph = DeclarationGraph::default();
    let mut declared: Vec<Declared> = Vec::new();
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        graph.nodes.push(node(r)?);
        let corrects: Option<String> = r.get(4)?;
        let supersedes: Option<String> = r.get(5)?;
        declared.push(Declared {
            corrects: corrects.map(|c| c.to_lowercase()),
            supersedes: supersedes
                .iter()
                .flat_map(|s| s.lines())
                .map(supersedes_keys)
                .collect(),
        });
    }
    if graph.nodes.is_empty() {
        return Ok(graph);
    }
    let mut wanted_exact: HashSet<&str> = HashSet::new();
    let mut wanted_files: HashSet<&str> = HashSet::new();
    for d in &declared {
        wanted_exact.extend(d.corrects.as_deref());
        for (name, link) in &d.supersedes {
            for key in [Some(name), link.as_ref()].into_iter().flatten() {
                wanted_exact.insert(key);
                wanted_files.insert(key);
            }
        }
    }

    let mut exact: HashMap<String, Holders> = HashMap::new();
    let mut files: HashMap<String, Holders> = HashMap::new();
    let mut st = conn.prepare_cached("SELECT path, frontmatter_id FROM known")?;
    let mut lowered = String::new();
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let (path, id) = (r.get_ref(0)?.as_str()?, r.get_ref(1)?.as_str_or_null()?);
        for name in [Some(path), id].into_iter().flatten() {
            lower_into(&mut lowered, name);
            if wanted_exact.contains(lowered.as_str()) {
                hold(&mut exact, &lowered, path);
            }
        }
        let at = Path::new(path);
        for name in [at.file_name(), at.file_stem()].into_iter().flatten() {
            lower_into(&mut lowered, &name.to_string_lossy());
            if wanted_files.contains(lowered.as_str()) {
                hold(&mut files, &lowered, path);
            }
        }
    }
    // An id or a path first: a note at the vault root has its file name as its path.
    let named = |key: &str| sole(exact.get(key).or_else(|| files.get(key)));

    let mut declares: Vec<(usize, String, bool)> = Vec::new();
    for (over, d) in declared.iter().enumerate() {
        if let Some(target) = d.corrects.as_deref().and_then(|c| sole(exact.get(c))) {
            declares.push((over, target.to_owned(), true));
        }
        for (name, link) in &d.supersedes {
            let target = named(name).or_else(|| named(link.as_deref()?));
            declares.extend(target.map(|t| (over, t.to_owned(), false)));
        }
    }
    #[cfg(test)]
    if let Some(hook) = BETWEEN_READS.with(|h| h.borrow_mut().take()) {
        hook();
    }
    let declaring: HashSet<&str> = graph.nodes.iter().map(|n| n.path.as_str()).collect();
    let missing: HashSet<&str> = declares
        .iter()
        .map(|(_, target, _)| target.as_str())
        .filter(|target| !declaring.contains(target))
        .collect();
    let mut st = conn.prepare_cached(&format!(
        "SELECT {NODE} FROM known n WHERE n.path IN (SELECT value FROM json_each(?1))"
    ))?;
    let named_only = st
        .query_map([serde_json::to_string(&missing)?], node)?
        .collect::<Result<Vec<_>, _>>()?;
    graph.nodes.extend(named_only);
    let at: HashMap<&str, usize> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.path.as_str(), i))
        .collect();
    graph.edges = declares
        .iter()
        .map(|(over, target, corrects)| (*over, at[target.as_str()], *corrects))
        .collect();
    Ok(graph)
}

/// For each node of `graph`, whether `view` holds it.
pub(crate) fn seen_in(
    conn: &Connection,
    view: &str,
    graph: &DeclarationGraph,
) -> anyhow::Result<Vec<bool>> {
    let paths: Vec<&str> = graph.nodes.iter().map(|n| n.path.as_str()).collect();
    let mut st = conn.prepare_cached(&format!(
        "SELECT n.path FROM {view} n WHERE n.path IN (SELECT value FROM json_each(?1))"
    ))?;
    let held: HashSet<String> = st
        .query_map([serde_json::to_string(&paths)?], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(paths.iter().map(|p| held.contains(*p)).collect())
}

#[cfg(test)]
mod tests {
    use super::{
        DeclarationGraph, Named, about_past, latest, load_declarations, overtakers,
        resolve_overtakers, said, seen_in, supersedes_keys,
    };
    use jiff::civil::{Date, date};
    use rusqlite::Connection;
    use std::collections::HashMap;

    /// A note as the declarations see it, and whether the shared view holds it.
    struct Row {
        path: &'static str,
        id: Option<&'static str>,
        said: Option<&'static str>,
        corrects: Option<&'static str>,
        supersedes: Option<&'static str>,
        file_ns: i64,
        shared: bool,
    }

    const fn row(path: &'static str) -> Row {
        Row {
            path,
            id: None,
            said: None,
            corrects: None,
            supersedes: None,
            file_ns: 1_000_000_000,
            shared: true,
        }
    }

    /// Two ids minted a millisecond apart, the second the later.
    const EARLY: &str = "0195f2e0-0000-7000-8000-000000000001";
    const LATE: &str = "0195f2e0-0001-7000-8000-000000000002";

    fn rows() -> Vec<Row> {
        vec![
            // A correction by id, and by path, one of them dated before what it corrects.
            Row {
                id: Some("0195f2e0-0000-7000-8000-0000000000a1"),
                said: Some("2026-10-01"),
                ..row("kept/old.md")
            },
            Row {
                said: Some("2026-09-01"),
                corrects: Some("0195F2E0-0000-7000-8000-0000000000A1"),
                ..row("kept/fix-by-id.md")
            },
            Row {
                said: Some("2026-11-01"),
                ..row("kept/older.md")
            },
            Row {
                said: Some("2026-10-01"),
                corrects: Some("kept/older.md"),
                ..row("kept/fix-by-path.md")
            },
            // Supersedes by stem, file name, link, link with a heading, a flow list, two lines.
            Row {
                said: Some("2026-10-01"),
                ..row("plan/one.md")
            },
            Row {
                said: Some("2026-10-05"),
                supersedes: Some("one"),
                ..row("plan/by-stem.md")
            },
            Row {
                said: Some("2026-10-01"),
                ..row("plan/two.md")
            },
            Row {
                said: Some("2026-10-05"),
                supersedes: Some("Two.MD"),
                ..row("plan/by-file.md")
            },
            Row {
                said: Some("2026-10-01"),
                ..row("plan/three.md")
            },
            Row {
                said: Some("2026-10-05"),
                supersedes: Some("[[three|the third]]"),
                ..row("plan/by-link.md")
            },
            Row {
                said: Some("2026-10-01"),
                ..row("plan/four.md")
            },
            Row {
                said: Some("2026-10-05"),
                supersedes: Some("[[four#top]]"),
                ..row("plan/by-heading.md")
            },
            Row {
                said: Some("2026-10-01"),
                ..row("plan/five.md")
            },
            Row {
                said: Some("2026-10-05"),
                supersedes: Some("[five]"),
                ..row("plan/by-flow.md")
            },
            Row {
                said: Some("2026-10-01"),
                ..row("plan/six.md")
            },
            Row {
                said: Some("2026-10-01"),
                ..row("plan/seven.md")
            },
            Row {
                said: Some("2026-10-05"),
                supersedes: Some("six\n [[seven]]\nnothing-by-this-name"),
                ..row("plan/by-two-lines.md")
            },
            // A supersedes dated before its target does not hold.
            Row {
                said: Some("2026-11-20"),
                ..row("plan/eight.md")
            },
            Row {
                said: Some("2026-11-01"),
                supersedes: Some("eight"),
                ..row("plan/too-early.md")
            },
            // A name two notes answer to names neither, and an extension-less path answers twice.
            Row {
                said: Some("2026-10-01"),
                ..row("x/shared.md")
            },
            Row {
                said: Some("2026-10-01"),
                ..row("y/shared.md")
            },
            Row {
                said: Some("2026-10-05"),
                supersedes: Some("shared"),
                ..row("plan/by-ambiguous.md")
            },
            Row {
                said: Some("2026-10-01"),
                ..row("dir/bare")
            },
            Row {
                said: Some("2026-10-05"),
                supersedes: Some("bare"),
                ..row("plan/by-bare.md")
            },
            // A target whose path and id hold capitals, named in lowercase.
            Row {
                said: Some("2026-10-01"),
                ..row("plan/Nine.MD")
            },
            Row {
                id: Some("0195F2E0-0000-7000-8000-0000000000B2"),
                said: Some("2026-10-01"),
                ..row("plan/ten.md")
            },
            Row {
                said: Some("2026-10-05"),
                supersedes: Some("nine.md"),
                ..row("plan/by-capitals.md")
            },
            Row {
                said: Some("2026-10-05"),
                corrects: Some("0195f2e0-0000-7000-8000-0000000000b2"),
                ..row("plan/by-capital-id.md")
            },
            // A path wins over a file name, so a note at the root is found by its path.
            Row {
                said: Some("2026-10-01"),
                ..row("root.md")
            },
            Row {
                said: Some("2026-10-05"),
                supersedes: Some("root.md"),
                ..row("plan/by-root.md")
            },
            // A note naming itself, and a pair naming each other, the later one's day not come.
            Row {
                supersedes: Some("itself"),
                ..row("itself.md")
            },
            Row {
                said: Some("2026-12-05"),
                supersedes: Some("pair-b"),
                ..row("pair-a.md")
            },
            Row {
                said: Some("2026-12-01"),
                supersedes: Some("pair-a"),
                ..row("pair-b.md")
            },
            // Names in Greek capitals end in a sigma that lowercases whole as a final one.
            Row {
                said: Some("2026-10-01"),
                ..row("greek/\u{39f}\u{394}\u{39f}\u{3a3}.md")
            },
            Row {
                said: Some("2026-10-05"),
                supersedes: Some("\u{3bf}\u{3b4}\u{3bf}\u{3c2}"),
                ..row("greek/by-name.md")
            },
            // Two declare one note on one day: the later minted id wins.
            Row {
                said: Some("2026-10-01"),
                ..row("many/target.md")
            },
            Row {
                said: Some("2026-10-05"),
                id: Some(LATE),
                supersedes: Some("many/target.md"),
                ..row("many/a.md")
            },
            Row {
                said: Some("2026-10-05"),
                id: Some(EARLY),
                supersedes: Some("many/target.md"),
                ..row("many/b.md")
            },
            // Four without an id: the later file, then the later path.
            Row {
                said: Some("2026-10-01"),
                ..row("many/target2.md")
            },
            Row {
                said: Some("2026-10-05"),
                supersedes: Some("many/target2.md"),
                file_ns: 9_000_000_000_000,
                ..row("many/c.md")
            },
            Row {
                said: Some("2026-10-05"),
                supersedes: Some("many/target2.md"),
                file_ns: 9_000_000_000_000,
                ..row("many/d.md")
            },
            Row {
                said: Some("2026-10-05"),
                supersedes: Some("many/target2.md"),
                file_ns: 5_000_000_000_000,
                ..row("many/e.md")
            },
            Row {
                said: Some("2026-10-05"),
                supersedes: Some("many/target2.md"),
                ..row("many/z.md")
            },
            // Held by the first view only: a mark stands only when the view holds both notes.
            Row {
                shared: false,
                said: Some("2026-10-01"),
                ..row("private/old.md")
            },
            Row {
                said: Some("2026-10-05"),
                supersedes: Some("private/old.md"),
                ..row("plan/by-private.md")
            },
            Row {
                shared: false,
                said: Some("2026-10-05"),
                supersedes: Some("one"),
                ..row("private/new.md")
            },
            // Notes that declare nothing and are named by nobody.
            row("plain/a.md"),
            row("plain/b.md"),
        ]
    }

    fn database(rows: &[Row]) -> Connection {
        let conn = crate::db::open_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE known(path TEXT, frontmatter_id TEXT, told_said TEXT, corrects TEXT,
                                supersedes TEXT, birth_ns INTEGER, mtime_ns INTEGER);
             CREATE TABLE notes(path TEXT);
             CREATE TABLE shared_notes(path TEXT);",
        )
        .unwrap();
        for r in rows {
            conn.execute(
                "INSERT INTO known VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6)",
                rusqlite::params![r.path, r.id, r.said, r.corrects, r.supersedes, r.file_ns],
            )
            .unwrap();
            conn.execute("INSERT INTO notes VALUES (?1)", [r.path])
                .unwrap();
            if r.shared {
                conn.execute("INSERT INTO shared_notes VALUES (?1)", [r.path])
                    .unwrap();
            }
        }
        conn
    }

    /// Every note, as the whole-index reading names them.
    fn named(rows: &[Row], today: Date, view: &str) -> Vec<Named> {
        rows.iter()
            .map(|r| Named {
                path: r.path.to_string(),
                id: r.id.map(str::to_string),
                said: said(r.said, today),
                corrects: r.corrects.map(str::to_string),
                supersedes: r.supersedes.map(str::to_string),
                seen: view == "notes" || r.shared,
                file_ns: r.file_ns,
            })
            .collect()
    }

    fn targeted(
        graph: &DeclarationGraph,
        conn: &Connection,
        view: &str,
        today: Date,
    ) -> HashMap<String, String> {
        let seen = seen_in(conn, view, graph).unwrap();
        resolve_overtakers(graph, today, &seen)
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn declaration_graph_matches_full_overtakers_across_dates_and_views() {
        let rows = rows();
        let conn = database(&rows);
        let graph = load_declarations(&conn).unwrap();
        // The graph holds the declaring notes and the notes they name, and no more.
        assert!(!graph.nodes.iter().any(|n| n.path.starts_with("plain/")));
        let mut kinds = 0;
        for today in [
            date(2026, 9, 15),
            date(2026, 11, 28),
            date(2026, 12, 2),
            date(2026, 12, 10),
        ] {
            for view in ["notes", "shared_notes"] {
                let all = named(&rows, today, view);
                let want: HashMap<String, String> = overtakers(&all)
                    .into_iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect();
                assert_eq!(targeted(&graph, &conn, view, today), want, "{today} {view}");
                kinds += want.len();
            }
        }
        assert!(kinds > 40, "{kinds} marks held");
    }

    /// The marks worked out by hand for the whole index on a day after every note's.
    #[test]
    fn declarations_resolve_as_each_form_says() {
        let rows = rows();
        let conn = database(&rows);
        let graph = load_declarations(&conn).unwrap();
        let marks = targeted(&graph, &conn, "notes", date(2026, 12, 10));
        let want = [
            ("kept/old.md", "kept/fix-by-id.md"),
            ("kept/older.md", "kept/fix-by-path.md"),
            ("plan/one.md", "private/new.md"),
            ("plan/two.md", "plan/by-file.md"),
            ("plan/three.md", "plan/by-link.md"),
            ("plan/four.md", "plan/by-heading.md"),
            ("plan/five.md", "plan/by-flow.md"),
            ("plan/six.md", "plan/by-two-lines.md"),
            ("plan/seven.md", "plan/by-two-lines.md"),
            ("plan/Nine.MD", "plan/by-capitals.md"),
            ("plan/ten.md", "plan/by-capital-id.md"),
            ("root.md", "plan/by-root.md"),
            ("pair-b.md", "pair-a.md"),
            ("greek/\u{39f}\u{394}\u{39f}\u{3a3}.md", "greek/by-name.md"),
            ("many/target.md", "many/a.md"),
            ("many/target2.md", "many/d.md"),
            ("private/old.md", "plan/by-private.md"),
        ];
        let want: HashMap<String, String> = want
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        assert_eq!(marks, want);
        // The shared view holds neither private note, so neither mark stands in it.
        let shared = targeted(&graph, &conn, "shared_notes", date(2026, 12, 10));
        assert_eq!(shared["plan/one.md"], "plan/by-stem.md");
        assert!(!shared.contains_key("private/old.md"));
    }

    #[test]
    fn a_name_is_read_as_a_path_or_a_link() {
        assert_eq!(supersedes_keys(" Plan.MD "), ("plan.md".to_string(), None));
        let link = |text| supersedes_keys(text).1;
        assert_eq!(link("[[Plan|the plan]]").as_deref(), Some("plan"));
        assert_eq!(link("[[plan#top]]").as_deref(), Some("plan"));
        assert_eq!(link("[plan]").as_deref(), Some("plan"));
        assert_eq!(link("[[ plan ]]").as_deref(), Some("plan"));
        assert_eq!(link("[plan"), None);
    }

    #[test]
    fn only_the_trigger_phrases_trigger() {
        for yes in [
            "what was the latest decision we made on watering",
            "Newest rulings, please",
            "most recent change to the plan",
            "the latest watering decisions",
            "any latest updates?",
            // The third word after is the furthest that counts.
            "latest watering rota change",
        ] {
            assert!(latest(yes).is_some(), "{yes}");
        }
        for no in [
            "the latest.json file has a note",
            "how does the current vent setup work",
            "current decision on watering",
            "most recent version of the plan",
            "latest watering and planting decision",
            "a recent decision on watering",
            "latest watering and planting direction decision",
            "decision on the latest model",
        ] {
            assert_eq!(latest(no), None, "{no}");
        }
    }

    #[test]
    fn the_frame_is_removed_up_to_the_topic() {
        let topic = |q| latest(q).flatten();
        assert_eq!(
            topic("what was the latest decision we made on watering / planting direction for the orchard")
                .as_deref(),
            Some("watering / planting direction for the orchard")
        );
        assert_eq!(
            topic("most recent ruling about Sam").as_deref(),
            Some("Sam")
        );
        assert_eq!(topic("latest decision on"), None);
        assert_eq!(topic("latest decision?"), None);
        assert_eq!(
            topic("latest decision, orchard watering").as_deref(),
            Some("orchard watering")
        );
        assert_eq!(
            topic("latest decision orchard watering planting direction").as_deref(),
            Some("orchard watering planting direction")
        );
    }

    #[test]
    fn a_question_naming_a_past_time_is_about_the_past() {
        for q in [
            "what were the contract rates in October",
            "price on 2026-11-20",
            "price on 27 Nov 2026",
            "what did we say on Tuesday",
            "the plan yesterday",
            "last week's rota",
            "the rota last month",
            "what we used to charge",
            "was it a flat fee",
            "the price two weeks ago",
            "what we charged previously",
        ] {
            assert!(about_past(q), "{q}");
        }
    }

    #[test]
    fn a_question_about_now_is_not_about_the_past() {
        for q in [
            "what is the price now",
            "the plan today",
            "this week's rota",
            "price offer minimum floor",
            "may we book the hall",
            "what did we decide on hall rental",
            "what were the terms",
            "the last step of the setup",
            "meet consent screen before joining a call",
            "the latest decision on rental",
        ] {
            assert!(!about_past(q), "{q}");
        }
    }
}
