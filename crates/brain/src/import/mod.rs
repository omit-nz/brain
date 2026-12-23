//! Importing a learning-loop brain: its vault and its auto-memory, copied into the brain vault.
//! The source is only read. Every note comes across private unless it declares otherwise or sits
//! in a folder the person chose to share and learning-loop's own rules do not withhold it.
//! A ledger remembers what was copied, so a second import updates only what changed and never
//! overwrites a copy the person edited.

mod archived;
mod blocklist;
mod follow;
mod hashes;
mod memory;
pub mod provider;
mod report;
mod review;
mod vault;

use std::collections::{BTreeMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, bail};
use brain_index::store::{Store, Updating};
use brain_index::vaults::Recognised;
use brain_note::{Layout, Place, Skip, Split, Vault, kept_from_ai, mark, rel_key};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, Privacy, replace_unchanged, set_modified, write_atomic};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::out::terminal;
use crate::setup::resolved;

pub use archived::{Archive, archived_line};
pub use blocklist::Blocklist;
pub use follow::{Followed, sync};
use hashes::Hashes;
pub use memory::{any as any_memory, left_out_by, trim_facts};
pub use report::report;
pub use review::{Left, plan as plan_clearing, rewrite_one, wait_at_gate, write_over};

pub const LEDGER: &str = "import-ledger.json";
/// Held by whoever reads, changes and saves the ledger.
pub const LOCK: &str = "import.lock";

/// The line a copy brain writes a new frontmatter block for says when its source says `no-ai`, or
/// may: a tag the source held in its own block would otherwise not come across.
pub(crate) const NO_AI: (&str, &str) = ("tags", "no-ai");

/// `made`, which brain wrote from the note `from` by adding to its frontmatter, kept from models if
/// `from` is. Frontmatter put over a note that has none brain can read makes words of what was
/// doubt, so it then says `no-ai` itself. Tags already there are the person's and are not written
/// over: that is an error.
pub(crate) fn still_kept(from: &str, made: String) -> anyhow::Result<String> {
    if !kept_from_ai(&Split::parse(from)) || kept_from_ai(&Split::parse(&made)) {
        return Ok(made);
    }
    let mut split = Split::parse(&made);
    let set = match split.fm.as_mut() {
        Ok(Some(fm)) => fm.get(NO_AI.0).is_none() && fm.set(NO_AI.0, NO_AI.1).is_ok(),
        _ => false,
    };
    anyhow::ensure!(set, "its frontmatter cannot take the no-ai tag");
    Ok(split.render())
}

/// What an import could not do to the file it names. The file may say `no-ai`, so the name is
/// said to the person alone.
#[derive(Debug)]
pub struct AtFile(pub String);

impl std::fmt::Display for AtFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LedgerEntry {
    pub id: Option<String>,
    pub src_hash: String,
    #[serde(flatten)]
    pub copy: Hashes,
    /// The folder the source was found in, a memory import's projects folder or the vault imported
    /// from; unknown for a copy made before this was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<PathBuf>,
    /// Where the vault the copy is in was when this was recorded; a release that knows no vault
    /// ids compares this alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault: Option<PathBuf>,
    /// The id of that vault, once it has one on record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault_id: Option<String>,
    /// The source's path in the folder it was found in, which the copy's path in the vault is not
    /// under `--into`; unknown for a copy made before this was kept, and for a memory copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src_rel: Option<PathBuf>,
    /// The last pass did not find the source.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub missing: bool,
}

impl LedgerEntry {
    /// Whether this records a copy in `vault`; an entry that names no vault counts as this one.
    fn of(&self, vault: &VaultId) -> bool {
        vault.holds(self.vault_id.as_deref(), self.vault.as_deref())
    }

    /// Records the copy as in `vault`, where it is now.
    fn place(&mut self, vault: &VaultId) {
        self.vault = Some(vault.root.clone());
        if vault.id.is_some() {
            self.vault_id.clone_from(&vault.id);
        }
    }
}

/// The vault a record is matched against: its id in brain's record, where it is and where it was.
#[derive(Debug, Default)]
pub struct VaultId {
    id: Option<String>,
    root: PathBuf,
    was: Vec<PathBuf>,
}

