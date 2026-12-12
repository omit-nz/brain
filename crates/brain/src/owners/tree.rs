//! An owner run's copy of its repository. Before the command starts the copy is made or put back
//! and checked; after it ends the copy's git folder is put back and checked again, and only a
//! branch that passed is brought back to the person's repository, as `owner/<room>`, the one
//! thing a run writes there.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output, Stdio};

use anyhow::{Context, ensure};
use brain_index::activity::Activity;
use brain_index::owners::Owner;
use brain_platform::fs::{
    Entry, Privacy, copy_tree, create_dir_private, is_folder, remove, remove_any, tree,
    write_atomic,
};
use brain_platform::process::spawn_alone;
use sha2::{Digest, Sha256};

use super::protected::{ANY_DEPTH, TOP};
use super::{brain_key, repo_of};

/// A git command at `dir`, a repository's top, that runs no setting, hook or filter a run left,
/// reads no replace ref and finds no repository above `dir`.
pub fn git(path: &OsStr, dir: &Path) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir).args([
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "submodule.recurse=false",
        "-c",
        "core.untrackedCache=false",
    ]);
    for (key, _) in std::env::vars_os() {
        if key.to_str().is_some_and(brain_key) {
            c.env_remove(key);
        }
    }
    c.env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_LFS_SKIP_SMUDGE", "1")
        .env("GIT_CEILING_DIRECTORIES", dir.parent().unwrap_or(dir))
        .env("PATH", path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

fn run(path: &OsStr, dir: &Path, args: &[&dyn AsRef<OsStr>]) -> anyhow::Result<Output> {
    let mut c = git(path, dir);
    c.args(args.iter().map(|a| a.as_ref()));
    spawn_alone(&mut c)
        .and_then(|child| child.wait_with_output())
        .context("git could not be run")
}

/// What `git` at `dir` printed, or an error holding what it said when it failed.
pub(super) fn out(path: &OsStr, dir: &Path, args: &[&dyn AsRef<OsStr>]) -> anyhow::Result<String> {
    let done = run(path, dir, args)?;
    ensure!(
        done.status.success(),
        "git {}: {}",
        args.first()
            .map_or(OsStr::new(""), |a| a.as_ref())
            .display(),
        String::from_utf8_lossy(&done.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&done.stdout).into_owned())
}

/// What `git` at `dir` printed, trimmed, or `None` when it exited non-zero.
fn answer(path: &OsStr, dir: &Path, args: &[&dyn AsRef<OsStr>]) -> anyhow::Result<Option<String>> {
    let done = run(path, dir, args)?;
    Ok(done
        .status
        .success()
        .then(|| String::from_utf8_lossy(&done.stdout).trim().to_string()))
}

/// The run's copy: `<data>/owners/trees/<room>/<key>`, the key the repository's own.
pub fn copy(data: &Path, o: &Owner) -> PathBuf {
    let hash = Sha256::digest(o.repo.as_os_str().as_encoded_bytes());
    let key: String = hash[..8].iter().map(|b| format!("{b:02x}")).collect();
    data.join("owners").join("trees").join(&o.room).join(key)
}

/// Every copy under `<data>/owners/trees/`, with whether its `owner/<room>` holds a commit the
/// repository named beside it lacks; a repository that is gone counts as lacking it.
pub fn copies(data: &Path, path: &OsStr) -> anyhow::Result<Vec<(PathBuf, bool)>> {
    let mut out = Vec::new();
    let Ok(rooms) = fs::read_dir(data.join("owners").join("trees")) else {
        return Ok(out);
    };
    for room in rooms {
        let room = room?;
        // A folder the person opens holds files of their own, such as Finder's.
        if !room.file_type()?.is_dir() {
            continue;
        }
        let room = room.path();
        let name = room.file_name().unwrap_or_default().to_string_lossy();
        for copy in fs::read_dir(&room)? {
            let copy = copy?;
            // A copy is a folder named by its key alone; what owner-run keeps beside it is not.
            if !copy.file_type()?.is_dir() || copy.path().extension().is_some() {
                continue;
            }
            let copy = copy.path();
            let tip = answer(
                path,
                &copy,
                &[
                    &"rev-parse",
                    &"--verify",
                    &"-q",
                    &format!("refs/heads/owner/{name}"),
                ],
            )?;
            // A repository gone, or a path that is not UTF-8, fails the git command, and one
            // never named asks no git: either way the commits count as held.
            let holds = match (tip, fs::read(beside(&copy, "repo"))) {
                (None, _) => false,
                (Some(_), Err(_)) => true,
                (Some(tip), Ok(repo)) => answer(
                    path,
                    &PathBuf::from(String::from_utf8_lossy(&repo).into_owned()),
                    &[&"cat-file", &"-e", &format!("{tip}^{{commit}}")],
                )?
                .is_none(),
            };
            out.push((copy, holds));
        }
    }
    out.sort();
    Ok(out)
}

/// The file beside the copy owner-run keeps `what` in.
fn beside(copy: &Path, what: &str) -> PathBuf {
    copy.with_extension(what)
}

/// The keys a `--local --no-checkout` clone and its first checkout write that a copy keeps, read
/// from the config kept beside it as a git config of those keys alone; `core.bare` is never
/// kept, so the copy is never read as bare. A value that is not one plain word is dropped.
fn base(path: &OsStr, copy: &Path) -> anyhow::Result<Vec<u8>> {
    const KEPT: [&str; 8] = [
        "core.repositoryformatversion",
        "core.filemode",
        "core.logallrefupdates",
        "core.ignorecase",
        "core.precomposeunicode",
        "extensions.objectformat",
        "extensions.refstorage",
        "lfs.repositoryformatversion",
    ];
    // A file a run left unreadable gives no keys, as git's defaults are a clone's.
    let listed = answer(
        path,
        copy,
        &[
            &"config",
            &"--file",
            &beside(copy, "config"),
            &"--list",
            &"-z",
        ],
    )?
    .unwrap_or_default();
    let mut text = String::new();
    let mut section = "";
    for entry in listed.split('\0') {
        let Some((key, value)) = entry.split_once('\n') else {
            continue;
        };
        let key = key.to_lowercase();
        let Some((head, name)) = KEPT
            .iter()
            .find(|k| k.eq_ignore_ascii_case(&key))
            .and_then(|k| k.split_once('.'))
        else {
            continue;
        };
        if value.is_empty() || !value.chars().all(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        if head != section {
            text.push_str(&format!("[{head}]\n"));
            section = head;
        }
        text.push_str(&format!("\t{name} = {value}\n"));
    }
    Ok(text.into_bytes())
}

fn keep(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::Error::new(ErrorKind::InvalidInput, "no file name"));
    };
    write_atomic(folder, Path::new(name), bytes, Privacy::Private)
}

