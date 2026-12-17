//! `brain floor set` and `brain floor accept`: the only ways a folder's floor is written,
//! accepted or forgotten, and what `brain status` says where the two have come apart. Both commands ask the
//! person at a terminal, who types `yes` and the folder, and neither is an MCP tool: a model that
//! can write a vault file can write a floor file, and a file alone never opens a folder. What is
//! recorded is the floor that was on the screen, never a file read again after the answer.

use std::ffi::OsStr;
use std::io::{BufRead, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, bail};
use brain_index::Index;
use brain_index::floors::Drift;
use brain_index::store::Store;
use brain_note::Vault;
use brain_note::floor::{self, FILE, Floor, Tier};
use brain_note::norm::{normalise, within};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, is_folder, is_link, write_atomic};

use crate::callers::{self, name};
use crate::config::Config;

/// What the person asked of a floor.
pub struct Set {
    pub tier: Tier,
    pub providers: Option<Vec<String>>,
    pub people: Option<Vec<String>>,
}

/// A folder a floor is set on: one in the vault, or a memory index folder outside it, which brain
/// shows a model the text of.
enum Place {
    Vault(String),
    Memory(PathBuf),
}

impl Place {
    /// `folder` as the person typed it: a folder of the vault, or one of the memory index folders
    /// they named, given whole.
    fn of(config: &Config, vault: &Vault, folder: &str) -> anyhow::Result<Place> {
        let given = normalise(Path::new(folder));
        let memory = config
            .session
            .indexes
            .iter()
            .find(|index| given.is_some() && normalise(index) == given);
        match memory {
            Some(index) if index.is_dir() && !is_link(index) => Ok(Place::Memory(index.clone())),
            _ => relative(vault, folder).map(Place::Vault),
        }
    }
}

/// The name `part` has in `dir`: as typed where the disk spells it so, else the one it folds to,
/// which only a disk that ignores case answers to.
fn spelled_on_disk(dir: &Path, part: &OsStr) -> Option<String> {
    let asked = part.to_str()?;
    std::fs::symlink_metadata(dir.join(asked)).ok()?;
    let names: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    let folded = |n: &str| normalise(Path::new(n));
    names
        .iter()
        .find(|n| *n == asked)
        .or_else(|| names.iter().find(|n| folded(n) == folded(asked)))
        .cloned()
}

/// `folder` as the vault names it and the disk spells it: `/` separators, empty for the vault
/// itself. A path in the vault may be given whole. No part of it is a link: brain indexes nothing
/// through one, so it writes and accepts nothing through one.
fn relative(vault: &Vault, folder: &str) -> anyhow::Result<String> {
    let given = Path::new(folder);
    let rel = given.strip_prefix(&vault.root).unwrap_or(given);
    let not_one = || format!("{folder} is not a folder inside your notes");
    let mut at = vault.root.clone();
    let mut parts = Vec::new();
    for part in rel.components() {
        match part {
            Component::Normal(p) => {
                let part = spelled_on_disk(&at, p).with_context(not_one)?;
                at.push(&part);
                anyhow::ensure!(
                    is_folder(&at) && !part.contains(char::is_control),
                    not_one()
                );
                parts.push(part);
            }
            Component::CurDir => {}
            _ => bail!("{folder}: name a folder inside your notes"),
        }
    }
    Ok(parts.join("/"))
}

/// The label the person types back: the folder, or `.` for the vault itself.
fn label(rel: &str) -> &str {
    if rel.is_empty() { "." } else { rel }
}

fn list(names: &[String]) -> String {
    if names.is_empty() {
        "no one".to_string()
    } else {
        names.join(", ")
    }
}

/// A floor in one line: its tier, and the lists where it has them.
fn summary(floor: &Floor) -> String {
    let mut line = format!("{} and above", floor.tier.map_or("open", Tier::as_str));
    for (key, names) in [("providers", &floor.providers), ("people", &floor.people)] {
        if let Some(names) = names {
            line.push_str(&format!("; {key} {}", list(names)));
        }
    }
    line
}

