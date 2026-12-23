//! Every way brain shows a model a note, a post or a session, and the call that holds each to the
//! floor of the one asking. A door not named here fails `every_door_is_in_the_doors_list`, so a new
//! tool, command or hook is decided about before it ships: it is a door with an enforcing call, or
//! it is named in `NOT_DOORS` with the reason it shows no vault text, and each command under
//! another is named in `UNDER`. A door a later task of the plan holds says which in `pending`, and
//! claims no more than it does today. What `main` answers before it parses a command, and the one
//! extension brain knows by name, are held to the same.

/// What kind of entry point a door is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// An MCP tool.
    Tool,
    /// A `brain` command.
    Command,
    /// A hook point, as `brain hook` takes it.
    Hook,
}

/// One door.
pub struct Door {
    pub kind: Kind,
    pub name: &'static str,
    /// The call that holds the caller to what it may read here.
    pub by: &'static str,
    /// What of this door is not held yet, and the task that holds it.
    pub pending: Option<&'static str>,
}

const fn door(kind: Kind, name: &'static str, by: &'static str) -> Door {
    Door {
        kind,
        name,
        by,
        pending: None,
    }
}

const fn partly(kind: Kind, name: &'static str, by: &'static str, pending: &'static str) -> Door {
    Door {
        kind,
        name,
        by,
        pending: Some(pending),
    }
}

/// What a door nothing holds yet is held by.
const NONE: &str = "none yet";
const VIEW: &str = "Call::index_of -> Index::as_caller: every read goes through visible_notes";
const CLI_VIEW: &str = "cli::reader -> Index::as_caller: every read goes through visible_notes";
const ROW: &str = "activity rows record the asker; readable() and counts for anyone but the person";
const MOVE: &str =
    "callers::need_person_where_floored before brain is pointed at another folder or set up again";
const SILENT: &str = "shows no vault text";
const ROOMS: &str = "task 6: the room resolver and its shadow";
const POSTS: &str = "task 6: posts in rooms the conversation follows";

use Kind::{Command, Hook, Tool};

pub const DOORS: &[Door] = &[
    partly(
        Tool,
        "search_my_brain",
        VIEW,
        "task 6: posts from rooms; task 7: past sessions",
    ),
    door(
        Tool,
        "search_company",
        "Call::index_of; shared_notes leaves out every floored folder",
    ),
    partly(
        Tool,
        "capture",
        "writes a new note and shows no other",
        "task 8: a commercial caller's note carries its tier",
    ),
    partly(
        Tool,
        "correct",
        VIEW,
        "task 8: a commercial caller's correction carries its tier",
    ),
    door(Tool, "confirm", VIEW),
    door(
        Tool,
        "report_miss",
        "Call::index_of: a floored id is as one that does not exist; the row records the asker",
    ),
    door(
        Tool,
        "report_slip",
        "slips::report: a post the asker may not read, or a room read would not show it, is not there; the row records the asker",
    ),
    door(Tool, "due", VIEW),
    door(Tool, "tutorial", VIEW),
    door(
        Tool,
        "share",
        "share::ask: a floored folder is refused, as a missing one to a caller below the floor",
    ),
    door(Tool, "share_off", SILENT),
    door(Tool, "turn_updating_on", SILENT),
    door(Tool, "setup", SILENT),
    door(Tool, "clients", "[floors] clients, judged by Asker::meets"),
    door(
        Tool,
        "hours",
        "[floors] hours, and [floors] clients for whose they are, judged by Asker::meets",
    ),
    partly(Tool, "room_post", NONE, ROOMS),
    partly(Tool, "room_new", NONE, ROOMS),
    partly(Tool, "room_join", NONE, ROOMS),
    partly(Tool, "room_leave", NONE, ROOMS),
    partly(Tool, "room_read", NONE, ROOMS),
    partly(Tool, "room_list", NONE, ROOMS),
    door(Command, "init", MOVE),
    door(Command, "setup", MOVE),
    door(
        Command,
        "import",
        "callers::need_every_floor: it reads and writes over the whole vault, and the memories it is given; it names and counts to a tool no note tagged `no-ai`, and what a clearing found to the person alone",
    ),
    partly(
        Command,
        "add",
        "writes a new note and shows no other",
        "task 8: a commercial caller's note carries its tier",
    ),
    door(
        Command,
        "meetings",
        "callers::Sight: lists and opens only the meeting notes the asker sees, the held ones for the person alone",
    ),
    door(
        Command,
        "usage",
        "callers::need_every_floor: what was sent counts the notes due under every floor, and is shown to the person alone",
    ),
    door(Command, "search", CLI_VIEW),
    door(Command, "due", CLI_VIEW),
    partly(
        Command,
        "correct",
        CLI_VIEW,
        "task 8: a commercial caller's correction carries its tier",
    ),
    door(Command, "confirm", CLI_VIEW),
    door(
        Command,
        "show",
        "cli::reader -> Index::resolve for an id, a path or a title, the person alone for a file \
         the index does not hold; Sight::shows before any read",
    ),
    door(
        Command,
        "inbox",
        "callers::Sight: lists and moves only what the asker sees, and moves nothing out from under its floor",
    ),
    door(Command, "share", "share::ask, as the share tool"),
    door(
        Command,
        "gaps",
        "activity rows record the asker; readable(), counts for anyone but the person, and an area for the person alone",
    ),
    door(Command, "misses", ROW),
    door(
        Command,
        "calls",
        "counts per tool for anyone but the person",
    ),
    door(
        Command,
        "unread-asks",
        "slips::may_read: the row's asker, the floor of its post and, for a tool, a post that reads and is not tagged `no-ai`",
    ),
    partly(
        Command,
        "status",
        "the index as the asker: skipped, withheld, lost and the shared folder leave out what it may not read",
        "task 7: the counts of past sessions",
    ),
    door(
        Command,
        "clients",
        "[floors] clients, judged by Asker::meets",
    ),
    door(
        Command,
        "hours",
        "[floors] hours, and [floors] clients for whose they are, judged by Asker::meets",
    ),
    partly(
        Command,
        "memory",
        "callers::need_person_where_floored for what changes what is followed or trimmed; import::memory::hold copies a floored memory only into a folder that holds its floor; a pass is told to the person alone",
        "task 7: a project whose code folder carries a floor",
    ),
    partly(
        Command,
        "transcripts",
        NONE,
        "task 7: sessions follow the floor of their root and folder",
    ),
    partly(Command, "room", NONE, ROOMS),
    partly(Command, "listen", NONE, ROOMS),
    door(
        Hook,
        "session-start",
        "brief: the due notes through the index as the caller; a memory index through the floor accepted for its folder",
    ),
    partly(
        Hook,
        "prompt",
        "callers::Sight: what post-write staged is quoted only to a caller that may read it",
        POSTS,
    ),
    partly(Hook, "stop", "quotes no note", POSTS),
    door(
        Hook,
        "session-end",
        "records the session's end and says nothing",
    ),
    partly(
        Hook,
        "post-write",
        "callers::Sight: a note is quoted back only to a caller that may read it",
        "task 8: a commercial caller's save carries its tier",
    ),
];