impl VaultId {
    /// `vault` known by its place alone.
    pub fn at(vault: &Vault) -> VaultId {
        VaultId {
            root: vault.root.clone(),
            ..VaultId::default()
        }
    }

    /// `vault` as brain has it on record. Before there is a record, its mark alone names it.
    pub fn of(dirs: &Dirs, vault: &Vault) -> anyhow::Result<VaultId> {
        let mut of = VaultId::at(vault);
        let store = match Store::open(&dirs.data) {
            Err(e) if e.is::<Updating>() => None,
            store => Some(store?),
        };
        if let Some(store) = &store
            && let Some(id) = store.vault_here(&vault.root)?
        {
            for path in store.vault_paths(&id)? {
                let at = PathBuf::from(path);
                // A place another vault is at now is that vault's.
                if store
                    .vault_at(&at)?
                    .is_none_or(|(other, _)| other.to_string() == id)
                {
                    of.was.push(at);
                }
            }
            of.id = Some(id);
        } else if let Ok(Some(mark)) = mark::read(&vault.root) {
            // With a record, only a mark no vault on it holds: another's is a copy's.
            of.id = match &store {
                None => Some(mark.id),
                Some(store) => match store.recognise(&vault.root)? {
                    Recognised::New { id } => id,
                    _ => None,
                },
            }
            .map(|id| id.to_string());
        }
        Ok(of)
    }

    /// Whether a record naming the vault `id`, or only the place `at`, is of this one.
    fn holds(&self, id: Option<&str>, at: Option<&Path>) -> bool {
        match id {
            Some(id) => self.id.as_deref() == Some(id),
            None => at
                .is_none_or(|at| self.was.iter().any(|was| was == at) || resolved(at) == self.root),
        }
    }
}

/// Brings every record of a copy in `vault` to its id and the place it is at now, and says how
/// many it changed. For a writer that has passed over the vault, holding the import lock.
pub fn rekey(dirs: &Dirs, vault: &Vault) -> anyhow::Result<usize> {
    let of = VaultId::of(dirs, vault)?;
    let mut ledger = Ledger::load(dirs)?;
    let mut in_ledger = 0;
    for entry in ledger.0.values_mut() {
        if entry.vault.is_some() && entry.of(&of) {
            let before = (entry.vault.clone(), entry.vault_id.clone());
            entry.place(&of);
            in_ledger += usize::from(before != (entry.vault.clone(), entry.vault_id.clone()));
        }
    }
    if in_ledger > 0 {
        ledger.save(dirs)?;
    }
    let mut archive = Archive::load(dirs)?;
    let in_archive = archive.rekey(&of);
    if in_archive > 0 {
        archive.save(dirs)?;
    }
    Ok(in_ledger + in_archive)
}

/// `rekey` after a pass that may have found nothing else amiss. False while another command holds
/// the import lock, for the next pass to try.
pub fn rekey_if_free(dirs: &Dirs, vault: &Vault) -> bool {
    let done = Lock::try_acquire(&dirs.data.join(LOCK))
        .map_err(anyhow::Error::from)
        .and_then(|held| held.map(|_held| rekey(dirs, vault)).transpose());
    match done {
        Ok(done) => done.is_some(),
        Err(e) => {
            say_not_rekeyed(&e);
            true
        }
    }
}

/// A rekey that failed is said and no more: entries still match by their place.
pub fn say_not_rekeyed(e: &anyhow::Error) {
    let said = format!("the memory records keep their old vault path: {e:#}");
    eprintln!("{}", terminal(&said));
}

/// What each import copied, keyed by the source's key (`vault/<path>` or
/// `memory/<project>/<file>`).
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Ledger(BTreeMap<String, LedgerEntry>);

/// Whether any memory was ever copied into any vault: a record in the ledger, or in follow's
/// archive of the copies it moved out.
pub fn memory_was_copied(dirs: &Dirs) -> anyhow::Result<bool> {
    let recorded = Ledger::load(dirs)?
        .0
        .keys()
        .any(|key| key.starts_with("memory/"));
    Ok(recorded || !archived::Archive::load(dirs)?.is_empty())
}

