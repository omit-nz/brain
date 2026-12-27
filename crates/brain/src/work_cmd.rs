//! `brain work`: the commands over the work graph. The rules are `brain_work`'s. This reads what
//! was typed, writes through its verbs, holds the post a block asks for and prints what happened.

use std::io::IsTerminal;
use std::path::Path;

use anyhow::Context;
use brain_index::records::{BatchId, Writer};
use brain_index::store::Updating;
use brain_note::{Vault, mark};
use brain_platform::dirs::Dirs;
use brain_work::open::{
    NodeView, OpenNode, UNANSWERED, asked_by, closed_by, open_for, show, unanswered,
};
use brain_work::verbs::{self, Blocker, Claim, FollowUp, Followup, Outcome};
use brain_work::{Work, drop_follow_up_post, set_follow_up_post};
use clap::{ArgGroup, Args, Subcommand};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use rusqlite::Connection;

use crate::config::Config;
use crate::out::terminal;
use crate::room_guard::Guard;
use crate::{push, room, scheduled};

/// The author of the posts about a node.
pub(crate) const AUTHOR: &str = "brain work";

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
    /// Update a queued node, keeping any fields you leave out.
    #[command(group(ArgGroup::new("fields").required(true).multiple(true)
        .args(["title", "owner", "done_check", "due"])))]
    Refresh {
        #[command(flatten)]
        on: On,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        owner: Option<String>,
        /// Pass an empty string to clear the check for parked work.
        #[arg(long)]
        done_check: Option<String>,
        /// A hard date owed, as for add.
        #[arg(long)]
        due: Option<String>,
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

/// The graph to write to, with the person's list of the names it must not hold. With none made it
/// is a failure, unlike brain's record while it updates: asking again would not help, and a script
/// must not take a change as stored.
pub(crate) fn graph(dirs: &Dirs) -> anyhow::Result<Work> {
    // With no config or no mark the vault is not known, and the graph still reads.
    let vault = Config::load(dirs).map(|config| config.vault);
    graph_of(dirs, vault.as_deref().ok())
}

/// `graph`, for writes that name rooms of the vault at `root`.
pub(crate) fn graph_of(dirs: &Dirs, root: Option<&Path>) -> anyhow::Result<Work> {
    let mark = root.and_then(|root| mark::read(root).ok().flatten());
    let vault = mark.map_or_else(String::new, |m| m.id.to_string());
    let work = Work::open_in(&dirs.data, Box::new(Guard::load(&dirs.config)));
    work.map(|work| work.in_vault(vault)).map_err(|e| {
        if e.is::<Updating>() {
            anyhow::anyhow!(
                "there is no work graph, so nothing was read or stored: a brain daemon from before \
                 the last update may still be running, so stop it and start it again; with no \
                 daemon, run brain index"
            )
        } else {
            e
        }
    })
}

/// Whether the held post `post` still has a node to ask about. A command or a daemon cut short can
/// leave one held whose node has moved on. A graph that cannot be read holds nothing back.
pub(crate) fn still_asks(data: &Path, post: &str) -> bool {
    Work::open_in(data, Box::new(Guard::default()))
        .and_then(|work| Ok(asked_by(work.conn(), post)?))
        .unwrap_or(true)
}

/// Tells the node that held `post`, just cancelled by hand, that nothing will ask now.
pub(crate) fn unask(data: &Path, post: &str) {
    if !data.join(brain_work::FILE).exists() {
        return;
    }
    let told = Work::open_in(data, Box::new(Guard::default()))
        .and_then(|work| Ok(drop_follow_up_post(&work, post)?));
    if let Err(why) = told {
        warn(&format!(
            "the work graph still says {post} is held: {why:#}"
        ));
    }
}

/// Whether a person is at this process's terminal: stdin and stdout both. A test types into a pipe
/// in a debug build.
fn at_terminal() -> bool {
    let faked = cfg!(debug_assertions) && std::env::var_os("BRAIN_TEST_TERMINAL").is_some();
    faked || (std::io::stdin().is_terminal() && std::io::stdout().is_terminal())
}

/// `room::check_room`, not repeating what it refuses: that is said before the graph is asked
/// whether it holds a listed name.
fn check_room(room: &str) -> anyhow::Result<()> {
    room::check_room(room).map_err(|_| {
        anyhow::anyhow!(
            "that is not a room name: 1 to 40 lowercase letters, digits and dashes, starting with \
             a letter or digit"
        )
    })
}

/// What the tools brain connects set for the commands they run: Claude Code the first two, Codex the
/// others.
const AGENT_MARKERS: [&str; 5] = [
    "CLAUDECODE",
    "CLAUDE_CODE_SESSION_ID",
    "CODEX_SANDBOX",
    "CODEX_SESSION_ID",
    "CODEX_THREAD_ID",
];

/// Who runs this command.
enum Caller {
    /// An agent, by its session where brain knows it.
    Agent(Option<String>),
    Person,
}

/// An agent when any marker is set, whatever its value; only with none is the terminal looked at.
fn caller() -> Caller {
    let marked = AGENT_MARKERS
        .iter()
        .any(|name| std::env::var_os(name).is_some());
    if !marked && at_terminal() {
        Caller::Person
    } else {
        Caller::Agent(push::session())
    }
}

fn writer() -> Writer {
    match caller() {
        Caller::Agent(session) => Writer::Agent(session),
        Caller::Person => Writer::Person,
    }
}

/// How a post this command makes was written.
pub(crate) fn written_by() -> room::By {
    match caller() {
        Caller::Agent(_) => room::By::Agent,
        Caller::Person => room::By::Terminal,
    }
}

fn by_hand() -> String {
    match caller() {
        Caller::Agent(Some(session)) => format!("hand:{session}"),
        Caller::Agent(None) => "hand:unknown".into(),
        Caller::Person => "hand:person".into(),
    }
}

pub(crate) fn run(dirs: &Dirs, now: Timestamp, action: Action) -> anyhow::Result<()> {
    let tz = TimeZone::system();
    let now_ms = now.as_millisecond();
    let work = &mut graph(dirs)?;
    let outcome = match action {
        Action::Show { node } => {
            let view = show(work.conn(), &node, now_ms)?;
            let view = view.with_context(|| format!("there is no node {node}"))?;
            return print_node(work.conn(), &view, &tz);
        }
        Action::Open { owner, all: _ } => {
            return print_open(work.conn(), owner.as_deref(), now_ms, &tz);
        }
        Action::Add {
            title,
            tier,
            due,
            claim,
        } => verbs::add(
            work,
            writer(),
            now_ms,
            &title,
            tier.as_deref(),
            date(due.as_deref(), &tz)?,
            claim.claim(&tz)?,
        )?,
        Action::Refresh {
            on,
            title,
            owner,
            done_check,
            due,
        } => verbs::refresh(
            work,
            writer(),
            now_ms,
            &on.node,
            on.version,
            verbs::Refresh {
                title: title.as_deref(),
                owner: owner.as_deref(),
                done_check: done_check.as_deref(),
                due: date(due.as_deref(), &tz)?,
            },
        )?,
        Action::Lock {
            on,
            claim,
            waits_for,
        } => verbs::lock(
            work,
            writer(),
            now_ms,
            &on.node,
            on.version,
            claim.claim(&tz)?,
            &waits_for,
        )?,
        Action::Release(on) => verbs::release(work, writer(), now_ms, &on.node, on.version)?,
        Action::Start { on, claim } => verbs::start(
            work,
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
            check_room(&follow_up_room)?;
            verbs::block(
                work,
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
        Action::Unblock(on) => verbs::unblock(work, writer(), now_ms, &on.node, on.version)?,
        Action::Await { on, room, author } => {
            check_room(&room)?;
            room::check_name(&author)?;
            let outcome =
                verbs::wait_for(work, writer(), now_ms, &on.node, on.version, &room, &author)?;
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
            verbs::done(work, writer(), now_ms, &on.node, on.version, &evidence)?
        }
        Action::Drop(on) => verbs::drop_node(work, writer(), now_ms, &on.node, on.version)?,
        Action::Link { on, serves, blocks } => {
            let (kind, to) = match (&serves, &blocks) {
                (Some(to), _) => ("serves", to),
                (None, Some(to)) => ("blocks", to),
                (None, None) => anyhow::bail!("give --serves or --blocks"),
            };
            verbs::link(work, writer(), now_ms, &on.node, on.version, kind, to)?
        }
        Action::Undo { batch } => verbs::undo(work, writer(), now_ms, &BatchId(batch))?,
    };
    print_wrote(&outcome);
    // The write is in, so neither of these can fail it.
    cancel(dirs, &outcome);
    // An undo can block any number of nodes again.
    for followup in &outcome.followups {
        if let Err(why) = hold(dirs, work, now, &tz, followup) {
            warn(&format!(
                "follow-up not scheduled: {why:#}. To be asked about {}, unblock it and block it \
                 again",
                followup.node
            ));
        }
    }
    Ok(())
}

fn warn(said: &str) {
    eprintln!("{}", terminal(said));
}

/// Takes back each held post a change made needless, and says which it could not.
fn cancel(dirs: &Dirs, outcome: &Outcome) {
    for post in &outcome.cancel_follow_ups {
        let cancelled = Config::load(dirs)
            .and_then(|config| scheduled::cancel(&dirs.data, &config.vault, post));
        // The reminder came before the change did, as it was meant to.
        if let Err(why) = cancelled
            && !why.is::<scheduled::AlreadyPosted>()
        {
            warn(&format!(
                "the follow-up post {post} was not cancelled: {why:#}"
            ));
        }
    }
}

/// Holds the post a blocked node asks again with, and records it on the node.
fn hold(
    dirs: &Dirs,
    work: &Work,
    now: Timestamp,
    tz: &TimeZone,
    followup: &Followup,
) -> anyhow::Result<()> {
    let config = Config::load(dirs)?;
    let vault = Vault::open(&config.vault)?;
    // Its room is another vault's, blocked there before this one was chosen.
    anyhow::ensure!(
        followup.vault.is_empty() || followup.vault == work.vault(),
        "it was blocked in another vault"
    );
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
            text: &followup.text,
            title: None,
            at: &at,
        },
    )?;
    let post = held.id.to_string();
    if let Err(why) = set_follow_up_post(work, &followup.node, followup.version, &post) {
        scheduled::cancel(&dirs.data, &config.vault, &post)
            .with_context(|| format!("the post {post} is still held"))?;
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

/// `text` on one line, so none can pass for another line of the reply.
pub(crate) fn one_line(text: &str) -> String {
    terminal(text).replace(['\n', '\t'], " ")
}

pub(crate) fn when(ms: i64, tz: &TimeZone) -> String {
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
