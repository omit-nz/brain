//! `brain floor set` and `brain floor accept`: the only ways a folder's floor is written,
//! accepted or forgotten, and what `brain status` says where the two have come apart. Both commands ask the
//! person at a terminal, who types `yes` and the folder, and neither is an MCP tool: a model that
//! can write a vault file can write a floor file, and a file alone never opens a folder. What is
//! recorded is the floor that was on the screen, never a file read again after the answer. Each
//! takes a memory index folder the person named too, which is outside the vault.

use std::ffi::OsStr;
use std::io::{BufRead, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, bail};
use brain::brief::{floored_in_vault, in_vault};
use brain_index::floors::Drift;
use brain_index::store::Store;
use brain_index::{Index, outside_floor_file};
use brain_note::Vault;
use brain_note::floor::{self, FILE, Floor, Tier, floors_enabled};
use brain_note::norm::{normalise, within};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, is_folder, is_link, write_atomic};

use crate::callers::{self, name};
use crate::config::Config;
use crate::mcp::quote;

/// What the person asked of a floor.
pub struct Set {
    pub tier: Tier,
    pub providers: Option<Vec<String>>,
    pub people: Option<Vec<String>>,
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

/// A folder a floor is set on: one of the vault, by the name the vault gives it, or a memory
/// index folder the vault's floors do not reach, whose text brain shows a model.
enum Place {
    Vault(String),
    Memory(PathBuf),
}

impl Place {
    /// `folder` as the person typed it: one of the memory index folders they named, given whole,
    /// else a folder of the vault. A memory index the vault's floors reach is the vault's folder.
    fn of(vault: &Vault, indexes: &[PathBuf], folder: &str) -> anyhow::Result<Place> {
        let named = normalise(&vault.root.join(folder));
        let there = || indexes.iter().filter(|i| is_folder(i));
        let listed = there()
            .find(|i| i.as_path() == Path::new(folder))
            // However it is spelled, as its record is kept.
            .or_else(|| there().find(|i| named.is_some() && normalise(i) == named));
        let inside = match listed {
            Some(index) => match floored_in_vault(&vault.root, index) {
                Some(rel) => vault.root.join(rel),
                None => return Ok(Place::Memory(index.clone())),
            },
            None => PathBuf::from(folder),
        };
        relative(vault, &inside.to_string_lossy()).map(Place::Vault)
    }

