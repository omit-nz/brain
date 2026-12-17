//! Claude Code auto-memory: `<projects>/*/memory/*.md`, each a small note with `name`,
//! `description` and a `type` either at the top or under `metadata`.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::ensure;
use brain_index::Index;
use brain_index::sessions::project_under;
use brain_index::store::{Store, Updating};
use brain_note::floor::{Floor, Tier, no_lower, strictest};
use brain_note::memory_trim::{Facts, Group, is_memory};
use brain_note::{
    Frontmatter, Kind, MAX_NOTE_BYTES, Skip, Split, Value, Vault, WITHHELD, holds_secret, rel_key,
    text_of,
};
use brain_platform::dirs::Dirs;
use brain_platform::fs::is_link;

use crate::config::Config;
use crate::floor_cmd::{self, Set};

use super::{Source, Written, follow::source_of};

/// The folder in `left_out` that leaves out what is at `path` in the project `name`: by the
/// project's own name, or by the project's under `from` that `path` is a link into.
pub fn left_out_by<'a>(
    from: &Path,
    name: &str,
    path: &Path,
    left_out: &'a [PathBuf],
) -> Option<&'a PathBuf> {
    let behind = leads_into(from, path);
    left_out.iter().find(|folder| {
        project_under(name, folder)
            || behind
                .as_ref()
                .is_some_and(|(project, _)| project_under(project, folder))
    })
}

/// The project under `from` whose memory `path` leads into, and what is left of the way there.
pub(super) fn leads_into(from: &Path, path: &Path) -> Option<(String, PathBuf)> {
    let target = path.canonicalize().ok()?;
    let mut parts = target.strip_prefix(from).ok()?.components();
    let project = parts.next()?.as_os_str().to_str()?.to_string();
    (parts.next()?.as_os_str() == "memory").then(|| (project, parts.as_path().to_path_buf()))
}

/// The projects under `root` that hold a memory folder, by name.
pub fn project_names(root: &Path) -> Vec<String> {
    let listed = fs::read_dir(root).into_iter().flatten().flatten();
    listed
        .filter(|project| project.path().join("memory").is_dir())
        .map(|project| project.file_name().to_string_lossy().into_owned())
        .collect()
}

