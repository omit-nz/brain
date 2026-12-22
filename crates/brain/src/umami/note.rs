//! The week's note: the totals, the top pages and sources, and the pages the person named. A
//! later pull of the week never replaces a note for another website, or one that holds more page
//! views than it read, whatever the reason it read fewer: the note may be the only copy.

use std::path::PathBuf;

use brain_note::holds_secret;
use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::client::{LIMIT, Row, Stats};
use crate::feed::{Week, cell, cut, field, one_line};
use crate::import::provider::{Rendered, id_of, note};

/// Rows of each list the note shows.
const TOP: usize = 10;
/// The most of a path or source a note shows.
const SHOWN: usize = 100;
/// The frontmatter keys a later pull reads back: the page views, and the website.
const VIEWS: &str = "page_views";
const SITE: &str = "website";

/// What a pull read, ready to write.
pub(crate) struct Read {
    pub website: String,
    pub stats: Stats,
    pub paths: Vec<Row>,
    pub sources: Vec<Row>,
}

/// A path or source as brain keeps it: nothing from `?` or `#` on (a query can hold an email
/// address, and Umami keeps the hash in the path), no backticks, since it is written as code, on
/// one line, and every closing slash off but for `/` alone. Backticks go first, so white space
/// they stood beside is folded with the rest. Anyone can send a page view with any path.
pub(crate) fn path(text: &str) -> String {
    let head = text.split(['?', '#']).next().unwrap_or_default();
    let line = cell(&head.replace('`', ""));
    let bare = line.trim_end_matches(['/', ' ']);
    match bare.is_empty() {
        true if line.starts_with('/') => "/".into(),
        _ => bare.to_string(),
    }
}

/// A row as the note shows it: its path, its visitors, and whether that is only the least it had.
struct Shown {
    path: String,
    visitors: u64,
    at_least: bool,
}

impl Shown {
    fn count(&self) -> String {
        match self.at_least {
            true => format!("at least {}", self.visitors),
            false => self.visitors.to_string(),
        }
    }

    /// Its table row, the path written as code so no stranger's text is read as HTML, a link or
    /// emphasis; or hidden, when the row would look like a key and stop the note.
    fn row(&self) -> String {
        self.row_saying(&self.count())
    }

    /// The row is hidden when it looks like a key whole, or as it would be written: a cut can
    /// split a key, and it can also make one, closing no brace a placeholder opened.
    fn row_saying(&self, n: &str) -> String {
        if self.path.is_empty() {
            return format!("| (none) | {n} |\n");
        }
        let written = format!("| `{}` | {n} |\n", cut(self.path.clone(), SHOWN));
        if holds_secret(&format!("| `{}` | {n} |", self.path)) || holds_secret(&written) {
            return format!("| (hidden, it looks like a key) | {n} |\n");
        }
        written
    }
}

/// `rows` merged by their whole path as brain keeps it, most visitors first. Umami counts distinct
/// visitors, which cannot be added, so a merged row is at least its largest; and every count from
/// a list Umami cut at its limit is at least what it says, since rows past the cut may share it.
fn fold(rows: &[Row]) -> Vec<Shown> {
    let full = rows.len() >= LIMIT;
    let mut out: Vec<Shown> = Vec::new();
    for (x, n) in rows {
        let p = path(x);
        match out.iter_mut().find(|s| s.path == p) {
            Some(s) => {
                s.visitors = s.visitors.max(*n);
                s.at_least = true;
            }
            None => out.push(Shown {
                path: p,
                visitors: *n,
                at_least: full,
            }),
        }
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.visitors));
    out
}

/// The row of a page the person named; `listed` is how many rows Umami sent.
fn named(page: &str, paths: &[Shown], listed: usize) -> String {
    let page = path(page);
    let found = paths.iter().find(|s| s.path == page);
    let s = Shown {
        path: page,
        visitors: found.map_or(0, |s| s.visitors),
        at_least: found.is_some_and(|s| s.at_least),
    };
    match found {
        // Absent from a list Umami cut at its limit: it may be past the cut, not at 0.
        None if listed >= LIMIT => s.row_saying(&format!("not in the first {LIMIT} pages")),
        _ => s.row(),
    }
}