/// The command's keys that keep a run from pushing or signing in anywhere, set after brain's own
/// keys are removed, so nothing declared or inherited undoes them.
pub fn env(data: &Path, room: &str) -> anyhow::Result<Vec<(&'static str, OsString)>> {
    let gh = data.join("owners").join("gh-none").join(room);
    remove_any(&gh)?;
    create_dir_private(&gh)?;
    Ok(vec![
        ("GIT_ALLOW_PROTOCOL", "".into()),
        ("GIT_CONFIG_COUNT", "2".into()),
        ("GIT_CONFIG_KEY_0", "protocol.allow".into()),
        ("GIT_CONFIG_VALUE_0", "never".into()),
        ("GIT_CONFIG_KEY_1", "credential.helper".into()),
        ("GIT_CONFIG_VALUE_1", "".into()),
        ("GIT_TERMINAL_PROMPT", "0".into()),
        ("GIT_ASKPASS", "/usr/bin/false".into()),
        ("GIT_SSH_COMMAND", "/usr/bin/false".into()),
        ("GH_CONFIG_DIR", gh.into_os_string()),
        ("GH_TOKEN", "".into()),
        ("GITHUB_TOKEN", "".into()),
        ("GH_ENTERPRISE_TOKEN", "".into()),
        ("GITHUB_ENTERPRISE_TOKEN", "".into()),
    ])
}

