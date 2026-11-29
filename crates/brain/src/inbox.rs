//! The inbox: what was captured and not yet kept. Keeping records that the person kept the note
//! and moves it out; skipping archives it. Nothing here deletes.

use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};
use brain_note::gate::{self, GateFacts};
use brain_note::{Disclosure, Entry, Note, Place, Split, Value, Vault, disclosure, owner, rel_key};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, archive, archive_name, is_link, rename_within};
use clap::ValueEnum;
use jiff::ToSpan;
use jiff::civil::Date;

use crate::capture::confirmed;
use crate::config::Config;
use crate::import;
use crate::out::terminal;

/// learning-loop's folders a kept note moves to.
#[derive(Clone, Copy, ValueEnum)]
pub enum Dest {
    Fleeting,
    Permanent,
    Literature,
    Maps,
}

impl Dest {
    pub fn folder(self) -> &'static str {
        match self {
            Dest::Fleeting => "1-fleeting",
            Dest::Literature => "2-literature",
            Dest::Permanent => "3-permanent",
            Dest::Maps => "5-maps",
        }
    }
}

struct Item {
    rel: PathBuf,
    id: Option<uuid::Uuid>,
    date: String,
    title: String,
    facts: GateFacts,
    broken: bool,
}

/// Inbox notes, oldest `date` first, then by path.
fn items(vault: &Vault) -> Vec<Item> {
    let mut out: Vec<Item> = vault
        .walk()
        .filter_map(|e| match e {
            Entry::Note {
                rel,
                place: Place::Inbox,
            } => Some(rel),
            _ => None,
        })
        .filter_map(|rel| {
            let raw = vault.read(&rel).ok()?;
            let split = Split::parse(&raw);
            let note = Note::parse(&rel, &raw, Place::Inbox);
            let fm = split.fm.as_ref().ok().and_then(Option::as_ref);
            let date = match fm.and_then(|f| f.get("date")) {
                Some(Value::Text(d)) => d,
                _ => String::new(),
            };
            Some(Item {
                facts: gate::facts(&note, &split),
                broken: split.fm.is_err(),
                id: note.id,
                title: note.title,
                rel,
                date,
            })
        })
        .collect();
    out.sort_by(|a, b| (&a.date, &a.rel).cmp(&(&b.date, &b.rel)));
    out
}

/// The inbox note `target` names, by id or by its path in the vault.
fn find(vault: &Vault, target: &str) -> anyhow::Result<Item> {
    let id = uuid::Uuid::parse_str(target).ok();
    items(vault)
        .into_iter()
        .find(|i| match id {
            Some(id) => i.id == Some(id),
            None => rel_key(&i.rel) == target,
        })
        .with_context(|| format!("no note in the inbox is {target}"))
}

pub fn list(vault: &Vault) -> anyhow::Result<()> {
    let items = items(vault);
    if items.is_empty() {
        println!("the inbox is empty");
    }
    for i in &items {
        let f = &i.facts;
        let date = if i.date.is_empty() {
            "no date"
        } else {
            &i.date
        };
        let line = format!(
            "{date}  {}  {}\n    markers: {}; links {}; source {}; {} lines; missing: {}; route: {:?}",
            rel_key(&i.rel),
            i.title,
            if f.markers.is_empty() {
                "none".into()
            } else {
                f.markers.join(" ")
            },
            f.wikilinks,
            if f.has_source { "yes" } else { "no" },
            f.body_lines,
            if f.missing_keys.is_empty() {
                "none".into()
            } else {
                f.missing_keys.join(", ")
            },
            gate::route(f, None, false),
        );
        let line = if i.broken {
            format!(
                "{line}\n    frontmatter is broken: the note stays private and brain writes nothing into it"
            )
        } else {
            line
        };
        println!("{}", terminal(&line));
    }
    Ok(())
}

/// A note just kept, where it now is; it has a review date unless its frontmatter cannot be read.
pub struct Kept {
    pub path: String,
    pub id: Option<uuid::Uuid>,
    pub title: String,
    pub review: Option<Date>,
}

/// What `me` may keep or skip: their own note, or nobody's.
fn theirs_to_sort(split: &Split<'_>, me: &str, rel: &Path) -> anyhow::Result<()> {
    ensure!(
        owner(split).is_none_or(|name| name == me),
        "{} is another person's note, or its owner cannot be read",
        rel_key(rel)
    );
    Ok(())
}