impl Ledger {
    pub fn load(dirs: &Dirs) -> anyhow::Result<Ledger> {
        let path = dirs.data.join(LEDGER);
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                serde_json::from_str(&text).with_context(|| format!("reading {}", path.display()))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Ledger::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    /// What was recorded of `key`'s copy in `vault`; a copy in another vault is no record.
    fn current(&self, key: &str, vault: &VaultId) -> Option<&LedgerEntry> {
        self.0.get(key).filter(|e| e.of(vault))
    }

    /// The source of the copy at `path` in `vault`, when that file no longer reads as it did when
    /// copied. A source that is gone or cannot be read says nothing, and so does a copy whose
    /// source folder was never recorded.
    pub fn moved_on(&self, vault: &Vault, of: &VaultId, path: &str) -> Option<PathBuf> {
        let (entry, source) = match self.current(&format!("vault/{path}"), of) {
            Some(entry) => {
                let rel = entry.src_rel.as_deref().unwrap_or(Path::new(path));
                (entry, entry.from.as_ref()?.join(rel))
            }
            None => {
                let rest = vault.layout.in_memory(Path::new(path))?;
                let key = format!("memory/{}", rel_key(rest));
                let entry = self.current(&key, of)?;
                (entry, follow::source_of(entry.from.as_ref()?, &key))
            }
        };
        let now = std::fs::read(&source).ok()?;
        (hash(&now) != entry.src_hash).then_some(source)
    }

    /// How many copies still in `vault` are behind their source.
    pub fn behind(&self, vault: &Vault, of: &VaultId) -> usize {
        self.0
            .keys()
            .filter_map(|key| match key.split_once('/')? {
                ("vault", path) => Some(path.to_string()),
                ("memory", rest) => Some(rel_key(&vault.layout.memory.join(rest))),
                _ => None,
            })
            .filter(|path| {
                vault.root.join(path).is_file() && self.moved_on(vault, of, path).is_some()
            })
            .count()
    }

    /// Whether a memory copy that is still there came from `folder`, or may have, in a project
    /// that is not under one of the `left_out` prefixes.
    fn holds_memory_of(
        &self,
        folder: &Path,
        vault: &Vault,
        of: &VaultId,
        left_out: &[String],
    ) -> bool {
        self.0.iter().any(|(key, e)| {
            key.starts_with("memory/")
                && !left_out.iter().any(|out| Path::new(key).starts_with(out))
                && e.of(of)
                && e.from.as_deref().is_none_or(|from| from == folder)
                && vault.root.join(follow::copy_of(vault, key)).is_file()
        })
    }

    /// The keys of the sources an import wrote the note `id` into `vault` from.
    fn keys_of<'a>(&'a self, vault: &'a VaultId, id: &'a str) -> impl Iterator<Item = &'a str> {
        self.0
            .iter()
            .filter(move |(_, e)| e.of(vault) && e.id.as_deref() == Some(id))
            .map(|(key, _)| key.as_str())
    }

    /// Records brain's rewrite of the copies in `vault` that read as `from`, and says whether
    /// any record changed.
    fn rewrite(&mut self, vault: &VaultId, from: &str, to: &str) -> bool {
        let mut changed = false;
        for entry in self.0.values_mut().filter(|e| e.of(vault)) {
            changed |= entry.copy.rewrite(from, to);
        }
        changed
    }

    /// Notes that the copy at `rel` in `vault` reads `now`, before brain rewrites it.
    fn reads(&mut self, vault: &Vault, of: &VaultId, rel: &Path, now: &str) {
        for (key, entry) in &mut self.0 {
            if entry.of(of) && copy_at(key, &vault.layout).as_deref() == Some(rel) {
                entry.copy.reads(now);
            }
        }
    }

    pub fn save(&self, dirs: &Dirs) -> anyhow::Result<()> {
        let text = serde_json::to_string_pretty(self)?;
        write_atomic(
            &dirs.data,
            Path::new(LEDGER),
            text.as_bytes(),
            Privacy::Private,
        )?;
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct ImportPlan {
    pub new: Vec<String>,
    pub updated: Vec<String>,
    pub unchanged: Vec<String>,
    pub conflicts: Vec<String>,
    pub skipped: Vec<(String, Skip)>,
    /// Where every source's copy goes, written this run or not.
    pub scope: HashSet<String>,
    /// The places above, of copies, whose source says `no-ai` or may: named and counted to the
    /// person alone.
    pub held: HashSet<String>,
    /// The same of the keys of `skipped`: apart, since a folder may be named as a key begins.
    pub held_skips: HashSet<String>,
}

/// A source to write, with the hash of its copy as classified (`None`: no copy yet).
type Todo = (Source, Option<String>);

/// One file the import reads and where its copy goes.
pub struct Source {
    key: String,
    /// The source's path in the folder it was found in.
    src_rel: PathBuf,
    dst_rel: PathBuf,
    raw: String,
    memory: bool,
    /// The memory folder it was found in.
    from: Option<PathBuf>,
    /// When the source was last changed; its copy says the same.
    modified: Option<SystemTime>,
}

/// What every copy is written with.
pub struct Written<'a> {
    pub me: &'a str,
    pub share: &'a [PathBuf],
    pub blocklist: Option<&'a Blocklist>,
    pub layout: &'a Layout,
    /// The vault folder `--into` puts vault notes in; empty for none.
    pub into: &'a Path,
}

