//! `brain work`: the commands over the work graph. The rules are `brain_work`'s. This reads what
//! was typed, writes through its verbs, holds the post a block asks for and prints what happened.

use std::path::Path;

use anyhow::Context;
use brain_index::records::{BatchId, Writer};
use brain_note::Vault;
use brain_platform::dirs::Dirs;
use brain_work::open::{NodeView, OpenNode, UNANSWERED, closed_by, open_for, show, unanswered};
use brain_work::verbs::{self, Blocker, Claim, FollowUp, Followup, Outcome};
use brain_work::{Work, set_follow_up_post};
use clap::{ArgGroup, Args, Subcommand};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use rusqlite::Connection;

use crate::config::Config;
use crate::out::{one_line, terminal};
use crate::{asks, callers, push, room, scheduled};

/// The author of the posts that nudge.
const AUTHOR: &str = "brain work";

#[derive(Subcommand)]
pub(crate) enum Action {
    /// Add a node, queued.
    Add {
        title: String,
        #[arg(long, value_parser = ["direct", "brief", "full"])]
        tier: Option<String>,
        /// A hard date owed: a node with one is a promise.
        #[arg(long)]
        due: Option<String>,
        #[command(flatten)]
        claim: ClaimArgs,
    },
    /// One node, its edges and what it is part of.
    Show { node: String },
    /// What is neither done nor dropped, oldest moved first.
    #[command(group(ArgGroup::new("whose").required(true).args(["owner", "all"])))]
    Open {
        #[arg(long)]
        owner: Option<String>,
        #[arg(long)]
        all: bool,
    },
    /// Claim a queued node: it needs an owner, a target, a done check and what it waits for.
    Lock {
        #[command(flatten)]
        on: On,
        #[command(flatten)]
        claim: ClaimArgs,
        /// What the node waits for, in words.
        #[arg(long)]
        waits_for: String,
    },
    /// Give a locked node back to the queue.
    Release(On),
    /// Set a queued or locked node going.
    Start {
        #[command(flatten)]
        on: On,
        #[command(flatten)]
        claim: ClaimArgs,
    },
    /// Stop an active node on a blocker, and ask again later.
    Block {
        #[command(flatten)]
        on: On,
        #[arg(long, value_parser = ["owner_decision", "external_wait", "dependency",
            "missing_ruling", "tooling_ci", "tooling_access"])]
        class: String,
        /// The blocking node's id for owner_decision, external_wait and dependency, else why.
        #[arg(long)]
        by: String,
        #[arg(long)]
        follow_up: String,
        #[arg(long)]
        follow_up_room: String,
    },
    /// Set a blocked node going again.
    Unblock(On),
    /// Let a post by one author in one room close the node.
    Await {
        #[command(flatten)]
        on: On,
        #[arg(long)]
        room: String,
        #[arg(long)]
        author: String,
    },
    /// Close a node.
    Done {
        #[command(flatten)]
        on: On,
        /// `adapter:<name>:<ref>`; with none, who closed it by hand.
        #[arg(long)]
        evidence: Option<String>,
    },
    /// Give a node up.
    Drop(On),
    /// Join a node to another it serves or blocks.
    #[command(group(ArgGroup::new("how").required(true).args(["serves", "blocks"])))]
    Link {
        #[command(flatten)]
        on: On,
        #[arg(long)]
        serves: Option<String>,
        #[arg(long)]
        blocks: Option<String>,
    },
    /// Take one change back, by the batch id it printed.
    Undo { batch: String },
}

/// The node a change is made to, at the version its caller read.
#[derive(Args)]
pub(crate) struct On {
    node: String,
    #[arg(long)]
    version: i64,
}

#[derive(Args)]
pub(crate) struct ClaimArgs {
    #[arg(long)]
    owner: Option<String>,
    /// What the work touches: a quote, an account, a document, a folder.
    #[arg(long)]
    target: Option<String>,
    /// A date set outside the graph, never a made-up one.
    #[arg(long)]
    target_date: Option<String>,
    #[arg(long)]
    done_check: Option<String>,
}

