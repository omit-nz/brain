//! Who is calling. A tool is a caller from the day the person connects it: `brain connect` mints a
//! random id into the store and bakes it into that tool's registration, hooks and listener. The id
//! is a bearer handle, as strong as the wall round the tool's own files; brain reads the row afresh
//! at each call, so a revoke holds on the next one. Raising trust (a tier above `consumer`, a
//! floor) takes the person at a terminal, who types `yes` and the label of what they allow.

use std::io::{BufRead, ErrorKind, IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use brain::brief::floored_in_vault;
pub use brain_index::Asker;
use brain_index::Index;
use brain_index::callers::{CallerRow, NewCaller};
use brain_index::store::{Store, Updating};
use brain_note::floor::{Caller, Floor, Tier, caller_satisfies, floors_enabled, no_lower};
use brain_note::norm::{normalise, within};
use brain_note::{Vault, rel_key, under};
use brain_platform::dirs::Dirs;
use sha2::{Digest, Sha256};

use crate::config::Config;
use crate::out::terminal as plain;
use crate::sessions::DEFAULT_ROOTS;

/// What brain says where it cannot tell what is floored.
const UNTOLD: &str = "brain cannot tell yet what is floored in your notes, so it keeps them all \
                      back from this tool: try again once they are indexed, or run this yourself \
                      in a terminal";

/// What a hook may quote of the vault: all of it, none of it while brain cannot say what is
/// floored, what the index applied to its asker sees, or every file but one tagged `no-ai`.
pub enum Sight {
    All,
    Nothing,
    Index(Box<Index>),
    /// Every file in the vault at the path held but one tagged `no-ai`, judged by the bytes it
    /// holds now: what a tool sees while floors are off.
    Untagged(PathBuf),
    /// The same with floors on, where the index does not answer and nothing of the vault can be
    /// floored: what is archived may have left a floor since forgotten behind.
    Unfloored(PathBuf),
}

impl Sight {
    /// What `asker` may be quoted of the vault at `vault`.
    pub fn of(data: &Path, asker: &Asker, vault: &Path) -> Sight {
        if asker.is_person() {
            return Sight::All;
        }
        if matches!(asker, Asker::Model) {
            return Sight::Untagged(vault.to_path_buf());
        }
        let open = || -> anyhow::Result<Index> {
            let index = Index::open(data)?;
            index.check(vault)?;
            asker.apply(&index)?;
            Ok(index)
        };
        let unfloored = || Store::open(data).and_then(|store| store.nothing_floored(vault));
        match open() {
            Ok(index) => Sight::Index(Box::new(index)),
            Err(_) if matches!(unfloored(), Ok(true)) => Sight::Unfloored(vault.to_path_buf()),
            Err(_) => Sight::Nothing,
        }
    }

    /// What to say where there is nothing to show: `none`, unless brain cannot tell what is
    /// there to show.
    pub fn none<'a>(&self, none: &'a str) -> &'a str {
        match self {
            Sight::Nothing => UNTOLD,
            _ => none,
        }
    }

    /// Whether the note at `rel` may be quoted.
    pub fn sees(&self, rel: &Path) -> bool {
        match self {
            Sight::All => true,
            Sight::Nothing => false,
            Sight::Index(index) => index.sees(&rel_key(rel)),
            Sight::Untagged(vault) | Sight::Unfloored(vault) => {
                !brain_index::file_tagged(&vault.join(rel))
            }
        }
    }

    /// Whether what is wrong with the frontmatter of the note at `rel` may be said, quoting none
    /// of its words: `sees` with `no-ai` aside.
    pub fn sees_frontmatter(&self, rel: &Path) -> bool {
        match self {
            Sight::All | Sight::Untagged(_) | Sight::Unfloored(_) => true,
            Sight::Nothing => false,
            Sight::Index(index) => index.sees_frontmatter(&rel_key(rel)),
        }
    }

    /// Whether the asker may move what is at `from` to `to`: a folder held as high, so a note is
    /// taken out from under its floor by the person alone.
    pub fn may_move(&self, from: &Path, to: &Path) -> bool {
        match self {
            Sight::All => true,
            Sight::Nothing => false,
            Sight::Untagged(_) | Sight::Unfloored(_) => self.sees(to),
            Sight::Index(index) => {
                let floor = |rel: &Path| index.floor_of(&rel_key(rel));
                self.sees(to)
                    && matches!((floor(to), floor(from)), (Ok(to), Ok(from)) if no_lower(&to, &from))
            }
        }
    }

    /// Whether the file at `rel` in `vault`, named by hand, may be read out: seen, and spelled
    /// as the disk lists it, since a disk may fold more than the floors' comparison does. Nothing
    /// archived is, since a copy moved there left its folder's floor behind. With no floor to
    /// hold, only `no-ai` is judged.
    pub fn shows(&self, vault: &Vault, rel: &Path) -> bool {
        match self {
            Sight::All => true,
            Sight::Untagged(_) => self.sees(rel),
            _ => self.sees(rel) && !under(rel, &vault.layout.archive) && listed(&vault.root, rel),
        }
    }

    /// Whether no floor and no stamp keeps anything of the vault from the asker; `no-ai` is not
    /// one.
    pub fn everything(&self) -> bool {
        match self {
            Sight::All | Sight::Untagged(_) | Sight::Unfloored(_) => true,
            Sight::Nothing => false,
            Sight::Index(index) => index.hides_nothing(),
        }
    }

    /// Whether brain can say a floor or a stamp keeps the note at `rel` from the asker.
    pub fn hides(&self, rel: &Path) -> bool {
        !matches!(self, Sight::Nothing) && !self.sees_frontmatter(rel)
    }
}