/// Commands that print no note, post or session text, each with why.
pub const NOT_DOORS: &[(&str, &str)] = &[
    ("index", "says what a pass counted to the person alone"),
    (
        "daemon",
        "logs its passes: counts, and a file a pass failed on. launchd runs it with no terminal, so a tool's shell cannot be told from it",
    ),
    ("mcp", "the server whose tools are the doors above"),
    (
        "connect",
        "registers a tool; a memory index it names is held to its floor at session start",
    ),
    ("floor", "asks the person at a terminal"),
    ("callers", "lists digests, never an id"),
    ("update", "brain's own version"),
    ("start", "starts the daemon and names its log"),
    ("stop", "stops the daemon"),
    ("hook", "the hook points above"),
    ("release-verify", "a release archive"),
    ("install-dir", "a folder"),
    ("plugin-refresh", "stages brain's own plugin"),
    (
        "people",
        "answers the call recorder, which runs with no terminal, yes or no about the names it gives, and keeps a no; it says no name and nothing of a note",
    ),
    (
        "meet",
        "the call recorder, an extension: meetings::notes_dir picks where its notes go, and holds retry to a terminal",
    ),
];

/// The commands under another, each held by the call of the one it is under or showing no vault
/// text. A new one fails the test until it is written here, once that call is seen to reach it.
pub const UNDER: &[(&str, &[&str])] = &[
    ("callers", &["revoke"]),
    (
        "clients",
        &[
            "add",
            "domain",
            "contact",
            "remove",
            "project",
            "sign",
            "import-old",
            "list",
        ],
    ),
    ("floor", &["set", "accept"]),
    ("hours", &["on", "off", "bridge"]),
    (
        "import",
        &[
            "learning-loop",
            "clear-review-dates",
            "chatgpt",
            "claude",
            "gemini",
        ],
    ),
    ("inbox", &["keep", "skip"]),
    ("meetings", &["open"]),
    (
        "memory",
        &[
            "follow",
            "unfollow",
            "run",
            "trim",
            "trim on",
            "trim off",
            "trim undo",
        ],
    ),
    ("misses", &["report", "cases"]),
    (
        "room",
        &[
            "post",
            "new",
            "read",
            "list",
            "watch",
            "scheduled",
            "cancel",
        ],
    ),
    ("setup", &["reminders"]),
    (
        "transcripts",
        &[
            "status", "on", "off", "pause", "resume", "keep", "skip", "unskip", "agents", "run",
            "search", "reset", "delete",
        ],
    ),
    ("unread-asks", &["report", "cases", "tick"]),
    ("usage", &["on", "off", "send"]),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn named(kind: Kind) -> Vec<&'static str> {
        DOORS
            .iter()
            .filter(|d| d.kind == kind)
            .map(|d| d.name)
            .collect()
    }

    /// The point each hook command in a plugin template runs.
    fn points(template: &str) -> Vec<String> {
        let mut out = Vec::new();
        for command in template.split("\"command\":").skip(1) {
            let command = command.split('"').nth(1).unwrap_or_default();
            let command = command.split("||").next().unwrap_or_default().trim();
            out.extend(command.split_whitespace().last().map(str::to_string));
        }
        out
    }

    #[test]
    fn every_door_is_in_the_doors_list() {
        let tools = crate::mcp::tool_names();
        let unlisted: Vec<_> = tools
            .iter()
            .filter(|t| !named(Kind::Tool).contains(&t.as_str()))
            .collect();
        assert!(unlisted.is_empty(), "tools that are no door: {unlisted:?}");
        let gone: Vec<_> = named(Kind::Tool)
            .into_iter()
            .filter(|t| !tools.iter().any(|n| n == t))
            .collect();
        assert!(gone.is_empty(), "doors for no tool: {gone:?}");

        let (nested, commands): (Vec<_>, Vec<_>) = crate::cli::command_names()
            .into_iter()
            .partition(|c| c.contains(' '));
        let under: Vec<String> = UNDER
            .iter()
            .flat_map(|(c, subs)| subs.iter().map(move |sub| format!("{c} {sub}")))
            .collect();
        // Taken in `main` before the commands are parsed: what brain answers there itself, and the
        // one extension it knows by name.
        let mut commands = commands;
        let early = crate::EARLY.iter().map(|(name, _)| *name);
        for name in early.chain([crate::meetings::NAME]) {
            if !commands.iter().any(|c| c == name) {
                commands.push(name.to_string());
            }
        }
        let undecided: Vec<_> = nested.iter().filter(|c| !under.contains(c)).collect();
        assert!(undecided.is_empty(), "commands not decided: {undecided:?}");
        let gone: Vec<_> = under.iter().filter(|c| !nested.contains(c)).collect();
        assert!(gone.is_empty(), "listed, and no command: {gone:?}");
        for c in &commands {
            let door = named(Kind::Command).contains(&c.as_str());
            let not = NOT_DOORS.iter().any(|(n, _)| n == c);
            assert!(
                door ^ not,
                "command {c} must be a door or not one, not both or neither"
            );
        }
        for name in named(Kind::Command)
            .into_iter()
            .chain(NOT_DOORS.iter().map(|(n, _)| *n))
        {
            assert!(
                commands.iter().any(|c| c == name),
                "listed, and no command: {name}"
            );
        }

        // Every hook a plugin template runs, Claude Code's and Antigravity's, and the listener.
        let mut hooks = points(include_str!("../../../plugin/hooks.json"));
        hooks.extend(points(include_str!("../../../plugin-agy/hooks.json")));
        for h in &hooks {
            assert!(
                named(Kind::Hook).contains(&h.as_str()),
                "a hook that is no door: {h}"
            );
        }
        let monitors = include_str!("../../../plugin/monitors.json");
        assert!(
            monitors.contains("listen"),
            "the listener moved: name its door"
        );
        assert!(named(Kind::Command).contains(&"listen"));
    }

    #[test]
    fn what_is_held_back_is_named_by_the_task_that_holds_it() {
        let plan = include_str!("../../../docs/omit/plans/2026-12-17-folder-policy.md");
        for d in DOORS {
            assert!(!d.by.is_empty(), "{} names no call", d.name);
            assert!(
                d.by != NONE || d.pending.is_some(),
                "{} is held by nothing and waits on no task",
                d.name
            );
            for task in d.pending.iter().flat_map(|p| p.split(';')) {
                let number = task
                    .trim()
                    .strip_prefix("task ")
                    .and_then(|t| t.split_once(':'))
                    .map(|(n, _)| n);
                assert!(
                    number.is_some_and(|n| plan.contains(&format!("### Task {n}:"))),
                    "{}: {task} names no task of the plan",
                    d.name
                );
            }
        }
    }
}