impl ClaimArgs {
    fn claim<'a>(&'a self, tz: &TimeZone) -> anyhow::Result<Claim<'a>> {
        Ok(Claim {
            owner: self.owner.as_deref(),
            target: self.target.as_deref(),
            target_date: date(self.target_date.as_deref(), tz)?,
            done_check: self.done_check.as_deref(),
        })
    }
}

/// A date may be past: what is already late can be written down.
fn date(at: Option<&str>, tz: &TimeZone) -> anyhow::Result<Option<i64>> {
    at.map(|at| scheduled::parse_at(at, Timestamp::UNIX_EPOCH, tz).map(Timestamp::as_millisecond))
        .transpose()
}

pub(crate) fn writer() -> Writer {
    match push::session() {
        Some(session) => Writer::Agent(Some(session)),
        None if callers::at_terminal() => Writer::Person,
        None => Writer::Agent(None),
    }
}

/// The longest title an ask gives its node.
const ASK_TITLE_CHARS: usize = 300;

/// A post whose first line opens "For <me>" asks the person something, so it becomes a queued
/// node of theirs. Returns what to tell whoever posted, or nothing for any other post. It runs
/// after the post is written, so a node that cannot be made is said and never fails the post.
/// brain's own nudges ask again about a node there already is.
#[allow(clippy::too_many_arguments)]
pub(crate) fn node_for_ask(
    data: &Path,
    writer: Writer,
    now_ms: i64,
    me: &str,
    author: &str,
    room: &str,
    post: uuid::Uuid,
    text: &str,
) -> Option<String> {
    if author == AUTHOR || asks::address(text).0.first() != Some(&asks::name(me)) {
        return None;
    }
    let title: String = asks::first_line(text)?
        .replace(char::is_control, " ")
        .chars()
        .take(ASK_TITLE_CHARS)
        .collect();
    let target = format!("post {post} in {room}");
    let claim = Claim {
        owner: Some(me),
        target: Some(&target),
        ..Claim::default()
    };
    let added = Work::open_in(data).and_then(|mut work| {
        Ok(verbs::add(
            work.conn(),
            writer,
            now_ms,
            &title,
            None,
            None,
            claim,
        )?)
    });
    Some(match added {
        Ok(Outcome {
            node,
            version: Some(version),
            ..
        }) => format!(
            "Added work node {node} for {me}. When it is answered, close it: \
             brain work drop {node} --version {version}"
        ),
        Ok(Outcome { node, .. }) => format!("Added work node {node} for {me}."),
        Err(why) => format!("Posted, but no work node was made for {me}: {why:#}"),
    })
}

fn by_hand() -> String {
    match push::session() {
        Some(session) => format!("hand:{session}"),
        None if callers::at_terminal() => "hand:person".into(),
        None => "hand:unknown".into(),
    }
}

