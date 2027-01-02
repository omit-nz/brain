use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::Context;
use brain_index::activity::{Activity, Reported};
use brain_index::infer::{self, InferBusy, InferClient};
use brain_index::rerank::{self, Reranker};
use brain_index::store::{self, Updating};
use brain_index::{Index, NOTHING_SHARED, Query, Scope, Scores, Unresolved, embed, is_gap};
use brain_note::floor::floors_enabled;
use brain_note::{Audience, Kind, Split, Vault, held_from};
use brain_platform::clock::{Clock, FixedClock, SystemClock};
use brain_platform::dirs::Dirs;
use brain_platform::fs::Lock;
use brain_platform::service::{self, Launchctl};
use brain_report::{Door, Event};
use clap::builder::NonEmptyStringValueParser;
use clap::{ArgGroup, ArgMatches, Args, FromArgMatches, Parser, Subcommand, ValueEnum};
use jiff::ToSpan;
use serde_json::json;

use brain::update;

use crate::callers;
use crate::calls;
use crate::capture::{self, Capture};
use crate::clients_cmd;
use crate::config::Config;
use crate::connect;
use crate::daemon::{self, Daemon, writer_lock};
use crate::filters_cmd;
use crate::floor_cmd;
use crate::gaps;
use crate::hours_bridge;
use crate::hours_cmd;
use crate::import::{self, Archive, Blocklist, Ledger, Left, VaultId, Written};
use crate::inbox::{self, Dest};
use crate::mcp;
use crate::meetings;
use crate::memory_trim;
use crate::misses;
use crate::money_cmd;
use crate::names_seen;
use crate::offer;
use crate::open;
use crate::out::terminal;
use crate::plugin;
use crate::room;
use crate::scheduled;
use crate::sessions::{self, TranscriptsAction};
use crate::setup::{self, SetupArgs};
use crate::share;
use crate::slips;
use crate::usage;
use crate::work_cmd;
use crate::zernio;

#[derive(Parser)]
#[command(
    name = "brain",
    version = concat!(env!("CARGO_PKG_VERSION"), " (protocol 1)"),
    about = "Your notes, searchable on your own machine."
)]
pub struct Cli {
    /// Read the clock at this instant instead of the system's (for tests).
    #[arg(long, global = true, hide = true)]
    now: Option<jiff::Timestamp>,
    /// Answer as the tool connected under this id (a launcher may set `BRAIN_CALLER` instead). A
    /// command with neither is no one in particular unless a person is at the terminal. With no
    /// value, as Claude Desktop may leave an unset setting, it names no one and never takes the
    /// next flag as its value.
    #[arg(long, global = true, hide = true, num_args = 0..=1, default_missing_value = "")]
    caller: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Set brain up over a folder of notes (the current folder unless --vault names one).
    Init {
        #[arg(long)]
        me: String,
        #[arg(long)]
        vault: Option<PathBuf>,
    },
    /// Bring the index up to date with the vault, and embed what is new.
    Index,
    /// Keep the index up to date as notes change, until stopped.
    Daemon {
        /// Read releases from this folder instead of GitHub (for tests).
        #[arg(long, hide = true)]
        from_dir: Option<PathBuf>,
    },
    /// Search your notes.
    Search {
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
        #[command(flatten)]
        s: SearchArgs,
    },
    /// Questions no note answered yet, newest first.
    Gaps {
        #[arg(long)]
        json: bool,
    },
    /// What sessions reported brain missed, buried or showed wrong, newest first; or report one, or
    /// fold them into a search test set.
    #[command(args_conflicts_with_subcommands = true)]
    Misses {
        #[arg(long)]
        json: bool,
        #[command(subcommand)]
        action: Option<MissesAction>,
    },
    /// Your recorded meetings, newest first: when, and how long.
    Meetings {
        #[command(subcommand)]
        action: Option<MeetingsAction>,
    },
    /// The tool calls AI tools made of brain lately, newest first, with what each asked.
    Calls {
        /// How many.
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..))]
        last: u32,
        #[arg(long)]
        json: bool,
    },
    /// Write a new note into the inbox.
    Add {
        text: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long, value_enum)]
        kind: Option<KindArg>,
    },
    /// Write a note that corrects another note, which is left as it is.
    Correct {
        /// The note's id, its path in the vault, or its title.
        target: String,
        text: String,
    },
    /// Record that a note is still true, so it is asked about later. Only when the person says so.
    Confirm {
        /// The note's id, its path in the vault, or its title; or `fence_loss` for
        /// that notice.
        target: String,
    },
    /// Asks posted for someone who was never shown them or never answered, newest first; or
    /// report one, or fold them into a cases file.
    #[command(
        name = "unread-asks",
        alias = "slips",
        args_conflicts_with_subcommands = true
    )]
    UnreadAsks {
        #[arg(long)]
        json: bool,
        #[command(subcommand)]
        action: Option<SlipsAction>,
    },
    /// Post to a room, or read what is new in it, for your other sessions.
    Room {
        #[command(subcommand)]
        action: RoomAction,
    },
    /// The work graph: what is owed, who owns it and what it waits on.
    Work {
        #[command(subcommand)]
        action: work_cmd::Action,
    },
    /// The clients your hours are placed on: who they are, and how their work is told apart.
    Clients {
        #[command(subcommand)]
        action: Option<ClientsAction>,
    },
    /// For a web chat app such as claude.ai, through a tunnel you own: on, off, or whether it is
    /// on. Not usable yet: no app can sign in or search.
    Remote {
        #[command(subcommand)]
        action: Option<RemoteAction>,
    },
    /// Hours per client, kept from what is in front of you: a week's, or turn them on or off.
    Hours {
        #[command(subcommand)]
        action: Option<HoursAction>,
        /// The week a day is in, as 2026-11-02: this week unless given.
        #[arg(long, num_args = 0..=1)]
        week: Option<Option<String>>,
        /// For another program: minutes per client per day, by source, and the accuracy counts.
        #[arg(long)]
        json: bool,
    },
    /// Money from your bank's CSV exports, kept on this computer: turn it on, import, remove.
    #[command(hide = true)]
    Money {
        #[command(subcommand)]
        action: MoneyAction,
    },
    /// What brain counts about its own use, and whether the day's counts go to omit.
    Usage {
        #[command(subcommand)]
        action: Option<UsageAction>,
    },
    /// Set brain up: the notes folder, the index and the config.
    #[command(args_conflicts_with_subcommands = true)]
    Setup {
        #[command(flatten)]
        args: SetupArgs,
        #[command(subcommand)]
        action: Option<SetupAction>,
    },
    /// The setup window of Claude Desktop's extension, in a process of its own, which chooses
    /// the name and folder it shows: the setup tool starts it, the extension's copy with
    /// `--installer`.
    #[command(hide = true)]
    SetupWindow {
        #[arg(long)]
        installer: bool,
    },
    /// Serve brain to an AI tool over MCP on stdin and stdout.
    Mcp {
        /// The AI tool this server answers, as its counts name it.
        #[arg(long, value_enum, default_value = "other")]
        door: DoorArg,
        /// Hand over to the installed brain when this copy is not it (the Claude Desktop
        /// extension's bundled copy).
        #[arg(long, hide = true)]
        hand_over: bool,
        /// The name this session posts and reads rooms under; the name brain was set up with
        /// unless given.
        #[arg(long = "as")]
        name: Option<String>,
        /// The session has had its brief from the server this one takes over from.
        #[arg(long, hide = true)]
        no_brief: bool,
        /// The folder of the brain to serve, as `BRAIN_HOME` names it. `main` has applied it
        /// before this is parsed.
        #[arg(long, hide = true)]
        home: Option<PathBuf>,
    },
    /// Connect an AI tool to the installed brain.
    Connect {
        #[arg(value_enum)]
        tool: ConnectTool,
        /// The name this tool's sessions post and read rooms under.
        #[arg(long = "as")]
        name: Option<String>,
        /// A memory folder whose MEMORY.md every session starts with (repeatable); the ones
        /// named before are replaced, and kept when none is named.
        #[arg(long = "index")]
        indexes: Vec<PathBuf>,
        /// Take brain out of the tool again (Antigravity or Codex).
        #[arg(long)]
        remove: bool,
        /// The account's provider, as a floor names it; the tool's own unless given.
        #[arg(long, hide = !floors_enabled())]
        provider: Option<String>,
        /// What kind of account the tool runs on; consumer unless the folder already has a seat,
        /// which is kept when no tier, provider or person is named. Above consumer you are asked
        /// at a terminal.
        #[arg(long, value_enum, hide = !floors_enabled())]
        tier: Option<TierArg>,
        /// The person the tool's account belongs to, as a floor's `people` names them.
        #[arg(long, hide = !floors_enabled())]
        person: Option<String>,
        /// Where the seat keeps its sessions, or `none`; a seat above consumer states one.
        #[arg(long, hide = !floors_enabled())]
        sessions: Option<String>,
    },
    #[command(flatten)]
    Floors(Floors),
    /// Keep brain's copies of Claude Code's auto-memory in step with their sources.
    Memory {
        #[command(subcommand)]
        action: MemoryAction,
    },
    /// Your kept notes whose review has come, oldest first and the oldest 20 of them (`--all` for
    /// every one, coming ones last), then recent ones with something left open. `--json` prints `{due, open, open_more, open_unread}`, every due note in it.
    Due {
        /// Print every due note, not the oldest 20.
        #[arg(long)]
        all: bool,
        /// Also list notes due within this many days.
        #[arg(long, default_value_t = 14, allow_negative_numbers = true)]
        within: i64,
        #[arg(long)]
        json: bool,
    },
    /// Print a note, by its id, its path in the vault, or its title.
    Show { target: String },
    /// Read a service you use on your own account, such as Zernio for your social posts.
    Feed {
        #[command(subcommand)]
        from: FeedFrom,
    },
    /// Copy another brain's notes into this vault.
    Import {
        #[command(subcommand)]
        from: ImportFrom,
    },
    /// List the inbox, oldest first, or keep or skip a note in it.
    Inbox {
        #[command(subcommand)]
        action: Option<InboxAction>,
    },
    /// Past Claude Code sessions: what is read of them, and searching what was said.
    Transcripts {
        #[command(subcommand)]
        action: TranscriptsAction,
    },
    /// Ask to share one folder of your notes, which a window on your screen asks you to
    /// confirm, or `off` to share nothing, at once.
    Share {
        /// A folder in your notes (`.` for all of them), or `off`.
        folder: String,
    },
    /// What each filter keeps back from AI models, and what brain could not judge. Told only to
    /// you at a terminal.
    Filters {
        #[arg(long)]
        json: bool,
    },
    /// Open brain's page in your browser, or the page named. It shows brain's status once that view
    /// is built.
    Open {
        /// The page to open; `status` when none is named.
        page: Option<String>,
    },
    /// What the index holds.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Install the newest signed release over this one.
    Update {
        /// Only say whether a newer release exists.
        #[arg(long)]
        check: bool,
        /// Read releases from this folder instead of GitHub (for tests).
        #[arg(long, hide = true)]
        from_dir: Option<PathBuf>,
    },
    /// Run the daemon at every login, and now (macOS).
    Start,
    /// Stop the daemon, and keep it from starting at login.
    Stop,
    /// Check a release archive's signature against this build's release key.
    /// What Claude Code's hooks call. `main` takes it before this parser, so that nothing here
    /// can make a hook exit non-zero; it is listed so the parser knows every command.
    #[command(hide = true)]
    Hook { point: Option<String> },
    #[command(hide = true)]
    ReleaseVerify { archive: PathBuf },
    /// Print the folder an install lives in, for scripts/install.sh.
    #[command(hide = true)]
    InstallDir,
    /// Bring the Claude Code plugin up to this release; `update` runs the new brain with it.
    #[command(hide = true)]
    PluginRefresh,
    /// Leave one daemon, running this install; the installer and `update` run it (macOS).
    #[command(hide = true)]
    TakeOver,
    /// What brain's Claude Code plugin starts in each session: one line a post in each room the
    /// session joined, which wakes it.
    #[command(hide = true)]
    Listen,
}

#[derive(Args)]
struct SearchArgs {
    #[arg(long, default_value_t = 10)]
    limit: usize,
    #[arg(long)]
    json: bool,
    /// Only the notes in the folder you chose to share.
    #[arg(long)]
    shared_only: bool,
    /// Include room posts in search results.
    #[arg(long)]
    rooms: bool,
}

#[derive(Subcommand)]
enum FeedFrom {
    /// Your Zernio account: which posts went out and how they did. Read only.
    Zernio {
        #[command(subcommand)]
        action: ZernioAction,
    },
}

#[derive(Subcommand)]
enum ZernioAction {
    /// Paste your Zernio key (read from standard input, never an argument), check it, and tick
    /// which accounts brain reads. Again, it replaces the key and the choice.
    Connect,
    /// Write a week's posts and their numbers into a note under feeds/zernio/.
    Pull {
        /// A day in the week to read, as 2026-12-14: the last whole week unless given.
        #[arg(long)]
        week: Option<jiff::civil::Date>,
    },
}

#[derive(Subcommand)]
enum ImportFrom {
    /// A learning-loop vault and, optionally, Claude Code auto-memory.
    LearningLoop(LearningLoop),
    /// Take out the review dates that brain 0.2.5 and earlier stamped on imported notes.
    ClearReviewDates(ClearReviewDates),
    /// What ChatGPT holds: its data export, and the memories copied from its settings.
    Chatgpt(ProviderImport),
    /// What Claude holds: its data export, and the memories copied from its settings.
    Claude(ProviderImport),
    /// What Gemini holds: its Google Takeout activity, and the saved info copied from its settings.
    Gemini(ProviderImport),
}

#[derive(Args)]
struct ProviderImport {
    /// The provider's data export: the zip as it was sent, the folder it was unzipped into, or
    /// its conversations file.
    #[arg(required_unless_present = "memory")]
    file: Option<PathBuf>,
    /// A text file of the memories and custom instructions copied from the provider's settings.
    #[arg(long)]
    memory: Option<PathBuf>,
}

#[derive(Args)]
struct ClearReviewDates {
    /// A day the notes were imported or followed, as 2026-11-27; give each one.
    #[arg(long, required = true)]
    imported_on: Vec<jiff::civil::Date>,
    /// Write the change. Without it, only say what would be cleared.
    #[arg(long)]
    apply: bool,
}