impl<'a> Written<'a> {
    /// What a memory copy is written with: it is private, so no share rule applies.
    pub fn for_memory(me: &'a str, vault: &'a Vault) -> Written<'a> {
        Written {
            me,
            share: &[],
            blocklist: None,
            layout: &vault.layout,
            into: Path::new(""),
        }
    }

    /// Visibility for a note that declares none: the inbox and the private folder stay private
    /// whatever is shared, so a kept inbox note is not shared on the way out; then a learning-loop
    /// rule that withholds it wins, then a shared folder; everything else is private.
    fn visibility(&self, rel: &Path) -> &'static str {
        if self.layout.place(rel) != Place::Kept
            || self.blocklist.is_some_and(|b| b.withholds(&rel_key(rel)))
        {
            "private"
        } else if self.share.iter().any(|f| rel.starts_with(f)) {
            "shared"
        } else {
            "private"
        }
    }
}

fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The `--share` folders as vault paths, with `./` and a trailing `/` dropped. A folder is refused
/// when it is empty or the vault itself, absolute, climbs out with `..`, or is not a folder of the
/// source spelled exactly as it is there, since the match is exact and a near miss would
/// silently share nothing.
pub fn share_folders(src: &Vault, share: &[PathBuf]) -> anyhow::Result<Vec<PathBuf>> {
    share
        .iter()
        .map(|f| {
            let mut rel = PathBuf::new();
            for c in f.components() {
                match c {
                    Component::CurDir => {}
                    Component::Normal(name) => rel.push(name),
                    _ => bail!("--share {}: name a folder inside the vault", f.display()),
                }
            }
            if rel.as_os_str().is_empty() {
                bail!(
                    "--share {:?}: name a folder inside the vault",
                    f.display().to_string()
                );
            }
            let mut dir = src.root.clone();
            for name in rel.iter() {
                let found = std::fs::read_dir(&dir)
                    .with_context(|| format!("reading {}", dir.display()))?
                    .filter_map(Result::ok)
                    .any(|e| e.file_name() == name && e.file_type().is_ok_and(|t| t.is_dir()));
                if !found {
                    bail!(
                        "--share {}: {} has no folder {}",
                        f.display(),
                        src.root.display(),
                        rel_key(&rel)
                    );
                }
                dir.push(name);
            }
            Ok(rel)
        })
        .collect()
}

