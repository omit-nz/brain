//! Stuck work's files: room posts, need files and reader stamps read into plain values for
//! `brain::stuck`, and its posts written.

use std::path::Path;

use brain::stuck::item::{NeedFile, on_need, on_post};
use brain::stuck::limits;
use brain::stuck::line::{holds_of, stall_line};
use brain::stuck::rules::RULES;
use brain_index::activity::Activity;
use brain_note::{Split, Vault, text_of};
use brain_platform::dirs::Dirs;
use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::asks;
use crate::config::Config;
use crate::room;
use crate::usage;

pub(crate) const NEEDS: &str = "needs";

/// Who wrote a post, as stuck work tells authors apart: the person, a session, or brain (`None`).
fn poster(author: &str, me: &str) -> Option<String> {
    let name = asks::name(author);
    if name.is_empty() || name == "brain" {
        return None;
    }
    Some(if name == asks::name(me) {
        "person".to_string()
    } else {
        format!("session:{name}")
    })
}

/// A need file's values, `None` when it is gone.
fn need_file(vault: &Vault, rel: &str) -> anyhow::Result<Option<NeedFile>> {
    if !vault.root.join(rel).is_file() {
        return Ok(None);
    }
    let text = vault
        .read(Path::new(rel))
        .map_err(|why| anyhow::anyhow!("{rel}: {}", why.describe()))?;
    let split = Split::parse(&text);
    let fm = match &split.fm {
        Ok(Some(fm)) => fm,
        Ok(None) => anyhow::bail!("{rel} has no frontmatter"),
        Err(_) => anyhow::bail!("{rel}: its frontmatter does not parse"),
    };
    let get = |k: &str| text_of(fm.get(k)).filter(|v| !v.is_empty());
    Ok(Some(NeedFile {
        status: get("status").unwrap_or_else(|| "open".into()),
        closed_by: get("closed_by"),
        closed_at: get("closed_at"),
        by: get("by"),
        review: get("review"),
        said: get("said"),
        text: format!("{}\n{}", get("title").unwrap_or_default(), split.body),
    }))
}

/// Takes the vault paths that changed: each room post in posting order, then each need file.
/// A post that is gone changes nothing; a need file that is gone closes its item. A file that
/// cannot be read is named and skipped.
pub fn saw(
    dirs: &Dirs,
    vault: &Vault,
    config: &Config,
    rels: &[String],
    now: Timestamp,
) -> anyhow::Result<()> {
    let act = Activity::open(&usage::store(dirs))?;
    let readers = asks::Readers::load(vault, &dirs.data)?;
    let read = |name: &str| {
        readers
            .of(&dirs.data, name)
            .into_iter()
            .filter_map(|r| r.last)
            .max()
    };
    let tz = TimeZone::system();
    let mut posts = Vec::new();
    let mut needs = Vec::new();
    for rel in rels {
        let parts: Vec<&str> = rel.split('/').collect();
        match parts.as_slice() {
            [r, room_name, file] if *r == room::ROOMS && room::is_post_name(file) => {
                if let Some(at) = room::posted_at(file) {
                    posts.push((at, rel.clone(), room_name.to_string(), file.to_string()));
                }
            }
            [n, file] if *n == NEEDS && file.ends_with(".md") && !file.starts_with('.') => {
                needs.push((rel.clone(), file.trim_end_matches(".md").to_string()));
            }
            _ => {}
        }
    }
    posts.sort();
    for (_, rel, room_name, file) in posts {
        if !vault.root.join(&rel).is_file() {
            continue;
        }
        let m = match room::read_post(vault, &room_name, &file) {
            Ok(m) => m,
            Err(why) => {
                eprintln!("stuck: {rel} not read: {why}");
                continue;
            }
        };
        if m.id.is_empty() || m.copy_of.is_some() || m.by_brain() {
            continue;
        }
        let Some(author) = poster(&m.author, &config.me) else {
            continue;
        };
        let text = format!("{}\n{}", m.title, m.body);
        if let Err(e) = on_post(&act, &RULES, &author, &text, &m.id, now, &read, asks::LIVE) {
            eprintln!("stuck: {rel} not taken: {e:#}");
        }
    }
    needs.sort();
    for (rel, stem) in needs {
        let key = format!("need:{stem}");
        let file = match need_file(vault, &rel) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("stuck: {e:#}");
                continue;
            }
        };
        let event = match &file {
            Some(f) => format!(
                "{key} {} {} {}",
                f.status,
                f.review.as_deref().unwrap_or_default(),
                f.closed_at.as_deref().unwrap_or_default()
            ),
            None => format!("{key} removed"),
        };
        if let Err(e) = on_need(&act, &RULES, &key, file, &event, now, &tz) {
            eprintln!("stuck: {rel} not taken: {e:#}");
        }
    }
    Ok(())
}

