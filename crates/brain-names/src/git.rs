//! What a `git` source reads, by the `git` program: a commit's tree and its files, never the
//! working tree. It does not fetch, and a hook's variables do not move it to another repo.

use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;

/// One entry of a commit's tree.
pub(crate) struct Entry {
    pub mode: Vec<u8>,
    pub oid: String,
    pub path: Vec<u8>,
}

/// What a hook hands down that says where the repo is or how git reads it, by git's own list, and
/// the namespace, which that list leaves out.
fn inherited() -> Option<&'static [String]> {
    static NAMES: OnceLock<Option<Vec<String>>> = OnceLock::new();
    NAMES
        .get_or_init(|| {
            let out = brain_platform::process::tool("git")
                .args(["rev-parse", "--local-env-vars"])
                .stdin(Stdio::null())
                .output()
                .ok()
                .filter(|out| out.status.success())?;
            let mut names: Vec<String> = String::from_utf8(out.stdout)
                .ok()?
                .lines()
                .map(String::from)
                .collect();
            names.push("GIT_NAMESPACE".into());
            Some(names)
        })
        .as_deref()
}

/// `git -C repo args`, with nothing a hook handed down. It reads the commits as they are, with
/// nothing put in their place.
fn command(repo: &Path, args: &[&str]) -> Option<Command> {
    let mut command: Command = brain_platform::process::tool("git");
    for name in inherited()? {
        command.env_remove(name);
    }
    command
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        // So its warning of an ambiguous ref can be told.
        .env("LC_ALL", "C")
        .args(["-c", "core.warnAmbiguousRefs=true", "-C"])
        .arg(repo)
        .args(args)
        .stdin(Stdio::null());
    Some(command)
}

/// What `git -C repo args` printed, or None when it did not run.
fn run(repo: &Path, args: &[&str]) -> Option<Output> {
    command(repo, args)?.output().ok()
}

/// What it printed, or None when it did not run or failed. What it says of a failure can hold a
/// path, so it is never passed on.
fn git(repo: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let out = run(repo, args)?;
    out.status.success().then_some(out.stdout)
}

/// Why `rev` names no one commit.
#[derive(Debug)]
pub(crate) enum NoCommit {
    Missing,
    /// A branch and a tag, or either and a remote's branch, go by the name, or a short id is
    /// more than one object's.
    Ambiguous,
    /// git did not run, or failed for another reason, so whether the repo has it is not known.
    Failed,
}

/// The commit `rev` names in `repo`.
pub(crate) fn commit(repo: &Path, rev: &str) -> Result<String, NoCommit> {
    // git looks above a folder that is no repo, and would read the one it finds there. Its prefix
    // is empty at a top and inside a git folder alike, so the folder holds `.git` or is bare.
    let held = repo.join(".git").exists();
    let asked = ["rev-parse", "--git-dir", "--show-prefix"];
    let out = git(repo, &asked).ok_or(NoCommit::Failed)?;
    let out = String::from_utf8_lossy(&out);
    let mut lines = out.lines();
    let dir = lines.next();
    let top = (held || dir == Some(".")) && lines.all(str::is_empty);
    if rev.starts_with('-') || !top {
        return Err(NoCommit::Missing);
    }
    let rev = format!("{rev}^{{commit}}");
    let out =
        run(repo, &["rev-parse", "--verify", "--end-of-options", &rev]).ok_or(NoCommit::Failed)?;
    let said = String::from_utf8_lossy(&out.stderr);
    if said.contains("ambiguous") {
        return Err(NoCommit::Ambiguous);
    }
    if !out.status.success() {
        // All git says of a rev it does not have. Anything more is a failure.
        return Err(if said.trim() == "fatal: Needed a single revision" {
            NoCommit::Missing
        } else {
            NoCommit::Failed
        });
    }
    let oid = String::from_utf8(out.stdout).map_err(|_| NoCommit::Missing)?;
    Ok(oid.trim().to_string())
}

/// Every entry of the whole tree of `commit`, folders included.
pub(crate) fn tree(repo: &Path, commit: &str) -> Option<Vec<Entry>> {
    let out = git(repo, &["ls-tree", "-r", "-t", "-z", "--full-tree", commit])?;
    out.split(|&b| b == 0)
        .filter(|record| !record.is_empty())
        .map(|record| {
            let tab = record.iter().position(|&b| b == b'\t')?;
            let mut fields = record[..tab].split(|&b| b == b' ');
            let mode = fields.next()?.to_vec();
            let oid = String::from_utf8(fields.nth(1)?.to_vec()).ok()?;
            Some(Entry {
                mode,
                oid,
                path: record[tab + 1..].to_vec(),
            })
        })
        .collect()
}

/// The bytes of the blob `oid`.
pub(crate) fn blob(repo: &Path, oid: &str) -> Option<Vec<u8>> {
    git(repo, &["cat-file", "blob", oid])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_hook_hands_down_is_cleared() {
        let command = command(Path::new("."), &[]).expect("git runs");
        let set: Vec<_> = command.get_envs().collect();
        for name in [
            "GIT_DIR",
            "GIT_CONFIG_PARAMETERS",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "GIT_SHALLOW_FILE",
            "GIT_NAMESPACE",
        ] {
            assert!(set.contains(&(name.as_ref(), None)), "{name}");
        }
        let kept = ("GIT_NO_REPLACE_OBJECTS".as_ref(), Some("1".as_ref()));
        assert!(set.contains(&kept), "{set:?}");
    }
}
