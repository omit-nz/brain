//! `brain floor set` and `brain floor accept`: the only ways a folder's floor is written or
//! accepted. Both ask the person at a terminal, who types `yes` and the folder, and neither is an
//! MCP tool: a model that can write a vault file can write a floor file, and a file alone never
//! opens a folder.

use std::io::{BufRead, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, bail};
use brain_index::Index;
use brain_index::store::Store;
use brain_note::Vault;
use brain_note::floor::{self, FILE, Floor, Tier};
use brain_note::norm::normalise;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, is_link, write_atomic};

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

    fn at(&self, vault: &Vault) -> PathBuf {
        match self {
            Place::Vault(rel) => vault.root.join(rel),
            Place::Memory(folder) => folder.clone(),
        }
    }

    /// The folder as `describe` shows it: empty for the vault itself.
    fn name(&self) -> String {
        match self {
            Place::Vault(rel) => rel.clone(),
            Place::Memory(folder) => folder.display().to_string(),
        }
    }

    /// What the person types back: the folder, `.` for the vault itself.
    fn label(&self) -> String {
        match self {
            Place::Vault(rel) => label(rel).to_string(),
            Place::Memory(folder) => folder.display().to_string(),
        }
    }

    fn accepted(&self, dirs: &Dirs, config: &Config, vault: &Vault) -> anyhow::Result<()> {
        match self {
            Place::Vault(rel) => accepted(dirs, config, vault, rel),
            Place::Memory(folder) => Store::open(&dirs.data)?.accept_outside_floor(folder),
        }
    }
}

/// `folder` as the vault names it: `/` separators, empty for the vault itself. A path in the
/// vault may be given whole.
fn relative(vault: &Vault, folder: &str) -> anyhow::Result<String> {
    let given = Path::new(folder);
    let rel = given.strip_prefix(&vault.root).unwrap_or(given);
    let mut parts = Vec::new();
    for part in rel.components() {
        match part {
            Component::Normal(p) => parts.push(p.to_string_lossy().into_owned()),
            Component::CurDir => {}
            _ => bail!("{folder}: name a folder inside your notes"),
        }
    }
    let rel = parts.join("/");
    let at = vault.root.join(&rel);
    anyhow::ensure!(
        at.is_dir() && !is_link(&at),
        "{folder} is not a folder inside your notes"
    );
    Ok(rel)
}

fn describe(rel: &str, floor: &Floor) -> String {
    let list = |l: &Option<Vec<String>>| match l {
        None => "any".to_string(),
        Some(l) if l.is_empty() => "no one".to_string(),
        Some(l) => l.join(", "),
    };
    format!(
        "Folder:    {}\nFloor:     {}\nProviders: {}\nPeople:    {}",
        if rel.is_empty() {
            "(all your notes)"
        } else {
            rel
        },
        floor.tier.map_or("open", Tier::as_str),
        list(&floor.providers),
        list(&floor.people),
    )
}

/// The label the person types back: the folder, or `.` for the vault itself.
fn label(rel: &str) -> &str {
    if rel.is_empty() { "." } else { rel }
}

fn file_text(id: &str, wish: &Set) -> anyhow::Result<String> {
    let mut table = toml::Table::new();
    table.insert("id".into(), id.into());
    table.insert("min_tier".into(), wish.tier.as_str().into());
    for (key, list) in [("providers", &wish.providers), ("people", &wish.people)] {
        if let Some(list) = list {
            for word in list {
                name(key, word)?;
            }
            table.insert(key.into(), list.clone().into());
        }
    }
    Ok(toml::to_string(&table)?)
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
    let config = Config::load(dirs)?;
    let vault = Vault::open(&config.vault)?;
    let place = Place::of(&config, &vault, folder)?;
    let at = place.at(&vault);
    let id = match std::fs::read_to_string(at.join(FILE))
        .ok()
        .and_then(|text| floor::parse(&text).ok())
        .and_then(|held| held.id)
    {
        Some(id) => id,
        None => uuid::Uuid::now_v7().to_string(),
    };
    let text = file_text(&id, wish)?;
    let wanted = Floor {
        tier: Some(wish.tier),
        providers: wish.providers.clone(),
        people: wish.people.clone(),
        id: None,
    };
    let shown = place.label();
    callers::confirm(
        terminal,
        input,
        out,
        &describe(&place.name(), &wanted),
        &shown,
    )?;
    write_atomic(&at, Path::new(FILE), text.as_bytes(), Privacy::Normal)
        .with_context(|| format!("writing {}", at.join(FILE).display()))?;
    place.accepted(dirs, &config, &vault)?;
    writeln!(out, "{shown} is now {} and above.", wish.tier.as_str())?;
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
    for (key, list) in [("providers", &wish.providers), ("people", &wish.people)] {
        for word in list.iter().flatten() {
            name(key, word)?;
        }
    }
    callers::confirm(terminal, input, out, &describe(folder, &wanted), folder)?;
    Store::open(&dirs.data)?.set_outside_floor(at, &wanted)?;
    writeln!(
        out,
        "what is read from or held in {folder} is now {} and above.",
        wish.tier.as_str()
    )?;
    Ok(())
}

/// `brain floor accept <folder>`: keeps the floor the folder's file holds, as it stands.
pub fn accept(
    dirs: &Dirs,
    folder: &str,
    terminal: bool,
    input: &mut impl BufRead,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    let config = Config::load(dirs)?;
    let vault = Vault::open(&config.vault)?;
    let place = Place::of(&config, &vault, folder)?;
    let at = place.at(&vault);
    anyhow::ensure!(!is_link(&at.join(FILE)), "the floor file there is a link");
    let text = std::fs::read_to_string(at.join(FILE)).context("no floor file there")?;
    let held = floor::parse(&text)?;
    let shown = place.label();
    callers::confirm(
        terminal,
        input,
        out,
        &describe(&place.name(), &held),
        &shown,
    )?;
    place.accepted(dirs, &config, &vault)?;
    writeln!(out, "the floor of {shown} is accepted.")?;
    Ok(())
}

/// Gives the folder `rel` of the vault the floor `wish` as a floor file, unless it holds one
/// already: a file there is the person's, whatever it says, and is left as it is. Whether this
/// wrote one. It is not accepted: `accepted` does that, and only for a floor that is stricter than
/// the open folder it replaces.
pub fn give(vault: &Vault, rel: &str, wish: &Set) -> anyhow::Result<bool> {
    let at = vault.root.join(rel);
    if std::fs::symlink_metadata(at.join(FILE)).is_ok() {
        return Ok(false);
    }
    let text = file_text(&uuid::Uuid::now_v7().to_string(), wish)?;
    write_atomic(
        &vault.root,
        &Path::new(rel).join(FILE),
        text.as_bytes(),
        Privacy::Normal,
    )
    .with_context(|| format!("writing {}", at.join(FILE).display()))?;
    Ok(true)
}

pub fn accepted(dirs: &Dirs, config: &Config, vault: &Vault, rel: &str) -> anyhow::Result<()> {
    let index = Index::open(&dirs.data)?;
    index.check(&config.vault)?;
    index.accept_floor(vault, rel)
}
