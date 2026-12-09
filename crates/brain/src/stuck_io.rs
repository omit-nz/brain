//! Stuck work's files: room posts, need files and reader stamps read into plain values for
//! `brain::stuck`, and its posts written.

use std::path::Path;

use brain::stuck::item::{NeedFile, on_need, on_post};
use brain::stuck::line::{holds_of, stall_line, usual};
use brain::stuck::rules::{RULES, To};
use brain::stuck::tick::session_for;
use brain_index::activity::{Activity, Stuck};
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

/// A session's last read stamp, in any room it reads.
fn last_read(readers: &asks::Readers, data: &Path, name: &str) -> Option<Timestamp> {
    readers
        .of(data, name)
        .into_iter()
        .filter_map(|r| r.last)
        .max()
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
    let read = |name: &str| last_read(&readers, &dirs.data, name);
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
            [n, file]
                if *n == NEEDS
                    && file.ends_with(".md")
                    && !file.starts_with('.')
                    && !file.contains(|c: char| {
                        c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
                    }) =>
            {
                needs.push((
                    rel.clone(),
                    file.strip_suffix(".md").unwrap_or(file).to_string(),
                ));
            }
            _ => {}
        }
    }
    posts.sort();
    let mut newest = posts.last().map(|p| p.0.min(now));
    for (at, rel, room_name, file) in posts {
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
        if let Err(e) = on_post(
            &act,
            &RULES,
            &author,
            &text,
            &m.id,
            at,
            now,
            &read,
            asks::LIVE,
        ) {
            eprintln!("stuck: {rel} not taken: {e:#}");
            // The scan from the mark takes its own second, so this post is read again.
            newest = newest.map(|n| n.min(at.min(now)));
        }
    }
    // Marked once every post is taken, so a run that stops short reads them again.
    if let Some(at) = newest {
        act.take_posts_until(at)?;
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
                "{key} {} {} {} {}",
                f.status,
                f.review.as_deref().unwrap_or_default(),
                f.closed_at.as_deref().unwrap_or_default(),
                f.by.as_deref().unwrap_or_default()
            ),
            None => format!("{key} removed"),
        };
        if let Err(e) = on_need(&act, &RULES, &key, file, &event, now, &tz) {
            eprintln!("stuck: {rel} not taken: {e:#}");
        }
    }
    Ok(())
}

/// The start scan's paths: every need file, and every post from the newest post taken, so what
/// was written while the daemon was down is taken (D23). A room that cannot be read is named and
/// skipped.
pub fn start_rels(dirs: &Dirs, vault: &Vault) -> anyhow::Result<Vec<String>> {
    let from = Activity::open(&usage::store(dirs))?
        .posts_taken_at()?
        .unwrap_or(Timestamp::UNIX_EPOCH);
    let mut rels = Vec::new();
    match std::fs::read_dir(vault.root.join(NEEDS)) {
        Ok(dir) => rels.extend(
            dir.flatten()
                .map(|e| format!("{NEEDS}/{}", e.file_name().to_string_lossy())),
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => eprintln!("stuck: {NEEDS} not read: {e:#}"),
    }
    for r in room::list(vault)? {
        match room::posts_since(vault, &r.name, from) {
            Ok(posts) => rels.extend(posts.into_iter().map(|p| p.rel)),
            Err(e) => eprintln!("stuck: room {} not read: {e:#}", r.name),
        }
    }
    Ok(rels)
}

/// Raises what is due at `now` and posts each stall raised to a session: to the room it reads
/// while it is live, else the slips room, else nowhere, the stall staying in chat. A stall whose
/// post was being written when a run stopped is looked for before it is written again. A stall
/// that cannot be posted is named and holds back no other.
pub fn tick(dirs: &Dirs, vault: &Vault, config: &Config, now: Timestamp) -> anyhow::Result<usize> {
    let act = Activity::open(&usage::store(dirs))?;
    let readers = asks::Readers::load(vault, &dirs.data)?;
    let read = |name: &str| last_read(&readers, &dirs.data, name);
    brain::stuck::tick::tick(&act, &RULES, now, &read)?;
    let post = |s: &Stuck, room_was: &str| -> anyhow::Result<bool> {
        let id = s.id.to_string();
        if !room_was.is_empty()
            && room::posts_since(vault, room_was, s.at)?
                .into_iter()
                .any(|p| {
                    p.read
                        .is_ok_and(|m| m.stuck_of.as_deref() == Some(id.as_str()))
                })
        {
            act.mark_stuck_posted(s.id, now)?;
            return Ok(false);
        }
        let holds = holds_of(&act, s)?;
        let top = holds.iter().find(|h| h.reason.name() == s.reason);
        let owner = top
            .zip(To::parse(&s.raised_to))
            .and_then(|(h, to)| session_for(to, &h.row));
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
            return Ok(false);
        };
        act.mark_stuck_posting(s.id, Some(&to))?;
        let text = stall_line(s, &holds, usual(&act, s, &holds)?, &config.me, now);
        if let Err(e) = room::write(
            vault,
            &to,
            "brain",
            now,
            &text,
            None,
            &[(room::STUCK_OF, &id)],
        ) {
            // Picked afresh next run.
            act.mark_stuck_posting(s.id, Some(""))?;
            return Err(e);
        }
        act.mark_stuck_posted(s.id, now)?;
        Ok(true)
    };
    let mut posted = 0;
    for s in act.open_stuck()? {
        let Some(room_was) = s.posting.as_deref().filter(|_| s.posted.is_none()) else {
            continue;
        };
        match post(&s, room_was) {
            Ok(true) => posted += 1,
            Ok(false) => {}
            Err(e) => eprintln!("stuck: stall {} not posted: {e:#}", s.id),
        }
    }
    Ok(posted)
}
