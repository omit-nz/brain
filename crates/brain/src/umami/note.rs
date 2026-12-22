//! The week's note: the totals, the top pages and sources, and the pages the person named.

use std::path::PathBuf;

use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::client::{LIMIT, Row, Stats};
use crate::feed::{Week, one_line};
use crate::import::provider::{Rendered, id_of, note};

/// Rows of each list the note shows.
const TOP: usize = 10;
/// The most of a path or source a note shows.
const SHOWN: usize = 100;

/// What a pull read, ready to write.
pub(crate) struct Read {
    pub stats: Stats,
    pub paths: Vec<Row>,
    pub sources: Vec<Row>,
}

/// A path as brain keeps it: nothing from `?` or `#` on, since a query can hold an email address,
/// on one line and cut. Anyone can send a page view with any path.
pub(crate) fn path(text: &str) -> String {
    let bare = text.split(['?', '#']).next().unwrap_or_default();
    one_line(bare, SHOWN)
}

/// What the note says of a page the person named.
fn named(page: &str, paths: &[Row]) -> String {
    match paths.iter().find(|(p, _)| path(p) == page) {
        Some((_, n)) => n.to_string(),
        // Absent from a list Umami cut at its limit: it may be past the cut, not at 0.
        None if paths.len() >= LIMIT => format!("not in the first {LIMIT} pages"),
        None => "0".into(),
    }
}

fn table(head: &str, rows: &[Row]) -> String {
    if rows.is_empty() {
        return "None this week.\n".into();
    }
    let mut t = format!("| {head} | Visitors |\n|---|---|\n");
    for (x, n) in rows.iter().take(TOP) {
        let x = path(x);
        let x = if x.is_empty() { "(none)".into() } else { x };
        t.push_str(&format!("| {x} | {n} |\n"));
    }
    t
}

pub(crate) struct Parts<'a> {
    pub read: &'a Read,
    pub week: Week,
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
         visitors.\n\n## The week\n\n| Visits | Visitors | Page views |\n|---|---|---|\n| {} | {} \
         | {} |\n",
        p.week.monday,
        p.week.sunday(),
        one_line(p.host, SHOWN),
        p.now.to_zoned(p.tz.clone()).date(),
        s.visits,
        s.visitors,
        s.views,
    );
    if *s == Stats::default() {
        b.push_str(
            "\nNo visits recorded; if the site had visits, check that its script is in place.\n",
        );
    }
    b.push_str("\n## Top pages\n\n");
    b.push_str(&table("Page", &p.read.paths));
    b.push_str("\n## Top sources\n\n");
    b.push_str(&table("Source", &p.read.sources));
    b.push_str(
        "\nDirect visits have no source and are not in this list, so the sources do not add up \
         to all visitors.\n",
    );
    if !p.pages.is_empty() {
        b.push_str("\n## Pages you named\n\n| Page | Visitors |\n|---|---|\n");
        for page in p.pages {
            b.push_str(&format!(
                "| {} | {} |\n",
                path(page),
                named(&path(page), &p.read.paths)
            ));
        }
    }
    let title = format!("Umami visits, week {label}");
    let fields = [
        ("title", title.as_str()),
        ("source", "umami"),
        ("week", label.as_str()),
    ];
    Ok(Rendered {
        rel: PathBuf::from("feeds")
            .join("umami")
            .join(format!("{label}.md")),
        text: note(&id_of(&format!("umami:{label}")), &fields, p.me, &b)?,
    })
}