/// The `--into` folder as a vault path, with `./` dropped. Every component must be a plain name
/// that no walk or visibility rule reads: not hidden, not one of the vault's own folders.
pub fn into_folder(layout: &Layout, into: &Path) -> anyhow::Result<PathBuf> {
    let mut rel = PathBuf::new();
    for c in into.components() {
        match c {
            Component::CurDir => {}
            Component::Normal(name) => rel.push(name),
            _ => bail!("--into {}: name a folder inside the vault", into.display()),
        }
    }
    let reserved = [
        &layout.inbox,
        &layout.private,
        &layout.archive,
        &layout.memory,
    ]
    .into_iter()
    .flat_map(|p| p.iter().map(|c| c.to_string_lossy().into_owned()))
    .chain([
        brain_note::INBOX.to_string(),
        crate::room::ROOMS.to_string(),
    ])
    .collect::<Vec<_>>();
    for name in rel.iter().map(|c| c.to_string_lossy()) {
        let hidden = name.starts_with('.') || name.starts_with('_');
        if hidden || reserved.iter().any(|r| r.eq_ignore_ascii_case(&name)) {
            bail!(
                "--into {}: {name} is not a name for an import folder",
                into.display()
            );
        }
    }
    if rel.as_os_str().is_empty() {
        bail!(
            "--into {:?}: name a folder inside the vault",
            into.display().to_string()
        );
    }
    Ok(rel)
}

/// Refuses a source that is the brain vault or inside it, or holds it.
pub fn check_apart(src: &Vault, dst: &Vault) -> anyhow::Result<()> {
    if src.root.starts_with(&dst.root) || dst.root.starts_with(&src.root) {
        bail!(
            "{} and the brain vault {} overlap; import from a separate folder",
            src.root.display(),
            dst.root.display()
        );
    }
    Ok(())
}

fn sources(
    src: &Vault,
    memory: Option<&Path>,
    dst: &Vault,
    left_out: &[PathBuf],
    into: &Path,
    plan: &mut ImportPlan,
) -> anyhow::Result<Vec<Source>> {
    let mut out = vault::sources(src, into, &mut plan.skipped, &mut plan.held_skips);
    if let Some(root) = memory {
        out.extend(memory::sources(
            root,
            &dst.layout.memory,
            left_out,
            &mut plan.skipped,
            Some(&mut plan.held_skips),
        )?);
    }
    Ok(out)
}

/// The plan and the sources to write (new and updated). A copy is compared with the ledger's
/// record of what was written: new when there is none (and nothing at its path), updated when
/// only the source changed, a conflict when both changed or an unrecorded file sits at its path.
fn classify(
    src: &Vault,
    memory: Option<&Path>,
    dst: &Vault,
    of: &VaultId,
    ledger: &Ledger,
    left_out: &[PathBuf],
    into: &Path,
) -> anyhow::Result<(ImportPlan, Vec<Todo>)> {
    let mut plan = ImportPlan::default();
    let all = sources(src, memory, dst, left_out, into, &mut plan)?;
    let todo = classify_sources(all, dst, of, ledger, &mut plan);
    Ok((plan, todo))
}

