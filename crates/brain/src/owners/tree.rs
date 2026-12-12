//! An owner run's copy of its repository. A run gets a fresh copy of its own, `git clone --local`
//! of the person's repository cut at a base commit, and after it ends brain never runs git in it:
//! only the objects its branch needs are read as files into a bare repository brain owns, judged
//! there, and a branch that passed is fetched into the person's repository as `owner/<room>`, the
//! one thing a run writes there. The copy is then deleted.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use anyhow::{Context, bail, ensure};
use brain_index::activity::Activity;
use brain_index::owners::Owner;
use brain_platform::fs::{copy_tree, create_dir_private, is_folder, remove_any};
use brain_platform::process::spawn_alone;

use super::protected::{hooks_folder, protected};
use super::quarantine::bring_objects;
use super::verify::{Verdict, verify};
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
        // Plain ref files, which the quarantine reads, whatever the person's default is; a git
        // that does not know the key ignores it.
        "-c",
        "init.defaultRefFormat=files",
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

pub(super) fn run(path: &OsStr, dir: &Path, args: &[&dyn AsRef<OsStr>]) -> anyhow::Result<Output> {
    launch(git(path, dir), args)
}

/// `run` with no setting of the person's own: no global or system config, so nothing they or an
/// earlier run set can weaken a check brain makes in its own repository. The file named is one
/// that does not exist.
pub(super) fn run_isolated(
    path: &OsStr,
    dir: &Path,
    args: &[&dyn AsRef<OsStr>],
) -> anyhow::Result<Output> {
    let mut c = git(path, dir);
    c.env("GIT_CONFIG_GLOBAL", dir.join("no-global-config"))
        .env("GIT_CONFIG_NOSYSTEM", "1");
    launch(c, args)
}

fn launch(mut c: Command, args: &[&dyn AsRef<OsStr>]) -> anyhow::Result<Output> {
    c.args(args.iter().map(|a| a.as_ref()));
    spawn_alone(&mut c)
        .and_then(|child| child.wait_with_output())
        .context("git could not be run")
}

/// What `git` at `dir` printed, or an error holding what it said when it failed.
pub(super) fn out(path: &OsStr, dir: &Path, args: &[&dyn AsRef<OsStr>]) -> anyhow::Result<String> {
    printed(run(path, dir, args)?, args)
}

/// What `run_isolated` printed, or an error holding what it said when it failed.
pub(super) fn out_isolated(
    path: &OsStr,
    dir: &Path,
    args: &[&dyn AsRef<OsStr>],
) -> anyhow::Result<String> {
    printed(run_isolated(path, dir, args)?, args)
}

