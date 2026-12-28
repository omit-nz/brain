use std::path::{Component, Path};

use jiff::tz::TimeZone;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::dates::candidates;
use crate::disclosure::{Disclosure, Place, disclosure, silent};
use crate::frontmatter::{Frontmatter, Split, Value, text_of};
use crate::links::wikilinks;
use crate::matching;
use crate::prose::prose;
use crate::sharing::named_private;
use crate::vault::{Layout, POSTED, is_post};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Knowledge,
    /// Working memory: how we work here.
    Rule,
    History,
}

impl Kind {
    /// The `kind` value as written in frontmatter and stored in the index; anything else reads as
    /// knowledge.
    pub fn parse(v: &str) -> Kind {
        match v {
            "rule" => Kind::Rule,
            "history" => Kind::History,
            _ => Kind::Knowledge,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Knowledge => "knowledge",
            Kind::Rule => "rule",
            Kind::History => "history",
        }
    }

    fn from_value(v: Option<String>) -> Kind {
        v.as_deref().map_or(Kind::Knowledge, Kind::parse)
    }
}

#[derive(Debug, Clone)]
pub struct Note {
    pub id: Option<Uuid>,
    pub key: String,
    pub title: String,
    pub tags: Vec<String>,
    pub kind: Kind,
    pub owner: Option<String>,
    pub review: Option<jiff::civil::Date>,
    pub confirmed: Option<jiff::civil::Date>,
    /// `open` or `done`; any other value is no status.
    pub status: Option<String>,
    /// The lines brain mirrors into its record, each as written; `None` when the frontmatter does
    /// not parse, so the file says nothing of them, not that they are gone.
    pub lines: Option<Lines>,
    /// The title the note gives itself, in frontmatter or a first heading; never its file name.
    pub own_title: Option<String>,
    pub disclosure: Disclosure,
    /// The filters that match the note, by name.
    pub filters: Vec<&'static str>,
    /// Shared by a release before the shared folder only because its frontmatter says nothing.
    pub silent: bool,
    pub body: String,
    pub links: Vec<String>,
    /// When the note says it was written, the candidates in the order they are tried.
    pub dates: Vec<jiff::civil::Date>,
    /// Where each of `dates` came from: `date`, `created`, `name`, `line`, `memory-line` or
    /// `modified`.
    pub said_from: Vec<&'static str>,
    /// The note this one says it corrects, as written.
    pub corrects: Option<String>,
    /// What this one says it supersedes, as written, one name to a line.
    pub supersedes: Option<String>,
    pub hash: [u8; 32],
}

/// The frontmatter lines a person can tell brain something with, each as written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lines {
    pub owner: Option<String>,
    pub confirmed: Option<String>,
    pub review: Option<String>,
    pub status: Option<String>,
}

/// Who a note says it belongs to; `None` is nobody. Somebody it does not name in words, as a
/// list, a nested key or broken frontmatter, is the empty name, which is no one's: never anyone's
/// to confirm, and never replaced.
pub fn owner(split: &Split<'_>) -> Option<String> {
    let fm = match &split.fm {
        Ok(fm) => fm.as_ref()?,
        Err(_) => return Some(String::new()),
    };
    match fm.get("owner") {
        None => fm.misplaced("owner").then(String::new),
        // YAML's spellings of nothing.
        Some(Value::Text(t))
            if matches!(
                t.as_str(),
                "" | "~" | "null" | "Null" | "NULL" | "\"\"" | "''"
            ) =>
        {
            None
        }
        value => Some(text_of(value).unwrap_or_default()),
    }
}

/// The frontmatter key that names what a note replaces.
pub const SUPERSEDES: &str = "supersedes";

/// What `fm` says its note supersedes, as written, one name to a line.
pub fn supersedes_of(fm: &Frontmatter) -> Option<String> {
    match fm.get(SUPERSEDES) {
        Some(Value::List(v)) => Some(v.join("\n")),
        other => text_of(other),
    }
}

/// The day a post's `posted` moment was where the person is.
pub fn posted_day(posted: &str) -> Option<jiff::civil::Date> {
    let at = posted.parse::<jiff::Timestamp>().ok()?;
    Some(at.to_zoned(TimeZone::system()).date())
}

/// When a post in a file named `20261126T080000Z-...` was posted.
pub fn posted_at(file: &str) -> Option<jiff::Timestamp> {
    let t = file.get(..16)?;
    let zoned = jiff::fmt::strtime::parse("%Y%m%dT%H%M%SZ", t)
        .ok()?
        .to_datetime()
        .ok()?
        .to_zoned(TimeZone::UTC)
        .ok()?;
    Some(zoned.timestamp())
}

/// A vault path as stored and printed everywhere: components joined with `/` on every platform.
pub fn rel_key(rel: &Path) -> String {
    rel.components()
        .filter_map(|c| match c {
            Component::Normal(p) => Some(p.to_string_lossy()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

impl Note {
    /// Never fails: broken frontmatter gives a note with no metadata, the whole text as its body,
    /// and nothing disclosed.
    pub fn parse(rel: &Path, raw: &str, place: Place) -> Note {
        let split = Split::parse(raw);
        let fm = split.fm.as_ref().ok().and_then(|f| f.as_ref());
        let get = |k: &str| fm.and_then(|f| text_of(f.get(k)));
        let tags = match fm.and_then(|f| f.get("tags")) {
            Some(Value::List(v)) => v,
            Some(Value::Text(t)) if !t.is_empty() => vec![t],
            _ => Vec::new(),
        };
        let heading = prose(split.body)
            .find_map(|l| l.strip_prefix("# "))
            .map(|h| h.trim().to_string());
        let stem = rel
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let posted = get(POSTED)
            .filter(|_| is_post(rel))
            .and_then(|t| posted_day(&t))
            .map(|d| (d.to_string(), "posted"));
        let written = posted
            .or_else(|| get("date").map(|d| (d, "date")))
            .or_else(|| get("created").map(|d| (d, "created")));
        let (dates, said_from) = candidates(
            written.as_ref().map(|(d, key)| (d.as_str(), *key)),
            &stem,
            split.body,
            Layout::default().is_memory(rel),
            get("modified").as_deref(),
        )
        .into_iter()
        .unzip();
        let lines = Lines {
            owner: get("owner"),
            confirmed: get("confirmed"),
            review: get("review"),
            status: get("status"),
        };
        let own_title = get("title").or(heading);
        let said = match place {
            Place::Kept if named_private(rel) => Place::Private,
            place => place,
        };
        Note {
            id: get("id").and_then(|s| Uuid::parse_str(&s).ok()),
            key: rel_key(rel),
            dates,
            said_from,
            corrects: get("corrects"),
            supersedes: fm.and_then(supersedes_of),
            title: own_title.clone().unwrap_or(stem),
            own_title,
            tags,
            kind: Kind::from_value(get("kind")),
            owner: owner(&split),
            review: lines.review.as_deref().and_then(|s| s.parse().ok()),
            confirmed: lines.confirmed.as_deref().and_then(|s| s.parse().ok()),
            status: lines
                .status
                .clone()
                .filter(|s| matches!(s.as_str(), "open" | "done")),
            lines: split.fm.is_ok().then_some(lines),
            disclosure: disclosure(&split, said),
            filters: matching(&split).map(|f| f.name).collect(),
            silent: silent(&split, place),
            body: split.body.to_string(),
            links: wikilinks(split.body),
            hash: Sha256::digest(raw.as_bytes()).into(),
        }
    }
}
