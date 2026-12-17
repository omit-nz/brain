//! Every way brain shows a model a note, a post or a session, and the call that holds each to the
//! floor of the one asking. A door not named here fails `every_door_is_in_the_doors_list`, so a new
//! tool, command or hook is decided about before it ships: it is a door with an enforcing call, or
//! it is named in `NOT_DOORS` with the reason it shows no vault text.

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
    /// What of this door is held back until a later part of the build, and which; none when the
    /// door is whole.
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

const VIEW: &str = "Call::index_of -> Index::as_caller: every read goes through visible_notes";
const CLI_VIEW: &str = "cli::reader -> Index::as_caller: every read goes through visible_notes";
const PATH: &str = "callers::Sight: the index's may_see_path for the path it reads";
const ROW: &str = "activity rows record the asker; readable() and counts for anyone but the person";
const ROOM: &str = "room::Rooms::place: the real room only for a caller that meets its floor, else the caller's own shadow";
const CORRECT: &str = "task 8: a commercial caller's correction is stamped with its tier";
const SESSIONS: &str = "task 7: sessions follow the floor of their root and folder";

use Kind::{Command, Hook, Tool};

pub const DOORS: &[Door] = &[
    partly(
        Tool,
        "search_my_brain",
        "Call::index_of -> Index::as_caller: every read goes through visible_notes; a room's posts are notes under rooms/<name>, held to its floor",
        "task 7: past sessions (an_exchange_under_a_floored_root_is_not_returned_or_counted_for_a_consumer...)",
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
        "task 8: a commercial caller's note is stamped with its tier",
    ),
    partly(Tool, "correct", VIEW, CORRECT),
    door(Tool, "confirm", VIEW),
    door(
        Tool,
        "report_miss",
        "Call::index_of: a floored id is as one that does not exist; the row records the asker",
    ),
    door(
        Tool,
        "report_slip",
        "slips::report: a post the asker may not read is not there; the row records the asker",
    ),
    door(Tool, "due", VIEW),
    door(Tool, "tutorial", VIEW),
    door(
        Tool,
        "share",
        "share::ask: a floored folder is refused, as a missing one to a caller below the floor",
    ),
    door(Tool, "share_off", "shows no vault text"),
    door(Tool, "turn_updating_on", "shows no vault text"),
    door(Tool, "setup", "shows no vault text"),
    door(Tool, "clients", "[floors] clients, judged by Asker::meets"),
    door(Tool, "hours", "[floors] hours, judged by Asker::meets"),
    door(Tool, "room_post", ROOM),
    door(Tool, "room_new", ROOM),
    door(
        Tool,
        "room_join",
        "room::Rooms::place; the watch token it prints carries the caller that joined, for that room and reader only",
    ),
    door(
        Tool,
        "room_leave",
        "watch_token::revoke and push::remove delete only the rows of the caller that asks, and the reply never tells of another's",
    ),
    door(Tool, "room_read", ROOM),
    door(Tool, "room_list", ROOM),
    door(Command, "search", CLI_VIEW),
    door(Command, "due", CLI_VIEW),
    partly(Command, "correct", CLI_VIEW, CORRECT),
    door(Command, "show", "cli::reader for an id, Sight for a path"),
    door(Command, "inbox", PATH),
    door(Command, "share", "share::ask, as the share tool"),
    door(Command, "gaps", ROW),
    door(Command, "misses", ROW),
    door(
        Command,
        "calls",
        "counts per tool for anyone but the person",
    ),
    door(
        Command,
        "unread-asks",
        "slips::may_read: the row's asker and the floor of its post",
    ),
    door(
        Command,
        "status",
        "the index as the asker: skipped, withheld and lost leave out what it may not read",
    ),
    door(
        Command,
        "clients",
        "[floors] clients, judged by Asker::meets",
    ),
    door(Command, "hours", "[floors] hours, judged by Asker::meets"),
    partly(
        Command,
        "memory",
        "a project's memory is copied into working-memory/<project>",
        "task 7: a project whose code folder carries a floor is copied under that floor",
    ),
    partly(Command, "transcripts", "none yet", SESSIONS),
    door(
        Command,
        "room",
        "room::Rooms::place for the asker; a watch given --follow is the caller its token names, asked again at every read pass",
    ),
    door(
        Command,
        "listen",
        "push::listen hears only the follows its own caller joined, asked again at every read pass",
    ),
    door(
        Hook,
        "session-start",
        "brief: the due notes through the index as the caller; a memory index through the floor the person accepted for its folder",
    ),
    door(Hook, "prompt", "says only brain's own setup offer"),
    door(
        Hook,
        "session-end",
        "records the session's end and says nothing",
    ),
    door(
        Hook,
        "post-write",
        "callers::Sight: a note is quoted back only to a caller that may read it",
    ),
    door(
        Hook,
        "stop",
        "post-write findings are held to Sight; hook::rooms_for reads only the follows its own caller joined, through room::Rooms",
    ),
];

