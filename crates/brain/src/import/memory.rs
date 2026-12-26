//! Claude Code auto-memory: `<projects>/*/memory/*.md`, each a small note with `name`,
//! `description` and a `type` either at the top or under `metadata`.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use brain_index::Index;
use brain_index::sessions::project_under;
use brain_index::store::Store;
use brain_note::floor::{Floor, floors_enabled, no_lower, strictest};
use brain_note::memory_trim::{Facts, Group, is_memory};
use brain_note::{
    Frontmatter, Kind, MAX_NOTE_BYTES, Skip, Split, Value, Vault, WITHHELD, holds_secret,
    is_withheld, kept_from_ai, rel_key, text_of,
};
use brain_platform::dirs::Dirs;
use brain_platform::fs::is_link;

use super::{
    NO_AI, Source, Written,
    follow::{project_behind, source_of},
};
use crate::floor_cmd;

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
    // Both as the disk has them, since `from` may be written from the folder brain is run in.
    let from = from.canonicalize().ok()?;
    let mut parts = target.strip_prefix(from).ok()?.components();
    let project = parts.next()?.as_os_str().to_str()?.to_string();
    (parts.next()?.as_os_str() == "memory").then(|| (project, parts.as_path().to_path_buf()))
}

/// `all` once the folder under the notes of each project holds the floor the person put on its
/// memory: the one on its memory index, and for a renamed project the one its old copies are
/// under. It is written and accepted before a copy is, so no copy of a floored memory is open. A
/// project whose folder cannot hold it is named in `skipped`, and in `held` since nothing of it
/// was judged, and none of its memory is copied.
pub(super) fn hold(
    dirs: &Dirs,
    vault: &Vault,
    followed: &Path,
    mut all: Vec<Source>,
    skipped: &mut Vec<(String, Skip)>,
    held: &mut HashSet<String>,
) -> anyhow::Result<Vec<Source>> {
    if !floors_enabled() {
        return Ok(all);
    }
    let copies = &vault.layout.memory;
    let mut wanted = floors_of_memories(dirs, vault, followed, &all)?;
    let renames: Vec<(&str, String)> = skipped
        .iter()
        .filter(|(_, why)| matches!(why, Skip::Link))
        .filter_map(|(key, _)| Some((key.strip_prefix("memory/")?, project_behind(followed, key)?)))
        .collect();
    if wanted.values().all(Floor::is_open) && renames.is_empty() {
        return Ok(all);
    }
    let index = Index::open_as_owner(&dirs.data)?;
    index.check(&vault.root)?;
    for (old, new) in renames {
        let before = index.floor_of(&rel_key(&copies.join(old)))?;
        let floor = wanted.entry(new).or_default();
        *floor = strictest(floor, &before);
    }
    let mut held_back = Vec::new();
    for (project, floor) in wanted {
        let folder = copies.join(&project);
        if let Err(e) = hold_one(&index, vault, &rel_key(&folder), floor) {
            let why = format!("not copied, under a floor: {e:#}");
            let key = format!("memory/{project}");
            held.insert(key.clone());
            skipped.push((key, Skip::Unreadable(why)));
            held_back.push(folder);
        }
    }
    all.retain(|s| {
        !s.memory
            || !held_back
                .iter()
                .any(|folder| s.dst_rel.parent() == Some(folder))
    });
    Ok(all)
}

/// The floor on the memory of each project whose memories are read in `all` and each brain holds copies of.
fn floors_of_memories(
    dirs: &Dirs,
    vault: &Vault,
    followed: &Path,
    all: &[Source],
) -> anyhow::Result<BTreeMap<String, Floor>> {
    let store = Store::open(&dirs.data)?;
    let read = all
        .iter()
        .filter(|s| s.memory)
        .filter_map(|s| s.dst_rel.parent()?.file_name())
        .map(|name| name.to_owned());
    let held = fs::read_dir(vault.root.join(&vault.layout.memory))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name());
    read.chain(held)
        .filter_map(|name| name.into_string().ok())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|name| {
            // The store reads a path through its links, so however the person listed the folder.
            let (floor, _) = store.outside_floor(&followed.join(&name).join("memory"))?;
            Ok((name, floor))
        })
        .collect()
}

/// The floor the person accepted over the vault folder `rel`, on it and on each folder above. It is
/// the least a later pass leaves in force, where a floor file changed by hand reads as owner only
/// until one sees it.
fn accepted_over(index: &Index, rel: &str) -> anyhow::Result<Floor> {
    Path::new(rel)
        .ancestors()
        .try_fold(Floor::open(), |floor, folder| {
            let accepted = index.accepted_floor(&rel_key(folder))?;
            Ok(strictest(&floor, &accepted.unwrap_or_default()))
        })
}

/// Gives the vault folder `rel` the floor `wanted`, or tightens the one brain gave it before,
/// unless it is held that high already.
fn hold_one(index: &Index, vault: &Vault, rel: &str, wanted: Floor) -> anyhow::Result<()> {
    if !no_lower(&accepted_over(index, rel)?, &wanted) {
        let written = match floor_cmd::give(index, vault, rel, wanted.clone())? {
            None => floor_cmd::tighten(index, vault, rel, &wanted)?,
            given => given,
        };
        if let Some(written) = written {
            index.accept_given(vault, rel, &written)?;
        }
    }
    anyhow::ensure!(
        no_lower(&accepted_over(index, rel)?, &wanted),
        "{rel} holds a floor lower than its memory's; set it with `brain floor set {rel}`"
    );
    Ok(())
}