/// A copy ready for a run, and what owner-run read before the start, held here so nothing the run
/// writes beside its copy moves what the checks after it compare against.
pub struct Ready {
    pub copy: PathBuf,
    pub cwd: PathBuf,
    top: PathBuf,
    room: String,
    path: OsString,
    checked: String,
    wrote: Vec<u8>,
    /// The repository's own hooks folder inside its checkout, relative to its top, and whether
    /// the person committed it.
    hooks: Option<(String, bool)>,
    /// Each hooks folder owner-run put in the copy: what it put there, where from, and where.
    put: Vec<(Option<Vec<Entry>>, PathBuf, PathBuf)>,
    /// The folders brain owns above the copy, whose files an agent reads from its parents.
    above: Vec<PathBuf>,
}

impl Ready {
    fn git(&self, args: &[&dyn AsRef<OsStr>]) -> anyhow::Result<String> {
        out(&self.path, &self.copy, args)
    }

    fn branch(&self) -> String {
        format!("owner/{}", self.room)
    }
}

/// Makes or puts back `o`'s copy and checks it, before the command starts. A failure's text is
/// the line the log gets.
pub fn ready(data: &Path, o: &Owner, activity: &Activity, log: &mut File) -> anyhow::Result<Ready> {
    let repo = repo_of(&o.folder)?;
    ensure!(
        repo.common == o.repo,
        "the folder's repository changed; declare the owner again"
    );
    let path = o
        .env
        .get("PATH")
        .map(OsString::from)
        .or_else(|| std::env::var_os("PATH"))
        .unwrap_or_default();
    let copy = copy(data, o);
    let top = |args: &[&dyn AsRef<OsStr>]| out(&path, &repo.top, args);
    let head = top(&[&"rev-parse", &"--verify", &"HEAD^{commit}"])?
        .trim()
        .to_string();
    // A run may leave its copy, or its room's folder, a link: the link goes, never what it names.
    if let Some(link) = link_above(&copy) {
        remove_any(link)?;
    }
    if fs::symlink_metadata(copy.join(".git")).is_ok() && !sound(&copy)? {
        remove_any(&copy)?;
    }
    let key = copy.to_string_lossy().into_owned();
    // A copy without its config kept beside it or a clean commit on record was left part-made:
    // it is made again.
    let known = activity
        .checked(&key)?
        .filter(|_| is_folder(&copy.join(".git")) && beside(&copy, "config").is_file());
    let checked = if let Some(known) = known {
        known
    } else {
        remove_any(&copy)?;
        create_dir_private(copy.parent().context("the copy has no folder")?)?;
        // --origin, so a person's clone.defaultRemoteName cannot rename it.
        top(&[
            &"clone",
            &"-q",
            &"--local",
            &"--no-checkout",
            &"--origin",
            &"origin",
            &repo.top,
            &copy,
        ])?;
        out(&path, &copy, &[&"remote", &"remove", &"origin"])?;
        out(
            &path,
            &copy,
            &[
                &"checkout",
                &"-q",
                &"-b",
                &format!("owner/{}", o.room),
                &head,
            ],
        )?;
        // After the checkout, so the key git-lfs writes as it first checks out is the copy's own.
        keep(
            &beside(&copy, "config"),
            &fs::read(copy.join(".git/config"))?,
        )?;
        keep(
            &beside(&copy, "repo"),
            repo.top.as_os_str().as_encoded_bytes(),
        )?;
        head.clone()
    };
    // A run can write the config kept beside its copy, so only the keys a clone writes are read
    // back from it, and attributes that could name a filter are not kept.
    keep(&copy.join(".git/config"), &base(&path, &copy)?)?;
    remove_any(&copy.join(".git/info/attributes"))?;
    for nested in nested_gits(&path, &copy)? {
        remove_any(&copy.join(&nested))?;
        writeln!(log, "removed {nested} from the copy")?;
    }
    let in_copy = |args: &[&dyn AsRef<OsStr>]| out(&path, &copy, args);
    let mut sources = vec![(repo.common.join("hooks"), copy.join(".git/hooks"))];
    copy_tree(&sources[0].0, &sources[0].1)?;
    let local = |key: &str| answer(&path, &repo.top, &[&"config", &"--local", &"--get", &key]);
    let mut hooks = None;
    if let Some(set) = local("core.hooksPath")? {
        let inside = repo
            .top
            .join(&set)
            .strip_prefix(&repo.top)
            .ok()
            .filter(|rel| rel.components().all(|c| matches!(c, Component::Normal(_))))
            .map(|rel| rel.to_string_lossy().into_owned());
        match inside {
            Some(rel) => {
                let tracked = !top(&[&"ls-files", &"--", &rel])?.is_empty();
                if !tracked {
                    copy_tree(&repo.top.join(&rel), &copy.join(&rel))?;
                    sources.push((repo.top.join(&rel), copy.join(&rel)));
                }
                in_copy(&[&"config", &"core.hooksPath", &rel])?;
                hooks = Some((rel, tracked));
            }
            None => {
                in_copy(&[&"config", &"core.hooksPath", &repo.top.join(&set)])?;
            }
        }
    }
    for key in ["user.name", "user.email"] {
        if let Some(value) = local(key)? {
            in_copy(&[&"config", &key, &value])?;
        }
    }
    let put = sources
        .into_iter()
        .map(|(from, to)| Ok((tree(&to)?, from, to)))
        .collect::<io::Result<_>>()?;
    let mut r = Ready {
        cwd: PathBuf::new(),
        wrote: fs::read(copy.join(".git/config"))?,
        checked,
        put,
        top: repo.top.clone(),
        room: o.room.clone(),
        above: copy
            .ancestors()
            .skip(1)
            .take(4)
            .map(Path::to_path_buf)
            .collect(),
        hooks,
        path,
        copy,
    };
    let found = protected_changes(&r)?;
    if !found.is_empty() {
        undo(&r)?;
        writeln!(log, "undone before the start: {}", found.join(", "))?;
    }
    r.git(&[
        &"fetch",
        &"-q",
        &"--no-tags",
        &"--no-write-fetch-head",
        &r.top,
        &head,
    ])?;
    if r.git(&[&"status", &"--porcelain"])?.is_empty() {
        r.git(&[&"checkout", &"-q", &r.branch()])?;
        let behind = answer(
            &r.path,
            &r.copy,
            &[&"merge-base", &"--is-ancestor", &r.branch(), &head],
        )?;
        if behind.is_some() {
            r.git(&[&"reset", &"-q", &"--hard", &head])?;
            r.checked = head;
        }
    } else {
        // Said only when the copy would have moved, had it been clean.
        let behind = answer(
            &r.path,
            &r.copy,
            &[&"merge-base", &"--is-ancestor", &"HEAD", &head],
        )?;
        let at = r.git(&[&"rev-parse", &"HEAD"])?.trim().to_string();
        if behind.is_some() && at != head {
            writeln!(log, "the copy stayed on {at}: it is not clean")?;
        }
    }
    activity.set_checked(&key, &r.checked)?;
    r.cwd = r.copy.join(o.folder.strip_prefix(&r.top)?);
    ensure!(
        is_folder(&r.cwd) && !holds_link_to(&r.copy, &r.cwd),
        "the folder is not committed"
    );
    Ok(r)
}