/// Moves the inbox note `target` into `to`, saying first, in the note, that the person kept it `today`:
/// confirmed, a review `days` on, and private unless it says otherwise. The words are written
/// while the note is still in the inbox and it moves last, so a keep cut short is still waiting.
/// A note whose frontmatter cannot be read is private as it stands, and moves unchanged.
pub fn keep(
    dirs: &Dirs,
    config: &Config,
    vault: &Vault,
    today: Date,
    target: &str,
    to: Dest,
    shown: Option<&str>,
) -> anyhow::Result<Kept> {
    let item = find(vault, target)?;
    let Some(name) = item.rel.file_name() else {
        bail!("{} has no file name", rel_key(&item.rel));
    };
    let _held = Lock::acquire(&dirs.data.join(import::LOCK))?;
    let raw = read_as(vault, &item.rel, shown)?;
    let folder = vault.root.join(to.folder());
    // Found out before the note is written, so a keep that cannot move changes nothing.
    ensure!(
        !is_link(&folder) && (folder.is_dir() || !folder.exists()),
        "{} is not a folder brain can move a note into",
        to.folder()
    );
    let dest = archive_name(&vault.root, Path::new(name), Path::new(to.folder()), |_| {
        false
    });
    let split = Split::parse(&raw);
    let mut review = None;
    if split.fm.is_ok() {
        theirs_to_sort(&split, &config.me, &item.rel)?;
        let on = today.checked_add(config.review_days().days())?;
        let text = confirmed(&raw, &config.me, today, on)?;
        // Decided by the note as it was, never by what the keep's own lines left of it.
        let text = match shares(&raw) {
            Some(_) => text,
            None => private(&text)?,
        };
        import::rewrite_one(dirs, vault, item.rel.clone(), raw, text)?;
        review = Some(on);
    }
    rename_within(&vault.root, &item.rel, &dest)
        .with_context(|| format!("moving {} to {}", rel_key(&item.rel), rel_key(&dest)))?;
    Ok(Kept {
        path: rel_key(&dest),
        id: item.id,
        title: item.title,
        review,
    })
}

/// `raw`, which has frontmatter, saying it is private: a kept note is not shared until its person
/// has been asked. A `visibility` written twice reads as private as it is.
fn private(raw: &str) -> anyhow::Result<String> {
    let mut split = Split::parse(raw);
    if let Ok(Some(fm)) = split.fm.as_mut()
        && fm.get("visibility") != Some(Value::Conflict)
    {
        fm.set("visibility", "private")
            .map_err(|_| anyhow::anyhow!("its frontmatter cannot take visibility"))?;
    }
    Ok(split.render())
}

/// The note at `rel`, refused when it is not the one `shown` names, so an answer is never applied
/// to words the person did not see. `shown` is the start of the file's hash, given by a caller
/// that showed it. Read under the import lock the caller holds.
pub fn read_as(vault: &Vault, rel: &Path, shown: Option<&str>) -> anyhow::Result<String> {
    let raw = vault
        .read(rel)
        .map_err(|why| anyhow::anyhow!("{}: {}", rel_key(rel), why.describe()))?;
    ensure!(
        shown.is_none_or(|seen| import::hash(raw.as_bytes()).starts_with(seen)),
        "{} changed since it was shown; call inbox again",
        rel_key(rel)
    );
    Ok(raw)
}

/// What others will see of the note `raw` once it is kept, when that is anything: only what it
/// says itself now, since keeping makes every other note private. The keep and the question that
/// goes before it both decide by this.
pub fn shares(raw: &str) -> Option<Disclosure> {
    let split = Split::parse(raw);
    let declared = matches!(&split.fm, Ok(Some(fm)) if fm.get("visibility").is_some());
    Some(disclosure(&split, Place::Kept)).filter(|seen| declared && *seen != Disclosure::Private)
}

/// Archives the inbox note `target`, and says where it went.
pub fn skip(
    dirs: &Dirs,
    vault: &Vault,
    me: &str,
    target: &str,
    shown: Option<&str>,
) -> anyhow::Result<String> {
    let item = find(vault, target)?;
    let _held = Lock::acquire(&dirs.data.join(import::LOCK))?;
    let raw = read_as(vault, &item.rel, shown)?;
    let split = Split::parse(&raw);
    if split.fm.is_ok() {
        theirs_to_sort(&split, me, &item.rel)?;
    }
    Ok(rel_key(&archive(
        &vault.root,
        &item.rel,
        &vault.layout.archive,
    )?))
}