/// Every memory file to import, in a stable order. A project or memory folder that is a link is
/// skipped as one, so a tree reached twice is read once. A project under a `left_out` folder is
/// not read. With `held`, a memory file passed over is in it too when it says `no-ai` or may, as
/// `held_unread_or_tagged` judges it.
pub fn sources(
    root: &Path,
    dst_folder: &Path,
    left_out: &[PathBuf],
    skipped: &mut Vec<(String, Skip)>,
    mut held: Option<&mut HashSet<String>>,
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
        // A project passed over whole is not read, so any memory in it may say `no-ai`: its
        // name and its count are the person's.
        let mut pass_over = |why: Skip| {
            let key = format!("memory/{name}");
            if let Some(held) = held.as_deref_mut() {
                held.insert(key.clone());
            }
            skipped.push((key, why));
        };
        if let Some(folder) = left_out_by(&from, &name, &dir, left_out) {
            pass_over(Skip::LeftOut(folder.clone()));
            continue;
        }
        if is_link(&project) || is_link(&dir) {
            pass_over(Skip::Link);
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
                pass_over(Skip::Unreadable(e.to_string()));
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
            let mut skip = |why: Skip| {
                if let Some(held) = held.as_deref_mut()
                    && held_unread_or_tagged(&file, &why)
                {
                    held.insert(key.clone());
                }
                skipped.push((key.clone(), why));
            };
            if is_link(&file) {
                skip(
                    left_out_by(&from, &name, &file, left_out)
                        .map_or(Skip::Link, |folder| Skip::LeftOut(folder.clone())),
                );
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
                Ok(Err(why)) => skip(why),
                Err(e) => skip(Skip::Unreadable(e.to_string())),
            }
        }
    }
    Ok(out)
}

/// Whether a source file passed over as `why` may say `no-ai`. One under a folder the person left
/// out is never read, nor is a link followed, nor is one read that could not be or that is larger
/// than a note may be: each is held. Any other is read for the tag.
pub(super) fn held_unread_or_tagged(file: &Path, why: &Skip) -> bool {
    match why {
        Skip::LeftOut(_) | Skip::Link | Skip::Unreadable(_) | Skip::TooLarge(_) => true,
        _ => brain_index::file_tagged(file),
    }
}

/// Whether a project under `root` holds a memory file, by names alone, of those whose name and
/// memory folder `may` passes.
pub fn any(root: &Path, may: impl Fn(&Path, &Path) -> bool) -> bool {
    let listed = |dir: &Path| fs::read_dir(dir).into_iter().flatten().flatten();
    listed(root).any(|project| {
        let memory = project.path().join("memory");
        listed(&memory).any(|file| is_memory(&file.file_name().to_string_lossy()))
            && may(Path::new(&project.file_name()), &memory)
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

/// Whether the memory says `no-ai`, or may: its copy, or the stub in its place, says it too.
pub(super) fn tagged(s: &Source) -> bool {
    kept_from_ai(&Split::parse(&s.raw))
}

/// Whether `copy` is what brain writes for the memory's key, or its lack: the memory's words
/// while they hold no credential, and a stub naming where the memory is while they do.
pub(super) fn fits_its_key(s: &Source, copy: &str) -> bool {
    if holds_secret(&s.raw) {
        is_withheld(copy) && copy.contains(&named(s))
    } else {
        !is_withheld(copy)
    }
}

/// `copy` with the `tags: no-ai` line the memory asks for, and nothing else of it changed, as
/// dates a confirm wrote: for a copy that fits its key and lacks only the tag. None when its
/// frontmatter cannot take the line, or already has tags.
pub(super) fn with_tag(s: &Source, copy: &str) -> Option<String> {
    if !tagged(s) || !fits_its_key(s, copy) {
        return None;
    }
    let mut split = Split::parse(copy);
    let fm = split.fm.as_mut().ok()?.as_mut()?;
    if fm.get(NO_AI.0).is_some() || fm.set(NO_AI.0, NO_AI.1).is_err() {
        return None;
    }
    Some(split.render())
}

/// The memory as a brain note: a new block with its id, title, kind, private visibility and
/// owner, and `no-ai` when the memory says it, then its description, or its name, as the first
/// body line. A memory that holds a credential is not copied: a stub says so, in no words of the
/// memory's own.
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
    // The block is new, so a tag the memory's own frontmatter held is written into it.
    fields.extend(tagged(s).then_some(NO_AI));
    render(id, &fields, &body)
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
    let title = one_line(&stem(s));
    let mut fields = vec![
        ("title", title.as_str()),
        ("kind", Kind::Knowledge.as_str()),
        ("visibility", "private"),
        ("owner", w.me),
        WITHHELD,
    ];
    // It names the memory's file, so it says what the memory says.
    fields.extend(tagged(s).then_some(NO_AI));
    render(id, &fields, &body)
}

fn render(id: &str, fields: &[(&str, &str)], body: &str) -> anyhow::Result<String> {
    let unsafe_value = |k: &str| anyhow::anyhow!("{k} cannot hold a line break");
    let mut out = Frontmatter::new_with("id", id, "\n").map_err(|_| unsafe_value("id"))?;
    for (k, v) in fields {
        out.set(k, v).map_err(|_| unsafe_value(k))?;
    }
    brain_note::mark_title(&mut out).map_err(|_| unsafe_value("title"))?;
    Ok(Split {
        bom: false,
        fm: Ok(Some(out)),
        body,
    }
    .render())
}