fn classify_sources(
    all: Vec<Source>,
    dst: &Vault,
    of: &VaultId,
    ledger: &Ledger,
    plan: &mut ImportPlan,
) -> Vec<Todo> {
    let mut todo = Vec::new();
    let mut claimed = HashSet::new();
    for s in all {
        plan.scope.insert(rel_key(&s.dst_rel));
        if kept_from_ai(&Split::parse(&s.raw)) {
            plan.held.insert(rel_key(&s.dst_rel));
        }
        let src_hash = hash(s.raw.as_bytes());
        let dst_path = dst.root.join(&s.dst_rel);
        let copy = std::fs::read(&dst_path).ok();
        let dst_hash = copy.as_deref().map(hash);
        // The copy is as brain left it, so writing over it takes no words of the person's.
        let ours = |e: &LedgerEntry| dst_hash.as_deref().is_some_and(|now| e.copy.accepts(now));
        // A memory's copy holds its words only while they hold no credential, its stub names
        // where the memory is now, and either says `no-ai` when the memory does, whatever an
        // earlier release or rule left there.
        let untagged = || {
            s.memory
                && memory::tagged(&s)
                && copy.as_deref().is_some_and(|copy| {
                    !kept_from_ai(&Split::parse(&String::from_utf8_lossy(copy)))
                })
        };
        let misfit = || {
            untagged()
                || s.memory
                    && copy.as_deref().is_some_and(|copy| {
                        !memory::fits_its_key(&s, &String::from_utf8_lossy(copy))
                    })
        };
        // Vault notes come first, so a vault note under working-memory/ keeps its path and the
        // memory note meant for it is the conflict.
        let first = claimed.insert(s.dst_rel.clone());
        match ledger.current(&s.key, of) {
            _ if !first => plan.conflicts.push(rel_key(&s.dst_rel)),
            None if dst_hash.is_some() => plan.conflicts.push(rel_key(&s.dst_rel)),
            None => {
                plan.new.push(rel_key(&s.dst_rel));
                todo.push((s, dst_hash));
            }
            // A copy the person wrote in keeps their words, but one that lacks its memory's tag
            // is named to them, since it is not kept from a model.
            Some(e) if e.src_hash == src_hash && !ours(e) && untagged() => {
                plan.conflicts.push(rel_key(&s.dst_rel));
            }
            Some(e) if e.src_hash == src_hash && !(ours(e) && misfit()) => {
                plan.unchanged.push(rel_key(&s.dst_rel));
            }
            Some(e) if ours(e) => {
                plan.updated.push(rel_key(&s.dst_rel));
                todo.push((s, dst_hash));
            }
            Some(_) => plan.conflicts.push(rel_key(&s.dst_rel)),
        }
    }
    todo
}

pub fn plan(
    src: &Vault,
    memory: Option<&Path>,
    dst: &Vault,
    of: &VaultId,
    ledger: &Ledger,
    left_out: &[PathBuf],
    into: &Path,
) -> anyhow::Result<ImportPlan> {
    Ok(classify(src, memory, dst, of, ledger, left_out, into)?.0)
}

/// Classifies, then writes every new and updated copy, each with its id, and records it in the
/// ledger. Returns the plan and the keys written, whose hash the caller refreshes with
/// `settle` after its own reindex, which can still give a copy a new id when another note holds
/// its id.
#[allow(clippy::too_many_arguments)]
pub fn apply(
    dirs: &Dirs,
    src: &Vault,
    memory: Option<&Path>,
    dst: &Vault,
    of: &VaultId,
    ledger: &mut Ledger,
    w: &Written<'_>,
    left_out: &[PathBuf],
) -> anyhow::Result<(ImportPlan, Vec<String>)> {
    let mut plan = ImportPlan::default();
    let mut all = sources(src, memory, dst, left_out, w.into, &mut plan)?;
    if let Some(root) = memory {
        all = memory::hold(
            dirs,
            dst,
            root,
            all,
            &mut plan.skipped,
            &mut plan.held_skips,
        )?;
    }
    // A record from before the ledger kept where a source was found learns it here.
    for s in &all {
        let present = dst.root.join(&s.dst_rel).is_file();
        if let Some(entry) = ledger.0.get_mut(&s.key)
            && entry.of(of)
            && present
        {
            entry.from = entry.from.take().or_else(|| s.from.clone());
            entry.place(of);
        }
    }
    let todo = classify_sources(all, dst, of, ledger, &mut plan);
    let mut written = Vec::new();
    for (s, seen) in todo {
        write_one(&s, seen, None, dst, of, ledger, w)?;
        written.push(s.key);
    }
    Ok((plan, written))
}

