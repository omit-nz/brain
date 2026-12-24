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

/// `git -C repo args`, or None when it did not run or failed. What it says of a failure can hold
/// a path, so it is never passed on.
fn git(repo: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let mut command: Command = brain_platform::process::tool("git");
    for name in INHERITED {
        command.env_remove(name);
    }
    let out: Output = command
        .env("GIT_NO_LAZY_FETCH", "1")
        .arg("-C")
        .arg(repo)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

/// The commit `rev` names in `repo`.
pub(crate) fn commit(repo: &Path, rev: &str) -> Option<String> {
    if rev.starts_with('-') {
        return None;
    }
    let rev = format!("{rev}^{{commit}}");
    let out = git(repo, &["rev-parse", "--verify", "--end-of-options", &rev])?;
    Some(String::from_utf8(out).ok()?.trim().to_string())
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