/// Commands that print no note, post or session text, each with why.
pub const NOT_DOORS: &[(&str, &str)] = &[
    ("init", "names the vault and the person"),
    ("index", "counts what the pass did"),
    ("daemon", "runs the pass"),
    ("meetings", "holds no vault text"),
    ("add", "writes a note and prints its path"),
    ("usage", "counts by day, kind and door"),
    ("setup", "sets brain up"),
    ("mcp", "the server whose tools are the doors above"),
    ("connect", "registers a tool"),
    ("floor", "the person's own command"),
    ("callers", "lists digests, never an id"),
    ("import", "reads files the person names and prints counts"),
    ("update", "brain's own version"),
    ("start", "the daemon"),
    ("stop", "the daemon"),
    ("hook", "the hook points above"),
    ("release-verify", "a release archive"),
    ("install-dir", "a folder"),
    ("plugin-refresh", "stages brain's own plugin"),
];

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    fn named(kind: Kind) -> Vec<&'static str> {
        DOORS
            .iter()
            .filter(|d| d.kind == kind)
            .map(|d| d.name)
            .collect()
    }

    /// The point a hook command in a plugin template runs.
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
        let listed = named(Kind::Tool);
        let gone: Vec<_> = listed
            .iter()
            .filter(|t| !tools.iter().any(|n| n == *t))
            .collect();
        assert!(gone.is_empty(), "doors for no tool: {gone:?}");

        let commands: Vec<String> = crate::cli::Cli::command()
            .get_subcommands()
            .map(|c| c.get_name().to_string())
            .collect();
        for c in &commands {
            let door = named(Kind::Command).contains(&c.as_str());
            let not = NOT_DOORS.iter().any(|(n, _)| n == c);
            assert!(
                door ^ not,
                "command {c} must be a door or not one, not both or neither"
            );
        }
        let doors_of_commands = named(Kind::Command);
        for d in &doors_of_commands {
            assert!(
                commands.iter().any(|c| c == d),
                "a door for no command: {d}"
            );
        }

        // Every hook a plugin template runs, Claude Code's, Antigravity's, and the listener.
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
        // `brain hook` takes these words, and the reflex engine's points are all among them.
        for p in ["session-start", "prompt", "stop", "session-end"] {
            assert!(brain_reflex::Point::parse(p).is_some());
            assert!(
                named(Kind::Hook).contains(&p),
                "a point that is no door: {p}"
            );
        }
    }

    #[test]
    fn what_is_held_back_is_named_by_the_task_that_holds_it() {
        for d in DOORS {
            assert!(!d.by.is_empty(), "{} names no call", d.name);
            // Tasks 6 to 9 are the ones left in the plan that hold a door back.
            if let Some(task) = d.pending {
                let owners: Vec<_> = task.split("task ").skip(1).collect();
                assert!(!owners.is_empty(), "{}: {task}", d.name);
                for owner in owners {
                    let number: u32 = owner
                        .chars()
                        .take_while(char::is_ascii_digit)
                        .collect::<String>()
                        .parse()
                        .unwrap_or(0);
                    assert!((6..=9).contains(&number), "{}: {task}", d.name);
                }
            }
        }
    }
}