/// Writes one source's copy and records it. `returning` is the id its copy had when it was
/// archived, for a source that has no record because of that.
fn write_one(
    s: &Source,
    seen: Option<String>,
    returning: Option<String>,
    dst: &Vault,
    of: &VaultId,
    ledger: &mut Ledger,
    w: &Written<'_>,
) -> anyhow::Result<()> {
    let prior = ledger
        .current(&s.key, of)
        .and_then(|e| e.id.clone())
        .or(returning);
    let named = || AtFile(format!("copying {}", s.key));
    // A copy of an unchanged memory that lacks only its tag gets the tag line and keeps the rest,
    // as dates a confirm wrote into it.
    let unchanged = ledger
        .current(&s.key, of)
        .is_some_and(|e| e.src_hash == hash(s.raw.as_bytes()));
    let retagged = || {
        let copy = std::fs::read_to_string(dst.root.join(&s.dst_rel)).ok()?;
        (seen.as_deref() == Some(hash(copy.as_bytes()).as_str()))
            .then(|| memory::with_tag(s, &copy))
            .flatten()
    };
    let (text, id) = if s.memory
        && unchanged
        && prior.is_some()
        && let Some(text) = retagged()
    {
        (text, prior)
    } else if s.memory {
        let id = prior.unwrap_or_else(|| uuid::Uuid::now_v7().to_string());
        (memory::to_note(s, &id, w).with_context(named)?, Some(id))
    } else {
        let text = vault::to_note(s, w, prior.as_deref()).with_context(named)?;
        let id = brain_note::Note::parse(&s.dst_rel, &text, brain_note::Place::Kept)
            .id
            .map(|u| u.to_string());
        (text, id)
    };
    // The copy as classified: absent, or the bytes the ledger recorded. A save made to it since
    // is left alone.
    replace_unchanged(
        &dst.root,
        &s.dst_rel,
        |now| now.map(hash) == seen,
        text.as_bytes(),
        Privacy::Normal,
    )
    .with_context(|| AtFile(format!("writing {}", rel_key(&s.dst_rel))))?;
    // Best effort: a copy that could not be stamped says it changed when brain wrote it.
    if let Some(at) = s.modified {
        let _ = set_modified(&dst.root, &s.dst_rel, at);
    }
    ledger.0.insert(
        s.key.clone(),
        LedgerEntry {
            id,
            src_hash: hash(s.raw.as_bytes()),
            copy: Hashes::of(hash(text.as_bytes())),
            from: s.from.clone(),
            vault: Some(of.root.clone()),
            vault_id: of.id.clone(),
            src_rel: (!s.memory).then(|| s.src_rel.clone()),
            missing: false,
        },
    );
    Ok(())
}

/// Where in the vault the copy a ledger key names is.
fn copy_at(key: &str, layout: &Layout) -> Option<PathBuf> {
    match key.split_once('/') {
        Some(("vault", rel)) => Some(PathBuf::from(rel)),
        Some(("memory", rest)) => Some(layout.memory.join(rest)),
        _ => None,
    }
}