pub(crate) fn run(dirs: &Dirs, now: Timestamp, action: Action) -> anyhow::Result<()> {
    let tz = TimeZone::system();
    let now_ms = now.as_millisecond();
    let mut work = Work::open_in(&dirs.data)?;
    let conn = work.conn();
    let outcome = match action {
        Action::Show { node } => {
            let view = show(conn, &node, now_ms)?;
            let view = view.with_context(|| format!("there is no node {node}"))?;
            return print_node(conn, &view, &tz);
        }
        Action::Open { owner, all: _ } => {
            return print_open(conn, owner.as_deref(), now_ms, &tz);
        }
        Action::Add {
            title,
            tier,
            due,
            claim,
        } => verbs::add(
            conn,
            writer(),
            now_ms,
            &title,
            tier.as_deref(),
            date(due.as_deref(), &tz)?,
            claim.claim(&tz)?,
        )?,
        Action::Lock {
            on,
            claim,
            waits_for,
        } => verbs::lock(
            conn,
            writer(),
            now_ms,
            &on.node,
            on.version,
            claim.claim(&tz)?,
            &waits_for,
        )?,
        Action::Release(on) => verbs::release(conn, writer(), now_ms, &on.node, on.version)?,
        Action::Start { on, claim } => verbs::start(
            conn,
            writer(),
            now_ms,
            &on.node,
            on.version,
            claim.claim(&tz)?,
        )?,
        Action::Block {
            on,
            class,
            by,
            follow_up,
            follow_up_room,
        } => {
            // Both are checked before the write, so what cannot be held blocks nothing.
            let at = scheduled::parse_at(&follow_up, now, &tz)?;
            room::check_room(&follow_up_room)?;
            verbs::block(
                conn,
                writer(),
                now_ms,
                &on.node,
                on.version,
                Blocker {
                    class: &class,
                    by: &by,
                },
                FollowUp {
                    at_ms: at.as_millisecond(),
                    room: &follow_up_room,
                },
            )?
        }
        Action::Unblock(on) => verbs::unblock(conn, writer(), now_ms, &on.node, on.version)?,
        Action::Await { on, room, author } => {
            room::check_room(&room)?;
            room::check_name(&author)?;
            let outcome =
                verbs::wait_for(conn, writer(), now_ms, &on.node, on.version, &room, &author)?;
            print_wrote(&outcome);
            println!("answer with: {}", verbs::answer_line(&outcome.node));
            return Ok(());
        }
        Action::Done { on, evidence } => {
            let evidence = match evidence {
                Some(said) => {
                    anyhow::ensure!(
                        said.starts_with("adapter:"),
                        "--evidence takes adapter:<name>:<ref>"
                    );
                    said
                }
                None => by_hand(),
            };
            verbs::done(conn, writer(), now_ms, &on.node, on.version, &evidence)?
        }
        Action::Drop(on) => verbs::drop_node(conn, writer(), now_ms, &on.node, on.version)?,
        Action::Link { on, serves, blocks } => {
            let (kind, to) = match (&serves, &blocks) {
                (Some(to), _) => ("serves", to),
                (None, Some(to)) => ("blocks", to),
                (None, None) => anyhow::bail!("give --serves or --blocks"),
            };
            verbs::link(conn, writer(), now_ms, &on.node, on.version, kind, to)?
        }
        Action::Undo { batch } => verbs::undo(conn, writer(), now_ms, &BatchId(batch))?,
    };
    print_wrote(&outcome);
    // The write is in, so neither of these can fail it.
    if let Err(why) = cancel(dirs, &outcome) {
        warn(&format!("a follow-up post was not cancelled: {why:#}"));
    }
    if let (Some(followup), Some(version)) = (&outcome.followup, outcome.version)
        && let Err(why) = hold(dirs, conn, now, &tz, followup, version)
    {
        warn(&format!("follow-up not scheduled: {why:#}"));
    }
    Ok(())
}

fn warn(said: &str) {
    eprintln!("{}", terminal(said));
}

fn cancel(dirs: &Dirs, outcome: &Outcome) -> anyhow::Result<()> {
    if outcome.cancel_follow_ups.is_empty() {
        return Ok(());
    }
    let config = Config::load(dirs)?;
    let mut failed = None;
    for post in &outcome.cancel_follow_ups {
        if let Err(why) = scheduled::cancel(&dirs.data, &config.vault, post) {
            failed = Some(why);
        }
    }
    failed.map_or(Ok(()), Err)
}

/// Holds the post a block asks for and records it on the node, at the version the block left.
fn hold(
    dirs: &Dirs,
    conn: &Connection,
    now: Timestamp,
    tz: &TimeZone,
    followup: &Followup,
    version: i64,
) -> anyhow::Result<()> {
    let config = Config::load(dirs)?;
    let vault = Vault::open(&config.vault)?;
    let at = Timestamp::from_millisecond(followup.at_ms)?.to_string();
    let held = scheduled::schedule(
        &vault,
        &dirs.data,
        &config.guard,
        now,
        tz,
        &scheduled::Ask {
            room: &followup.room,
            author: AUTHOR,
            me: &config.me,
            text: &followup.text,
            title: None,
            kind: None,
            replaces: None,
            at: &at,
        },
    )?;
    let post = held.id.to_string();
    if let Err(why) = set_follow_up_post(conn, &followup.node, version, &post) {
        scheduled::cancel(&dirs.data, &config.vault, &post)?;
        return Err(why.into());
    }
    Ok(())
}