fn table(head: &str, rows: &[Shown]) -> String {
    if rows.is_empty() {
        return "None this week.\n".into();
    }
    let mut t = format!("| {head} | Visitors |\n|---|---|\n");
    for s in rows.iter().take(TOP) {
        t.push_str(&s.row());
    }
    t
}

pub(crate) struct Parts<'a> {
    pub read: &'a Read,
    pub week: Week,
    /// Whether the week had ended when it was read.
    pub over: bool,
    pub pages: &'a [String],
    pub host: &'a str,
    pub now: Timestamp,
    pub tz: &'a TimeZone,
    pub me: &'a str,
}

pub(crate) fn render(p: &Parts) -> anyhow::Result<Rendered> {
    let label = p.week.label();
    let s = &p.read.stats;
    let mut b = format!(
        "# Umami, week {label}\n\n{} to {}, as Umami at {} counted it, read on {}. Visitors in a \
         list are counted once for each row, so the rows do not add up to the week's \
         visitors.\n",
        p.week.monday,
        p.week.sunday(),
        one_line(p.host, SHOWN),
        p.now.to_zoned(p.tz.clone()).date(),
    );
    if !p.over {
        b.push_str("\nThis week is not over; read it again after Sunday.\n");
    }
    b.push_str(&format!(
        "\n## The week\n\n| Visits | Visitors | Page views |\n|---|---|---|\n| {} | {} | {} |\n",
        s.visits, s.visitors, s.views,
    ));
    if *s == Stats::default() {
        b.push_str(
            "\nNo visits recorded; if the site had visits, check that its script is in place.\n",
        );
    }
    let paths = fold(&p.read.paths);
    b.push_str("\n## Top pages\n\n");
    b.push_str(&table("Page", &paths));
    b.push_str("\n## Top sources\n\n");
    b.push_str(&table("Source", &fold(&p.read.sources)));
    b.push_str(
        "\nDirect visits have no source and are not in this list, so the sources do not add up \
         to all visitors.\n",
    );
    if !p.pages.is_empty() {
        b.push_str("\n## Pages you named\n\n| Page | Visitors |\n|---|---|\n");
        for page in p.pages {
            b.push_str(&named(page, &paths, p.read.paths.len()));
        }
    }
    let title = format!("Umami visits, week {label}");
    let views = s.views.to_string();
    // The day search dates the note by: nothing else in it holds one.
    let monday = p.week.monday.to_string();
    let fields = [
        ("title", title.as_str()),
        ("date", monday.as_str()),
        ("source", "umami"),
        ("week", label.as_str()),
        (SITE, p.read.website.as_str()),
        (VIEWS, views.as_str()),
    ];
    Ok(Rendered {
        rel: PathBuf::from("feeds")
            .join("umami")
            .join(format!("{label}.md")),
        text: note(&id_of(&format!("umami:{label}")), &fields, p.me, &b)?,
    })
}

/// Why a note that reads `old` is kept over `read`, if it is: one for another website, or one
/// that holds more page views than this pull read. The writer asks it of the note as it read it.
/// A note that says neither goes on, and the writer keeps a note the person changed.
pub(crate) fn kept(old: &str, read: &Read) -> Option<String> {
    let views = field(old, VIEWS).and_then(|n| n.trim().parse::<u64>().ok());
    let why = if field(old, SITE).is_some_and(|w| w != read.website) {
        "it is for another website"
    } else if views.is_some_and(|v| v > read.stats.views) {
        "it holds more page views than this pull read"
    } else {
        return None;
    };
    Some(format!(
        "kept as it was; {why}; to take this pull instead, delete the note and pull again, and \
         lines you added to it go too"
    ))
}

/// Writes `rendered`, the note of `read`, under `root`: the writer's outcome, or why the note
/// there was kept.
pub(crate) fn save(
    root: &std::path::Path,
    rendered: &Rendered,
    read: &Read,
) -> anyhow::Result<Result<crate::import::provider::Outcome, String>> {
    let why = std::cell::RefCell::new(None);
    let o = crate::import::provider::write_keeping(root, std::slice::from_ref(rendered), &|old| {
        let k = kept(old, read);
        let keep = k.is_some();
        *why.borrow_mut() = k;
        keep
    })?;
    match why.into_inner() {
        Some(kept) if !o.held.is_empty() => Ok(Err(kept)),
        _ => Ok(Ok(o)),
    }
}