fn printed(done: Output, args: &[&dyn AsRef<OsStr>]) -> anyhow::Result<String> {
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

/// The run's copy: `<data>/owners/trees/<room>/<run id>`.
pub fn copy(data: &Path, room: &str, run: i64) -> PathBuf {
    data.join("owners")
        .join("trees")
        .join(room)
        .join(run.to_string())
}

/// Every run's copy under `<data>/owners/trees/`, with its room, left by a run that could not
/// delete it or bring its commits back. Only listed: nothing in one is opened, and git never runs
/// in it.
pub fn copies(data: &Path) -> io::Result<Vec<(String, PathBuf)>> {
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
        let name = room.file_name().to_string_lossy().into_owned();
        let Ok(runs) = fs::read_dir(room.path()) else {
            continue;
        };
        for run in runs {
            let run = run?;
            if run.file_type()?.is_dir() {
                out.push((name.clone(), run.path()));
            }
        }
    }
    out.sort();
    Ok(out)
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

/// A run's copy and what it is judged against, made before the command starts. Nothing is read
/// back from the copy afterwards but the objects of its branch.
pub struct Ready {
    pub copy: PathBuf,
    pub cwd: PathBuf,
    top: PathBuf,
    common: PathBuf,
    room: String,
    path: OsString,
    base: String,
    bare: PathBuf,
    /// `<data>/owners`, the folder every place a run can reach from its copy lies in.
    owners: PathBuf,
    /// The repository's own `core.hooksPath`, as the person set it.
    hooks_path: Option<String>,
}

impl Ready {
    /// Names the run's copy and bare repository and the commit the copy is cut at, and makes
    /// neither. A failure's text is the line the log gets.
    pub fn new(data: &Path, o: &Owner, run: i64) -> anyhow::Result<Ready> {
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
        let head = out(
            &path,
            &repo.top,
            &[&"rev-parse", &"--verify", &"HEAD^{commit}"],
        )?
        .trim()
        .to_string();
        let copy = copy(data, &o.room, run);
        // The value git would use, whichever file sets it: brain's own `-c` is the one scope left out.
        let hooks_path = answer(
            &path,
            &repo.top,
            &[&"config", &"--get-all", &"--show-scope", &"core.hooksPath"],
        )?
        .and_then(|set| {
            set.lines()
                .filter_map(|l| l.split_once('\t'))
                .rfind(|(scope, _)| *scope != "command")
                .map(|(_, value)| value.to_string())
        });
        Ok(Ready {
            cwd: copy.join(o.folder.strip_prefix(&repo.top)?),
            base: base(&path, &repo.top, &o.room, head)?,
            bare: data
                .join("owners")
                .join("quarantine")
                .join(&o.room)
                .join(format!("{run}.git")),
            owners: data.join("owners"),
            top: repo.top,
            common: repo.common,
            room: o.room.clone(),
            hooks_path,
            path,
            copy,
        })
    }

    /// Makes the copy: a local clone with no remote, on `owner/<room>` at the base, with the
    /// person's hooks, hooks path, name and email in it, so their checks run and their commits
    /// carry their name. Its folder is checked committed, and no link leads to it. A run is not
    /// sandboxed: what an earlier one wrote into the folders above the copy is cleared first.
    pub fn make(&self) -> anyhow::Result<()> {
        // A run may leave its copy, or a folder above it, a link: the link goes, never what it
        // names. A killed run's bare repository goes with its room's whole folder.
        clear(&self.copy, &self.owners)?;
        clear(
            self.bare
                .parent()
                .context("the bare repository has no folder")?,
            &self.owners,
        )?;
        let room = self.copy.parent().context("the copy has no folder")?;
        create_dir_private(room)?;
        for above in room.ancestors().take(4) {
            sweep(above)?;
        }
        let (path, copy, top) = (&self.path, &self.copy, &self.top);
        // --origin, so a person's clone.defaultRemoteName cannot rename it.
        out(
            path,
            top,
            &[
                &"clone",
                &"-q",
                &"--local",
                &"--no-hardlinks",
                &"--no-checkout",
                &"--origin",
                &"origin",
                top,
                copy,
            ],
        )?;
        let in_copy = |args: &[&dyn AsRef<OsStr>]| out(path, copy, args);
        in_copy(&[&"remote", &"remove", &"origin"])?;
        in_copy(&[
            &"checkout",
            &"-q",
            &"-B",
            &format!("owner/{}", self.room),
            &self.base,
        ])?;
        copy_tree(&self.common.join("hooks"), &copy.join(".git/hooks"))?;
        let local = |key: &str| answer(path, top, &[&"config", &"--local", &"--get", &key]);
        if let Some(set) = &self.hooks_path {
            match self.hooks() {
                Some(rel) => {
                    if out(path, top, &[&"ls-files", &"--", &rel])?.is_empty() {
                        copy_tree(&top.join(&rel), &copy.join(&rel))?;
                    }
                    in_copy(&[&"config", &"core.hooksPath", &rel])?;
                }
                None => {
                    in_copy(&[&"config", &"core.hooksPath", &top.join(set)])?;
                }
            }
        }
        for key in ["user.name", "user.email"] {
            if let Some(value) = local(key)? {
                in_copy(&[&"config", &key, &value])?;
            }
        }
        ensure!(
            is_folder(&self.cwd) && !holds_link_to(copy, &self.cwd),
            "the folder is not committed"
        );
        Ok(())
    }

    /// The folder `core.hooksPath` names inside the checkout, relative to its top, tracked or not.
    fn hooks(&self) -> Option<String> {
        self.hooks_path
            .as_deref()
            .and_then(|set| hooks_folder(&self.top, set))
    }
}

/// The commit a run's copy is cut at: the person's `owner/<room>` while it holds commits their
/// checkout lacks, so runs stack, and their checkout's `head` otherwise.
fn base(path: &OsStr, top: &Path, room: &str, head: String) -> anyhow::Result<String> {
    let branch = format!("refs/heads/owner/{room}^{{commit}}");
    let Some(owner) = answer(path, top, &[&"rev-parse", &"-q", &"--verify", &branch])? else {
        return Ok(head);
    };
    let held = run(path, top, &[&"merge-base", &"--is-ancestor", &owner, &head])?;
    match held.status.code() {
        Some(0) => Ok(head),
        Some(1) => Ok(owner),
        _ => bail!(
            "git merge-base: {}",
            String::from_utf8_lossy(&held.stderr).trim()
        ),
    }
}

/// Whether a link stands anywhere between `top` and `below`.
fn holds_link_to(top: &Path, below: &Path) -> bool {
    below
        .ancestors()
        .take_while(|p| *p != top)
        .any(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_symlink()))
}