/// Whether a link stands anywhere between `top` and `below`.
fn holds_link_to(top: &Path, below: &Path) -> bool {
    below
        .ancestors()
        .take_while(|p| *p != top)
        .any(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_symlink()))
}

/// The highest link among the copy, its room's folder and `<data>/owners/trees`, the folders a
/// run can reach from its own.
fn link_above(copy: &Path) -> Option<&Path> {
    copy.ancestors()
        .take(3)
        .filter(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_symlink()))
        .last()
}

/// Whether the copy's `.git` is a real folder of its own, reached through no link: no file
/// pointing elsewhere, no `commondir` and no link anywhere in it.
fn sound(copy: &Path) -> io::Result<bool> {
    if link_above(copy).is_some() {
        return Ok(false);
    }
    let git = copy.join(".git");
    let meta = match fs::symlink_metadata(&git) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        found => found?,
    };
    Ok(meta.is_dir() && fs::symlink_metadata(git.join("commondir")).is_err() && !holds_link(&git)?)
}

fn holds_link(dir: &Path) -> io::Result<bool> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_symlink() || (kind.is_dir() && holds_link(&entry.path())?) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a folder entry is a `.git` as APFS finds names: in any case.
fn is_git(name: &OsStr) -> bool {
    name.to_str().is_some_and(|n| fold(n) == ".git")
}