/// Gives the folder under the notes of each of `projects` whose code folder carries a floor
/// (`brain floor set --code`) the same floor, written and accepted, before a copy of its memory is
/// written: auto-memory of client work never lands in the open `working-memory/`. The projects
/// whose folder could not hold the floor are named with why, and none of their memory is to be
/// copied.
pub fn hold(
    dirs: &Dirs,
    vault: &Vault,
    projects: &[String],
) -> anyhow::Result<Vec<(String, anyhow::Error)>> {
    let code = match Store::open(&dirs.data) {
        Ok(store) => store.outside_accepted()?,
        // Nothing is made yet, so no floor is recorded.
        Err(e) if e.is::<Updating>() => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut failed = Vec::new();
    for name in projects {
        let wanted = code
            .iter()
            .filter(|(folder, _)| project_under(name, Path::new(folder)))
            .fold(Floor::open(), |all, (_, floor)| strictest(&all, floor));
        if wanted.is_open() {
            continue;
        }
        if let Err(e) = hold_one(dirs, vault, name, &wanted) {
            failed.push((name.clone(), e));
        }
    }
    Ok(failed)
}

fn hold_one(dirs: &Dirs, vault: &Vault, name: &str, wanted: &Floor) -> anyhow::Result<()> {
    let config = Config::load(dirs)?;
    let rel = rel_key(&vault.layout.memory.join(name));
    let wish = Set {
        tier: wanted.tier.unwrap_or(Tier::Owner),
        providers: wanted.providers.clone(),
        people: wanted.people.clone(),
    };
    // A floor file already there is the person's and is left as it is; only one brain wrote is
    // accepted here, never one a model may have.
    if let Some(written) = floor_cmd::give(vault, &rel, &wish)? {
        floor_cmd::accepted(dirs, &config, vault, &rel, &written)?;
    }
    let index = Index::open(&dirs.data)?;
    index.check(&config.vault)?;
    ensure!(
        no_lower(&index.floor_of(&rel)?, wanted),
        "its folder {rel} holds a floor lower than its code folder's"
    );
    Ok(())
}

/// Every memory file to import, in a stable order. A project or memory folder that is a link is
/// skipped as one, so a tree reached twice is read once. A project under a `left_out` folder is
/// not read.
pub fn sources(
    root: &Path,
    dst_folder: &Path,
    left_out: &[PathBuf],
    skipped: &mut Vec<(String, Skip)>,
) -> anyhow::Result<Vec<Source>> {
    let mut out = Vec::new();
    let from = root.canonicalize()?;
    let mut projects: Vec<PathBuf> = fs::read_dir(root)?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    projects.sort();
    for project in projects {
        let name = project
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let dir = project.join("memory");
        if let Some(folder) = left_out_by(&from, &name, &dir, left_out) {
            skipped.push((format!("memory/{name}"), Skip::LeftOut(folder.clone())));
            continue;
        }
        if is_link(&project) || is_link(&dir) {
            skipped.push((format!("memory/{name}"), Skip::Link));
            continue;
        }
        if !dir.is_dir() {
            continue;
        }
        // One project that cannot be listed is named and passed over, never the end of the run.
        let listed: std::io::Result<Vec<PathBuf>> =
            fs::read_dir(&dir).and_then(|d| d.map(|e| e.map(|e| e.path())).collect());
        let mut files = match listed {
            Ok(files) => files,
            Err(e) => {
                skipped.push((format!("memory/{name}"), Skip::Unreadable(e.to_string())));
                continue;
            }
        };
        files.sort();
        for file in files {
            let fname = file
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if !is_memory(&fname) || file.is_dir() {
                continue;
            }
            let key = format!("memory/{name}/{fname}");
            if is_link(&file) {
                let why = left_out_by(&from, &name, &file, left_out)
                    .map_or(Skip::Link, |folder| Skip::LeftOut(folder.clone()));
                skipped.push((key, why));
                continue;
            }
            let mut modified = None;
            let read = fs::metadata(&file).and_then(|m| {
                modified = m.modified().ok();
                if m.len() > MAX_NOTE_BYTES {
                    Ok(Err(Skip::TooLarge(m.len())))
                } else {
                    fs::read(&file).map(|b| String::from_utf8(b).map_err(|_| Skip::NotUtf8))
                }
            });
            match read {
                Ok(Ok(raw)) => out.push(Source {
                    key,
                    src_rel: dst_folder.join(&name).join(&fname),
                    dst_rel: dst_folder.join(&name).join(&fname),
                    raw,
                    memory: true,
                    from: Some(from.clone()),
                    modified,
                }),
                Ok(Err(why)) => skipped.push((key, why)),
                Err(e) => skipped.push((key, Skip::Unreadable(e.to_string()))),
            }
        }
    }
    Ok(out)
}

/// Whether a project under `root` holds a memory file, by names alone.
pub fn any(root: &Path) -> bool {
    let listed = |dir: &Path| fs::read_dir(dir).into_iter().flatten().flatten();
    listed(root).any(|project| {
        listed(&project.path().join("memory"))
            .any(|file| is_memory(&file.file_name().to_string_lossy()))
    })
}

fn kind_of(t: &str) -> Kind {
    match t.trim() {
        "feedback" => Kind::Rule,
        "project" => Kind::History,
        _ => Kind::Knowledge,
    }
}

/// What a memory says under `key`, at the top or under `metadata`.
fn said(fm: &Frontmatter, key: &str) -> Option<String> {
    text(fm.get(key)).or_else(|| text(fm.get_path(&["metadata", key])))
}

/// What the index trim asks of a memory file: its kind, by its `type` and without one by the
/// start of its name, its own day, and whether it says its line stays.
pub fn trim_facts(raw: &str, name: &str) -> Facts {
    let split = Split::parse(raw);
    let fm = split.fm.as_ref().ok().and_then(Option::as_ref);
    let kind = fm.and_then(|f| said(f, "type"));
    let kind = kind
        .as_deref()
        .unwrap_or_else(|| name.split(['_', '-']).next().unwrap_or_default());
    Facts {
        group: Group::parse(kind),
        day: modified(raw).and_then(|day| day.parse().ok()),
        pinned: fm
            .and_then(|f| said(f, "pinned"))
            .is_some_and(|p| p == "true"),
    }
}

fn text(v: Option<Value>) -> Option<String> {
    text_of(v)
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

/// The memory as a brain note: a new block with its id, title, kind, private visibility and
/// owner, then its description, or its name, as the first body line. A memory that holds a
/// credential is not copied: a stub says so, in no words of the memory's own.
pub fn to_note(s: &Source, id: &str, w: &Written<'_>) -> anyhow::Result<String> {
    if holds_secret(&s.raw) {
        return stub(s, id, w);
    }
    let split = Split::parse(&s.raw);
    let fm = split.fm.as_ref().ok().and_then(Option::as_ref);
    let get = |k: &str| fm.and_then(|f| text(f.get(k)));
    let kind = fm
        .and_then(|f| said(f, "type"))
        .map_or(Kind::Knowledge, |t| kind_of(&t));
    let title = get("name").unwrap_or_else(|| stem(s));
    // One line about the memory leads every copy, so its own first line is always the next: the
    // date reader counts on it.
    let head = fm
        .and_then(|f| f.words("description"))
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| title.clone());
    // With frontmatter that never closes, the body is the whole file.
    let own = split.body.trim_start_matches(['\n', '\r']);
    let body = format!("{head}\n\n{own}");
    let changed = modified(&s.raw);
    let mut fields = vec![
        ("title", title.as_str()),
        ("kind", kind.as_str()),
        ("visibility", "private"),
        ("owner", w.me),
    ];
    fields.extend(changed.as_deref().map(|day| ("modified", day)));
    render(s, id, &fields, &body)
}

/// The day the memory says it was last changed: its own `modified`, or Claude Code's under
/// `metadata`. Never the file's time, which a copy or a checkout resets.
pub(super) fn modified(raw: &str) -> Option<String> {
    let split = Split::parse(raw);
    let fm = split.fm.as_ref().ok()?.as_ref()?;
    let said = said(fm, "modified")?;
    let day = said.get(..10)?;
    day.parse::<jiff::civil::Date>().ok()?;
    Some(day.to_string())
}

fn stem(s: &Source) -> String {
    s.dst_rel
        .file_stem()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// A file name may hold a line break, which a stub's words and frontmatter may not.
fn one_line(text: &str) -> String {
    text.replace(['\n', '\r'], " ")
}

/// The source file as a stub names it.
pub(super) fn named(s: &Source) -> String {
    let source = s.from.as_deref().map(|from| source_of(from, &s.key));
    one_line(&source.unwrap_or_default().display().to_string())
}

fn stub(s: &Source, id: &str, w: &Written<'_>) -> anyhow::Result<String> {
    let body = format!(
        "brain did not copy this memory: it looks like it holds a key or password.\n\n\
         Take it out of {} and brain copies the memory here. brain does not write over a note \
         you have written in: delete its `withheld` line to have it searched.\n",
        named(s)
    );
    render(
        s,
        id,
        &[
            ("title", &one_line(&stem(s))),
            ("kind", Kind::Knowledge.as_str()),
            ("visibility", "private"),
            ("owner", w.me),
            WITHHELD,
        ],
        &body,
    )
}

fn render(s: &Source, id: &str, fields: &[(&str, &str)], body: &str) -> anyhow::Result<String> {
    let unsafe_value = |k: &str| anyhow::anyhow!("{}: {k} cannot hold a line break", s.key);
    let mut out = Frontmatter::new_with("id", id, "\n").map_err(|_| unsafe_value("id"))?;
    for (k, v) in fields {
        out.set(k, v).map_err(|_| unsafe_value(k))?;
    }
    Ok(Split {
        bom: false,
        fm: Ok(Some(out)),
        body,
    }
    .render())
}