/// Removes from `dir` every entry named as an agent's instructions, settings or tools, in any
/// case, and so loaded from a folder above a run's copy. Only names are read.
fn sweep(dir: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if protected(&entry.file_name().to_string_lossy(), None) {
            remove_any(&entry.path())?;
        }
    }
    Ok(())
}

/// Removes `path`, or the highest link among it and the folders above it down to `owners`, the
/// places a run can reach from its own: the link goes, never what it names.
fn clear(path: &Path, owners: &Path) -> io::Result<()> {
    let link = path
        .ancestors()
        .take_while(|p| p.starts_with(owners))
        .filter(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_symlink()))
        .last();
    remove_any(link.unwrap_or(path))
}

/// What a run's branch came to.
pub enum Judged {
    /// The copy has no branch, or one at the base: nothing to bring back.
    Nothing,
    /// A commit of the branch changes what a run may not, or the objects are not sound.
    Blocked(String),
    /// The branch's tip, which every commit after the base passed.
    Tip(String),
}

/// Brings the copy's branch into the run's bare repository and judges it there. Git runs in the
/// bare repository and the person's repository, never in the copy.
pub fn judge(r: &Ready) -> anyhow::Result<Judged> {
    // A run can swap a folder above the bare repository for a link after its copy was made.
    ensure!(
        !holds_link_to(&r.owners, &r.bare),
        "a link stands above the quarantine"
    );
    let Some(tip) = bring_objects(&r.path, &r.top, &r.base, &r.copy, &r.room, &r.bare)? else {
        return Ok(Judged::Nothing);
    };
    Ok(
        match verify(&r.path, &r.bare, &r.base, &tip, r.hooks().as_deref())? {
            Verdict::Unchanged => Judged::Nothing,
            Verdict::Passed => Judged::Tip(tip),
            Verdict::Refused(why) => Judged::Blocked(why.to_string()),
        },
    )
}

/// Brings `tip` back to the person's repository as `owner/<room>`, never forced: whether it could.
/// A branch the person checked out or moved elsewhere refuses it and is left as it was.
pub fn bring_back(r: &Ready, tip: &str) -> anyhow::Result<bool> {
    let to = format!("{tip}:refs/heads/owner/{}", r.room);
    let fetched = answer(
        &r.path,
        &r.top,
        &[
            &"fetch",
            &"-q",
            &"--no-tags",
            &"--no-write-fetch-head",
            &"--no-auto-maintenance",
            &r.bare,
            &to,
        ],
    )?;
    Ok(fetched.is_some())
}

/// Deletes the run's bare repository and its copy. A copy that `keep` holds, or that cannot be
/// deleted, is left and recorded as the run's, for `due` and `brain owners` to name.
pub fn finish(
    r: &Ready,
    keep: bool,
    activity: &Activity,
    run: i64,
    log: Option<&mut File>,
) -> anyhow::Result<()> {
    let _ = clear(&r.bare, &r.owners);
    if !keep {
        match clear(&r.copy, &r.owners) {
            Ok(()) => return Ok(()),
            Err(e) => {
                if let Some(log) = log {
                    let _ = writeln!(log, "the copy could not be deleted: {e}");
                }
            }
        }
    }
    activity.kept(run, &r.copy.to_string_lossy(), super::bytes(&r.copy))
}