fn print_wrote(outcome: &Outcome) {
    let version = outcome
        .version
        .map_or("is gone".to_string(), |v| format!("version {v}"));
    println!(
        "{}",
        terminal(&format!(
            "{}  {version}  batch {}",
            outcome.node, outcome.batch.0
        ))
    );
}

fn when(ms: i64, tz: &TimeZone) -> String {
    Timestamp::from_millisecond(ms).map_or_else(|_| ms.to_string(), |at| scheduled::local(at, tz))
}

/// What is wrong or waiting on an open node, each in brackets.
fn marks(n: &OpenNode) -> String {
    let mut marks = Vec::new();
    if n.past_date {
        marks.push("past its date".to_string());
    }
    if n.state == "blocked" {
        let class = n.blocker_class.as_deref().unwrap_or_default();
        let state = n.blocker_state.as_deref();
        let state = state.map_or(String::new(), |s| format!(" ({s})"));
        marks.push(format!(
            "blocked on {class} {}{state}",
            one_line(&n.blocker_ref)
        ));
        if !n.follow_up_scheduled {
            marks.push("follow-up not scheduled".into());
        }
        if n.follow_up_due {
            marks.push("follow-up past due".into());
        }
    }
    if !n.waits_on_text.is_empty() {
        marks.push(format!("waits for {}", one_line(&n.waits_on_text)));
    }
    if let Some(waits) = &n.waits_on {
        marks.push(format!(
            "waits on {} in {}",
            one_line(&waits.author),
            one_line(&waits.room)
        ));
    }
    marks.iter().map(|m| format!("  [{m}]")).collect()
}

fn node_line(n: &OpenNode) -> String {
    let owner = match one_line(&n.owner) {
        owner if owner.is_empty() => "no owner".to_string(),
        owner => owner,
    };
    format!(
        "{}  v{}  {}  {owner}  {}{}",
        n.id,
        n.version,
        n.state,
        one_line(&n.title),
        marks(n)
    )
}

fn print_open(
    conn: &Connection,
    owner: Option<&str>,
    now_ms: i64,
    tz: &TimeZone,
) -> anyhow::Result<()> {
    let open = open_for(conn, owner, now_ms)?;
    let Some(oldest) = open.oldest_moved else {
        println!("0 open");
        return Ok(());
    };
    println!(
        "{} open, oldest last moved {}",
        open.nodes.len(),
        when(oldest, tz)
    );
    for n in &open.nodes {
        println!("{}  [moved {}]", node_line(n), when(n.last_moved, tz));
        for decision in unanswered(conn, &n.id)? {
            println!("    {decision}: {UNANSWERED}");
        }
    }
    Ok(())
}

fn print_node(conn: &Connection, view: &NodeView, tz: &TimeZone) -> anyhow::Result<()> {
    let n = &view.node;
    println!("{}", node_line(n));
    let line = |name: &str, value: &str| {
        if !value.is_empty() {
            println!("{name}: {}", one_line(value));
        }
    };
    line("owner", &n.owner);
    line("tier", &view.tier);
    line("target", &view.target);
    let date = |ms: Option<i64>| ms.map(|ms| when(ms, tz)).unwrap_or_default();
    line("target date", &date(view.target_date));
    line("due", &date(view.due));
    line("done when", &view.done_check);
    line("last moved", &when(n.last_moved, tz));
    line("follow up", &date(n.follow_up_at));
    if let Some(closed) = closed_by(conn, &n.id)? {
        println!("{}", one_line(&closed));
    }
    for decision in unanswered(conn, &n.id)? {
        println!("{decision}: {UNANSWERED}");
    }
    for e in &view.edges {
        let (how, other) = match (e.from == n.id, e.kind.as_str()) {
            (true, kind) => (kind, &e.to),
            (false, "blocks") => ("blocked by", &e.from),
            (false, _) => ("served by", &e.from),
        };
        println!("{how} {other}, {}: {}", e.state, one_line(&e.title));
    }
    for c in &view.chain {
        println!("part of {}, {}: {}", c.id, c.state, one_line(&c.title));
    }
    Ok(())
}