/// What the person is shown before they answer: the folder, what they accepted for it before, and
/// the floor a yes records, none for a folder that is gone.
fn describe(rel: &str, accepted: Option<&Floor>, floor: Option<&Floor>) -> String {
    let any = |names: &Option<Vec<String>>| names.as_deref().map_or("any".to_string(), list);
    let folder = if rel.is_empty() {
        "(all your notes)"
    } else {
        rel
    };
    let before = accepted.map_or("none yet".to_string(), summary);
    let after = floor.map_or(
        "none: the folder is gone, and a yes forgets what you accepted for it; names of notes deleted with it may be shown again".to_string(),
        |floor| {
            format!(
                "{}\nProviders: {}\nPeople:    {}",
                floor.tier.map_or("open", Tier::as_str),
                any(&floor.providers),
                any(&floor.people),
            )
        },
    );
    format!("Folder:    {folder}\nAccepted:  {before}\nFloor:     {after}")
}

/// The folder `asked` names, where it is gone and a floor accepted for it is still held.
fn gone(index: &Index, vault: &Vault, asked: &str) -> anyhow::Result<Option<String>> {
    let given = Path::new(asked);
    let asked = normalise(given.strip_prefix(&vault.root).unwrap_or(given));
    Ok(index
        .floor_drift()?
        .into_iter()
        .find(|(f, how)| *how == Drift::Gone && normalise(Path::new(f)) == asked)
        .map(|(f, _)| f))
}

/// `brain floor accept` of a folder that is gone: on a typed yes, its floor is forgotten.
fn forget(
    index: &Index,
    rel: &str,
    terminal: bool,
    input: &mut impl BufRead,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    // The name is the store's, from a folder a tool may have made, so it is never a line.
    let name = rel.replace(char::is_control, " ");
    // Refused before the person is asked, not after.
    index.may_forget(rel)?;
    let accepted = index.accepted_floor(rel)?;
    callers::confirm(
        terminal,
        input,
        out,
        &describe(&name, accepted.as_ref(), None),
        label(&name),
    )?;
    index.forget_floor(rel)?;
    writeln!(out, "the floor of {} is forgotten.", label(&name))?;
    Ok(())
}

/// Every name in a floor's lists is a plain word: the prompt prints them, and a line break in one
/// would pass for a line of brain's own.
fn plain_words(floor: &Floor) -> anyhow::Result<()> {
    for (key, names) in [("providers", &floor.providers), ("people", &floor.people)] {
        for word in names.iter().flatten() {
            name(key, word)?;
        }
    }
    Ok(())
}

fn file_text(floor: &Floor) -> anyhow::Result<String> {
    let mut table = toml::Table::new();
    table.insert("id".into(), floor.id.clone().context("an id")?.into());
    table.insert(
        "min_tier".into(),
        floor.tier.context("a tier")?.as_str().into(),
    );
    for (key, names) in [("providers", &floor.providers), ("people", &floor.people)] {
        if let Some(names) = names {
            table.insert(key.into(), names.clone().into());
        }
    }
    Ok(toml::to_string(&table)?)
}

/// The vault and the index that keeps its floors, both found before anything is asked or written.
fn kept(dirs: &Dirs) -> anyhow::Result<(Config, Vault, Index)> {
    let config = Config::load(dirs)?;
    let vault = Vault::open(&config.vault)?;
    let index = Index::open(&dirs.data)?;
    index.check(&config.vault)?;
    Ok((config, vault, index))
}

/// Says where a folder above, or a later change to the file, holds `rel` tighter than `asked`.
/// Returns whether it does.
fn tighter(index: &Index, rel: &str, asked: &Floor, out: &mut impl Write) -> anyhow::Result<bool> {
    let here = normalise(Path::new(rel)).unwrap_or_default();
    let force = index
        .floors_in_force()?
        .iter()
        .filter(|f| within(&here, &normalise(Path::new(&f.folder)).unwrap_or_default()))
        .fold(Floor::open(), |all, f| floor::strictest(&all, &f.floor));
    if summary(&force) == summary(asked) {
        return Ok(false);
    }
    writeln!(
        out,
        "{} asks for {}, but {} is in force: a floor above it is stricter, or its file changed since.",
        label(rel),
        summary(asked),
        summary(&force)
    )?;
    Ok(true)
}

