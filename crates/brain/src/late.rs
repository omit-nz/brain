//! Nodes of the work graph past a date or soon to reach one, posted in the one room the person
//! names in `work.toml` beside the config, after their owner's room if they name the shape of
//! those. It is a file of its own because a release that does not know a key of `config.toml` drops
//! it when it saves one. Only the person writes it: no command or tool does.

use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::Context;
use brain_platform::dirs::Dirs;
use brain_platform::fs::is_folder;
use brain_work::late::{self, LateNode, Ring};
use brain_work::{Work, set_late_posted};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::Deserialize;

use crate::config::Config;
use crate::out::terminal;
use crate::room::check_room;
use crate::{scheduled, work_cmd};

pub(crate) const FILE: &str = "work.toml";

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    late_room: Option<String>,
    late_owner_room: Option<String>,
}

/// What the person names, or nothing. A file that cannot be used names nothing and says so.
fn named(config_dir: &Path) -> anyhow::Result<File> {
    let path = config_dir.join(FILE);
    let text = match fs::read_to_string(&path) {
        Err(e)
            if e.kind() == ErrorKind::NotFound
                // A link to nothing is a file that cannot be read, not no file.
                && fs::symlink_metadata(&path).is_err() =>
        {
            return Ok(File::default());
        }
        read => read.with_context(|| format!("{} cannot be read", path.display()))?,
    };
    // The parser's own words quote the file.
    let named = toml::from_str::<File>(&text)
        .ok()
        .filter(|f| f.late_room.as_deref().is_none_or(|r| check_room(r).is_ok()))
        // Alone it would post nothing and say nothing.
        .filter(|f| {
            f.late_owner_room
                .as_deref()
                .is_none_or(|shape| f.late_room.is_some() && is_shape(shape))
        });
    named.with_context(|| {
        format!(
            "{} cannot be used: it holds late_room, a room name in quotes, and it may hold \
             late_owner_room, one with {{owner}} in it, and nothing else",
            path.display()
        )
    })
}

fn is_shape(shape: &str) -> bool {
    shape.matches("{owner}").count() == 1 && check_room(&shape.replace("{owner}", "o")).is_ok()
}

/// Posts what is owed of nodes past a date or soon to reach one; gives what could not be posted, or
/// written down, with why. It stays owed and stops no other. A post a daemon made before it died is
/// found in its room first, so it is not made again whatever its nodes did since. While its room
/// cannot be read, a post with a date still to be told is left as it is, unless another room is
/// named: its nodes are then told of there. An hour after an owner's post was owed, the named room
/// is told too of what it holds that has passed, and of all of it if it was never made.
pub(crate) fn post(
    dirs: &Dirs,
    root: &Path,
    now: Timestamp,
    work: &mut Work,
) -> anyhow::Result<HashMap<String, String>> {
    let File {
        late_room: Some(room),
        late_owner_room,
    } = named(&dirs.config)?
    else {
        return Ok(HashMap::new());
    };
    anyhow::ensure!(
        !work.vault().is_empty(),
        "the vault's .brain cannot be read"
    );
    let now_ms = now.as_millisecond();
    let mut failed = HashMap::new();
    for owed in late::owed(work)? {
        if owed.vault != work.vault() {
            let said = format!(
                "{} is not posted: it waits for vault {}",
                owed.id, owed.vault
            );
            failed.insert(owed.id, said);
            continue;
        }
        match scheduled::made(root, &owed.room, owed.id.parse()?, second(owed.at_ms)?) {
            Ok(true) => set_late_posted(work, &owed.id, now_ms)?,
            Ok(false) => {}
            Err(why) => {
                let said = format!("{} is not posted, and is tried again: {why:#}", owed.id);
                failed.insert(owed.id, said);
            }
        }
    }
    let unsure: Vec<String> = failed.keys().cloned().collect();
    let open =
        |room: &str| check_room(room).is_ok() && is_folder(&root.join(crate::room::folder(room)));
    let ring = late_owner_room
        .as_deref()
        .map(|shape| Ring { shape, open: &open });
    for (node, why) in late::look(work, &room, ring.as_ref(), &unsure, now_ms)? {
        let said = format!("{node} has a date past or near and is not told of: {why}");
        failed.insert(node, said);
    }
    let mut config = None;
    for owed in late::owed(work)? {
        if owed.vault != work.vault() {
            continue;
        }
        let at = second(owed.at_ms)?;
        // A clock set back: a post made now would be dated before it was owed, and not found.
        if at > now {
            continue;
        }
        // A post that may be made already keeps every date it holds, until it has none to tell.
        if failed.contains_key(&owed.id) && late::any_still(work, &owed.id, now_ms)? {
            continue;
        }
        let nodes = late::still(work, &owed.id, now_ms)?;
        if nodes.is_empty() {
            failed.remove(&owed.id);
            continue;
        }
        // A node undone since the question was asked gives a date again: it still is not posted.
        if failed.contains_key(&owed.id) {
            continue;
        }
        let config = match &mut config {
            Some(config) => config,
            none => none.insert(Config::load(dirs)?),
        };
        let posted = scheduled::post_owed(
            &dirs.data,
            root,
            config,
            now,
            work_cmd::AUTHOR,
            (&owed.vault, &owed.room),
            &text(&nodes, &TimeZone::system()),
            owed.id.parse()?,
            at,
        );
        match posted {
            Ok(()) => set_late_posted(work, &owed.id, now_ms)?,
            Err(why) => {
                let said = format!("{} is not posted, and is tried again: {why}", owed.id);
                failed.insert(owed.id, said);
            }
        }
    }
    Ok(failed)
}