/// The floors on the memories outside the vault: each the person accepted, and those of the
/// folders the config names, or that are under `also`, a folder of projects, as they stand now.
fn outside_floors(dirs: &Dirs, config: &Config, also: Option<&Path>) -> anyhow::Result<Vec<Floor>> {
    let store = Store::open(&dirs.data)?;
    let mut floors = store.accepted_outside_floors()?;
    let mut projects = Vec::new();
    for folder in [config.memory.projects.as_deref(), also]
        .into_iter()
        .flatten()
    {
        // Only one that is not there, or is a file, holds no project; any other may hold a floor.
        match std::fs::read_dir(folder) {
            Ok(entries) => {
                for entry in entries {
                    projects.push(entry?.path());
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {}
            Err(e) => return Err(e.into()),
        }
    }
    let memories = projects
        .into_iter()
        // A file among the projects is none, and holds no floor; what cannot be told is looked at.
        .filter(|project| std::fs::metadata(project).map_or(true, |m| m.is_dir()))
        .map(|project| project.join("memory"));
    let indexes = config.session.indexes.iter().cloned();
    // One the vault's own floors reach is under those.
    for folder in indexes
        .chain(memories)
        .filter(|folder| floored_in_vault(&config.vault, folder).is_none())
    {
        floors.push(store.outside_floor(&folder)?.0);
    }
    Ok(floors)
}

/// Whether `asker` meets the floor of `folder`, outside the vault. One brain cannot tell the floor
/// of is the person's.
pub fn may_read_outside(dirs: &Dirs, asker: &Asker, folder: &Path) -> bool {
    asker.meets_every_floor()
        || Store::open(&dirs.data)
            .and_then(|store| store.outside_floor(folder))
            .is_ok_and(|(floor, _)| caller_satisfies(&floor, asker.caller()))
}

/// The refusal of what changes which folders brain reads, follows or writes in to anyone but the
/// person, once a floor may be in force on the notes or on a memory outside them: a folder inside
/// a floored one says nothing of the floor above it, so meeting every floor is not enough. With
/// nothing floored, or no brain set up yet, it refuses no one.
pub fn need_person_where_floored(dirs: &Dirs, asker: &Asker) -> anyhow::Result<()> {
    if asker.meets_every_floor() {
        return Ok(());
    }
    let Some(config) = Config::find(dirs)? else {
        return Ok(());
    };
    let open = || -> anyhow::Result<bool> {
        Ok(Store::open(&dirs.data)?.nothing_floored(&config.vault)?
            && outside_floors(dirs, &config, None)?
                .iter()
                .all(Floor::is_open))
    };
    anyhow::ensure!(
        matches!(open(), Ok(true)),
        "this changes which folders brain reads and keeps, and some may be under a floor, so only \
         you do it: run it yourself in a terminal"
    );
    Ok(())
}

/// The refusal of what reads, writes over or counts the whole vault at once to a caller below any
/// floor of the notes, or of a memory outside them, those under the projects folder `also`
/// included: no floor can be held to a part of it.
pub fn need_every_floor(dirs: &Dirs, asker: &Asker, also: Option<&Path>) -> anyhow::Result<()> {
    let config = Config::load(dirs)?;
    if asker.meets_every_floor() {
        return Ok(());
    }
    let sight = Sight::of(&dirs.data, asker, &config.vault);
    anyhow::ensure!(!matches!(sight, Sight::Nothing), UNTOLD);
    anyhow::ensure!(
        sight.everything()
            // One brain cannot tell the floor of is met by no tool, and named to none.
            && outside_floors(dirs, &config, also).is_ok_and(|floors| {
                floors
                    .iter()
                    .all(|floor| caller_satisfies(floor, asker.caller()))
            }),
        "this reaches all of your notes at once, and some are under a floor this tool does not \
         meet: run it yourself in a terminal"
    );
    Ok(())
}

/// Whether every part of `rel` is a name its folder lists, byte for byte.
fn listed(root: &Path, rel: &Path) -> bool {
    let mut at = root.to_path_buf();
    // No folder lists `.`, `..` or a root, so a path holding one is not listed.
    rel.components().all(|part| {
        let name = part.as_os_str();
        let held = std::fs::read_dir(&at)
            .is_ok_and(|mut entries| entries.any(|e| e.is_ok_and(|e| e.file_name() == name)));
        at.push(name);
        held
    })
}

/// Whether a person is at this process's terminal: stdin and stdout both. A test types into a pipe
/// in a debug build.
pub fn at_terminal() -> bool {
    let faked = cfg!(debug_assertions) && std::env::var_os("BRAIN_TEST_TERMINAL").is_some();
    faked || (std::io::stdin().is_terminal() && std::io::stdout().is_terminal())
}

/// `id` as the first sixteen hex digits of its hash: what names a caller's staged folder and what
/// `brain callers` shows, since the id itself is the handle.
pub fn digest(id: &str) -> String {
    Sha256::digest(id.as_bytes())
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Claude Code's folder: `CLAUDE_CONFIG_DIR`, else `~/.claude`.
pub fn claude_folder() -> anyhow::Result<PathBuf> {
    match std::env::var_os("CLAUDE_CONFIG_DIR").filter(|c| !c.is_empty()) {
        Some(folder) => Ok(PathBuf::from(folder)),
        None => Ok(std::env::home_dir()
            .context("this computer names no home folder")?
            .join(".claude")),
    }
}

/// The config folder `tool` runs on for this process: the one its variable names, else its
/// default. None for a tool no variable moves, whose seats brain cannot tell apart.
fn running_on(tool: &str) -> Option<PathBuf> {
    match tool {
        "claude-code" => claude_folder().ok(),
        "codex" => crate::codex_agents::home().ok(),
        _ => None,
    }
}

/// The refusal of what only floors give while the master gate keeps them off, as it does in every
/// release build.
pub fn need_floors() -> anyhow::Result<()> {
    anyhow::ensure!(floors_enabled(), "floors are not switched on in this build");
    Ok(())
}

/// `numbered` to the person, or a tool while floors are off. Anyone else is told only that what they reported is kept: brain
/// numbers it over everyone's, so the number says how many the person has.
pub fn recorded(asker: &Asker, numbered: String) -> String {
    if asker.meets_every_floor() {
        numbered
    } else {
        "Recorded.".into()
    }
}

/// Who `id` is, for a process that carries it. No id at a terminal is the person; with no id and
/// no terminal, or an id the store does not hold live, or one presented from another seat's config
/// folder, it is no one in particular. While floors are off no floor holds anyone back, so no id
/// is looked up, and anyone but the person at a terminal is a tool, which reads no note tagged
/// `no-ai`.
pub fn resolve(data: &Path, id: Option<&str>, terminal: bool) -> Asker {
    let id = id.filter(|id| !id.is_empty());
    if !floors_enabled() {
        return match (id, terminal) {
            (None, true) => Asker::Person,
            _ => Asker::Model,
        };
    }
    let Some(id) = id else {
        return if terminal {
            Asker::Person
        } else {
            Asker::Unknown
        };
    };
    let row = Store::open(data)
        .and_then(|store| store.caller(id))
        .ok()
        .flatten();
    judge(row, running_on)
}

/// `row` as a caller, unless it is revoked or presented from a config folder other than the one
/// it was connected on, where `seen` can tell.
fn judge(row: Option<CallerRow>, seen: impl Fn(&str) -> Option<PathBuf>) -> Asker {
    let Some(row) = row.filter(|row| !row.revoked) else {
        return Asker::Unknown;
    };
    if let (Some(recorded), Some(now)) = (&row.config_dir, seen(&row.tool)) {
        let same = match (normalise(Path::new(recorded)), normalise(&now)) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        };
        if !same {
            return Asker::Unknown;
        }
    }
    Asker::Tool(Caller {
        tier: row.tier,
        provider: row.provider,
        person: row.person,
    })
}

/// Says on stderr when `id`, the caller a staged hook or listener carries, names no one live
/// (revoked, or never minted here): what it does reads as no one in particular. Silent with no id.
pub fn say_if_unknown(data: &Path, id: Option<&str>, what: &str) {
    let Some(id) = id.filter(|id| !id.is_empty()) else {
        return;
    };
    if matches!(resolve(data, Some(id), false), Asker::Unknown) {
        eprintln!(
            "brain: the caller this {what} was staged with is not a caller brain knows, so it reads only what is open; run `brain connect` for this tool again"
        );
    }
}

/// A word a provider or a person can be named by: it ends up in floor files and folder names.
pub fn name(what: &str, word: &str) -> anyhow::Result<()> {
    let ok = (1..=64).contains(&word.len())
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    anyhow::ensure!(
        ok,
        "{what} {word:?} is not a word of letters, digits, `-`, `_` and `.` up to 64 long"
    );
    Ok(())
}

/// The refusal of what only the person at a terminal may do, said before anything is read for it.
pub fn need_terminal(terminal: bool) -> anyhow::Result<()> {
    anyhow::ensure!(
        terminal,
        "this changes who may read your notes, so it asks you at a terminal: run it yourself in one"
    );
    Ok(())
}

/// What the person is asked to allow, and how the prompt reads what they type back.
pub fn confirm(
    terminal: bool,
    input: &mut impl BufRead,
    out: &mut impl Write,
    shows: &str,
    label: &str,
) -> anyhow::Result<()> {
    need_terminal(terminal)?;
    writeln!(out, "{}", plain(shows))?;
    write!(
        out,
        "Type `yes {label}` to allow it; anything else cancels: "
    )?;
    out.flush()?;
    let mut line = String::new();
    if input.read_line(&mut line).context("reading the answer")? == 0 {
        bail!("no answer, so nothing was changed");
    }
    anyhow::ensure!(
        line.trim() == format!("yes {label}"),
        "not confirmed, so nothing was changed"
    );
    Ok(())
}

/// The three folders every tool's sessions are read from by default, under `home`.
fn default_roots(home: &Path) -> Vec<String> {
    DEFAULT_ROOTS
        .iter()
        .filter_map(|rel| normalise(&home.join(rel)))
        .collect()
}

/// `--sessions` as brain keeps it: the folder it names from here, or `none`. A `~` brain would
/// have to guess at is refused.
fn stated_root(sessions: &str) -> anyhow::Result<String> {
    if sessions == "none" {
        return Ok(sessions.to_string());
    }
    anyhow::ensure!(
        !sessions.starts_with('~'),
        "--sessions {sessions}: a ~ the shell did not expand names no folder; write the path out"
    );
    let root = std::path::absolute(sessions)
        .with_context(|| format!("--sessions {sessions}: not a folder brain can compare"))?;
    Ok(root.display().to_string())
}

/// A seat above `consumer` keeps its words out of the places a consumer tool reads: it is connected
/// with a session root of its own, or `none` when it keeps none, and never on a default one.
/// `tool_sessions` is where the tool itself keeps sessions, which is the default root for a tool
/// run in its home. Returns the root to keep for the seat.
pub fn check_sessions(
    tier: Tier,
    sessions: Option<&str>,
    tool_sessions: Option<&Path>,
    home: &Path,
) -> anyhow::Result<Option<String>> {
    let sessions = sessions.map(stated_root).transpose()?;
    if tier == Tier::Consumer {
        return Ok(sessions);
    }
    let Some(stated) = sessions.as_deref() else {
        bail!(
            "a seat above consumer is connected with a session root of its own: add --sessions <folder>, or --sessions none when it keeps none"
        );
    };
    if stated == "none" {
        return Ok(sessions);
    }
    let defaults = default_roots(home);
    let root = normalise(Path::new(stated))
        .with_context(|| format!("--sessions {stated}: not a folder brain can compare"))?;
    for default in &defaults {
        anyhow::ensure!(
            !within(&root, default) && !within(default, &root),
            "--sessions {stated} is one of the default places every tool's sessions are read from; give the seat a root of its own"
        );
    }
    if let Some(own) = tool_sessions.and_then(normalise) {
        anyhow::ensure!(
            !defaults.contains(&own),
            "this tool keeps its sessions in {own}, one of the default places every tool's sessions are read from; connect it on a config folder of its own"
        );
    }
    Ok(sessions)
}

/// Mints a caller into `store` and returns its id, with the live ids it will replace: a connect on
/// a config folder again is the same seat, and they are revoked once the tool carries the new id.
pub fn mint(
    store: &Store,
    new: &NewCaller<'_>,
    now: &str,
) -> anyhow::Result<(String, Vec<String>)> {
    name("provider", new.provider)?;
    if let Some(person) = new.person {
        name("person", person)?;
    }
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no randomness for an id: {e}"))?;
    let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let replaced = store.mint_caller(&id, new, now)?;
    Ok((id, replaced))
}

/// `brain callers`: every caller, by digest, never by id.
pub fn list(dirs: &Dirs) -> anyhow::Result<String> {
    let store = Store::open(&dirs.data)?;
    let rows = store.callers()?;
    if rows.is_empty() {
        return Ok("no tool is connected as a caller".into());
    }
    let lines: Vec<String> = rows
        .iter()
        .map(|r| {
            format!(
                "{}  {}  {}  person {}  config {}  sessions {}  {}{}",
                digest(&r.id),
                r.provider,
                r.tier.as_str(),
                r.person.as_deref().unwrap_or("any"),
                r.config_dir.as_deref().unwrap_or("-"),
                r.sessions_root.as_deref().unwrap_or("-"),
                r.created.get(..10).unwrap_or(&r.created),
                if r.revoked { "  revoked" } else { "" },
            )
        })
        .collect();
    Ok(lines.join("\n"))
}

/// Revokes the live callers pinned on the config folder `config`, and takes their staged folders
/// away: the tool it was for is no longer connected. A brain not set up has none.
pub fn revoke_seat(dirs: &Dirs, config: &Path) -> anyhow::Result<()> {
    if !floors_enabled() {
        return Ok(());
    }
    let store = match Store::open(&dirs.data) {
        Ok(store) => store,
        Err(e) if e.is::<Updating>() => return Ok(()),
        Err(e) => return Err(e),
    };
    for row in store.callers()? {
        if !row.revoked && row.sits_on(config) {
            store.revoke_caller(&row.id)?;
            crate::plugin::unstage(dirs, &row.id);
        }
    }
    Ok(())
}

/// `brain callers revoke <digest>`: the caller whose digest starts with `which`. Lowering trust
/// asks nothing.
pub fn revoke(dirs: &Dirs, which: &str) -> anyhow::Result<String> {
    anyhow::ensure!(
        which.len() >= 6,
        "name a caller by at least six digits of its digest"
    );
    let store = Store::open(&dirs.data)?;
    let found: Vec<CallerRow> = store
        .callers()?
        .into_iter()
        .filter(|r| digest(&r.id).starts_with(which))
        .collect();
    match found.as_slice() {
        [] => bail!("no caller has a digest starting {which}; `brain callers` lists them"),
        [row] if row.revoked => Ok(format!("{} was revoked already", digest(&row.id))),
        [row] => {
            store.revoke_caller(&row.id)?;
            Ok(format!(
                "revoked {}; its hooks and listener are no one's from the next call",
                digest(&row.id)
            ))
        }
        _ => bail!("more than one caller starts {which}; give more of the digest"),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use brain_platform::fs::{Privacy, create_dir_private, write_atomic};

    use super::*;

    /// With no index and nothing floored a tool is shown what is there, but an archived copy may
    /// have left a floor since forgotten behind, and a name is taken only as the disk lists it.
    #[test]
    fn with_no_index_a_tool_is_shown_nothing_archived() {
        let home = tempfile::tempdir().unwrap();
        let (data, root) = (home.path().join("data"), home.path().join("vault"));
        create_dir_private(&root).unwrap();
        for rel in ["suppliers/roses.md", "_archive/retainers/fees.md"] {
            write_atomic(&root, Path::new(rel), b"words\n", Privacy::Normal).unwrap();
        }
        crate::usage::make(&data);
        let vault = Vault::open(&root).unwrap();
        let shows = |asker: &Asker, rel: &str| {
            let sight = Sight::of(&data, asker, &vault.root);
            assert!(sight.everything());
            sight.shows(&vault, Path::new(rel))
        };
        assert!(shows(&Asker::Unknown, "suppliers/roses.md"));
        assert!(!shows(&Asker::Unknown, "_archive/retainers/fees.md"));
        assert!(!shows(&Asker::Unknown, "suppliers/../suppliers/roses.md"));
        assert!(shows(&Asker::Person, "_archive/retainers/fees.md"));
    }

    fn row(config: Option<&str>, revoked: bool) -> CallerRow {
        CallerRow {
            id: "x".into(),
            provider: "anthropic".into(),
            tool: "claude-code".into(),
            tier: Tier::Commercial,
            person: None,
            config_dir: config.map(String::from),
            sessions_root: None,
            created: "2026-12-17T00:00:00Z".into(),
            revoked,
        }
    }

    #[test]
    fn a_revoked_or_missing_row_is_no_one() {
        assert!(matches!(judge(None, |_| None), Asker::Unknown));
        assert!(matches!(
            judge(Some(row(None, true)), |_| None),
            Asker::Unknown
        ));
        assert!(matches!(
            judge(Some(row(None, false)), |_| None),
            Asker::Tool(_)
        ));
    }

    #[test]
    fn a_config_folder_that_is_not_the_recorded_one_is_refused_where_it_can_be_seen() {
        let at = |seen: Option<&str>| {
            judge(Some(row(Some("/seats/a"), false)), |_| {
                seen.map(PathBuf::from)
            })
        };
        assert!(matches!(at(Some("/seats/a")), Asker::Tool(_)));
        assert!(matches!(at(Some("/seats/b")), Asker::Unknown));
        // Where the tool says nothing of its folder, brain cannot tell.
        assert!(matches!(at(None), Asker::Tool(_)));
    }

    #[test]
    fn the_prompt_takes_yes_and_the_label_together_and_only_at_a_terminal() {
        let ask = |terminal: bool, typed: &str| {
            confirm(
                terminal,
                &mut Cursor::new(typed),
                &mut Vec::new(),
                "shows",
                "retainers",
            )
        };
        assert!(ask(true, "yes retainers\n").is_ok());
        assert!(ask(true, "  yes retainers  \n").is_ok());
        for wrong in [
            "yes\n",
            "y\n",
            "yes retainer\n",
            "YES retainers\n",
            "yes  retainers x\n",
            "",
        ] {
            assert!(ask(true, wrong).is_err(), "{wrong:?}");
        }
        assert!(ask(false, "yes retainers\n").is_err());
    }

    #[test]
    fn a_seat_above_consumer_needs_its_own_session_root() {
        // Absolute as this system writes it, which on Windows takes a drive letter.
        let abs = |path: &str| std::path::absolute(path).unwrap();
        let home = abs("/home/riley");
        let own = abs("/home/riley/.claude-team/projects");
        let check = |tier, sessions, tool| check_sessions(tier, sessions, tool, &home);
        assert!(check(Tier::Consumer, None, None).is_ok());
        assert!(check(Tier::Commercial, None, None).is_err());
        assert!(check(Tier::Commercial, Some("none"), None).is_ok());
        assert!(check(Tier::Commercial, Some("/work/seat"), Some(&own)).is_ok());
        let defaults = [
            "/home/riley/.claude/projects",
            "/home/riley/.codex/sessions",
        ]
        .map(|d| (d, abs(d)));
        for (default, own) in &defaults {
            assert!(
                check(Tier::Commercial, Some(default), None).is_err(),
                "{default}"
            );
            assert!(check(Tier::Owner, Some("/work/seat"), Some(own)).is_err());
        }
        // A folder holding a default root takes it in too.
        assert!(check(Tier::Commercial, Some("/home/riley/.claude"), None).is_err());
    }

    #[test]
    fn a_name_is_a_plain_word() {
        assert!(name("provider", "anthropic").is_ok());
        assert!(name("person", "a-name_2.b").is_ok());
        for bad in ["", "a b", "a/b", "\"x", &"x".repeat(65)] {
            assert!(name("provider", bad).is_err(), "{bad:?}");
        }
    }
}