/// `brain floor set <folder>`: shows the floor, asks, writes the file and accepts it, so the
/// floor holds before this returns.
pub fn set(
    dirs: &Dirs,
    folder: &str,
    wish: &Set,
    code: bool,
    terminal: bool,
    input: &mut impl BufRead,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    if code {
        return set_code(dirs, folder, wish, terminal, input, out);
    }
    callers::need_terminal(terminal)?;
    let (config, vault, index) = kept(dirs)?;
    let rel = match Place::of(&config, &vault, folder)? {
        Place::Vault(rel) => rel,
        Place::Memory(folder) => return set_memory(dirs, &folder, wish, input, out),
    };
    let accepted = index.accepted_floor(&rel)?;
    let mut wanted = Floor {
        tier: Some(wish.tier),
        providers: wish.providers.clone(),
        people: wish.people.clone(),
        id: floor::read(&vault.root.join(&rel)).id,
    };
    plain_words(&wanted)?;
    // The id this folder's floor was known by, which a copy of the folder holds too.
    let known = Floor {
        id: wanted
            .id
            .clone()
            .or_else(|| accepted.as_ref().and_then(|a| a.id.clone())),
        ..wanted.clone()
    };
    if let Some(id) = &known.id {
        index.see_copies(&vault, id)?;
    }
    let copies = index.held_elsewhere(&rel, &known)?;
    // The file's id stays, unless it has none or writing its record here would change the floor
    // of another folder that holds it.
    if wanted.id.is_none() || !copies.is_empty() {
        wanted.id = Some(uuid::Uuid::now_v7().to_string());
    }
    let text = file_text(&wanted)?;
    callers::confirm(
        terminal,
        input,
        out,
        &describe(&rel, accepted.as_ref(), Some(&wanted)),
        label(&rel),
    )?;
    let file = Path::new(&rel).join(FILE);
    write_atomic(&vault.root, &file, text.as_bytes(), Privacy::Normal)
        .with_context(|| format!("writing {}", vault.root.join(&file).display()))?;
    index.accept_floor(&vault, &rel, &wanted)?;
    if !tighter(&index, &rel, &wanted, out)? {
        writeln!(out, "{} is now {}.", label(&rel), summary(&wanted))?;
    }
    if !copies.is_empty() {
        let names: Vec<String> = copies
            .iter()
            .map(|c| label(c).replace(char::is_control, " "))
            .collect();
        writeln!(
            out,
            "copies of its floor file keep the floor they had: {}; `brain floor set <folder>` changes each.",
            names.join(", ")
        )?;
    }
    Ok(())
}

/// `brain floor set --code <folder>`: a folder whose sessions are held to a floor, which holds no
/// floor file of its own. It is somebody's repository, or the folder a tool keeps its sessions in,
/// and what is held to its floor is the sessions read from it or held in it, and the memory a
/// tool keeps for it. A folder of the notes is floored by `floor set` without `--code`, which
/// holds its notes and not the sessions held in it.
fn set_code(
    dirs: &Dirs,
    folder: &str,
    wish: &Set,
    terminal: bool,
    input: &mut impl BufRead,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    let at = Path::new(folder);
    anyhow::ensure!(
        at.is_dir() && !is_link(at),
        "{folder} is not a folder brain can set a floor on"
    );
    let wanted = Floor {
        tier: Some(wish.tier),
        providers: wish.providers.clone(),
        people: wish.people.clone(),
        id: None,
    };
    plain_words(&wanted)?;
    callers::confirm(
        terminal,
        input,
        out,
        &describe(folder, None, Some(&wanted)),
        folder,
    )?;
    Store::open(&dirs.data)?.set_outside_floor(at, &wanted)?;
    writeln!(
        out,
        "what is read from or held in {folder} is now {} and above.",
        wish.tier.as_str()
    )?;
    Ok(())
}