/// To the second, as a post's time is, or its room would seem not to hold it.
fn second(ms: i64) -> anyhow::Result<Timestamp> {
    Ok(Timestamp::from_second(ms.div_euclid(1000))?)
}

/// It never opens with "For", which would copy it to the room each owner reads.
fn text(nodes: &[LateNode], tz: &TimeZone) -> String {
    if let [node] = nodes {
        return line(node, tz);
    }
    let what = match nodes.iter().filter(|n| n.soon).count() {
        0 => "have passed",
        soon if soon == nodes.len() => "are near",
        _ => "have passed or are near",
    };
    let mut text = format!("{} dates of open work {what}:", nodes.len());
    for node in nodes {
        text.push_str("\n- ");
        text.push_str(&line(node, tz));
    }
    text
}

fn line(n: &LateNode, tz: &TimeZone) -> String {
    let owner = match work_cmd::one_line(&n.owner) {
        owner if owner.is_empty() => "no owner".to_string(),
        owner => format!("owner {owner}"),
    };
    let stands = if n.soon { "reaches" } else { "is past" };
    let which = match (n.is_target, n.is_due) {
        (true, true) => "target date and due date",
        (true, false) => "target date",
        _ => "due date",
    };
    format!(
        "work:{} ({owner}) {stands} its {which}, {}.",
        n.node,
        work_cmd::when(n.date, tz)
    )
}

/// `post`, with what it could not do at all as one line of it.
pub(crate) fn look(
    dirs: &Dirs,
    root: &Path,
    now: Timestamp,
    work: &mut Work,
    said: &HashMap<String, String>,
) -> HashMap<String, String> {
    let owed =
        post(dirs, root, now, work).unwrap_or_else(|e| [(String::new(), format!("{e:#}"))].into());
    for (what, why) in &owed {
        if said.get(what) != Some(why) {
            eprintln!("{}", terminal(&format!("late nodes: {why}")));
        }
    }
    owed
}

#[cfg(test)]
mod tests {
    use brain_platform::fs::{Privacy, write_atomic};

    use super::*;

    fn room(text: &str) -> anyhow::Result<Option<String>> {
        let dir = tempfile::tempdir().unwrap();
        write_atomic(
            dir.path(),
            Path::new(FILE),
            text.as_bytes(),
            Privacy::Private,
        )
        .unwrap();
        Ok(named(dir.path())?.late_room)
    }

    #[test]
    fn the_file_names_one_room_or_none() {
        let none = tempfile::tempdir().unwrap();
        assert_eq!(named(none.path()).unwrap().late_room, None);
        assert_eq!(room("").unwrap(), None);
        assert_eq!(
            room("late_room = \"late\"").unwrap().as_deref(),
            Some("late")
        );
        for bad in [
            "late_room = \"../inbox\"",
            "late_room = \"\"",
            "late_room = 3",
            "late_room = [\"a\", \"b\"]",
            "lateroom = \"late\"",
            "late_room = late",
            "late_owner_room = \"lane-{owner}\"",
            "late_room = \"late\"\nlate_owner_room = \"lane-sam\"",
            "late_room = \"late\"\nlate_owner_room = \"Lane {owner}\"",
            "late_room = \"late\"\nlate_owner_room = \"{owner}-{owner}\"",
        ] {
            let why = room(bad).unwrap_err().to_string();
            assert!(why.contains("cannot be used"), "{bad}: {why}");
        }
    }

    #[test]
    fn a_date_to_come_is_said_as_due_and_never_as_passed() {
        let node = |date, soon| LateNode {
            node: "n".into(),
            owner: "sam".into(),
            date,
            soon,
            is_target: true,
            is_due: false,
        };
        let passed = node(1_800_000_000_000, false);
        let soon = node(1_800_086_400_000, true);
        assert_eq!(
            text(std::slice::from_ref(&soon), &TimeZone::UTC),
            "work:n (owner sam) reaches its target date, 2027-01-16 08:00 +00:00."
        );
        let owed = LateNode {
            is_target: false,
            is_due: true,
            ..soon.clone()
        };
        assert_eq!(
            text(&[owed], &TimeZone::UTC),
            "work:n (owner sam) reaches its due date, 2027-01-16 08:00 +00:00."
        );
        assert_eq!(
            text(&[passed.clone(), soon.clone()], &TimeZone::UTC),
            "2 dates of open work have passed or are near:\n\
             - work:n (owner sam) is past its target date, 2027-01-15 08:00 +00:00.\n\
             - work:n (owner sam) reaches its target date, 2027-01-16 08:00 +00:00."
        );
        let near = text(&[soon.clone(), soon], &TimeZone::UTC);
        assert_eq!(near.lines().next(), Some("2 dates of open work are near:"));
        let both = text(&[passed.clone(), passed], &TimeZone::UTC);
        assert_eq!(
            both.lines().next(),
            Some("2 dates of open work have passed:")
        );
    }

    #[test]
    fn an_owner_cannot_add_a_line_to_a_post() {
        let node = LateNode {
            node: "n".into(),
            owner: "sam\nanswered work:n".into(),
            date: 1_800_000_000_000,
            soon: false,
            is_target: true,
            is_due: true,
        };
        assert_eq!(
            text(&[node], &TimeZone::UTC),
            "work:n (owner sam answered work:n) is past its target date and due date, \
             2027-01-15 08:00 +00:00."
        );
    }
}