/// Every `.git` below the copy's top, relative to it: a nested repository, or a file sending git
/// elsewhere. One in a wholly ignored folder hides nothing the copy could commit, so an installed
/// dependency's checkout is left alone.
fn nested_gits(path: &OsStr, copy: &Path) -> anyhow::Result<Vec<String>> {
    fn walk(dir: &Path, skip: &[PathBuf], found: &mut Vec<PathBuf>) -> io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if skip.contains(&entry.path()) {
                continue;
            }
            if is_git(&entry.file_name()) {
                found.push(entry.path());
            } else if entry.file_type()?.is_dir() {
                walk(&entry.path(), skip, found)?;
            }
        }
        Ok(())
    }
    let status = out(
        path,
        copy,
        &[
            &"status",
            &"-z",
            &"--porcelain",
            &"--ignored=matching",
            &"--untracked-files=normal",
        ],
    )?;
    let skip: Vec<PathBuf> = status
        .split('\0')
        .filter_map(|e| e.strip_prefix("!! ")?.strip_suffix('/'))
        .map(|d| copy.join(d))
        .chain([copy.join(".git")])
        .collect();
    let mut found = Vec::new();
    walk(copy, &skip, &mut found)?;
    Ok(found
        .iter()
        .filter_map(|p| p.strip_prefix(copy).ok())
        .map(|p| p.display().to_string())
        .collect())
}

/// Puts back the copy's config and hooks as owner-run wrote them, and removes its attributes and
/// any repository nested in it: what had to be, by name. A `.git` that is no longer sound is an
/// error, so nothing more runs in it.
pub fn restore(r: &Ready) -> anyhow::Result<Vec<String>> {
    ensure!(
        sound(&r.copy)?,
        "the copy's git folder was changed; the next run makes the copy again"
    );
    let mut changed = Vec::new();
    let config = r.copy.join(".git/config");
    if fs::read(&config).ok().as_deref() != Some(&r.wrote[..]) {
        keep(&config, &r.wrote)?;
        changed.push("the copy's git config".to_string());
    }
    let attributes = r.copy.join(".git/info/attributes");
    if fs::symlink_metadata(&attributes).is_ok() {
        remove_any(&attributes)?;
        changed.push("the copy's git attributes".to_string());
    }
    for (put, from, live) in &r.put {
        if tree(live)? != *put {
            copy_tree(from, live)?;
            changed.push(format!("the hooks in {}", live.display()));
        }
    }
    for nested in nested_gits(&r.path, &r.copy)? {
        remove_any(&r.copy.join(&nested))?;
        changed.push(nested);
    }
    Ok(changed)
}

/// `name` folded as APFS compares names, so another case, a long s or a Kelvin sign matches.
fn fold(name: &str) -> String {
    name.to_uppercase().to_lowercase()
}

/// Whether the path `name`, relative to the copy's top, is one a run may not change.
fn protected(name: &str, tracked_hooks: Option<&str>) -> bool {
    let name = fold(name);
    let parts: Vec<&str> = name.trim_end_matches('/').split('/').collect();
    ANY_DEPTH
        .iter()
        .any(|p| parts.contains(&fold(p.trim_end_matches('/')).as_str()))
        || TOP
            .iter()
            .copied()
            .chain(tracked_hooks)
            .any(|p| name.starts_with(&format!("{}/", fold(p.trim_end_matches('/')))))
}