/// `floor set` on a memory index folder outside the vault: as on a folder of the notes, what is
/// recorded is the floor on the screen, and another folder's floor is not changed by it.
fn set_memory(
    dirs: &Dirs,
    folder: &Path,
    wish: &Set,
    input: &mut impl BufRead,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    let store = Store::open(&dirs.data)?;
    let mut wanted = Floor {
        tier: Some(wish.tier),
        providers: wish.providers.clone(),
        people: wish.people.clone(),
        id: floor::read(folder).id,
    };
    plain_words(&wanted)?;
    if wanted.id.is_none() || !store.outside_held_elsewhere(folder, &wanted)?.is_empty() {
        wanted.id = Some(uuid::Uuid::now_v7().to_string());
    }
    let text = file_text(&wanted)?;
    let shown = folder.display().to_string();
    let accepted = store.outside_record(folder)?;
    callers::confirm(
        true,
        input,
        out,
        &describe(&shown, accepted.as_ref(), Some(&wanted)),
        &shown,
    )?;
    write_atomic(folder, Path::new(FILE), text.as_bytes(), Privacy::Normal)
        .with_context(|| format!("writing {}", folder.join(FILE).display()))?;
    store.accept_outside_floor(folder, &wanted)?;
    writeln!(out, "{shown} is now {}.", summary(&wanted))?;
    Ok(())
}

/// `floor accept` on a memory index folder outside the vault.
fn accept_memory(
    dirs: &Dirs,
    folder: &Path,
    input: &mut impl BufRead,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    let file = folder.join(FILE);
    anyhow::ensure!(!is_link(&file), "the floor file there is a link");
    let text = std::fs::read_to_string(&file).context("no floor file there")?;
    let held = floor::parse(&text)?;
    plain_words(&held)?;
    let store = Store::open(&dirs.data)?;
    // Refused before the person is asked, not after.
    store.refuse_outside_shared_id(folder, &held)?;
    let shown = folder.display().to_string();
    let accepted = store.outside_record(folder)?;
    callers::confirm(
        true,
        input,
        out,
        &describe(&shown, accepted.as_ref(), Some(&held)),
        &shown,
    )?;
    store.accept_outside_floor(folder, &held)?;
    writeln!(out, "the floor of {shown} is accepted.")?;
    Ok(())
}

/// `brain floor accept <folder>`: keeps the floor the folder's file holds, as it stands; for a
/// folder that is gone, forgets the one accepted for it.
pub fn accept(
    dirs: &Dirs,
    folder: &str,
    terminal: bool,
    input: &mut impl BufRead,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    callers::need_terminal(terminal)?;
    let (config, vault, index) = kept(dirs)?;
    if let Some(rel) = gone(&index, &vault, folder)? {
        return forget(&index, &rel, terminal, input, out);
    }
    let rel = match Place::of(&config, &vault, folder)? {
        Place::Vault(rel) => rel,
        Place::Memory(folder) => return accept_memory(dirs, &folder, input, out),
    };
    let file = vault.root.join(&rel).join(FILE);
    anyhow::ensure!(!is_link(&file), "the floor file there is a link");
    let shown = index.floor_file(&vault, &rel)?;
    plain_words(&shown)?;
    if let Some(id) = &shown.id {
        index.see_copies(&vault, id)?;
    }
    let accepted = index.accepted_floor(&rel)?;
    // Refused before the person is asked, not after.
    index.refuse_shared_id(&rel, &shown)?;
    callers::confirm(
        terminal,
        input,
        out,
        &describe(&rel, accepted.as_ref(), Some(&shown)),
        label(&rel),
    )?;
    index.accept_floor(&vault, &rel, &shown)?;
    writeln!(out, "the floor of {} is accepted.", label(&rel))?;
    tighter(&index, &rel, &shown, out)?;
    Ok(())
}

