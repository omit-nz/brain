//! `ring`: one call that asks a person a question and keeps it open in the work graph until they
//! answer. The rules are `brain_work::ring`'s. This posts the question and the answer.

use anyhow::Context;
use brain_index::records::Writer;
use brain_note::Vault;
use brain_platform::dirs::Dirs;
use brain_work::Work;
use brain_work::ring::{Ask, ROOM, Ring, find, ring, set_posted};
use jiff::Timestamp;

use crate::config::Config;
use crate::out::{one_line, terminal};
use crate::{asks, daemon, push, room};

/// The author of a ring whose asker gave no name.
const AUTHOR: &str = "brain work";

/// Makes the ring and posts its question. Asked again while it is open, it posts only what was not
/// posted before.
pub(crate) fn rang(
    dirs: &Dirs,
    now: Timestamp,
    writer: Writer,
    person: &str,
    question: &str,
    waits: &str,
    asker: Option<&str>,
) -> anyhow::Result<String> {
    room::check_name(person)?;
    let config = Config::load(dirs)?;
    if let Some(asker) = asker {
        room::check_author(asker, &config.me)?;
    }
    let session = push::session().unwrap_or_default();
    let mut work = Work::open_in(&dirs.data)?;
    let ask = Ask {
        person,
        question,
        waits,
        session: &session,
        asker,
    };
    let rung = ring(work.conn(), writer, now.as_millisecond(), ask)?;
    let id = &rung.node;
    if rung.posted {
        return Ok(format!("Already open: {id}. Nothing posted again."));
    }
    let text = format!(
        "For {}: {}\nWaiting on it: {}\nwork:{id}. To answer: brain work answer {id} --as \"{}\" \
         \"<answer>\", or the ring tool. To end it unanswered: brain work drop {id} --version {}.",
        rung.person,
        one_line(question),
        one_line(waits),
        rung.person,
        rung.version,
    );
    let author = rung.asker.as_deref().unwrap_or(AUTHOR);
    let mut reply = match post(&config, dirs, now, author, &text) {
        Ok(said) => {
            set_posted(work.conn(), id)?;
            // A post for this computer's owner is copied to no room (see `asks`).
            let owner = asks::recipients(&format!("For {}:", rung.person), &config.me).is_empty();
            let told = if owner {
                " It is in rings and in brain work open, nobody was told."
            } else {
                ""
            };
            format!("Rang {}: {id}, posted in {ROOM}.{told}{said}", rung.person)
        }
        Err(why) => {
            eprintln!(
                "{}",
                terminal(&format!("ring: {id} is not posted: {why:#}"))
            );
            format!("{id} is made but not posted: {why:#}. The same ask again posts it.")
        }
    };
    if rung.asker.is_none() {
        reply.push_str(&format!(
            "\nThe answer will be in {ROOM} only: look for work:{id}."
        ));
    }
    reply.push_str(&format!(
        "\nThere is no take back: `brain work drop {id} --version {}` ends it.",
        rung.version
    ));
    Ok(reply)
}

/// Posts `text` as `name`, who must be the person rung. The daemon closes the ring on that post.
pub(crate) fn answered(
    dirs: &Dirs,
    now: Timestamp,
    id: &str,
    text: &str,
    name: &str,
) -> anyhow::Result<String> {
    room::check_name(name)?;
    anyhow::ensure!(!text.trim().is_empty(), "an answer says something");
    let mut work = Work::open_in(&dirs.data)?;
    let Ring {
        person,
        asker,
        since_s,
        open,
        ..
    } = find(work.conn(), id)?.with_context(|| format!("there is no ring {id}"))?;
    anyhow::ensure!(open, "{id} is no longer open");
    anyhow::ensure!(
        name.trim() == person,
        "only {person} answers {id}, not {name}"
    );
    anyhow::ensure!(
        now.as_second() > since_s,
        "too soon after the ring for an answer to count; nothing posted, answer again"
    );
    let line = brain_work::verbs::answer_line(id);
    let text = match &asker {
        Some(asker) => format!("For {asker}: answer to work:{id}\n{line}\n{text}"),
        None => format!("{line}\n{text}"),
    };
    let config = Config::load(dirs)?;
    let said = post(&config, dirs, now, &person, &text)?;
    let mut reply = format!("Answered {id} in {ROOM}.{said}");
    if !daemon::running(dirs) {
        reply.push_str("\nIt stays open until brain's daemon runs.");
    }
    Ok(reply)
}

/// The post, and what there is to say of its copies.
fn post(
    config: &Config,
    dirs: &Dirs,
    now: Timestamp,
    author: &str,
    text: &str,
) -> anyhow::Result<String> {
    let vault = Vault::open(&config.vault)?;
    let posted = room::deliver(
        &vault,
        &dirs.data,
        &config.guard,
        ROOM,
        author,
        &config.me,
        now,
        text,
        None,
        None,
        None,
        false,
    )?;
    let mut said = String::new();
    for (to, why) in &posted.failed {
        said.push_str(&format!("\nNot copied to {to}: {why}."));
    }
    for line in &posted.said {
        said.push_str(&format!("\n{line}"));
    }
    Ok(said)
}
