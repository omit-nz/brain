//! What a `git` source reads, by the `git` program: a commit's tree and its files, never the
//! working tree. It does not fetch, and a hook's variables do not move it to another repo.

use std::path::Path;
use std::process::{Command, Output, Stdio};

/// What a hook hands down that says where the repo is.
const INHERITED: [&str; 6] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_INDEX_FILE",
    "GIT_NAMESPACE",
];

/// One entry of a commit's tree.
pub(crate) struct Entry {
    pub mode: Vec<u8>,
    pub oid: String,
    pub path: Vec<u8>,
}

/// What `git -C repo args` printed. It reads the commits as they are, with nothing put in their
/// place.
fn run(repo: &Path, args: &[&str]) -> Option<Output> {
    let mut command: Command = brain_platform::process::tool("git");
    for name in INHERITED {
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
        .stdin(Stdio::null())
        .output()
        .ok()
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
    /// A branch and a tag, or either and a remote's branch, go by the name.
    Ambiguous,
}

/// The commit `rev` names in `repo`.
pub(crate) fn commit(repo: &Path, rev: &str) -> Result<String, NoCommit> {
    // git looks above a folder that is no repo, and would read the one it finds there.
    // Inside its git folder the prefix is empty too: a bare repo is read from its own top alone.
    let asked = [
        "rev-parse",
        "--is-inside-work-tree",
        "--git-dir",
        "--show-prefix",
    ];
    let top = git(repo, &asked).is_some_and(|out| {
        let out = String::from_utf8_lossy(&out);
        let mut lines = out.lines();
        let (tree, dir) = (lines.next(), lines.next());
        (tree == Some("true") || dir == Some(".")) && lines.all(str::is_empty)
    });
    if rev.starts_with('-') || !top {
        return Err(NoCommit::Missing);
    }
    let rev = format!("{rev}^{{commit}}");
    let out = run(repo, &["rev-parse", "--verify", "--end-of-options", &rev])
        .filter(|out| out.status.success())
        .ok_or(NoCommit::Missing)?;
    if String::from_utf8_lossy(&out.stderr).contains("ambiguous") {
        return Err(NoCommit::Ambiguous);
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