#[derive(Args)]
#[command(group(ArgGroup::new("blocklist").args(["ll_config", "no_ll_config"])))]
struct LearningLoop {
    /// The learning-loop vault; it is only read.
    #[arg(long)]
    from: PathBuf,
    /// Claude Code's projects folder, whose `*/memory/*.md` become working memory.
    #[arg(long)]
    memory: Option<PathBuf>,
    /// A vault folder whose undeclared notes come across shared.
    #[arg(long, requires = "blocklist")]
    share: Vec<PathBuf>,
    /// learning-loop's config folder, whose visibility rules can keep a note private.
    #[arg(long)]
    ll_config: Option<PathBuf>,
    /// Share without learning-loop's rules.
    #[arg(long)]
    no_ll_config: bool,
    /// A folder of the brain vault to copy these notes into, so two source vaults never share a path.
    #[arg(long)]
    into: Option<PathBuf>,
    /// Show what would change and write nothing.
    #[arg(long)]
    dry_run: bool,
}

#[derive(Subcommand)]
enum InboxAction {
    /// Move a note out of the inbox, unchanged.
    Keep {
        /// The note's id or its path in the vault.
        target: String,
        #[arg(long, value_enum, default_value = "fleeting")]
        to: Dest,
    },
    /// Archive a note; nothing is deleted.
    Skip {
        /// The note's id or its path in the vault.
        target: String,
    },
}

#[derive(Subcommand)]
enum RoomAction {
    /// Write a post into a room.
    Post {
        /// The post; give `--stdin` instead to keep it out of the process's arguments.
        #[arg(required_unless_present = "stdin")]
        text: Option<String>,
        /// Read the post from stdin, where no other user on the machine can see it in `ps`.
        #[arg(long, conflicts_with = "text")]
        stdin: bool,
        #[arg(long, default_value = room::DEFAULT_ROOM)]
        room: String,
        /// One line; the text's first line unless given.
        #[arg(long)]
        title: Option<String>,
        /// Who is posting; the name brain was set up with unless given.
        #[arg(long = "as")]
        author: Option<String>,
        /// What the post is for; a watch given `--kind` passes over the others. A post with no
        /// kind counts as an ask.
        #[arg(long, value_enum)]
        kind: Option<room::Kind>,
        /// The id of an earlier post in the room, by the same author, that this one replaces, as
        /// `room post` printed it: `room read` and `room new` then mark that post overtaken.
        #[arg(long, value_name = "ID")]
        replaces: Option<String>,
        /// Hold it and post it at this time instead: "YYYY-MM-DD HH:MM" in this computer's time
        /// zone, or RFC 3339 with an offset. brain's daemon posts it then. To remind yourself,
        /// open the text with "For <your name>": a `--named` watch hears only posts that name
        /// its reader.
        #[arg(long, value_name = "TIME")]
        at: Option<String>,
    },
    /// The posts held for a time, soonest first, and why the last try failed for any that did.
    Scheduled {
        /// Only those held for this room.
        #[arg(long)]
        room: Option<String>,
        /// As JSON, for other programs.
        #[arg(long)]
        json: bool,
    },
    /// Take back a post held for a time, by the id `scheduled` shows, before it is posted.
    Cancel { id: String },
    /// The posts this reader has not been shown yet, oldest first.
    New {
        #[arg(long, default_value = room::DEFAULT_ROOM)]
        room: String,
        /// Who is reading; the name brain was set up with unless given.
        #[arg(long = "as")]
        reader: Option<String>,
    },
    /// The last posts in a room, newest last, whoever has read them; none counts as shown.
    Read {
        #[arg(long, default_value = room::DEFAULT_ROOM)]
        room: String,
        /// How many posts, 1 to 50.
        #[arg(long, default_value_t = room::READ_DEFAULT)]
        last: usize,
        /// Who is reading: an ask for this name among the posts printed then counts as shown.
        #[arg(long = "as")]
        reader: Option<String>,
    },
    /// The rooms, with how many posts each holds and when the newest came.
    List,
    /// Each new post as one line as it lands, until the reader goes; the reader's own posts are
    /// passed over.
    Watch {
        /// A room to watch; give it again for each further room.
        #[arg(long = "room", value_name = "NAME", default_value = room::DEFAULT_ROOM)]
        rooms: Vec<String>,
        /// Who is reading; the name brain was set up with unless given.
        #[arg(long = "as")]
        reader: Option<String>,
        /// Only posts that name the reader.
        #[arg(long)]
        named: bool,
        /// Stop after the first wake that prints a post.
        #[arg(long)]
        once: bool,
        /// Read only: nothing is marked seen, and another watch under this name keeps going.
        #[arg(long)]
        peek: bool,
        /// Pass over posts whose title or text holds this, in any case; give it again for more.
        #[arg(long, value_name = "TEXT", value_parser = NonEmptyStringValueParser::new())]
        ignore: Vec<String>,
        /// Pass over posts of any other kind, which count as seen; give it again for more. A post
        /// with a missing or unknown kind is an ask. With none given, every post is heard.
        #[arg(long, value_enum)]
        kind: Vec<room::Kind>,
        /// Wake only for a post that needs the reader: hold posts until one for it has waited this
        /// long, so those that arrive together come as one wake.
        #[arg(long, value_name = "SECONDS", value_parser = clap::value_parser!(u32).range(1..=3600))]
        batch: Option<u32>,
        /// With `--batch`, whose `red` posts go through at once; give it again for more. With none
        /// given, anyone's do.
        #[arg(long = "red-from", value_name = "NAME", requires = "batch", value_parser = sender)]
        red_from: Vec<String>,
    },
}

/// A sender's name, refused when nothing of it is left once read as names are compared.
fn sender(raw: &str) -> Result<String, String> {
    match crate::asks::name(raw).as_str() {
        "" | "the" => Err("it names nobody".to_string()),
        _ => Ok(raw.to_string()),
    }
}

#[derive(Subcommand)]
enum ClientsAction {
    /// Add a client, or rename one.
    Add { id: String, name: String },
    /// A site of the client's, such as their own domain.
    Domain { client: String, domain: String },
    /// A name or address of the client's people, kept only to keep it out of a model.
    Contact { client: String, contact: String },
    /// Take a client off the list.
    Remove { client: String },
    /// A project of a client's.
    Project {
        id: String,
        client: String,
        name: String,
    },
    /// What tells a project's work apart: `repo`, `url`, `word`, `branch` or `app`, and its value.
    Sign {
        project: String,
        kind: String,
        value: String,
    },
    /// Add the clients an older screen capture on this computer kept, from its client file.
    ImportOld { file: PathBuf },
    /// The list.
    List,
}

#[derive(Subcommand)]
enum HoursAction {
    /// Ask, in a window, whether to keep your hours.
    On,
    /// Stop keeping hours; what was counted stays.
    Off,
    /// Count hours now from the capture's file the config names; the daemon does this hourly.
    Bridge,
}

#[derive(Subcommand)]
enum RemoteAction {
    /// Listen for your tunnel for as long as this runs.
    On {
        /// The public https address your own tunnel serves (host name only, port 443).
        #[arg(long)]
        url: String,
        /// The port on 127.0.0.1 the tunnel forwards to.
        #[arg(long, default_value_t = crate::remote::PORT)]
        port: u16,
    },
    /// Stop serving.
    Off,
    /// Whether brain remote is running now.
    Status,
}

#[derive(Subcommand)]
enum MoneyAction {
    /// Ask, in a window, whether to keep money records.
    On,
    /// Stop importing; your assistant reads no totals; what was imported stays until removed.
    Off,
    /// Read one bank CSV export; name its columns the first time brain meets its layout.
    Import(Box<MoneyImport>),
    /// Whether your AI assistant may read money's totals, asked in a window of its own.
    Assistant {
        #[arg(value_enum)]
        state: Switch,
    },
    /// Remove records, here and from brain's daily copies.
    Remove {
        #[arg(long)]
        account: Option<String>,
        #[arg(long)]
        all: bool,
    },
}

#[derive(clap::Args)]
struct MoneyImport {
    file: PathBuf,
    /// The label these records go under, as everyday: never the account number. Every import
    /// names it, and a layout is mapped once for each account.
    #[arg(long)]
    account: String,
    /// The date's column, by its header.
    #[arg(long)]
    date: Option<String>,
    /// d/m/y, d/m/yy, d-m-y, y-m-d or y/m/d.
    #[arg(long)]
    date_format: Option<String>,
    /// The signed amount's column, money in positive.
    #[arg(long)]
    amount: Option<String>,
    /// The amount's column prints spending positive, as a card export does.
    #[arg(long)]
    spend_positive: bool,
    /// The debit's column, in place of --amount, with --credit.
    #[arg(long)]
    debit: Option<String>,
    #[arg(long)]
    credit: Option<String>,
    /// The description's column, by its header: given again for each further one.
    #[arg(long)]
    description: Vec<String>,
    /// The column of the bank's own transaction id, where the export has one.
    #[arg(long)]
    id: Option<String>,
    /// The ISO 4217 code of the file's amounts, as NZD.
    #[arg(long)]
    currency: Option<String>,
    /// The column and the word by which the bank marks a row pending, as Status=Pending.
    #[arg(long)]
    pending: Option<String>,
}

#[derive(Subcommand)]
enum MemoryAction {
    /// Follow the auto-memory under Claude Code's projects folder, from now on.
    Follow { projects: PathBuf },
    /// Stop following; the copies stay.
    Unfollow,
    /// One pass now; the daemon makes one every minute.
    Run,
    /// Keep each followed memory index under what Claude Code loads.
    Trim {
        #[command(subcommand)]
        action: TrimAction,
    },
}

#[derive(Subcommand)]
enum TrimAction {
    /// Move older lines into files beside the index, from now on.
    On,
    /// Move nothing more, and do not ask again.
    Off,
    /// Put every moved line back in its index, and turn trimming off.
    Undo,
}