/// Records each written copy's bytes as they are now, after the index rewrote any id, so
/// brain's own write never reads as the person's edit on the next import.
pub fn settle(ledger: &mut Ledger, dst: &Vault, written: &[String]) -> anyhow::Result<()> {
    for key in written {
        let Some(entry) = ledger.0.get_mut(key) else {
            continue;
        };
        let Some(rel) = copy_at(key, &dst.layout) else {
            continue;
        };
        if let Ok(bytes) = std::fs::read(dst.root.join(&rel)) {
            // A copy the record already accepts, as one restored and not yet written, keeps
            // both its hashes.
            let now = hash(&bytes);
            if !entry.copy.accepts(&now) {
                entry.copy = Hashes::of(now);
            }
            let text = String::from_utf8_lossy(&bytes);
            if let Some(id) = brain_note::Note::parse(&rel, &text, brain_note::Place::Kept).id {
                entry.id = Some(id.to_string());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use brain_platform::fs::create_dir_private;

    /// macOS and Windows disks ignore case, so a copy under `Working-Memory/` is a memory's copy.
    #[test]
    fn a_memory_copy_is_followed_in_any_case_of_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("projects");
        create_dir_private(&from.join("kiln/memory")).unwrap();
        write_atomic(
            &from,
            Path::new("kiln/memory/one.md"),
            b"revised\n",
            Privacy::Normal,
        )
        .unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let ledger: Ledger = serde_json::from_value(serde_json::json!({
            "memory/kiln/one.md": {
                "id": null, "src_hash": "old", "dst_hash": "", "was": "",
                "from": from, "vault": vault.root
            }
        }))
        .unwrap();
        let of = VaultId::at(&vault);
        assert!(
            ledger
                .moved_on(&vault, &of, "Working-Memory/kiln/one.md")
                .is_some()
        );
    }

    /// A copy brain has just read from disk is the only thing its record stands for: the hash it
    /// was rewritten from is no file's any more.
    #[test]
    fn settling_a_copy_keeps_only_what_is_there() {
        let dir = tempfile::tempdir().unwrap();
        write_atomic(
            dir.path(),
            Path::new("a.md"),
            b"as it is\n",
            Privacy::Normal,
        )
        .unwrap();
        let mut ledger: Ledger = serde_json::from_value(serde_json::json!({
            "vault/a.md": { "id": null, "src_hash": "", "dst_hash": "new", "was": "old" }
        }))
        .unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        settle(&mut ledger, &vault, &["vault/a.md".into()]).unwrap();
        let entry = &ledger.0["vault/a.md"];
        assert!(entry.copy.accepts(&hash(b"as it is\n")));
        assert!(!entry.copy.accepts("old"));
    }

    /// A copy restored and not yet written may be put back to either of its two hashes.
    #[test]
    fn settling_an_accepted_copy_keeps_both_hashes() {
        let dir = tempfile::tempdir().unwrap();
        write_atomic(
            dir.path(),
            Path::new("a.md"),
            b"as it was\n",
            Privacy::Normal,
        )
        .unwrap();
        let mut ledger: Ledger = serde_json::from_value(serde_json::json!({
            "vault/a.md": { "id": null, "src_hash": "", "dst_hash": "new",
                            "was": hash(b"as it was\n") }
        }))
        .unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        settle(&mut ledger, &vault, &["vault/a.md".into()]).unwrap();
        let entry = &ledger.0["vault/a.md"];
        assert!(entry.copy.accepts("new") && entry.copy.accepts(&hash(b"as it was\n")));
    }

    #[test]
    fn into_refuses_reserved_and_hidden_names() {
        let layout = Layout::default();
        for bad in [
            "",
            "/abs",
            "..",
            "a/../b",
            "0-inbox",
            "private",
            "_archive",
            "working-memory",
            "inbox",
            "rooms",
            "Private",
            "INBOX",
            "Rooms",
            "Working-Memory",
            ".hidden",
            "_tmp",
            "areas/private",
            "areas/inbox",
            "areas/.hidden",
            "areas/_tmp",
        ] {
            assert!(
                into_folder(&layout, Path::new(bad)).is_err(),
                "{bad:?} was taken"
            );
        }
        for (given, kept) in [
            ("general", "general"),
            ("./area-a", "area-a"),
            ("areas/general", "areas/general"),
        ] {
            assert_eq!(
                into_folder(&layout, Path::new(given)).unwrap(),
                Path::new(kept)
            );
        }
    }

    #[test]
    fn an_old_ledger_entry_without_src_rel_still_finds_its_source() {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        write_atomic(src.path(), Path::new("a.md"), b"now\n", Privacy::Normal).unwrap();
        let ledger: Ledger = serde_json::from_value(serde_json::json!({
            "vault/a.md": {
                "id": null, "src_hash": hash(b"then\n"), "dst_hash": "x", "from": src.path(),
            }
        }))
        .unwrap();
        let vault = Vault::open(dst.path()).unwrap();
        let moved = ledger.moved_on(&vault, &VaultId::at(&vault), "a.md");
        assert_eq!(moved, Some(src.path().join("a.md")));
    }

    #[test]
    fn a_copy_under_into_finds_its_source_by_src_rel() {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        write_atomic(src.path(), Path::new("a.md"), b"now\n", Privacy::Normal).unwrap();
        let ledger: Ledger = serde_json::from_value(serde_json::json!({
            "vault/area/a.md": {
                "id": null, "src_hash": hash(b"then\n"), "dst_hash": "x", "from": src.path(),
                "src_rel": "a.md",
            }
        }))
        .unwrap();
        let vault = Vault::open(dst.path()).unwrap();
        let moved = ledger.moved_on(&vault, &VaultId::at(&vault), "area/a.md");
        assert_eq!(moved, Some(src.path().join("a.md")));
    }
}
