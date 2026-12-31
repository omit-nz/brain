//! `ring`: one call that asks a person a question and keeps it open in the work graph until they
//! answer. The rules are `brain_work::ring`'s. This posts the question and the answer.

use anyhow::Context;
use brain_index::records::Writer;
use brain_note::Vault;
use brain_platform::dirs::Dirs;
use brain_work::ring::{Ask, ROOM, Ring, find, ring, set_posted};
use jiff::Timestamp;
use rusqlite::Connection;

use uuid::Uuid;

use crate::config::Config;
use crate::out::{one_line, terminal};
use crate::{asks, daemon, push, room};

/// The author of a ring whose asker gave no name.
const AUTHOR: &str = "brain work";

/// The post that asks ring `id`, as it stands at `version`.
fn asked(person: &str, question: &str, waits: &str, id: &str, version: i64) -> String {
    format!(
        "For {person}: {}\nWaiting on it: {}\nwork:{id}. To answer from a terminal: brain work \
         answer {id} --as \"{person}\" \"<answer>\". To end it unanswered: brain work drop {id} \
         --version {version}.",
        one_line(question),
        one_line(waits),
    )
}

/// Makes the ring and posts its question. Asked again while it is open, it posts only what was not
/// posted before.
#[allow(clippy::too_many_arguments)]
pub(crate) fn rang(
    conn: &mut Connection,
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
        anyhow::ensure!(!asker.trim().is_empty(), "a name is not blank");
        room::check_author(asker, &config.me)?;
    }
    let author = asker.map(str::trim).unwrap_or(AUTHOR);
    let session = push::session().unwrap_or_default();
    // A post the room would never take is refused before there is a node to strand. The id and
    // version stand in for the node's, at the same length.
    let draft = asked(person.trim(), question, waits, &Uuid::nil().to_string(), 1);
    room::compose(
        &config.guard,
        &room::Draft {
            room: ROOM,
            author,
            text: &draft,
            title: None,
            now,
            id: Uuid::nil(),
            session: (!session.is_empty()).then_some(session.as_str()),
            extra: &[],
        },
    )?;
    let ask = Ask {
        person,
        question,
        waits,
        session: &session,
        asker,
    };
    let rung = ring(conn, writer, now.as_millisecond(), ask)?;
    let id = &rung.node;
    anyhow::ensure!(rung.open, "{id} is no longer open");
    if rung.posted {
        return Ok(format!("Already open: {id}. Nothing posted again."));
    }
    let text = asked(&rung.person, question, waits, id, rung.version);
    let mut reply = match post(&config, dirs, now, author, &text) {
        Ok(said) => {
            // The post is out, so an error here would only hide the node's id.
            if let Err(why) = set_posted(conn, id) {
                eprintln!(
                    "{}",
                    terminal(&format!("ring: {id} is posted but not marked so: {why}"))
                );
            }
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
        "\nTo take it back: `brain work drop {id} --version {}`.",
        rung.version
    ));
    Ok(reply)
}

/// Posts `text` as `name`, who must be the person rung. The daemon closes the ring on that post.
pub(crate) fn answered(
    conn: &mut Connection,
    dirs: &Dirs,
    now: Timestamp,
    id: &str,
    text: &str,
    name: &str,
) -> anyhow::Result<String> {
    room::check_name(name)?;
    anyhow::ensure!(!text.trim().is_empty(), "an answer says something");
    let Ring {
        person,
        asker,
        since_s,
        open,
        ..
    } = find(conn, id)?.with_context(|| format!("there is no ring {id}"))?;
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