#[derive(Subcommand)]
enum MissesAction {
    /// Report a search that missed, buried, misdated or got wrong what was true.
    Report {
        /// The search, as asked.
        #[arg(long)]
        query: String,
        #[arg(long, value_enum)]
        kind: misses::Kind,
        /// What the search should have given.
        #[arg(long)]
        expected: String,
        /// What was true.
        #[arg(long)]
        truth: String,
        /// Where the truth lives: a note's id or path, a file or a link.
        #[arg(long)]
        source: String,
        /// A note the search showed that was out of date or wrong.
        #[arg(long)]
        shown: Option<String>,
    },
    /// Every report as a search test case, one JSON line each; with --into, append those the
    /// file does not have yet.
    Cases {
        #[arg(long)]
        into: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum SlipsAction {
    /// Report an ask that went unread: a post for someone that was never seen or never answered.
    Report {
        /// The room the ask was posted in.
        #[arg(long)]
        room: String,
        /// The ask's id or its path in the vault.
        #[arg(long)]
        post: String,
        /// Who the ask was for.
        #[arg(long)]
        owes: String,
        /// What went wrong.
        #[arg(long)]
        what: Option<String>,
    },
    /// Every unread ask as a case, one JSON line each; with --into, append those the file does not
    /// have yet.
    Cases {
        #[arg(long)]
        into: Option<PathBuf>,
    },
    /// Raise the unread asks due now, as the daemon does every ten minutes.
    #[command(hide = true)]
    Tick,
}

#[derive(Subcommand)]
enum MeetingsAction {
    /// Open one in TextEdit: the newest, or the number `brain meetings` gives it.
    Open {
        #[arg(value_parser = clap::value_parser!(u32).range(1..))]
        n: Option<u32>,
    },
}

#[derive(Subcommand)]
enum SetupAction {
    /// Turn brain's reminder to run setup off or on.
    Reminders { state: Switch },
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Switch {
    On,
    Off,
}

#[derive(Subcommand)]
enum UsageAction {
    /// Send the day's counts to omit (the default).
    On,
    /// Keep the counts on this machine only.
    Off,
    /// Send the closed days' counts now; the daemon does this hourly.
    #[command(hide = true)]
    Send,
}

#[derive(Clone, Copy, ValueEnum)]
enum ConnectTool {
    /// Claude Code, through `claude mcp add`.
    ClaudeCode,
    /// Codex, through `codex mcp add`.
    Codex,
    /// Gemini CLI, through `gemini mcp add`.
    Gemini,
    /// Antigravity, through `agy mcp add` and `agy plugin install`.
    #[value(alias = "agy")]
    Antigravity,
}

#[derive(Clone, Copy, ValueEnum)]
enum TierArg {
    Consumer,
    Commercial,
    Owner,
}

impl From<TierArg> for brain_note::floor::Tier {
    fn from(t: TierArg) -> Self {
        match t {
            TierArg::Consumer => Self::Consumer,
            TierArg::Commercial => Self::Commercial,
            TierArg::Owner => Self::Owner,
        }
    }
}

/// The commands only floors give.
#[derive(Subcommand)]
enum FloorCommand {
    /// Who may read a folder of your notes: write its floor, or accept the one its file holds.
    Floor {
        #[command(subcommand)]
        action: FloorAction,
    },
    /// The tools connected as callers, by digest; or revoke one.
    Callers {
        #[command(subcommand)]
        action: Option<CallersAction>,
    },
}

/// `FloorCommand` where floors are on, and no command at all where they are off, as in every
/// release build: an unknown word there is answered as it always was.
struct Floors(FloorCommand);

impl FromArgMatches for Floors {
    fn from_arg_matches(matches: &ArgMatches) -> Result<Self, clap::Error> {
        FloorCommand::from_arg_matches(matches).map(Floors)
    }

    fn update_from_arg_matches(&mut self, matches: &ArgMatches) -> Result<(), clap::Error> {
        self.0.update_from_arg_matches(matches)
    }
}

impl Subcommand for Floors {
    fn augment_subcommands(command: clap::Command) -> clap::Command {
        if floors_enabled() {
            FloorCommand::augment_subcommands(command)
        } else {
            command
        }
    }

    fn augment_subcommands_for_update(command: clap::Command) -> clap::Command {
        Floors::augment_subcommands(command)
    }

    fn has_subcommand(name: &str) -> bool {
        FloorCommand::has_subcommand(name)
    }
}

#[derive(Subcommand)]
enum FloorAction {
    /// Write the folder's floor file and keep it as the floor you chose.
    Set {
        /// A folder in your notes (`.` for all of them).
        folder: String,
        /// The lowest tier that may read it.
        #[arg(long, value_enum)]
        min_tier: TierArg,
        /// Only these providers, comma separated; empty for none.
        #[arg(long)]
        providers: Option<String>,
        /// Only these people, comma separated; empty for none.
        #[arg(long)]
        people: Option<String>,
    },
    /// Keep the floor the folder's file holds, as it stands; or forget that of a folder that is
    /// gone.
    Accept { folder: String },
}

#[derive(Subcommand)]
enum CallersAction {
    /// Stop a tool being this caller, from its next call. Take the digest from `brain callers`.
    Revoke { digest: String },
}

#[derive(Clone, Copy, ValueEnum)]
enum DoorArg {
    ClaudeCode,
    ClaudeDesktop,
    /// Antigravity, whose calls are counted as another tool's until the day endpoint names it.
    Antigravity,
    Other,
}

impl From<DoorArg> for Door {
    fn from(d: DoorArg) -> Door {
        match d {
            DoorArg::ClaudeCode => Door::ClaudeCode,
            DoorArg::ClaudeDesktop => Door::ClaudeDesktop,
            DoorArg::Antigravity | DoorArg::Other => Door::Other,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum KindArg {
    Knowledge,
    Rule,
    History,
}

impl From<KindArg> for Kind {
    fn from(k: KindArg) -> Kind {
        match k {
            KindArg::Knowledge => Kind::Knowledge,
            KindArg::Rule => Kind::Rule,
            KindArg::History => Kind::History,
        }
    }
}

fn index(dirs: &Dirs) -> anyhow::Result<Index> {
    Index::open(&dirs.data)
}

/// The index, to answer `asking` from: refused while it holds another vault's notes. With no id a
/// person at a terminal is read as themselves, and a pipe as no one in particular.
fn reader(dirs: &Dirs, config: &Config, asking: Option<&str>) -> anyhow::Result<Index> {
    let idx = index(dirs)?;
    idx.check(&config.vault)?;
    callers::resolve(&dirs.data, asking, callers::at_terminal()).apply(&idx)?;
    Ok(idx)
}

/// Whether brain has a command of its own called `name`, which no extension may take over.
pub fn is_command(name: &str) -> bool {
    use clap::CommandFactory;
    name == "help" || Cli::command().find_subcommand(name).is_some()
}

pub fn run(cli: Cli, dirs: &Dirs) -> anyhow::Result<()> {
    match command(cli, dirs) {
        // Not a failure: brain answers once a writer has made its record.
        Err(e) if e.chain().any(|c| c.is::<Updating>()) => {
            println!(
                "{}",
                match Config::find(dirs) {
                    // A daemon may run and wait for setup too. Only a setup at work makes a record.
                    Ok(None) if !Lock::is_held(&writer_lock(dirs)) => NO_SETUP.into(),
                    _ => daemon::updating(dirs, daemon::look(dirs), |seen| {
                        make_the_record(dirs, seen)
                    }),
                }
            );
            Ok(())
        }
        done => done,
    }
}

fn command(cli: Cli, dirs: &Dirs) -> anyhow::Result<()> {
    let clock: Box<dyn Clock> = match cli.now {
        Some(t) => Box::new(FixedClock(t)),
        None => Box::new(SystemClock),
    };
    // A launcher's variable names the caller of a command; a server or listener takes only its flag.
    let flag = cli.caller;
    let asking = flag.clone().or_else(|| std::env::var("BRAIN_CALLER").ok());
    let asking = asking.as_deref();
    match cli.command {
        Command::Init { me, vault } => init(dirs, me, vault),
        Command::SetupWindow { installer } => {
            if installer {
                crate::setup_window::run_installer(dirs)
            } else {
                crate::setup_window::run(dirs)
            }
        }
        Command::Index => reindex(dirs, &*clock),
        Command::Hook { .. } => anyhow::bail!("`brain hook` takes no option before it"),
        Command::Daemon { from_dir } => daemon::run(dirs, clock.into(), from_dir.as_deref()),
        Command::Search { text, s } => search(dirs, &*clock, &text.join(" "), s, asking),
        Command::Gaps { json } => list_gaps(dirs, &*clock, json),
        Command::Calls { last, json } => list_calls(dirs, last, json),
        Command::Misses { json, action } => misses_cmd(dirs, &*clock, json, action, asking),
        Command::Meetings { action } => {
            let config = Config::load(dirs)?;
            match action {
                None => meetings::list(dirs, &config),
                Some(MeetingsAction::Open { n }) => meetings::open(dirs, &config, n.unwrap_or(1))?,
            }
            Ok(())
        }
        Command::Add { text, title, kind } => {
            let config = Config::load(dirs)?;
            let vault = Vault::open(&config.vault)?;
            let c = Capture {
                text: &text,
                title: title.as_deref(),
                kind: kind.map(Kind::from),
                corrects: None,
            };
            let days = config.review_days();
            let w = capture::write(&vault, &config.me, clock.today(), days, &c)?;
            println!("{}", terminal(&w.rel));
            let cli = Some(Door::Cli);
            usage::count(&dirs.data, clock.today(), Event::CaptureWritten, cli);
            Ok(())
        }
        Command::Correct { target, text } => {
            let config = Config::load(dirs)?;
            let vault = Vault::open(&config.vault)?;
            let today = clock.today();
            let idx = reader(dirs, &config, asking)?;
            let days = config.review_days();
            let (w, _) = capture::correct(&vault, &idx, &config.me, today, days, &target, &text)?;
            println!("{}", terminal(&w.rel));
            usage::count(&dirs.data, today, Event::Correction, Some(Door::Cli));
            Ok(())
        }
        Command::Confirm { target } if target == store::FENCE_LOSS => {
            println!("{}", capture::accept_fence_loss(&dirs.data)?);
            Ok(())
        }
        Command::Confirm { target } => {
            let config = Config::load(dirs)?;
            let vault = Vault::open(&config.vault)?;
            let idx = reader(dirs, &config, asking)?;
            let days = config.review_days();
            let today = clock.today();
            let (note, review) =
                capture::confirm(dirs, &vault, &idx, &config.me, today, days, &target)?;
            let said = format!("Confirmed: {}. brain asks again on {review}.", note.path);
            println!("{}", terminal(&said));
            Ok(())
        }
        Command::Room { action } => room_cmd(dirs, &*clock, action),
        Command::Work { action } => work_cmd::run(dirs, clock.now(), action),
        Command::Listen => crate::push::listen(
            dirs,
            &*clock,
            flag.as_deref(),
            &mut std::io::stdout().lock(),
        ),
        Command::UnreadAsks { json, action } => slips_cmd(dirs, &*clock, json, action),
        Command::Clients { action } => {
            let hours = brain_hours::Hours::open(&dirs.data)?;
            let action = clients_action(action.unwrap_or(ClientsAction::List));
            let said = clients_cmd::apply(&hours, action)?;
            println!("{}", terminal(&said));
            Ok(())
        }
        Command::Remote { action } => match action.unwrap_or(RemoteAction::Status) {
            RemoteAction::On { url, port } => {
                crate::remote::on(dirs, crate::remote::On { url, port })
            }
            RemoteAction::Off => {
                println!("{}", terminal(&crate::remote::off(dirs)?));
                Ok(())
            }
            RemoteAction::Status => {
                println!("{}", terminal(&crate::remote::status(dirs)));
                Ok(())
            }
        },
        Command::Hours { action, week, json } => {
            let said = match action {
                None => hours_cmd::show(dirs, clock.now(), week.flatten().as_deref(), json)?,
                Some(HoursAction::On) => hours_cmd::on(dirs)?,
                Some(HoursAction::Off) => hours_cmd::off(dirs)?,
                Some(HoursAction::Bridge) => {
                    let vault = Vault::open(&Config::load(dirs)?.vault)?;
                    hours_bridge::pass(dirs, &vault, clock.now())?.said()
                }
            };
            println!("{}", terminal(&said));
            Ok(())
        }
        Command::Money { action } => {
            let said = money(dirs, &*clock, action)?;
            println!("{}", terminal(&said));
            Ok(())
        }
        Command::Setup { args, action: None } => setup::run(dirs, &*clock, args),
        Command::Setup {
            action: Some(SetupAction::Reminders { state }),
            ..
        } => {
            let on = matches!(state, Switch::On);
            offer::set_reminders(&dirs.data, &*clock, on)?;
            println!("Setup reminders: {}", if on { "on" } else { "off" });
            Ok(())
        }
        Command::Usage { action } => match action {
            None => usage::show(dirs, clock.today()),
            Some(UsageAction::On) => usage::set(dirs, &*clock, true),
            Some(UsageAction::Off) => usage::set(dirs, &*clock, false),
            Some(UsageAction::Send) => {
                println!("{}", usage::send_due(dirs, &index(dirs)?, &*clock)?.line());
                Ok(())
            }
        },
        Command::Memory { action } => memory_cmd(dirs, &*clock, action),
        Command::Transcripts { action } => sessions::command(dirs, clock.now(), action),
        Command::Due { all, within, json } => due(dirs, &*clock, within, all, json, asking),
        Command::Mcp {
            door,
            hand_over,
            name,
            no_brief,
            home,
        } => {
            // `main` reads it only where `mcp` comes first; anywhere else it would be dropped and
            // another brain served.
            anyhow::ensure!(
                home.is_none_or(|home| std::env::var_os("BRAIN_HOME")
                    .is_some_and(|set| set == home.as_os_str())),
                "--home goes after `mcp`, with `mcp` as the first word"
            );
            let door_name = door
                .to_possible_value()
                .expect("every door has a name")
                .get_name()
                .to_string();
            // A setting left empty reaches brain as an empty word: no caller.
            let caller = flag.filter(|id| !id.is_empty());
            if hand_over {
                mcp::hand_over(dirs, &door_name, name.as_deref(), caller.as_deref())?;
            }
            mcp::run(dirs, clock, door.into(), door_name, name, no_brief, caller)
        }
        Command::Connect {
            tool,
            name,
            indexes,
            remove,
            provider,
            tier,
            person,
            sessions,
        } => {
            if remove {
                return match tool {
                    ConnectTool::Antigravity => connect::disconnect_antigravity(dirs),
                    ConnectTool::Codex => connect::disconnect_codex(dirs),
                    ConnectTool::Gemini if floors_enabled() => connect::disconnect_gemini(dirs),
                    _ => anyhow::bail!("--remove is supported only for antigravity and codex"),
                };
            }
            let (name, indexes) = (name.as_deref(), &indexes[..]);
            let seat = connect::Seat {
                provider,
                tier: tier.map(Into::into),
                person,
                sessions,
            };
            if seat.named() {
                callers::need_floors()?;
            }
            match tool {
                ConnectTool::ClaudeCode => connect::claude_code(dirs, name, indexes, &seat),
                ConnectTool::Codex => connect::codex(dirs, name, indexes, &seat),
                ConnectTool::Gemini => connect::gemini(dirs, name, indexes, &seat),
                ConnectTool::Antigravity => connect::antigravity(dirs, name, indexes, &seat),
            }
        }
        Command::Floors(Floors(FloorCommand::Floor { action })) => floor(dirs, action),
        Command::Floors(Floors(FloorCommand::Callers { action })) => {
            let said = match action {
                None => callers::list(dirs)?,
                Some(CallersAction::Revoke { digest }) => callers::revoke(dirs, &digest)?,
            };
            println!("{}", terminal(&said));
            Ok(())
        }
        Command::Show { target } => show(dirs, &*clock, &target, asking),
        Command::Share { folder } => share_folder(dirs, &folder, clock.now()),
        Command::Open { page } => crate::launch::run(dirs, page.as_deref()),
        Command::Status { json } => status(dirs, clock.now(), json, asking),
        Command::Filters { json } => filters_cmd::run(dirs, json, asking),
        Command::Update { check, from_dir } => match from_dir {
            Some(dir) => update(dirs, check, update::LocalDir(dir)),
            None => update(dirs, check, update::GitHub),
        },
        Command::Start => {
            println!("{}", terminal(&started(&start(dirs)?)));
            if matches!(Config::find(dirs), Ok(None)) {
                println!("It waits for `brain setup` to choose your notes folder.");
            }
            Ok(())
        }
        Command::Stop => {
            launchctl()?.stop()?;
            println!("brain's daemon is stopped and will not start at login");
            Ok(())
        }
        Command::ReleaseVerify { archive } => {
            update::verify(&archive, &update::release_trust().keys)?;
            println!(
                "{}: signed by the brain release key",
                terminal(&archive.display().to_string())
            );
            Ok(())
        }
        Command::InstallDir => {
            println!("{}", update::install_dir(&dirs.bin).display());
            Ok(())
        }
        Command::PluginRefresh => plugin::refresh(dirs),
        Command::TakeOver => crate::take_over::run(dirs),
        Command::Feed {
            from: FeedFrom::Zernio { action },
        } => match action {
            ZernioAction::Connect => zernio::run_connect(dirs),
            ZernioAction::Pull { week } => zernio::run_pull(dirs, clock.as_ref(), week),
        },
        Command::Import {
            from: ImportFrom::LearningLoop(args),
        } => import_learning_loop(dirs, clock.today(), args),
        Command::Import {
            from: ImportFrom::Chatgpt(a),
        } => provider_import(dirs, import::provider::Provider::ChatGpt, &a),
        Command::Import {
            from: ImportFrom::Claude(a),
        } => provider_import(dirs, import::provider::Provider::Claude, &a),
        Command::Import {
            from: ImportFrom::Gemini(a),
        } => provider_import(dirs, import::provider::Provider::Gemini, &a),
        Command::Import {
            from: ImportFrom::ClearReviewDates(args),
        } => clear_review_dates(dirs, clock.today(), args),
        Command::Inbox { action } => {
            let vault = Vault::open(&Config::load(dirs)?.vault)?;
            let (result, event) = match action {
                None => return inbox::list(&vault),
                Some(InboxAction::Keep { target, to }) => {
                    (inbox::keep(&vault, &target, to), Event::CaptureKept)
                }
                Some(InboxAction::Skip { target }) => {
                    (inbox::skip(&vault, &target), Event::CaptureSkipped)
                }
            };
            result?;
            usage::count(&dirs.data, clock.today(), event, Some(Door::Cli));
            Ok(())
        }
    }
}

fn memory_cmd(dirs: &Dirs, clock: &dyn Clock, action: MemoryAction) -> anyhow::Result<()> {
    let config = match action {
        MemoryAction::Unfollow => {
            Config::edit(dirs, |config| config.memory.off())?;
            println!("brain no longer follows your auto-memory; its copies stay");
            return Ok(());
        }
        MemoryAction::Follow { projects } => {
            let found = setup::followable(&projects)
                .with_context(|| format!("{}: no such folder", projects.display()))?;
            // Nothing is followed while what is left out cannot be read, as the pass itself holds.
            sessions::left_out(dirs)?;
            Config::edit(dirs, |config| config.memory.on(Some(found)))?
        }
        MemoryAction::Run => Config::load(dirs)?,
        MemoryAction::Trim { action } => {
            let said = match action {
                TrimAction::On => memory_trim::on(dirs, clock)?,
                TrimAction::Off => memory_trim::off(dirs)?,
                TrimAction::Undo => memory_trim::undo(dirs)?,
            };
            println!("{}", terminal(&said));
            return Ok(());
        }
    };
    let Some(followed) = &config.memory.projects else {
        anyhow::bail!("brain follows no auto-memory; run `brain memory follow <projects folder>`");
    };
    // A missing vault is never made again here.
    let vault = Vault::open(&config.vault)?;
    let _held = Lock::acquire(&dirs.data.join(import::LOCK))?;
    let writer = Lock::try_acquire(&writer_lock(dirs))?;
    let w = Written::for_memory(&config.me, &vault);
    let done = import::sync(dirs, &vault, followed, &w, clock.today(), |vault| {
        if writer.is_some() {
            let r = daemon::writer_index(dirs, vault, clock.now())?.reindex(vault, clock.now())?;
            daemon::forget(dirs, &r, clock.now());
        }
        Ok(())
    })?;
    if writer.is_some() {
        import::rekey(dirs, &vault)?;
    }
    let mut lines = vec![done.summary()];
    lines.extend(done.archived.iter().map(|p| format!("archived: {p}")));
    lines.extend(done.restored.iter().map(|p| format!("restored: {p}")));
    lines.extend(done.kept.iter().map(|p| format!("kept as it is: {p}")));
    lines.extend(
        done.skipped
            .iter()
            .map(|(k, why)| format!("skipped: {k}: {why}")),
    );
    println!("{}", terminal(&lines.join("\n")));
    if let Some(why) = done.lost {
        anyhow::bail!("{why}");
    }
    Ok(())
}

/// What setup and init do about the daemon once the config is written, and what they say of it: one
/// line, or two where a refusal is said beside a daemon that runs (`say_left`). The installed brain
/// starts its agent on a first setup and restarts it on a later one if it is loaded, so one the
/// person stopped stays stopped. A build run from anywhere else never registers a launch agent. A
/// daemon nothing here started or restarted, run by hand and waiting for a config or not, is said to
/// be running, once; with none, how to run one is said instead. So too in a home whose login item is
/// not this brain's to change, after the reason.
pub(crate) fn after_setup(dirs: &Dirs, first: bool) {
    let installed = service::SUPPORTED && update::runs_from(&update::install_dir(&dirs.bin));
    if installed && first {
        match start(dirs) {
            Ok(log) => println!("{}", terminal(&started(&log))),
            Err(e) => say_left(dirs, "start", &e),
        }
        return;
    }
    let restarted = if installed {
        launchctl().and_then(|agent| {
            // Asked even with no login item here, or the reply would offer a `brain start` that refuses.
            agent.check_owner()?;
            Ok(agent.restart_if_loaded()?)
        })
    } else {
        Ok(false)
    };
    match restarted {
        Ok(true) => println!("brain's daemon restarted."),
        Ok(false) => match already_there(dirs) {
            Some(said) => println!("{said}"),
            None if installed => println!(
                "brain's daemon is not running; `brain start` starts it, now and at every login."
            ),
            None => say_run_daemon(),
        },
        Err(e) => say_left(dirs, "restart", &e),
    }
}

/// Says why the daemon did not `start` or `restart`. Where the reason ends with the advice to run
/// one by hand and one is there already, that is said in its place.
fn say_left(dirs: &Dirs, what: &str, e: &anyhow::Error) {
    let why = format!("brain's daemon did not {what}: {e:#}");
    let by_hand = why.rsplit_once(service::RUN_BY_HAND);
    match by_hand.and_then(|(why, _)| Some((why, already_there(dirs)?))) {
        Some((why, there)) => {
            eprintln!("{}", terminal(&format!("{why}.")));
            println!("{there} Do not run another.");
        }
        None => eprintln!("{}", terminal(&why)),
    }
}

/// Said where setup cannot start or restart the daemon and one is running.
const ALREADY_RUNNING: &str = "A brain is already running; it goes on as the release it started as until it is stopped and started again.";

/// What is said there of the daemon that is there, if one is.
fn already_there(dirs: &Dirs) -> Option<String> {
    match daemon::look(dirs) {
        Daemon::Stopped => None,
        Daemon::Retrying => Some(not_yet()),
        Daemon::Serving => Some(ALREADY_RUNNING.into()),
    }
}

/// What is said where a daemon whose start fails is there.
fn not_yet() -> String {
    format!("{}; `brain status` says why.", daemon::NOT_YET)
}

fn say_run_daemon() {
    println!("To keep the index up to date as notes change, run `brain daemon` in a terminal.");
}

fn init(dirs: &Dirs, me: String, vault: Option<PathBuf>) -> anyhow::Result<()> {
    let me = me.trim().to_string();
    room::check_name(&me)?;
    let named = vault.is_some();
    let root = match vault {
        Some(v) => v,
        None => std::env::current_dir()?,
    };
    let configured = Config::find(dirs)?.map(|config| config.vault);
    let recorded =
        setup::take_folder(dirs, SystemClock.now(), &root, named, configured.as_deref())?;
    let vault = setup::make_vault(&root)?;
    let kept = setup::keep_record(dirs, &vault.root, &recorded)?;
    // A second init keeps everything else the person set; an unreadable config fails rather than
    // quietly switching usage sending back on.
    let mut first = false;
    Config::update(dirs, |before| {
        first = before.is_none();
        let mut config = before.unwrap_or_else(|| Config::new(vault.root.clone(), me.clone()));
        setup::name_vault(dirs, &mut config, &vault.root, kept)?;
        config.me = me.clone();
        Ok(config)
    })?;
    // The store and the index are made by the writer: the daemon when one runs, else this init.
    brain_platform::fs::create_dir_private(&dirs.data)?;
    if let Some(_writer) = Lock::try_acquire(&writer_lock(dirs))? {
        daemon::writer_index(dirs, &vault, SystemClock.now())?;
    }
    println!(
        "{}",
        terminal(&format!(
            "brain is set up for {me} over {}.\nNext: `brain add <text>`, `brain index`, `brain search <words>`.",
            vault.root.display()
        ))
    );
    after_setup(dirs, first);
    Ok(())
}

fn reindex(dirs: &Dirs, clock: &dyn Clock) -> anyhow::Result<()> {
    let config = Config::load(dirs)?;
    let vault = Vault::open(&config.vault)?;
    let Some(_lock) = Lock::try_acquire(&writer_lock(dirs))? else {
        // During a try of a start that fails, the daemon holds the lock and keeps nothing up to date.
        let said = match daemon::look(dirs) {
            Daemon::Retrying => terminal(&make_the_record(dirs, Daemon::Retrying)),
            _ => "brain's daemon keeps the index up to date, or another brain command is updating it now".into(),
        };
        println!("{said}");
        return Ok(());
    };
    let mut idx = daemon::writer_index(dirs, &vault, clock.now())?;
    let r = idx.reindex(&vault, clock.now())?;
    daemon::forget(dirs, &r, clock.now());
    import::rekey_if_free(dirs, &vault);
    println!("{}", daemon::summary(&r));
    let provider = match embed::load() {
        Ok(provider) => {
            let e = idx.embed_pending(&*provider, 32, clock.today())?;
            println!(
                "{} embedded, {} failed, {} pending",
                e.done, e.failed, e.pending
            );
            if let Some(why) = e.stopped {
                println!("{}", terminal(&format!("embedding stopped: {why}")));
            }
            Some(provider)
        }
        Err(e) => {
            println!(
                "{}",
                terminal(&format!(
                    "embeddings skipped, search uses words and links: {e:#}"
                ))
            );
            None
        }
    };
    if r.added + r.changed + r.removed > 0 {
        // This process ends here, so it has no earlier scores to start from.
        let scores = &mut Scores::default();
        // This holds the writer lock, so no daemon has the models loaded: they load here.
        let reranker = rerank::local().ok().map(|r| r as &dyn Reranker);
        let filled = gaps::recheck(
            &idx,
            &activity(dirs)?,
            provider.as_deref(),
            reranker,
            clock,
            scores,
            &|| false,
        )?;
        if filled > 0 {
            println!("{}", plural(filled, "gap") + " filled");
        }
    }
    Ok(())
}

pub fn activity(dirs: &Dirs) -> anyhow::Result<Activity> {
    Activity::open(&dirs.data)
}

fn misses_cmd(
    dirs: &Dirs,
    clock: &dyn Clock,
    as_json: bool,
    action: Option<MissesAction>,
    asking: Option<&str>,
) -> anyhow::Result<()> {
    let config = Config::load(dirs)?;
    let a = activity(dirs)?;
    match action {
        None => {
            let misses = a.misses()?;
            if as_json {
                let rows: Vec<_> = misses
                    .iter()
                    .map(|m| {
                        json!({
                            "id": m.id,
                            "at": m.at.to_string(),
                            "door": m.door.as_str(),
                            "kind": m.kind,
                            "query": m.query,
                            "expected": m.expected,
                            "truth": m.truth,
                            "source": m.source,
                            "shown": m.shown,
                        })
                    })
                    .collect();
                println!("{}", serde_json::to_string_pretty(&rows)?);
                return Ok(());
            }
            let mut lines: Vec<String> = misses
                .iter()
                .map(|m| {
                    let day = m.at.to_zoned(jiff::tz::TimeZone::system()).date();
                    format!("{day}  {}  {}  {}", m.door.as_str(), m.kind, m.query)
                })
                .collect();
            if lines.is_empty() {
                lines.push("no misses reported".into());
            }
            println!("{}", terminal(&lines.join("\n")));
        }
        Some(MissesAction::Report {
            query,
            kind,
            expected,
            truth,
            source,
            shown,
        }) => {
            let r = Reported {
                kind: kind.as_str(),
                query: &query,
                expected: &expected,
                truth: &truth,
                source: &source,
                shown: shown.as_deref(),
            };
            println!("miss {}", a.report_miss(clock.now(), Door::Cli, &r)?);
        }
        Some(MissesAction::Cases { into }) => {
            let vault = Vault::open(&config.vault)?;
            let index = reader(dirs, &config, asking)?;
            let held = match &into {
                Some(path) => match std::fs::read_to_string(path) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                    read => read?,
                },
                None => String::new(),
            };
            let cases = misses::cases(&a, &vault, &index, &held)?;
            match into {
                Some(path) => {
                    misses::append(&path, &held, &cases)?;
                    println!("added {} cases to {}", cases.len(), path.display());
                }
                None => {
                    for case in cases {
                        println!("{case}");
                    }
                }
            }
        }
    }
    Ok(())
}

fn slips_cmd(
    dirs: &Dirs,
    clock: &dyn Clock,
    as_json: bool,
    action: Option<SlipsAction>,
) -> anyhow::Result<()> {
    let config = Config::load(dirs)?;
    let vault = Vault::open(&config.vault)?;
    let a = activity(dirs)?;
    match action {
        None => {
            let slips = a.slips()?;
            if as_json {
                let rows: Vec<_> = slips.iter().map(slips::row).collect();
                println!("{}", serde_json::to_string_pretty(&rows)?);
                return Ok(());
            }
            let mut lines: Vec<String> = slips
                .iter()
                .map(|s| {
                    let day = s.at.to_zoned(jiff::tz::TimeZone::system()).date();
                    let kind = match s.kind.as_str() {
                        slips::UNANSWERED => "unanswered (shadow, not posted)".to_string(),
                        slips::REPORTED => format!("reported ({})", s.source),
                        k => k.to_string(),
                    };
                    let mut line = format!(
                        "{day}  {}  {kind}  {} asked {} in {}: {}",
                        s.state.as_str(),
                        s.asker,
                        s.owes,
                        s.room,
                        s.title
                    );
                    if let Some(what) = &s.what {
                        line.push_str(&format!("  ({what})"));
                    }
                    line
                })
                .collect();
            if lines.is_empty() {
                lines.push("no unread asks".into());
            }
            println!("{}", terminal(&lines.join("\n")));
        }
        Some(SlipsAction::Report {
            room,
            post,
            owes,
            what,
        }) => {
            let source = Door::Cli.as_str();
            let r = slips::Report {
                room: &room,
                post: &post,
                owes: &owes,
                what: what.as_deref(),
            };
            let n = slips::report(&vault, &a, clock.now(), source, &r)?;
            println!("unread ask {n}");
        }
        Some(SlipsAction::Cases { into }) => {
            let held = match &into {
                Some(path) => match std::fs::read_to_string(path) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                    read => read?,
                },
                None => String::new(),
            };
            let cases = slips::cases(&a, &vault, &dirs.data, &held)?;
            match into {
                Some(path) => {
                    misses::append(&path, &held, &cases)?;
                    println!("added {} cases to {}", cases.len(), path.display());
                }
                None => {
                    for case in cases {
                        println!("{case}");
                    }
                }
            }
        }
        Some(SlipsAction::Tick) => {
            let n = slips::tick(&dirs.data, &vault, &config, clock.now())?;
            println!("{} posted", plural(n, "unread ask"));
        }
    }
    Ok(())
}

fn list_gaps(dirs: &Dirs, clock: &dyn Clock, as_json: bool) -> anyhow::Result<()> {
    Config::load(dirs)?;
    let a = activity(dirs)?;
    let open = a.open_gaps(usize::MAX)?;
    let filled = a.filled_since(clock.now() - jiff::SignedDuration::from_hours(30 * 24))?;
    if as_json {
        let rows: Vec<_> = open
            .iter()
            .map(|g| {
                json!({
                    "at": g.at.to_string(),
                    "door": g.door.as_str(),
                    "area": g.area,
                    "query": g.query,
                })
            })
            .collect();
        let v = json!({ "open": rows, "filled_last_30_days": filled });
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }
    let mut lines: Vec<String> = open
        .iter()
        .map(|g| {
            format!(
                "{}  {}  {}  {}",
                g.at.strftime("%Y-%m-%d"),
                g.door.as_str(),
                g.area.as_deref().unwrap_or("-"),
                g.query
            )
        })
        .collect();
    if open.is_empty() {
        lines.push("no open gaps".into());
    }
    lines.push(format!("{filled} filled in the last 30 days"));
    println!("{}", terminal(&lines.join("\n")));
    Ok(())
}

fn search(
    dirs: &Dirs,
    clock: &dyn Clock,
    text: &str,
    s: SearchArgs,
    asking: Option<&str>,
) -> anyhow::Result<()> {
    let config = Config::load(dirs)?;
    let idx = reader(dirs, &config, asking)?;
    if s.shared_only && idx.shared_folder()?.is_none() {
        let said = if s.json {
            serde_json::to_string_pretty(
                &json!({"gap": false, "hits": [], "note": NOTHING_SHARED}),
            )?
        } else {
            NOTHING_SHARED.into()
        };
        println!("{said}");
        return Ok(());
    }
    let infer = InferClient::new(&dirs.data);
    let rerank = infer.can_rerank();
    let q = Query {
        text,
        limit: s.limit,
        kinds: None,
        scope: if s.shared_only {
            Scope::SharedOnly
        } else {
            Scope::Mine
        },
        rerank,
        include_rooms: s.rooms,
        today: clock.today(),
    };
    let started = std::time::Instant::now();
    let reranker = rerank.then_some(&infer as &dyn Reranker);
    let mut found = match idx.search(&q, Some(&infer), reranker) {
        Err(e) if e.downcast_ref::<InferBusy>().is_some() => {
            anyhow::bail!(
                "brain search is busy with other requests right now; try again in a moment."
            )
        }
        // No embedder to be had: the words and links still answer.
        Err(e) => {
            eprintln!(
                "{}",
                terminal(&format!(
                    "brain could not use its models, so search matches words only: {e:#}"
                ))
            );
            idx.search(&Query { rerank: false, ..q }, None, None)?
        }
        found => found?,
    };
    let vault = Vault::open(&config.vault).ok();
    if let Some(vault) = &vault {
        room::unmark_other_authors(vault, &mut found);
    }
    let ms = started.elapsed().as_millis();
    usage::searched(&dirs.data, clock, Door::Cli, text, &found, ms);
    let gap = is_gap(&found);
    let answers = found.hits.len();
    let hits: Vec<_> = found.hits.into_iter().chain(found.near).collect();
    // An unreadable ledger flags nothing: the notes are still worth showing.
    let ledger = Ledger::load(dirs).ok();
    let of = vault.as_ref().and_then(|v| VaultId::of(dirs, v).ok());
    let newer: Vec<_> = hits
        .iter()
        .map(|h| {
            ledger
                .as_ref()?
                .moved_on(vault.as_ref()?, of.as_ref()?, &h.path)
        })
        .collect();
    if s.json {
        let rows: Vec<_> = hits
            .iter()
            .zip(&newer)
            .map(|(h, newer)| {
                json!({
                    "id": h.note.to_string(),
                    "path": h.path,
                    "title": h.title,
                    "kind": h.kind.as_str(),
                    "disclosure": h.disclosure.as_str(),
                    "score": h.score,
                    "snippet": h.snippet,
                    "said": h.said.map(|d| d.to_string()),
                    "changed": h.changed.map(|d| d.to_string()),
                    "first_seen": h.first_seen.to_string(),
                    "overtaken_by": h.overtaken_by,
                    "older_than": h.older_than,
                    "source_newer": newer.is_some(),
                })
            })
            .collect();
        let (hits, near) = rows.split_at(answers);
        let v = json!({
            "gap": gap,
            "hits": hits,
            "near": near,
        });
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }
    if gap {
        println!("no note answers this; logged as a gap");
        if !hits.is_empty() {
            println!("closest notes, which may not answer it:");
        }
    } else if hits.is_empty() {
        println!("nothing found");
    }
    for (h, newer) in hits.iter().zip(newer) {
        let stale = newer
            .map(|source| {
                format!(
                    "\n    its source has changed since it was copied: {}",
                    source.display()
                )
            })
            .unwrap_or_default();
        let said = match h.said {
            Some(d) => format!(", said {d}"),
            None => format!(", first seen {}", h.first_seen),
        };
        let changed = h
            .changed
            .map(|d| format!(", changed {d}"))
            .unwrap_or_default();
        let overtaken = h
            .overtaken_by
            .as_ref()
            .map(|by| format!("\n    overtaken by {by}"))
            .unwrap_or_default();
        let older = h
            .older_than
            .as_ref()
            .map(|newer| format!("\n    newer on this subject: {newer}"))
            .unwrap_or_default();
        println!(
            "{}",
            terminal(&format!(
                "{}  ({}{said}{changed}, id {})\n    {}{overtaken}{older}{stale}",
                h.title, h.path, h.note, h.snippet
            ))
        );
    }
    Ok(())
}

/// A page's posts as lines: time, author, id and title, what overtook it, then the body indented.
/// A post with no id that overtook another on the page shows its path instead.
fn post_lines(page: &room::Page) -> Vec<String> {
    let marks = room::overtaken(&page.posts.iter().collect::<Vec<_>>());
    let named: HashSet<&str> = marks.values().map(String::as_str).collect();
    let mut lines = Vec::new();
    for p in &page.posts {
        match &p.read {
            Ok(m) => {
                let kind = m
                    .kind
                    .map_or(String::new(), |k| format!("[{}]  ", k.name()));
                let id = if !m.id.is_empty() {
                    format!("[id {}]  ", m.id)
                } else if named.contains(p.rel.as_str()) {
                    format!("[path {}]  ", p.rel)
                } else {
                    String::new()
                };
                lines.push(format!(
                    "{}  {} [{}]  {id}{kind}{}",
                    m.posted,
                    m.author,
                    m.session_mark(),
                    m.title
                ));
                // Indented less than a body, which so cannot pass for it.
                if let Some(by) = marks.get(p.rel.as_str()) {
                    lines.push(format!("  overtaken by {by}"));
                }
                lines.extend(m.body.trim_end().lines().map(|l| format!("    {l}")));
            }
            Err(why) => lines.push(format!("{}  (cannot be read: {why})", p.file)),
        }
    }
    // Each line alone: an escape string one post leaves open must not eat the ones after it,
    // which count as shown.
    lines.iter().map(|l| terminal(l)).collect()
}

/// `brain money` and its actions.
fn money(dirs: &Dirs, clock: &dyn Clock, action: MoneyAction) -> anyhow::Result<String> {
    match action {
        MoneyAction::On => money_cmd::on(dirs),
        MoneyAction::Off => money_cmd::off(dirs),
        MoneyAction::Import(import) => {
            let MoneyImport {
                file,
                account,
                date,
                date_format,
                amount,
                spend_positive,
                debit,
                credit,
                description,
                id,
                currency,
                pending,
            } = *import;
            let columns = money_cmd::Columns {
                date,
                date_format,
                amount,
                spend_positive,
                debit,
                credit,
                description,
                id,
                currency,
                pending,
            };
            let now = clock.now().as_millisecond();
            money_cmd::import(dirs, now, &file, &account, columns)
        }
        MoneyAction::Assistant { state: Switch::On } => money_cmd::assistant_on(dirs),
        MoneyAction::Assistant { state: Switch::Off } => money_cmd::assistant_off(dirs),
        MoneyAction::Remove { account, all } => money_cmd::remove(dirs, account.as_deref(), all),
    }
}

fn clients_action(action: ClientsAction) -> clients_cmd::Action {
    use clients_cmd::Action;
    match action {
        ClientsAction::Add { id, name } => Action::Add { id, name },
        ClientsAction::Domain { client, domain } => Action::Domain { client, domain },
        ClientsAction::Contact { client, contact } => Action::Contact { client, contact },
        ClientsAction::Remove { client } => Action::Remove { client },
        ClientsAction::Project { id, client, name } => Action::Project { id, client, name },
        ClientsAction::Sign {
            project,
            kind,
            value,
        } => Action::Sign {
            project,
            kind,
            value,
        },
        ClientsAction::ImportOld { file } => Action::ImportOld { file },
        ClientsAction::List => Action::List,
    }
}

/// A post's text: as given, or read from stdin when it was not (clap asks for one or the other).
fn post_text(text: Option<String>) -> anyhow::Result<String> {
    if let Some(t) = text {
        return Ok(t);
    }
    let mut bytes = Vec::new();
    std::io::stdin()
        .take(brain_note::MAX_NOTE_BYTES + 1)
        .read_to_end(&mut bytes)
        .context("reading the post from stdin")?;
    // Measured before the trim and the decode, which could hide a cut.
    anyhow::ensure!(
        bytes.len() as u64 <= brain_note::MAX_NOTE_BYTES,
        "a post is at most {} MiB",
        brain_note::MAX_NOTE_BYTES >> 20
    );
    let t = String::from_utf8(bytes).context("the post on stdin is not UTF-8")?;
    // A file saved with a byte order mark would hide its address line.
    Ok(t.strip_prefix('\u{feff}').map(str::to_owned).unwrap_or(t))
}

fn room_cmd(dirs: &Dirs, clock: &dyn Clock, action: RoomAction) -> anyhow::Result<()> {
    let config = Config::load(dirs)?;
    // Held posts live in the data folder, so they can be listed while the vault is away.
    match &action {
        RoomAction::Scheduled { room, json } => {
            return list_scheduled(dirs, &config, room.as_deref(), *json);
        }
        RoomAction::Cancel { id } => {
            scheduled::cancel(&dirs.data, &config.vault, id)?;
            println!("cancelled {}", terminal(id));
            return Ok(());
        }
        _ => {}
    }
    let vault = Vault::open(&config.vault)?;
    match action {
        RoomAction::Post {
            text,
            stdin: _,
            room: name,
            title,
            author,
            kind,
            replaces,
            at: Some(at),
        } => {
            let author = author.unwrap_or_else(|| config.me.clone());
            let text = post_text(text)?;
            let tz = jiff::tz::TimeZone::system();
            let (held, unreached) = scheduled::schedule(
                &vault,
                &dirs.data,
                &config.guard,
                clock.now(),
                &tz,
                &scheduled::Ask {
                    room: &name,
                    author: &author,
                    me: &config.me,
                    text: &text,
                    title: title.as_deref(),
                    kind,
                    replaces: replaces.as_deref(),
                    at: &at,
                },
            )?;
            println!("held {} for {}", held.id, scheduled::local(held.at, &tz));
            if let Some(line) = unreached {
                println!("{}", terminal(&line));
            }
            match daemon::look(dirs) {
                Daemon::Serving => {}
                Daemon::Retrying => {
                    println!("nothing will be posted yet: {}", daemon::NOT_YET);
                }
                Daemon::Stopped => {
                    println!("nothing will be posted until brain daemon is running");
                }
            }
        }
        RoomAction::Post {
            text,
            stdin: _,
            room: name,
            title,
            author,
            kind,
            replaces,
            at: None,
        } => {
            let author = author.unwrap_or_else(|| config.me.clone());
            let text = post_text(text)?;
            let p = room::post(
                &vault,
                &dirs.data,
                &config.guard,
                &name,
                &author,
                &config.me,
                clock.now(),
                &text,
                title.as_deref(),
                kind,
                replaces.as_deref(),
            )?;
            println!("{}", p.id);
            for line in &p.said {
                println!("{}", terminal(line));
            }
            for to in &p.copies {
                println!("{}", terminal(&format!("copied to {to}")));
            }
            for (to, why) in &p.failed {
                println!("{}", terminal(&format!("not copied to {to}: {why}")));
            }
        }
        RoomAction::New { room: name, reader } => {
            let reader = reader.unwrap_or(config.me);
            // Read, print, then mark, as a watch does, so a write that fails leaves the page
            // unseen. The print is outside the reader's lock: one that stops draining holds up
            // only another `new`, which so cannot show the same posts.
            let _printing = room::printing(&dirs.data, &name, &reader)?;
            let (text, files, asked) = room::read_new(
                &vault,
                &dirs.data,
                &name,
                &reader,
                clock.now(),
                room::keep_all,
                |page| {
                    let mut lines = post_lines(page);
                    if page.posts.is_empty() {
                        lines.push(format!("nothing new in {name}"));
                    }
                    if page.more > 0 {
                        lines.push(format!(
                            "{} more not shown; run brain room new again",
                            page.more
                        ));
                    }
                    let files: Vec<_> = page.posts.iter().map(|p| p.file.clone()).collect();
                    let asked: Vec<_> = page
                        .posts
                        .iter()
                        .filter_map(|p| slips::asked_of(p, &reader))
                        .collect();
                    ((lines.join("\n"), files, asked), 0)
                },
            )?;
            let mut out = std::io::stdout().lock();
            writeln!(out, "{}", terminal(&text)).and_then(|()| out.flush())?;
            slips::keep_asked(&dirs.data, asked.into_iter());
            let files: Vec<_> = files.iter().collect();
            room::mark_seen(&vault, &dirs.data, &name, &reader, &files)?;
        }
        RoomAction::Read {
            room: name,
            last,
            reader,
        } => {
            reader.as_deref().map(room::check_name).transpose()?;
            let page = room::read_last(&vault, &name, last)?;
            let mut lines = post_lines(&page);
            if page.posts.is_empty() {
                lines.push(format!("nothing in {name}"));
            }
            if page.more > 0 {
                lines.push(format!("{} older not shown", page.more));
            }
            println!("{}", terminal(&lines.join("\n")));
            if let Some(reader) = reader {
                slips::read_by(&dirs.data, &reader, &page.posts);
            }
        }
        RoomAction::Scheduled { .. } | RoomAction::Cancel { .. } => {
            unreachable!("done before the vault is opened")
        }
        RoomAction::List => {
            let rooms = room::list(&vault)?;
            if rooms.is_empty() {
                println!("no rooms yet");
            }
            for r in &rooms {
                let line = match &r.posts {
                    Ok((n, Some(t))) => format!("{}  {}  newest {t}", r.name, plural(*n, "post")),
                    Ok((n, None)) => format!("{}  {}", r.name, plural(*n, "post")),
                    Err(why) => format!("{}  unreadable: {why}", r.name),
                };
                println!("{}", terminal(&line));
            }
        }
        RoomAction::Watch {
            rooms,
            reader,
            named,
            once,
            peek,
            ignore,
            kind,
            batch,
            red_from,
        } => {
            let watching = crate::room_watch::Watching {
                rooms: &rooms,
                reader: &reader.unwrap_or(config.me),
                named,
                once,
                peek,
                ignore: &ignore,
                kinds: &kind,
                batch: batch.map(|seconds| crate::wake::Batch {
                    window: jiff::SignedDuration::from_secs(seconds.into()),
                    red_from,
                }),
            };
            crate::room_watch::watch(
                &vault,
                &dirs.data,
                &watching,
                clock,
                &mut std::io::stdout().lock(),
            )?;
        }
    }
    Ok(())
}

/// The held posts, each with why it is not posted yet when there is a reason beyond its time.
fn list_scheduled(
    dirs: &Dirs,
    config: &Config,
    room: Option<&str>,
    as_json: bool,
) -> anyhow::Result<()> {
    let tz = jiff::tz::TimeZone::system();
    // The vault a daemon would post into now.
    let here = brain_platform::fs::is_folder(&config.vault)
        .then(|| brain_note::mark::read(&config.vault).ok().flatten());
    // Another vault first: a daemon serving it never tries the post, so a stored error is old.
    let state = |h: &scheduled::Held| -> Option<String> {
        match (&here, &h.error) {
            (Some(Some(m)), _) if m.id != h.vault => Some(format!("waits for vault {}", h.vault)),
            (_, Some(error)) => Some(error.clone()),
            (None, None) => Some("the vault is missing".to_string()),
            (Some(None), None) => Some("the vault has no readable .brain".to_string()),
            (Some(Some(_)), None) => None,
        }
    };
    let all = scheduled::list(&dirs.data)?;
    let mut out = Vec::new();
    let mut lines = Vec::new();
    for entry in all {
        match entry {
            Ok(h) if room.is_none_or(|r| r == h.room) => {
                let state = state(&h);
                let title = h
                    .title
                    .clone()
                    .unwrap_or_else(|| crate::asks::first_line(&h.text).unwrap_or("").to_string());
                let mut line = format!(
                    "{}  {}  {}  {}  {title}",
                    h.id,
                    scheduled::local(h.at, &tz),
                    h.room,
                    h.author
                );
                if let Some(s) = &state {
                    line.push_str(&format!("  ({s})"));
                }
                lines.push(line);
                let mut v = serde_json::to_value(&h)?;
                v["state"] = json!(state);
                out.push(v);
            }
            Ok(_) => {}
            Err((name, why)) if room.is_none() => {
                lines.push(format!("{name}  unreadable: {why}"));
                out.push(json!({ "file": name, "unreadable": why }));
            }
            Err(_) => {}
        }
    }
    if as_json {
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    if lines.is_empty() {
        println!("nothing held");
    }
    for line in lines {
        println!("{}", terminal(&line));
    }
    Ok(())
}

fn list_calls(dirs: &Dirs, last: u32, as_json: bool) -> anyhow::Result<()> {
    let calls = calls::last(dirs, usize::try_from(last)?)?;
    if as_json {
        println!("{}", serde_json::to_string_pretty(&calls)?);
        return Ok(());
    }
    if calls.is_empty() {
        println!("no calls recorded");
    }
    for call in calls {
        let word = |key: &str| call[key].as_str().unwrap_or_default().to_string();
        let notes = call["notes"].as_array().map_or(0, Vec::len);
        let aside = match call["archived"].as_array().map_or(0, Vec::len) {
            0 => String::new(),
            n => format!(" ({n} archived)"),
        };
        let line = format!(
            "{}  {}  {}  {}  {} bytes, {notes} note{}{aside}{}",
            word("at"),
            word("door"),
            word("tool"),
            call["args"],
            call["reply_bytes"],
            if notes == 1 { "" } else { "s" },
            if call["error"] == true { ", error" } else { "" },
        );
        println!("{}", terminal(&line));
    }
    Ok(())
}

fn due(
    dirs: &Dirs,
    clock: &dyn Clock,
    within: i64,
    all: bool,
    as_json: bool,
    asking: Option<&str>,
) -> anyhow::Result<()> {
    let config = Config::load(dirs)?;
    let today = clock.today();
    let by = today.checked_add(within.days())?;
    let index = reader(dirs, &config, asking)?;
    let due = index.due(&config.me, by)?;
    let open = open::notes(&index, &Vault::open(&config.vault)?, &config.me, today)?;
    let lost = index.lost_told(clock.now())?;
    let shown = open.notes.iter().take(open::SHOWN);
    let more = open.notes.len().saturating_sub(open::SHOWN);
    if as_json {
        let rows: Vec<_> = due
            .iter()
            .map(|d| {
                json!({
                    "id": d.note.to_string(),
                    "path": d.path,
                    "title": d.title,
                    "review": d.review.to_string(),
                })
            })
            .collect();
        let left: Vec<_> = shown
            .map(|w| {
                json!({
                    "id": w.note.to_string(),
                    "path": w.path,
                    "title": w.title,
                    "said": w.said.to_string(),
                })
            })
            .collect();
        let all = json!({
            "due": rows,
            "lost": lost_rows(&lost),
            "open": left,
            "open_more": more,
            "open_unread": open.unread,
        });
        println!("{}", serde_json::to_string_pretty(&all)?);
        return Ok(());
    }
    if due.is_empty() {
        println!("nothing of yours is due");
    }
    let listed = if all { due.len() } else { mcp::DUE_SHOWN };
    for d in due.iter().take(listed) {
        println!(
            "{}",
            terminal(&format!("{}  {}  {}", d.review, d.path, d.title))
        );
    }
    let rest = due.len().saturating_sub(listed);
    if rest > 0 {
        println!("{rest} more not listed: `brain due --within {within} --all` prints them all.");
    }
    for l in &lost {
        println!("{}", terminal(&brain::out::lost(&l.path, l)));
    }
    if !open.notes.is_empty() {
        println!("{}", open::heading());
    }
    for w in shown {
        println!(
            "{}",
            terminal(&format!("{}  {}  {}", w.said, w.path, w.title))
        );
    }
    if more > 0 {
        println!("{more} more not listed.");
    }
    if let Some(line) = open.unread_line() {
        println!("{line}");
    }
    Ok(())
}

fn show(dirs: &Dirs, clock: &dyn Clock, target: &str, asking: Option<&str>) -> anyhow::Result<()> {
    let config = Config::load(dirs)?;
    let vault = Vault::open(&config.vault)?;
    let asker = callers::resolve(&dirs.data, asking, callers::at_terminal());
    let person = matches!(asker, callers::Asker::Person);
    // The words of the file at `path`, or none where the asker may not have them: for anyone but
    // the person that is also a file brain cannot read out, since saying why names it. The bytes
    // read out are what is judged, so what the index has not seen is met here.
    let read_out = |path: &str| -> anyhow::Result<Option<String>> {
        let rel = Path::new(path);
        match vault.read(rel) {
            Ok(text) => {
                let may = person
                    || !held_from(&Split::parse(&text), Audience::Model)
                        && vault.left_out(rel, &text).is_none();
                Ok(may.then_some(text))
            }
            Err(why) if person => anyhow::bail!("cannot show {path}: {why:?}"),
            Err(_) => Ok(None),
        }
    };
    // Why the person's note cannot be read is the answer, and no other file is looked for.
    let found = reader(dirs, &config, asking).and_then(|idx| {
        let (_, read) =
            idx.resolve_given(target, clock.today(), |path| read_out(path).transpose())?;
        Ok(read)
    });
    let text = match found {
        Ok(read) => read?,
        // Whoever meets every floor is also shown a file they name that the index does not hold,
        // or cannot yet. Anyone else reads only what the index shows them.
        Err(e) => {
            // A title two notes have is a name already taken, whatever file is called it.
            if e.downcast_ref::<Unresolved>()
                .is_some_and(|miss| !miss.same.is_empty())
            {
                return Err(e);
            }
            let every_floor = matches!(asker, callers::Asker::Person | callers::Asker::Model);
            if !every_floor {
                return Err(e);
            }
            // Asked of the record as a whole, before the file is looked at, so that the line says
            // nothing of the file.
            if !person && let Some(why) = brain_index::record_refusal(&dirs.data) {
                anyhow::bail!("{why}");
            }
            let file = vault.root.join(target).symlink_metadata();
            // A model is read out a file only under a name a pass would take it by.
            let named = person || vault.gives_asked(Path::new(target));
            if !named || !file.is_ok_and(|m| !m.is_dir()) {
                return Err(e);
            }
            // What the asker may not have answers as the miss does.
            match read_out(target)? {
                Some(text) => text,
                None => return Err(e),
            }
        }
    };
    print!("{}", terminal(&text));
    Ok(())
}

/// `brain floor set|accept`: asks the person at this terminal.
fn floor(dirs: &Dirs, action: FloorAction) -> anyhow::Result<()> {
    let (terminal_now, mut out, mut input) = (
        callers::at_terminal(),
        std::io::stdout(),
        std::io::stdin().lock(),
    );
    for line in connect::unpinned(dirs) {
        println!("{}", terminal(&line));
    }
    match action {
        FloorAction::Set {
            folder,
            min_tier,
            providers,
            people,
        } => {
            // An empty list is a list: no one passes it.
            let list = |l: Option<String>| {
                l.map(|l| {
                    l.split(',')
                        .map(str::trim)
                        .filter(|w| !w.is_empty())
                        .map(String::from)
                        .collect::<Vec<_>>()
                })
            };
            let wish = floor_cmd::Set {
                tier: min_tier.into(),
                providers: list(providers),
                people: list(people),
            };
            floor_cmd::set(dirs, &folder, &wish, terminal_now, &mut input, &mut out)
        }
        FloorAction::Accept { folder } => {
            floor_cmd::accept(dirs, &folder, terminal_now, &mut input, &mut out)
        }
    }
}

/// `launchctl` as `BRAIN_LAUNCHCTL` names it, so a test can hand brain a stub.
pub(crate) fn launchctl() -> anyhow::Result<Launchctl> {
    Ok(Launchctl {
        program: std::env::var_os("BRAIN_LAUNCHCTL")
            .map_or_else(|| PathBuf::from("/bin/launchctl"), PathBuf::from),
        home: std::env::home_dir().context("no home folder for the launch agent")?,
        account_home: service::account_home(),
        brain_home: std::env::var_os("BRAIN_HOME").map(PathBuf::from),
    })
}

/// Loads the daemon as a launchd agent, once everything it needs is in place, so launchd is never
/// handed a daemon that exits at once and restarts every ten seconds. Returns its log and prints
/// nothing, for the caller to say: the MCP server's standard output is its protocol.
pub(crate) fn start(dirs: &Dirs) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(
        service::SUPPORTED,
        "brain start runs the daemon as a launchd agent, which is macOS only in this release; run `brain daemon` in a terminal instead"
    );
    let exe = update::install_dir(&dirs.bin).join(update::exe_name());
    anyhow::ensure!(
        exe.is_file(),
        "no install at {}; {} first",
        exe.display(),
        service::HOW_TO_INSTALL
    );
    first_step(dirs)?;
    load_daemon(dirs)
}

/// The daemon's first step, taken here so a failure is said now; a writer at work has taken it, but
/// not a daemon in a try of a start that fails. With no config the daemon waits for setup, which
/// builds the index.
fn first_step(dirs: &Dirs) -> anyhow::Result<()> {
    let Some(config) = Config::find(dirs)? else {
        return Ok(());
    };
    match Lock::try_acquire(&writer_lock(dirs))? {
        Some(_lock) => {
            daemon::writer_index(dirs, &Vault::open(&config.vault)?, SystemClock.now())?;
        }
        None => anyhow::ensure!(daemon::look(dirs) != Daemon::Retrying, not_yet()),
    }
    Ok(())
}

/// Writes the login item of the installed brain and loads it. Returns the daemon's log.
pub(crate) fn load_daemon(dirs: &Dirs) -> anyhow::Result<PathBuf> {
    let exe = update::install_dir(&dirs.bin).join(update::exe_name());
    let agent = launchctl()?;
    let log = agent.home.join("Library/Logs/brain/daemon.log");
    agent.start(&service::plist(&exe, &log, agent.brain_home.as_deref()))?;
    offer::updating_started(&dirs.data);
    Ok(log)
}

pub(crate) fn started(log: &Path) -> String {
    format!(
        "brain's daemon is running and starts at every login; its log is {}",
        log.display()
    )
}

/// Runs `command` of the release just installed: only it holds the new plugin files and code.
fn run_new(new: &Path, command: &str) -> anyhow::Result<()> {
    let status = std::process::Command::new(new)
        .arg(command)
        .status()
        .with_context(|| format!("running {}", new.display()))?;
    anyhow::ensure!(status.success(), "{} failed ({status})", new.display());
    Ok(())
}

/// Whether the release at `new` has `take-over`.
fn takes_over(new: &Path) -> bool {
    std::process::Command::new(new)
        .args(["take-over", "--help"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn update(dirs: &Dirs, check: bool, source: impl update::Source + Clone) -> anyhow::Result<()> {
    let version = env!("CARGO_PKG_VERSION");
    // Each wait is named before it starts, so a slow line never reads as a hang.
    let looking = || eprintln!("Looking for a newer release...");
    if check {
        looking();
        match update::check(source, version)? {
            Some(newer) => {
                println!("brain {newer} is out; you have {version}. Run `brain update`.")
            }
            None => println!("brain {version} is the newest release."),
        }
        return Ok(());
    }
    let current = update::install_dir(&dirs.bin);
    anyhow::ensure!(
        current.join(update::exe_name()).is_file(),
        "no install at {}; brain updates only an installed brain, so {} first",
        current.display(),
        service::HOW_TO_INSTALL
    );
    looking();
    let trust = update::release_trust();
    let newer = update::newer(|| source.clone(), &trust, &current, version)?;
    let installed = newer.unwrap_or_else(|| version.to_string());
    if installed == version {
        println!("brain {version} is the newest release.");
    } else {
        println!("brain {installed} installed over {version}.");
        let new = current.join(update::exe_name());
        if plugin::any_written(dirs)
            && let Err(e) = run_new(&new, "plugin-refresh")
        {
            eprintln!(
                "{}",
                terminal(&format!("an editor plugin was not updated: {e:#}"))
            );
        }
        // The new release is in place either way, so a daemon left as it was is only said.
        let restarted = if service::SUPPORTED && takes_over(&new) {
            run_new(&new, "take-over")
        } else {
            // A release from before `take-over`, as a rollback installs: restarted from here.
            launchctl()
                .and_then(|agent| Ok(agent.restart_if_loaded()?))
                .map(|restarted| {
                    if restarted {
                        println!("restarted the daemon");
                    }
                })
        };
        if let Err(e) = restarted {
            eprintln!(
                "{}",
                terminal(&format!("brain's daemon did not restart: {e:#}"))
            );
        }
    }
    Ok(())
}

/// The notes brain lost track of, as `--json` gives them.
fn lost_rows(lost: &[brain_index::store::Lost]) -> Vec<serde_json::Value> {
    lost.iter()
        .map(|l| {
            json!({
                "id": l.id.to_string(),
                "path": l.path,
                "what": l.what,
                "gone_at": l.gone_at.to_string(),
            })
        })
        .collect()
}

fn share_folder(dirs: &Dirs, folder: &str, now: jiff::Timestamp) -> anyhow::Result<()> {
    let config = Config::load(dirs)?;
    if folder == "off" {
        share::off(dirs)?;
        println!("{}", share::OFF);
        return Ok(());
    }
    if let Some(failed) = share::last_failure(dirs)? {
        println!("{}", terminal(&failed));
    }
    share::ask(dirs, &Vault::open(&config.vault)?, folder, now, |seen| {
        daemon::not_serving(
            seen,
            "brain is not running; start it with `brain start`, then ask again",
        )
    })?;
    println!("{}", share::ASKED);
    Ok(())
}

/// What status says is shared of the vault at `root`.
fn shared_line(root: &Path, folder: Option<&str>) -> String {
    match folder {
        None => "shared folder: none, nothing is shared".into(),
        Some("") => "shared folder: the whole notes folder".into(),
        // The grant is exact, and a disk that folds case answers for a folder renamed in case
        // alone: it is there only when the disk still spells it so.
        Some(name)
            if Vault::open(root)
                .and_then(|v| share::resolve(&v, &v.layout.inbox, name))
                .is_ok_and(|spelled| spelled == name) =>
        {
            format!("shared folder: {name}")
        }
        Some(name) => format!("shared folder: {name} is not there, so nothing is shared"),
    }
}

const NOT_BUILT: &str =
    "search indexes not built; they build at the next `brain index` or when the daemon starts";

/// What is said of the record while the daemon's start fails.
const NOT_UPDATED: &str = "brain has not finished updating its record of your notes";

/// What is said of the record before setup.
const NO_SETUP: &str = "brain is not set up yet; run `brain setup` first";

/// The daemon's line in status while its start fails, with the cause it gives. `brain index` takes
/// the same start, or says this while a try is on.
fn daemon_retrying(why: Option<&str>) -> String {
    match why {
        // A file name may hold a line break, which would pass for a line of brain's own.
        Some(why) => format!(
            "daemon: not started yet; it tries again by itself. Why: {}",
            why.replace(['\n', '\r'], " ")
        ),
        None => {
            "daemon: not started yet; it tries again by itself, and `brain index` says why".into()
        }
    }
}

/// What a person at a terminal is told when no writer is making the record: to make it, or that
/// the daemon `seen` tries again.
fn make_the_record(dirs: &Dirs, seen: Daemon) -> String {
    if seen == Daemon::Retrying {
        let line = daemon_retrying(daemon::why_not_started(dirs).as_deref());
        return format!("{NOT_UPDATED}\n{line}");
    }
    let how = if service::SUPPORTED {
        "start brain with `brain start`, or run `brain index`"
    } else {
        "run `brain index`"
    };
    format!("brain needs to update its record of your notes: {how}")
}

/// What status says with no record of the notes to count from, as while a first upgrade fails.
fn status_with_no_record(
    dirs: &Dirs,
    config: &Config,
    as_json: bool,
    [setup, hours, stores]: [&[String]; 3],
    lines: &[String],
) -> anyhow::Result<()> {
    let daemon = daemon::look(dirs);
    let retrying = daemon == Daemon::Retrying;
    let why = if retrying {
        NOT_UPDATED.into()
    } else {
        daemon::updating(dirs, daemon, |seen| make_the_record(dirs, seen))
    };
    let cause = retrying.then(|| daemon::why_not_started(dirs)).flatten();
    let version = env!("CARGO_PKG_VERSION");
    if as_json {
        let v = json!({
            "daemon": daemon == Daemon::Serving,
            "daemon_retrying": retrying,
            "daemon_why": cause,
            "record": why,
            "setup_unreadable": setup,
            "hours_unreadable": hours,
            "store_unreadable": stores,
            "vault": config.vault,
            "version": version,
        });
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }
    // With none retrying, the text is the one every command says.
    let text = if retrying {
        let vault = config.vault.display();
        let line = daemon_retrying(cause.as_deref());
        let said = format!("brain {version}, vault {vault}\n{why}\n{line}");
        [&[said][..], lines].concat().join("\n")
    } else {
        why
    };
    println!("{}", terminal(&text));
    Ok(())
}

fn status(
    dirs: &Dirs,
    now: jiff::Timestamp,
    as_json: bool,
    asking: Option<&str>,
) -> anyhow::Result<()> {
    let aside = offer::set_aside(&dirs.data);
    let aside_lines: Vec<String> = aside
        .iter()
        .map(|name| {
            format!(
                "{name}: brain set this unreadable file aside and its reminders started again; \
                 `brain setup reminders off` turns them off"
            )
        })
        .collect();
    let config = Config::load(dirs).inspect_err(|_| {
        for line in &aside_lines {
            eprintln!("{}", terminal(line));
        }
    })?;
    let aside_stores = store::set_aside(&dirs.data);
    let aside_hours = brain_index::copies::set_aside(&dirs.data, brain_index::files::HOURS);
    let aside_store_lines: Vec<String> = [("notes", &aside_stores), ("hours", &aside_hours)]
        .into_iter()
        .flat_map(|(what, names)| names.iter().map(move |name| (what, name)))
        .map(|(what, name)| {
            format!(
                "brain could not read its record of your {what} and set it aside as {name}; \
                 it went on from the newest copy that read, or a fresh record; once you do not need \
                 it, delete the files in {} whose names start with {name}",
                dirs.data.display()
            )
        })
        .collect();
    let idx = match index(dirs) {
        Err(e) if e.chain().any(|c| c.is::<Updating>()) => {
            let aside = [&aside[..], &aside_hours[..], &aside_stores[..]];
            let lines = [aside_store_lines, aside_lines].concat();
            return status_with_no_record(dirs, &config, as_json, aside, &lines);
        }
        idx => idx?,
    };
    // Another vault's counts are not this one's.
    let other = idx.check(&config.vault).err().map(|e| e.to_string());
    let s = idx.stats()?;
    let lost = idx.lost_told(now)?;
    let mark = idx.mark_problem(&config.vault)?;
    let folder = idx.shared_folder()?;
    let unsaid = idx.notices(store::Door::Status)?;
    let notices: Vec<&String> = unsaid.iter().map(|(_, text)| text).collect();
    // Marked once it is printed; if that cannot be written it is only said again. Each mark
    // waits for a store another writer holds, so after one fails the rest are left to be said
    // again rather than waited for in turn.
    let said = || {
        // Held here, a test has another writer hold the store while status marks what it said.
        brain_platform::fs::wait_at_gate("BRAIN_TEST_STATUS_MARK_GATE");
        for (kind, text) in &unsaid {
            // Nobody is recorded until this one is answered, so status says it each time.
            if *kind == store::FENCE_LOSS {
                continue;
            }
            if let Err(e) = idx.said(kind, store::Door::Status, text) {
                eprintln!("{}", terminal(&format!("{e:#}")));
                break;
            }
        }
    };
    // A store that cannot be read is named, and the rest is still said.
    let past = sessions::held(dirs, now);
    let version = env!("CARGO_PKG_VERSION");
    let runtime = std::env::var_os("ORT_DYLIB_PATH").map(PathBuf::from);
    let seen = daemon::look(dirs);
    let (daemon, retrying) = (seen == Daemon::Serving, seen == Daemon::Retrying);
    let cause = retrying.then(|| daemon::why_not_started(dirs)).flatten();
    let daemon_line = match seen {
        Daemon::Serving => "daemon: running".into(),
        Daemon::Retrying => daemon_retrying(cause.as_deref()),
        Daemon::Stopped => "daemon: not running".into(),
    };
    let models = infer::status(&dirs.data);
    // `None` for a count its records cannot say.
    let (mut behind, mut archived, mut unread) = (Some(0), Some(0), Vec::new());
    if let Ok(vault) = Vault::open(&config.vault) {
        match VaultId::of(dirs, &vault) {
            Ok(of) => {
                match Ledger::load(dirs) {
                    Ok(ledger) => behind = Some(ledger.behind(&vault, &of)),
                    Err(e) => {
                        behind = None;
                        unread.push(format!("the import ledger cannot be read: {e:#}"));
                    }
                }
                match Archive::load(dirs) {
                    Ok(archive) => archived = Some(archive.waiting(&vault, &of)),
                    Err(e) => {
                        archived = None;
                        unread.push(format!("the archive records cannot be read: {e:#}"));
                    }
                }
            }
            Err(e) => {
                (behind, archived) = (None, None);
                unread.push(format!("brain's record of the vault cannot be read: {e:#}"));
            }
        }
    }
    if let Some(why) = other {
        if as_json {
            let v = json!({
                "daemon": daemon,
                "daemon_retrying": retrying,
                "daemon_why": cause,
                "index": why,
                "search_indexes_built": s.search_indexes_built,
                "notices": notices,
                "setup_unreadable": aside,
                "hours_unreadable": aside_hours,
                "store_unreadable": aside_stores,
                "vault": config.vault,
                "version": version,
            });
            println!("{}", serde_json::to_string_pretty(&v)?);
        } else {
            let mut lines = vec![format!(
                "brain {version}, vault {}\n{why}\n{daemon_line}",
                config.vault.display()
            )];
            if !s.search_indexes_built {
                lines.push(NOT_BUILT.into());
            }
            lines.extend(notices.iter().map(|n| n.to_string()));
            lines.extend(aside_store_lines);
            lines.extend(aside_lines);
            println!("{}", terminal(&lines.join("\n")));
        }
        said();
        return Ok(());
    }
    let person = matches!(
        callers::resolve(&dirs.data, asking, callers::at_terminal()),
        callers::Asker::Person
    );
    let floors = floor_cmd::status_lines(&idx, person)?;
    if as_json {
        let mut v = json!({
            "daemon": daemon,
            "daemon_retrying": retrying,
            "daemon_why": cause,
            "shared_models": models,
            "runtime": runtime,
            "notes": s.notes,
            "embedded": s.embedded,
            "failed": s.failed,
            "pending": s.pending,
            "skipped": s.skipped,
            "withheld": s.withheld,
            "lost": lost_rows(&lost),
            "index_behind": s.behind_rules,
            "search_indexes_built": s.search_indexes_built,
            "behind_source": behind,
            "memories_archived": archived,
            "sessions": match &past {
                Ok(held) => json!(held),
                Err(e) => json!({ "unreadable": format!("{e:#}") }),
            },
            "mark": mark,
            "shared_folder": folder,
            "notices": notices,
            "setup_unreadable": aside,
            "hours_unreadable": aside_hours,
            "store_unreadable": aside_stores,
            "vault": config.vault,
            "version": version,
        });
        // Only where there is something to say, so a brain with no floors answers as before.
        if !floors.is_empty() {
            v["floors"] = json!(floors);
        }
        println!("{}", serde_json::to_string_pretty(&v)?);
        said();
        return Ok(());
    }
    let mut lines = vec![
        format!("brain {version}, vault {}", config.vault.display()),
        format!(
            "{} notes: {} embedded, {} pending, {} failed",
            s.notes, s.embedded, s.pending, s.failed
        ),
        match &runtime {
            Some(lib) => format!("ONNX Runtime: {}", lib.display()),
            None => "ONNX Runtime: none, so search uses words and links only".into(),
        },
        daemon_line,
        match &models {
            Some(m) => format!(
                "Shared models: ready ({} workers, reranking on {}, {} searches, {} busy)",
                m.rerank_workers,
                if m.rerank_backend.is_empty() {
                    "cpu"
                } else {
                    &m.rerank_backend
                },
                m.rerank_calls,
                m.busy_rejections
            ),
            None => "Shared models: off".into(),
        },
    ];
    // Asked only of a running daemon; an older one has no control endpoint and says nothing.
    // Only what is off is said: views that are on are opened with `brain open`.
    if let Some(brain::web::Views::Off(why)) = daemon.then(|| daemon::views(dirs)).flatten() {
        lines.push(format!("views: off, {why}"));
    }
    lines.push(shared_line(&config.vault, folder.as_deref()));
    lines.extend(notices.iter().map(|n| n.to_string()));
    lines.extend(aside_store_lines);
    // A store that cannot be read is named further down.
    lines.extend(share::last_failure(dirs).ok().flatten());
    lines.extend(mark);
    for (reason, n) in &s.skipped {
        lines.push(format!("skipped, {reason}: {n}"));
    }
    // A file name may hold a line break, which would pass for a line of brain's own.
    for path in s.withheld.iter().take(10) {
        lines.push(format!("not searched: {}", path.replace(['\n', '\r'], " ")));
    }
    if s.withheld.len() > 10 {
        lines.push(format!(
            "and {} more (`brain status --json` lists them)",
            s.withheld.len() - 10
        ));
    }
    if !s.withheld.is_empty() {
        lines.push(
            "to search one, take the key out of its source memory; in a note you have written in, \
             take out the key and any `withheld` line"
                .into(),
        );
    }
    if s.behind_rules {
        lines.push(
            "the index was built by another version of brain; run `brain index`, or `brain start` \
             to restart the daemon"
                .into(),
        );
    }
    if !s.search_indexes_built {
        lines.push(NOT_BUILT.into());
    }
    for l in lost.iter().take(10) {
        lines.push(brain::out::lost(&l.path, l));
    }
    if lost.len() > 10 {
        lines.push(format!(
            "and {} more (`brain due` names them all)",
            lost.len() - 10
        ));
    }
    match behind.unwrap_or(0) {
        0 => {}
        1 => lines.push("1 copy is behind its source".into()),
        n => lines.push(format!("{n} copies are behind their source")),
    }
    lines.extend(archived.filter(|n| *n > 0).map(import::archived_line));
    lines.extend(unread);
    match &past {
        Ok(held) => lines.extend(held.lines()),
        Err(e) => lines.push(sessions::unreadable(e)),
    }
    lines.extend(config.out_of_bounds());
    if !config.guard.has_rules() {
        lines.extend(names_seen::status_lines(&dirs.config, &dirs.data));
    }
    lines.extend(config.guard.status());
    // Only what `connect` wrote can be seen, not whether Claude Code still runs it.
    if !plugin::any_written(dirs) {
        lines.push(
            "Claude Code hooks are not connected, so notes written by Claude Code are not \
             checked; run `brain connect claude-code`"
                .into(),
        );
    }
    if plugin::written_antigravity(dirs) && !plugin::installed_antigravity() {
        lines.push(
            "Antigravity hooks are not connected, so notes written by Antigravity are not \
             checked; run `brain connect antigravity`"
                .into(),
        );
    }
    lines.extend(floors);
    lines.extend(connect::unpinned(dirs));
    lines.extend(connect::guarded_lines(dirs));
    lines.extend(aside_lines);
    if s.notes == 0 {
        lines.push("the index is empty; run `brain index`".into());
    }
    println!("{}", terminal(&lines.join("\n")));
    said();
    Ok(())
}

pub(crate) fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("{n} {word}")
    } else {
        format!("{n} {word}s")
    }
}

fn provider_import(
    dirs: &Dirs,
    provider: import::provider::Provider,
    a: &ProviderImport,
) -> anyhow::Result<()> {
    import::provider::run(dirs, provider, a.file.as_deref(), a.memory.as_deref())
}

fn import_learning_loop(
    dirs: &Dirs,
    today: jiff::civil::Date,
    a: LearningLoop,
) -> anyhow::Result<()> {
    let config = Config::load(dirs)?;
    let dst = Vault::open(&config.vault)?;
    let src = Vault::open(&a.from)?;
    import::check_apart(&src, &dst)?;
    let share = import::share_folders(&src, &a.share)?;
    let into = match &a.into {
        Some(into) => import::into_folder(&dst.layout, into)?,
        None => PathBuf::new(),
    };
    let blocklist = a.ll_config.as_deref().map(Blocklist::load).transpose()?;
    let w = Written {
        me: &config.me,
        share: &share,
        blocklist: blocklist.as_ref(),
        layout: &dst.layout,
        into: &into,
    };
    // Held from the ledger's read to its last save, so a memory pass never writes it too.
    let _held = if a.dry_run {
        None
    } else {
        Some(Lock::acquire(&dirs.data.join(import::LOCK))?)
    };
    let mut ledger = Ledger::load(dirs)?;
    let left_out = sessions::left_out(dirs)?;
    // Held through the copy too, so a daemon started mid-import waits for it.
    let lock = if a.dry_run {
        None
    } else {
        Lock::try_acquire(&writer_lock(dirs))?
    };
    let of = VaultId::of(dirs, &dst)?;
    let (plan, written) = if a.dry_run {
        (
            import::plan(
                &src,
                a.memory.as_deref(),
                &dst,
                &of,
                &ledger,
                &left_out,
                &into,
            )?,
            Vec::new(),
        )
    } else {
        // The ledger already holds every copy written before a failure; keeping it lets the next
        // run see those copies as its own instead of as conflicts.
        match import::apply(
            &src,
            a.memory.as_deref(),
            &dst,
            &of,
            &mut ledger,
            &w,
            &left_out,
        ) {
            Ok(applied) => applied,
            Err(e) => {
                ledger.save(dirs)?;
                return Err(e);
            }
        }
    };
    let mut lines = vec![format!(
        "{} new, {} updated, {} unchanged, {}, {} skipped{}",
        plan.new.len(),
        plan.updated.len(),
        plan.unchanged,
        plural(plan.conflicts.len(), "conflict"),
        plan.skipped.len(),
        if a.dry_run {
            " (dry run: nothing written)"
        } else {
            ""
        }
    )];
    if !plan.conflicts.is_empty() {
        lines.push("changed on both sides, left as they are:".into());
        lines.extend(plan.conflicts.iter().map(|p| format!("  {p}")));
    }
    if !plan.skipped.is_empty() {
        lines.push("skipped:".into());
        lines.extend(
            plan.skipped
                .iter()
                .map(|(k, why)| format!("  {k}: {why:?}")),
        );
    }
    println!("{}\n", terminal(&lines.join("\n")));
    if a.dry_run {
        return Ok(());
    }
    let reindexed = match lock {
        Some(_) => daemon::writer_index(dirs, &dst, SystemClock.now())
            .and_then(|mut ix| ix.reindex(&dst, SystemClock.now()))
            .inspect(|r| daemon::forget(dirs, r, SystemClock.now()))
            .map(Some),
        None => Ok(None),
    };
    import::settle(&mut ledger, &dst, &written)?;
    ledger.save(dirs)?;
    if reindexed?.is_some() {
        if let Err(e) = import::rekey(dirs, &dst) {
            import::say_not_rekeyed(&e);
        }
    } else {
        println!("{}\n", daemon::who_indexes(dirs));
    }
    println!(
        "{}",
        terminal(&import::report(&dst, today, &plan.scope).to_string())
    );
    Ok(())
}

/// The days most of the dates left point to, newest first among equals, and how many more.
fn days_line(days: &BTreeMap<jiff::civil::Date, usize>) -> String {
    const SHOWN: usize = 10;
    let mut by: Vec<_> = days.iter().collect();
    by.sort_by_key(|(day, n)| std::cmp::Reverse((**n, **day)));
    let mut line: Vec<String> = by
        .iter()
        .take(SHOWN)
        .map(|(day, n)| format!("{day} ({})", plural(**n, "note")))
        .collect();
    if by.len() > SHOWN {
        line.push(format!("and {}", plural(by.len() - SHOWN, "more day")));
    }
    line.join(", ")
}

/// `heading` and every one of `paths`, when there are any.
fn listed(lines: &mut Vec<String>, heading: &str, paths: Vec<String>) {
    if paths.is_empty() {
        return;
    }
    lines.push(format!("{heading}:"));
    lines.extend(paths.iter().map(|p| format!("  {p}")));
}

fn clear_review_dates(
    dirs: &Dirs,
    today: jiff::civil::Date,
    a: ClearReviewDates,
) -> anyhow::Result<()> {
    if let Some(day) = a.imported_on.iter().find(|day| **day > today) {
        anyhow::bail!("{day} is still to come, so no import ran on it; nothing changed");
    }
    let config = Config::load(dirs)?;
    let vault = Vault::open(&config.vault)?;
    // A vault out of reach would read as one with nothing to clear.
    std::fs::read_dir(&vault.root).with_context(|| {
        format!(
            "the vault folder {} cannot be read; nothing changed",
            vault.root.display()
        )
    })?;
    if a.apply {
        // No note is written for a folder whose upgrade may be refused.
        sessions::left_out(dirs)?;
    }
    // Held from the records' reading to their last save, as an import holds it: a follow pass
    // saving an older copy over them would undo what this run recorded.
    let _held = Lock::acquire(&dirs.data.join(import::LOCK))?;
    let writer = Lock::try_acquire(&writer_lock(dirs))?;
    let mut ledger = Ledger::load(dirs)?;
    let mut archive = Archive::load(dirs)?;
    let of = VaultId::of(dirs, &vault)?;
    let plan = import::plan_clearing(
        &vault,
        &of,
        &ledger,
        &archive,
        &a.imported_on,
        today,
        config.review_days(),
    );
    // A preview counts every change as one it would make.
    let mut done: Vec<String> = plan.changes.iter().map(|c| c.path()).collect();
    let (mut left, mut stopped, mut indexed) = (Vec::new(), Ok(()), Ok(()));
    if a.apply {
        println!(
            "clearing {}; if this is interrupted, run the same command again",
            plural(plan.changes.len(), "review date")
        );
        let out = import::write_over(
            &vault,
            &of,
            &plan.changes,
            &mut ledger,
            &mut archive,
            &mut |ledger| ledger.save(dirs),
            &mut |archive| archive.save(dirs),
        );
        (done, left, stopped) = (out.done, out.left, out.stopped);
        // Said after the report: the notes are written whatever the index does.
        if writer.is_some() {
            indexed = daemon::writer_index(dirs, &vault, SystemClock.now())
                .and_then(|mut ix| ix.reindex(&vault, SystemClock.now()))
                .map(|r| daemon::forget(dirs, &r, SystemClock.now()))
                .and_then(|()| import::rekey(dirs, &vault).map(drop));
        }
    }
    let undone = left.len();
    let (mut saved, mut refused) = (Vec::new(), Vec::new());
    for note in left {
        match note {
            Left::Saved(path) => saved.push(path),
            Left::Refused(path, why) => refused.push((path, why)),
        }
    }
    let mut lines = vec![format!(
        "{} {}, {} written by capture and {} set some other way left as they are{}",
        plural(done.len(), "review date"),
        if a.apply {
            "cleared"
        } else {
            "would be cleared"
        },
        plan.captured,
        plan.other,
        if a.apply { "" } else { " (nothing written)" }
    )];
    lines.extend(done.iter().take(10).map(|p| format!("  {p}")));
    if !plan.days.is_empty() {
        lines.push(format!(
            "if an import or a follow wrote any of those left, it was on one of: {}",
            days_line(&plan.days)
        ));
        lines.push(
            "name such a day with --imported-on; each day named can also take a date set by hand"
                .into(),
        );
    }
    let skipped = plan.skipped.iter().map(|(p, why)| format!("{p}: {why}"));
    listed(&mut lines, "not looked at", skipped.collect());
    listed(
        &mut lines,
        "changed since they were read; run it again",
        saved,
    );
    let refused = refused.iter().map(|(p, why)| format!("{p}: {why}"));
    listed(
        &mut lines,
        "could not be written; put right what each says, then run it again",
        refused.collect(),
    );
    if !a.apply && !plan.changes.is_empty() {
        lines.push(
            "commit your vault first so they can be put back, then run it again with --apply"
                .into(),
        );
    } else if a.apply && writer.is_none() {
        lines.push(daemon::who_indexes(dirs));
    }
    // Only one error can end the run, so the index's trouble is said in the report when the
    // clearing stopped as well.
    if let (Err(_), Err(e)) = (&stopped, &indexed) {
        lines.push(format!(
            "the index could not be updated either; run `brain index`: {e:#}"
        ));
    }
    println!("{}", terminal(&lines.join("\n")));
    stopped.context("the clearing stopped; run the same command again")?;
    indexed
        .context("the notes are written but the index could not be updated; run `brain index`")?;
    anyhow::ensure!(undone == 0, "{} left undone", plural(undone, "note"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    /// The pages that name commands: the README and the docs it sends a reader to.
    const PAGES: &[&str] = &[
        include_str!("../../../README.md"),
        include_str!("../../../docs/commands.md"),
        include_str!("../../../docs/features.md"),
        include_str!("../../../docs/install.md"),
        include_str!("../../../docs/limits.md"),
        include_str!("../../../docs/memory.md"),
        include_str!("../../../docs/rooms.md"),
        include_str!("../../../docs/sessions.md"),
    ];
    const COMMANDS: &str = include_str!("../../../docs/commands.md");

    /// A writer at work has taken the daemon's first step, and a try of a start that fails has not:
    /// `brain start` loads no daemon as running over it.
    #[test]
    fn a_start_beside_one_that_fails_is_no_start() {
        let home = tempfile::tempdir().unwrap();
        let dirs = Dirs::from_home(home.path());
        let vault = home.path().join("notes");
        Config::update(&dirs, |_| Ok(Config::new(vault, "riley".into()))).unwrap();
        let lock = |name| Lock::acquire(&dirs.data.join(name)).unwrap();
        let _held = [
            lock(brain_index::files::DAEMON_LOCK),
            lock(brain_index::files::WRITER_LOCK),
        ];
        first_step(&dirs).unwrap();

        let _failing = lock(brain_index::files::START_RETRY_LOCK);
        let said = first_step(&dirs).unwrap_err().to_string();
        assert!(said.contains("has not started yet"), "{said}");
    }

    /// A file's name may hold a line break, and a line of status is brain's own.
    #[test]
    fn a_cause_stays_on_its_line() {
        let said = daemon_retrying(Some("damaged a\ndaemon: running"));
        assert_eq!(said.lines().count(), 1, "{said}");
    }

    /// Spans that name a command clap does not know: an installed extension, and `brain names`,
    /// which `main` takes before the command line is parsed.
    const EXTENSIONS: &[&str] = &[
        "brain meet",
        "brain names accept",
        "brain names check",
        "brain names status",
    ];
    /// Whether `span` runs one of them, whose own arguments clap does not know either.
    fn runs_an_extension(span: &str) -> bool {
        EXTENSIONS
            .iter()
            .any(|e| span == *e || span.starts_with(&format!("{e} ")))
    }

    /// Every `` `brain ...` `` in `text`, without the backticks, and without the folder the Mac
    /// and Linux install link brain into, where a page gives the full path.
    fn spans(text: &str) -> impl Iterator<Item = &str> {
        text.split('`')
            .skip(1)
            .step_by(2)
            .map(|s| s.strip_prefix("~/.local/bin/").unwrap_or(s))
            .filter(|s| s.starts_with("brain "))
    }

    /// Every span in `pages` that names no command brain has.
    fn unknown<'a>(cli: &clap::Command, pages: &[&'a str]) -> Vec<&'a str> {
        pages
            .iter()
            .flat_map(|page| spans(page))
            .filter(|s| !runs_an_extension(s) && named(cli, s).is_none())
            .collect()
    }

    /// The command `span` names, as its path; `None` when a word where a command goes is none.
    /// What follows a command that takes no further command is its arguments.
    fn named(cli: &clap::Command, span: &str) -> Option<String> {
        let mut at = cli;
        let mut path = Vec::new();
        for word in span.split_whitespace().skip(1) {
            let plain = word.chars().all(|c| c.is_ascii_lowercase() || c == '-');
            if !at.has_subcommands() || !plain || word.starts_with('-') {
                break;
            }
            at = at.find_subcommand(word)?;
            path.push(word);
        }
        (!path.is_empty()).then(|| path.join(" "))
    }

    /// Every command a person can run: each not hidden that takes no further command, and each
    /// that also runs alone.
    fn runnable(at: &clap::Command, path: &str, out: &mut Vec<String>) {
        for sub in at.get_subcommands().filter(|s| !s.is_hide_set()) {
            let path = format!("{path} {}", sub.get_name()).trim().to_string();
            if !sub.has_subcommands() || !sub.is_subcommand_required_set() {
                out.push(path.clone());
            }
            runnable(sub, &path, out);
        }
    }

    #[test]
    fn a_span_names_a_command_only_when_every_command_word_is_one() {
        let cli = Cli::command();
        assert_eq!(
            named(&cli, "brain memory follow ~/x").unwrap(),
            "memory follow"
        );
        assert_eq!(named(&cli, "brain init --me <you>").unwrap(), "init");
        assert_eq!(named(&cli, "brain memory mend"), None);
        assert_eq!(named(&cli, "brain mend"), None);
    }

    #[test]
    fn the_days_left_are_listed_newest_first_and_the_rest_counted() {
        let days: BTreeMap<jiff::civil::Date, usize> = (1..=12)
            .map(|d| (jiff::civil::date(2026, 11, d), 1))
            .collect();
        let line = days_line(&days);
        assert!(
            line.starts_with("2026-11-12 (1 note), 2026-11-11 (1 note)"),
            "{line}"
        );
        assert!(line.ends_with("and 2 more days"), "{line}");
        let eleven = days.into_iter().take(11).collect();
        assert!(days_line(&eleven).ends_with("and 1 more day"));
    }

    #[test]
    fn brain_open_names_its_argument_as_the_docs_do() {
        let mut cli = Cli::command();
        let help = cli
            .find_subcommand_mut("open")
            .unwrap()
            .render_long_help()
            .to_string();
        assert!(help.contains("[PAGE]"), "{help}");
        assert!(help.contains("The page to open"), "{help}");
        assert!(COMMANDS.contains("`brain open <page>`"));
        // Neither promises the status before its view is built.
        for text in [help.as_str(), COMMANDS] {
            assert!(text.contains("brain's status once that view is built"));
            assert!(!text.contains("brain's status page"), "{text}");
        }
    }

    #[test]
    fn the_docs_name_the_commands_the_cli_has() {
        let cli = Cli::command();
        assert_eq!(
            unknown(&cli, PAGES),
            Vec::<&str>::new(),
            "named, and not a command"
        );
        let listed: Vec<String> = spans(COMMANDS).filter_map(|s| named(&cli, s)).collect();
        let mut commands = Vec::new();
        runnable(&cli, "", &mut commands);
        commands.retain(|c| !listed.contains(c));
        assert_eq!(commands, Vec::<String>::new(), "a command, and not listed");
    }

    #[test]
    fn a_command_given_by_its_full_path_is_checked() {
        let page = "Run `~/.local/bin/brain mend`, then `~/.local/bin/brain status`.";
        assert_eq!(unknown(&Cli::command(), &[page]), ["brain mend"]);
    }
}