/// What the run changed that it may not: hidden index entries, a branch gone, protected paths
/// committed since the last clean commit, left in the tree or ignored, and protected files in the
/// folders above the copy. Reads only.
pub fn protected_changes(r: &Ready) -> anyhow::Result<Vec<String>> {
    let mut found = Vec::new();
    for entry in r.git(&[&"ls-files", &"-v", &"-z"])?.split('\0') {
        if let Some((tag, name)) = entry.split_once(' ')
            && (tag == "S" || tag.chars().any(|c| c.is_ascii_lowercase()))
        {
            found.push(name.to_string());
        }
    }
    let mut names = Vec::new();
    let tip = tip(r)?;
    if tip.is_none() {
        found.push(r.branch());
    }
    for to in std::iter::once("HEAD").chain(tip.as_deref()) {
        let diff = r.git(&[
            &"diff",
            &"-z",
            &"--name-only",
            &"--no-renames",
            &r.checked,
            &to,
        ])?;
        names.extend(diff.split('\0').map(String::from));
    }
    let status: [&[&dyn AsRef<OsStr>]; 2] = [
        &[
            &"status",
            &"-z",
            &"--porcelain",
            &"--no-renames",
            &"--untracked-files=all",
        ],
        &[
            &"status",
            &"-z",
            &"--porcelain",
            &"--no-renames",
            &"--ignored=matching",
            &"--untracked-files=normal",
        ],
    ];
    for args in status {
        let entries = r.git(args)?;
        names.extend(
            entries
                .split('\0')
                .filter_map(|e| e.get(3..))
                .map(String::from),
        );
    }
    let tracked_hooks = r
        .hooks
        .as_ref()
        .filter(|(_, t)| *t)
        .map(|(rel, _)| rel.as_str());
    found.extend(
        names
            .into_iter()
            .filter(|n| !n.is_empty() && protected(n, tracked_hooks)),
    );
    found.extend(above(r)?.iter().map(|p| p.display().to_string()));
    found.sort();
    found.dedup();
    Ok(found)
}

/// The protected files directly in the folders brain owns above the copy.
fn above(r: &Ready) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for dir in &r.above {
        for entry in fs::read_dir(dir)? {
            let name = entry?.file_name();
            let name = name.to_string_lossy();
            if ANY_DEPTH
                .iter()
                .any(|p| fold(p.trim_end_matches('/')) == fold(&name))
            {
                found.push(dir.join(&*name));
            }
        }
    }
    Ok(found)
}

/// The commit `owner/<room>` points at in the copy, if it is there.
fn tip(r: &Ready) -> anyhow::Result<Option<String>> {
    let branch = format!("refs/heads/{}^{{commit}}", r.branch());
    answer(
        &r.path,
        &r.copy,
        &[&"rev-parse", &"-q", &"--verify", &branch],
    )
}

/// Puts the copy back at the last clean commit, on its branch, with nothing else in it.
pub fn undo(r: &Ready) -> anyhow::Result<()> {
    remove(&r.copy.join(".git/index"))?;
    r.git(&[&"checkout", &"-q", &"-f", &"-B", &r.branch(), &r.checked])?;
    r.git(&[&"reset", &"-q", &"--hard", &r.checked])?;
    // The second f removes a nested repository too.
    r.git(&[&"clean", &"-q", &"-ffdx"])?;
    for file in above(r)? {
        remove_any(&file)?;
    }
    restore(r)?;
    Ok(())
}

/// Records the copy's branch as clean, after a run that passed: the commit it points at.
pub fn passed(r: &Ready, activity: &Activity) -> anyhow::Result<String> {
    let tip = tip(r)?.context("the copy's branch is gone")?;
    activity.set_checked(&r.copy.to_string_lossy(), &tip)?;
    Ok(tip)
}

/// Brings `tip` back to the person's repository as `owner/<room>`, never forced: whether it could.
/// A branch the person checked out or moved elsewhere refuses it and is left as it was.
pub fn bring_back(r: &Ready, tip: &str) -> anyhow::Result<bool> {
    let to = format!("{tip}:refs/heads/{}", r.branch());
    let fetched = answer(
        &r.path,
        &r.top,
        &[
            &"fetch",
            &"-q",
            &"--no-tags",
            &"--no-write-fetch-head",
            &"--no-auto-maintenance",
            &r.copy,
            &to,
        ],
    )?;
    Ok(fetched.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_matches_any_depth_the_top_and_a_tracked_hooks_folder() {
        let upper = format!("{}settings.json", ANY_DEPTH[0].to_uppercase());
        let nested = format!("new/{}", ANY_DEPTH[1]);
        for name in [
            "CONTEXT.md",
            "a/b/AGENTS.md",
            &upper,
            &nested,
            "AGENT\u{17f}.md",
            ".github/workflows/ci.yml",
            ".githooks/pre-commit",
        ] {
            assert!(protected(name, Some(".githooks")), "{name}");
        }
        for name in [
            "node_modules/",
            "notes.md",
            "a/.github/workflows/ci.yml",
            ".githooks-old/x",
            "MYCONTEXT.md",
        ] {
            assert!(!protected(name, Some(".githooks")), "{name}");
        }
    }
}