    fn dir(&self, vault: &Vault) -> PathBuf {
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

/// Writes the floor file of the vault folder `rel`, unless it holds one already. What is written is
/// the strictest of `wish` and what was accepted for the folder, so a deleted file never comes back
/// looser than either. Returns what was written, which `accept_given` takes.
pub fn give(index: &Index, vault: &Vault, rel: &str, wish: Floor) -> anyhow::Result<Option<Floor>> {
    let file = Path::new(rel).join(FILE);
    if std::fs::symlink_metadata(vault.root.join(&file)).is_ok() {
        return Ok(None);
    }
    let accepted = index.accepted_floor(rel)?.unwrap_or_default();
    write_given(vault, rel, &floor::strictest(&accepted, &wish)).map(Some)
}

/// Writes the floor file brain gave the vault folder `rel` again, as the strictest of what it says
/// and `wish`. Any other file is the person's, whatever it says, and is left: one they set, one
/// never accepted, and one changed in any way since brain wrote it. Returns what was written,
/// which `accept_given` takes.
pub fn tighten(
    index: &Index,
    vault: &Vault,
    rel: &str,
    wish: &Floor,
) -> anyhow::Result<Option<Floor>> {
    let Some(given) = index.given_floor(rel)? else {
        return Ok(None);
    };
    let file = vault.root.join(rel).join(FILE);
    let wrote = file_text(&given)?;
    if is_link(&file) || !std::fs::read_to_string(&file).is_ok_and(|text| text == wrote) {
        return Ok(None);
    }
    write_given(vault, rel, &floor::strictest(&given, wish)).map(Some)
}

/// Writes `floor` as the floor file of the vault folder `rel`, under an id of its own, so no
/// other folder's record changes with it.
fn write_given(vault: &Vault, rel: &str, floor: &Floor) -> anyhow::Result<Floor> {
    let file = Path::new(rel).join(FILE);
    let floor = Floor {
        id: Some(uuid::Uuid::now_v7().to_string()),
        ..floor.clone()
    };
    write_atomic(
        &vault.root,
        &file,
        file_text(&floor)?.as_bytes(),
        Privacy::Normal,
    )
    .with_context(|| format!("writing {}", vault.root.join(&file).display()))?;
    Ok(floor)
}

/// The vault, the index that keeps its floors and the memory index folders, all found before
/// anything is asked or written.
fn kept(dirs: &Dirs) -> anyhow::Result<(Vault, Index, Vec<PathBuf>)> {
    let config = Config::load(dirs)?;
    let vault = Vault::open(&config.vault)?;
    let index = Index::open_as_owner(&dirs.data)?;
    index.check(&config.vault)?;
    Ok((vault, index, config.session.indexes))
}

/// Says where a folder above, or a later change to the file, holds `place` tighter than `asked`,
/// the floor just accepted for it. Returns whether it does.
fn tighter(
    index: &Index,
    vault: &Vault,
    place: &Place,
    asked: &Floor,
    out: &mut impl Write,
) -> anyhow::Result<bool> {
    let rel = match place {
        Place::Vault(rel) => PathBuf::from(rel),
        // The vault's floors hold over an index in it, whichever record is its own.
        Place::Memory(folder) => match in_vault(&vault.root, folder) {
            Some(rel) => rel,
            None => return Ok(false),
        },
    };
    let here = normalise(&rel).unwrap_or_default();
    let force = index
        .floors_in_force()?
        .iter()
        .filter(|f| within(&here, &normalise(Path::new(&f.folder)).unwrap_or_default()))
        .fold(asked.clone(), |all, f| floor::strictest(&all, &f.floor));
    if summary(&force) == summary(asked) {
        return Ok(false);
    }
    writeln!(
        out,
        "{} asks for {}, but {} is in force: a floor above it is stricter, or its file changed since.",
        label(&place.name()),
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
    terminal: bool,
    input: &mut impl BufRead,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    callers::need_terminal(terminal)?;
    let (vault, index, indexes) = kept(dirs)?;
    let place = Place::of(&vault, &indexes, folder)?;
    let rel = place.name();
    let accepted = match &place {
        Place::Vault(rel) => index.accepted_floor(rel)?,
        Place::Memory(folder) => Store::open(&dirs.data)?.accepted_outside_floor(folder)?,
    };
    let mut wanted = Floor {
        tier: Some(wish.tier),
        providers: wish.providers.clone(),
        people: wish.people.clone(),
        // Read as `accept` reads it: a file it would refuse names no id.
        id: outside_floor_file(&place.dir(&vault))
            .ok()
            .and_then(|there| there.id),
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
    let copies = match &place {
        Place::Vault(rel) => index.held_elsewhere(rel, &known)?,
        Place::Memory(folder) => index.held_elsewhere_outside(folder, &known)?,
    };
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
    let (root, file) = match &place {
        Place::Vault(rel) => (vault.root.as_path(), Path::new(rel).join(FILE)),
        Place::Memory(folder) => (folder.as_path(), PathBuf::from(FILE)),
    };
    write_atomic(root, &file, text.as_bytes(), Privacy::Normal)
        .with_context(|| format!("writing {}", root.join(&file).display()))?;
    match &place {
        Place::Vault(rel) => index.accept_floor(&vault, rel, &wanted)?,
        Place::Memory(folder) => index.accept_outside_floor(folder, &wanted)?,
    }
    if !tighter(&index, &vault, &place, &wanted, out)? {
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
    let (vault, index, indexes) = kept(dirs)?;
    if let Some(rel) = gone(&index, &vault, folder)? {
        return forget(&index, &rel, terminal, input, out);
    }
    let place = Place::of(&vault, &indexes, folder)?;
    let rel = place.name();
    let file = place.dir(&vault).join(FILE);
    anyhow::ensure!(!is_link(&file), "the floor file there is a link");
    let shown = match &place {
        Place::Vault(rel) => index.floor_file(&vault, rel)?,
        Place::Memory(folder) => outside_floor_file(folder)?,
    };
    plain_words(&shown)?;
    if let Some(id) = &shown.id {
        index.see_copies(&vault, id)?;
    }
    let accepted = match &place {
        Place::Vault(rel) => {
            // Refused before the person is asked, not after.
            index.refuse_shared_id(rel, &shown)?;
            index.accepted_floor(rel)?
        }
        Place::Memory(folder) => {
            index.refuse_shared_id_outside(folder, &shown)?;
            Store::open(&dirs.data)?.accepted_outside_floor(folder)?
        }
    };
    callers::confirm(
        terminal,
        input,
        out,
        &describe(&rel, accepted.as_ref(), Some(&shown)),
        label(&rel),
    )?;
    match &place {
        // A yes to the floor brain gave, as it gave it, leaves it one brain may tighten.
        Place::Vault(rel) if index.given_floor(rel)?.as_ref() == Some(&shown) => {
            index.accept_given(&vault, rel, &shown)?
        }
        Place::Vault(rel) => index.accept_floor(&vault, rel, &shown)?,
        Place::Memory(folder) => index.accept_outside_floor(folder, &shown)?,
    }
    writeln!(out, "the floor of {} is accepted.", label(&rel))?;
    tighter(&index, &vault, &place, &shown, out)?;
    Ok(())
}

/// A folder as a word of a command a person may paste: quoted where a shell would read it as more
/// than a name. cmd.exe passes single quotes through, so Windows gets double ones, but for a name
/// PowerShell would expand or end inside them: that one keeps PowerShell's literal single quotes.
/// None for a name no one quoting holds in both shells.
fn word(folder: &str, windows: bool) -> Option<String> {
    // A leading dash would make it a flag.
    let dashed = folder.starts_with('-').then(|| format!("./{folder}"));
    let folder = dashed.as_deref().unwrap_or(folder);
    let plain = folder
        .chars()
        .all(|c| c.is_alphanumeric() || "-_./".contains(c));
    // PowerShell expands these inside double quotes, or ends them there.
    let single = folder.contains(['$', '`', '"', '\u{201C}', '\u{201D}', '\u{201E}']);
    // cmd.exe acts on & and ^ inside single quotes, and on % inside any.
    if windows && (folder.contains('%') || single && folder.contains(['&', '^'])) {
        return None;
    }
    Some(if plain {
        folder.to_string()
    } else if !windows {
        quote(folder)
    } else if single {
        // Doubled, as PowerShell takes a single quote, typographic ones included.
        let doubled = |c| matches!(c, '\'' | '\u{2018}'..='\u{201B}');
        let held: String = folder
            .chars()
            .flat_map(|c| std::iter::repeat_n(c, if doubled(c) { 2 } else { 1 }))
            .collect();
        format!("'{held}'")
    } else {
        // A backslash before the closing quote would make the quote part of the word.
        let trailing = folder.len() - folder.trim_end_matches('\\').len();
        format!("\"{folder}{}\"", "\\".repeat(trailing))
    })
}

/// What `brain status` says of one drifted folder to the person. `takes` is whether `accept` would
/// take its file.
fn line(folder: &str, how: Drift, takes: bool, windows: bool) -> String {
    // A folder's name is a tool's to choose, so it is never a line of its own.
    let folder = folder.replace(char::is_control, " ");
    let name = label(&folder);
    let arg = word(name, windows);
    let offer = |verb: &str, flags: &str| match &arg {
        Some(arg) => format!("`brain floor {verb} {arg}{flags}`"),
        None => format!("brain floor {verb}{flags} with the folder typed by you"),
    };
    let differs = format!("floor of {name} differs from the one you accepted");
    let unaccepted = format!("floor of {name} is not one you accepted, so it reads as owner only");
    let accept = offer("accept", "");
    let again = offer("set", " --min-tier <tier>");
    match how {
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
    }
}

/// Each folder whose floor is not the one the person accepted, in the vault or a memory index
/// outside it: its name, how it differs, and whether `accept` would take its file, which it does
/// not for one with no id of its own.
fn drifted(
    index: &Index,
    data: &Path,
    vault: &Path,
    indexes: &[PathBuf],
) -> anyhow::Result<Vec<(String, Drift, bool)>> {
    // The others hold no file to accept.
    let accepts = |how| matches!(how, Drift::Unaccepted | Drift::Changed);
    let mut out = Vec::new();
    for (folder, how) in index.floor_drift()? {
        let takes = accepts(how)
            && index
                .accept_takes(&folder)?
                .is_some_and(|floor| plain_words(&floor).is_ok());
        out.push((folder, how, takes));
    }
    if !floors_enabled() {
        return Ok(out);
    }
    let store = Store::open(data)?;
    // One that is not there, or is a link, is not shown to a model, so it closes nothing.
    let outside = |f: &&PathBuf| is_folder(f) && floored_in_vault(vault, f).is_none();
    for folder in indexes.iter().filter(outside) {
        let how = match normalise(folder) {
            Some(_) => store.outside_floor(folder)?.1,
            // A path brain cannot compare has no record to read, and is shown to no caller.
            None => Some(Drift::Unreadable),
        };
        let Some(how) = how else { continue };
        // Only a file brain reads is one `accept` takes, and it refuses what this refuses.
        let takes = accepts(how)
            && outside_floor_file(folder).is_ok_and(|floor| {
                plain_words(&floor).is_ok()
                    && index.refuse_shared_id_outside(folder, &floor).is_ok()
            });
        out.push((folder.display().to_string(), how, takes));
    }
    Ok(out)
}

/// What `brain status` says of floors that are not what the person accepted: which, and the
/// command that settles it, to the person; to anyone else only how many.
pub fn status_lines(
    index: &Index,
    data: &Path,
    vault: &Path,
    indexes: &[PathBuf],
    person: bool,
) -> anyhow::Result<Vec<String>> {
    let drift = drifted(index, data, vault, indexes)?;
    if drift.is_empty() {
        return Ok(Vec::new());
    }
    if !person {
        return Ok(vec![format!(
            "folder floors not as you accepted them: {}; `brain status` at your terminal names them",
            drift.len()
        )]);
    }
    let windows = std::env::consts::FAMILY == "windows";
    Ok(drift
        .into_iter()
        .map(|(folder, how, takes)| line(&folder, how, takes, windows))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::{Drift, line, word};

    #[test]
    fn the_offered_memory_command_is_quoted_for_the_shell() {
        for windows in [false, true] {
            assert_eq!(
                word("suppliers/memory-2", windows).as_deref(),
                Some("suppliers/memory-2"),
                "{windows}"
            );
        }
        // cmd.exe passes single quotes through, so Windows gets double ones.
        for (folder, windows) in [
            (
                r"C:\Users\Riley Poe\memory",
                r#""C:\Users\Riley Poe\memory""#,
            ),
            (r"C:\O'Brien & co\memory", r#""C:\O'Brien & co\memory""#),
            // A backslash before the closing quote would make the quote part of the path.
            (r"C:\memory\", r#""C:\memory\\""#),
            // PowerShell expands these inside double quotes, so they keep the single ones.
            (r"C:\a$(calc)\memory", r"'C:\a$(calc)\memory'"),
            ("a`b", "'a`b'"),
            ("a\u{201C};calc", "'a\u{201C};calc'"),
            ("a\u{201D};calc", "'a\u{201D};calc'"),
            ("a\u{201E};calc", "'a\u{201E};calc'"),
            ("a\";calc", "'a\";calc'"),
            ("o'$x\u{2019}", "'o''$x\u{2019}\u{2019}'"),
        ] {
            assert_eq!(word(folder, true).as_deref(), Some(windows));
        }
        // cmd.exe runs what follows the & inside single quotes, and PowerShell expands the $ inside
        // double ones, so a name that holds both kinds is typed by the person, never pasted.
        // It expands %PATH% inside double quotes too.
        for folder in [
            "suppliers/a$&calc&",
            "a`&calc",
            "a$^b",
            "a`%PATH%",
            "suppliers/a%PATH%",
            "suppliers/a\u{201C}&calc&",
            "a\u{201D}&calc",
            "a\u{201E}^b",
            "a\"&calc",
        ] {
            for (how, takes) in [
                (Drift::Unaccepted, true),
                (Drift::Unaccepted, false),
                (Drift::Changed, true),
                (Drift::Changed, false),
                (Drift::Removed, false),
                (Drift::Unreadable, false),
                (Drift::Gone, false),
            ] {
                let told = line(folder, how, takes, true);
                assert!(
                    !told.contains("`brain") && !told.contains(&format!("'{folder}'")),
                    "a command to paste: {told}"
                );
                assert!(told.contains("with the folder typed by you"), "{told}");
            }
            // One quoting holds it in a POSIX shell, so there the command is offered.
            let told = line(folder, Drift::Unaccepted, true, false);
            assert!(
                told.contains(&format!("`brain floor accept '{folder}'`")),
                "{told}"
            );
        }
        // A leading dash would be read as a flag.
        for windows in [false, true] {
            assert_eq!(
                word("-retainers", windows).as_deref(),
                Some("./-retainers"),
                "{windows}"
            );
        }
        assert_eq!(word("-a b", false).as_deref(), Some("'./-a b'"));
        assert_eq!(word("-a b", true).as_deref(), Some("\"./-a b\""));
        assert_eq!(
            word("o'brien & co", false).as_deref(),
            Some(r"'o'\''brien & co'")
        );
    }
}