/// Gives the folder `rel` of the vault the floor `wish` as a floor file, unless it holds one
/// already: a file there is the person's, whatever it says, and is left as it is. The floor this
/// wrote, which `accepted` takes: only for one stricter than the open folder it replaces.
pub fn give(vault: &Vault, rel: &str, wish: &Set) -> anyhow::Result<Option<Floor>> {
    let at = vault.root.join(rel);
    if std::fs::symlink_metadata(at.join(FILE)).is_ok() {
        return Ok(None);
    }
    let floor = Floor {
        tier: Some(wish.tier),
        providers: wish.providers.clone(),
        people: wish.people.clone(),
        id: Some(uuid::Uuid::now_v7().to_string()),
    };
    write_atomic(
        &vault.root,
        &Path::new(rel).join(FILE),
        file_text(&floor)?.as_bytes(),
        Privacy::Normal,
    )
    .with_context(|| format!("writing {}", at.join(FILE).display()))?;
    Ok(Some(floor))
}

/// Keeps `written`, the floor `give` wrote in `rel`, whatever the file says by now.
pub fn accepted(
    dirs: &Dirs,
    config: &Config,
    vault: &Vault,
    rel: &str,
    written: &Floor,
) -> anyhow::Result<()> {
    let index = Index::open(&dirs.data)?;
    index.check(&config.vault)?;
    index.accept_floor(vault, rel, written)
}

/// A folder as a word of a command a person may paste: quoted where a shell would read it as more
/// than a name.
fn word(folder: &str) -> String {
    let plain = folder
        .chars()
        .all(|c| c.is_alphanumeric() || "-_./".contains(c));
    if plain {
        folder.to_string()
    } else {
        format!("'{}'", folder.replace('\'', r"'\''"))
    }
}

/// What `brain status` says of floors that are not what the person accepted: which, and the
/// command that settles it, to the person; to anyone else only how many.
pub fn status_lines(index: &Index, person: bool) -> anyhow::Result<Vec<String>> {
    let drift = index.floor_drift()?;
    if drift.is_empty() {
        return Ok(Vec::new());
    }
    if !person {
        return Ok(vec![format!(
            "folder floors not as you accepted them: {}; `brain status` at your terminal names them",
            drift.len()
        )]);
    }
    drift
        .into_iter()
        .map(|(folder, how)| {
            // `accept` refuses a file with no id of its own, so `set` is offered for one.
            let takes = match how {
                Drift::Unaccepted | Drift::Changed => index.accept_takes(&folder)?,
                _ => false,
            };
            // A folder's name is a tool's to choose, so it is never a line of its own.
            let folder = folder.replace(char::is_control, " ");
            let (name, arg) = (label(&folder), word(label(&folder)));
            let differs = format!("floor of {name} differs from the one you accepted");
            let unaccepted =
                format!("floor of {name} is not one you accepted, so it reads as owner only");
            let accept = format!("`brain floor accept {arg}`");
            let again = format!("`brain floor set {arg} --min-tier <tier>`");
            Ok(match how {
                Drift::Unaccepted if takes => format!("{unaccepted}; {accept} accepts it"),
                Drift::Unaccepted => format!("{unaccepted}; {again} sets one"),
                Drift::Changed if takes => format!("{differs}; {accept} accepts it"),
                Drift::Changed => format!("{differs}; {again} replaces it"),
                Drift::Removed => format!(
                    "{differs}: its file is gone and the accepted floor holds; {again} writes it again"
                ),
                Drift::Unreadable => format!(
                    "{} cannot be read, so {name} is owner only; fix it, or run {again}",
                    Path::new(&folder).join(FILE).display()
                ),
                Drift::Gone => format!(
                    "{differs}: the folder is gone, and the floor holds for what was in it; {accept} forgets it"
                ),
            })
        })
        .collect()
}