/// Raises what is due at `now` and posts each stall raised to a session: to the room it reads
/// while it is live, else the slips room, else nowhere, the stall staying in chat. A stall whose
/// post was being written when a run stopped is looked for before it is written again.
pub fn tick(dirs: &Dirs, vault: &Vault, config: &Config, now: Timestamp) -> anyhow::Result<usize> {
    let act = Activity::open(&usage::store(dirs))?;
    let readers = asks::Readers::load(vault, &dirs.data)?;
    let read = |name: &str| {
        readers
            .of(&dirs.data, name)
            .into_iter()
            .filter_map(|r| r.last)
            .max()
    };
    let raised = brain::stuck::tick::tick(&act, &RULES, now, &read)?;
    let owners: std::collections::HashMap<i64, String> = raised
        .into_iter()
        .filter_map(|r| Some((r.id, r.owner?)))
        .collect();
    let mut posted = 0;
    for s in act.open_stuck()? {
        let Some(room_was) = s.posting.clone().filter(|_| s.posted.is_none()) else {
            continue;
        };
        if !room_was.is_empty() {
            let id = s.id.to_string();
            if room::posts_since(vault, &room_was, s.at)?
                .into_iter()
                .any(|p| {
                    p.read
                        .is_ok_and(|m| m.stuck_of.as_deref() == Some(id.as_str()))
                })
            {
                act.mark_stuck_posted(s.id, now)?;
                continue;
            }
        }
        let holds = holds_of(&act, &s)?;
        let owner = owners
            .get(&s.id)
            .cloned()
            .or_else(|| holds.first().and_then(|h| h.row.owner.clone()));
        let name = owner
            .as_deref()
            .and_then(|o| o.strip_prefix("session:"))
            .unwrap_or_default();
        let live = readers
            .of(&dirs.data, name)
            .into_iter()
            .filter(|r| r.last.is_some_and(|l| now.duration_since(l) < asks::LIVE))
            .map(|r| r.room)
            .find(|r| vault.root.join(room::folder(r)).is_dir());
        let Some(to) = live.or_else(|| config.rooms.slips.clone()) else {
            // No room hears it: the stall stays in chat only.
            act.mark_stuck_posting(s.id, None)?;
            continue;
        };
        act.mark_stuck_posting(s.id, Some(&to))?;
        let source = holds
            .first()
            .map(|h| h.row.source.clone())
            .unwrap_or_default();
        let waits = act.waits(&s.reason, &source, limits::SEEN)?;
        let text = stall_line(&s, &holds, limits::usual(&waits), &config.me, now);
        let id = s.id.to_string();
        match room::write(
            vault,
            &to,
            "brain",
            now,
            &text,
            None,
            &[(room::STUCK_OF, &id)],
        ) {
            Ok(_) => {
                act.mark_stuck_posted(s.id, now)?;
                posted += 1;
            }
            // Picked afresh next run.
            Err(e) => {
                act.mark_stuck_posting(s.id, Some(""))?;
                eprintln!("stuck: stall {} not posted: {e:#}", s.id);
            }
        }
    }
    Ok(posted)
}
