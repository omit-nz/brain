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
    // Only an answer is kept, so a git that failed once is asked again.
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    if let Some(names) = NAMES.get() {
        return Some(names);
    }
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
    Some(NAMES.get_or_init(|| names))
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
        // A trace asked for in the caller's shell would read as git saying something went wrong.
        .env("GIT_TRACE", "0")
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

/// Refuses a folder that is not the top of a repo of its own.
fn top(repo: &Path) -> Result<(), NoCommit> {
    // git looks above a folder that is no repo, and would read the one it finds there. Its prefix
    // is empty at a top and inside a git folder alike, so the folder holds `.git` or is bare.
    let held = repo.join(".git").exists();
    let asked = ["rev-parse", "--git-dir", "--show-prefix"];
    let out = git(repo, &asked).ok_or(NoCommit::Failed)?;
    let out = String::from_utf8_lossy(&out);
    let mut lines = out.lines();
    let dir = lines.next();
    let top = (held || dir == Some(".")) && lines.all(str::is_empty);
    top.then_some(()).ok_or(NoCommit::Missing)
}

/// The commit a `--ref` names. It may be a commit id, or a branch, a tag or a remote's branch, with
/// what follows from `^`, `~`, `:` or `@{`. git takes `@{u}` after a short name alone, so it is
/// not taken here. Anything else is a rev the repo lacks: git would read
/// a word such as `head` from the folder it runs in, which is not the caller's.
pub(crate) fn callers_commit(repo: &Path, rev: &str) -> Result<String, NoCommit> {
    top(repo)?;
    if rev.starts_with('-') {
        return Err(NoCommit::Missing);
    }
    // A branch name may hold `@` or `{`, but not the two together.
    let end = [rev.find(['^', '~', ':']), rev.find("@{")]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(rev.len());
    let (name, rest) = rev.split_at(end);
    if name.is_empty() {
        return Err(NoCommit::Missing);
    }
    const UNDER: [&str; 3] = ["refs/heads/", "refs/tags/", "refs/remotes/"];
    let full: Vec<String> = if UNDER.iter().any(|under| name.starts_with(under)) {
        vec![name.to_string()]
    } else {
        UNDER.iter().map(|under| format!("{under}{name}")).collect()
    };
    let mut found = Vec::new();
    for full in full {
        // `show-ref` says of a broken ref what it says of no ref. This one warns of it on stderr,
        // so anything there is a failure.
        let asked = ["for-each-ref", "--format=%(refname)", &full];
        let out = run(repo, &asked).ok_or(NoCommit::Failed)?;
        if !out.status.success() || !out.stderr.is_empty() {
            return Err(NoCommit::Failed);
        }
        // It lists the refs under the name too.
        if String::from_utf8_lossy(&out.stdout)
            .lines()
            .any(|listed| listed == full)
        {
            found.push(full);
        }
    }
    let id = name.len() >= 4 && name.bytes().all(|b| b.is_ascii_hexdigit());
    match found.as_slice() {
        // The ref by its full name, never the word as typed.
        [full] => {
            if id {
                let asked = format!("--disambiguate={name}");
                let objects = git(repo, &["rev-parse", &asked]).ok_or(NoCommit::Failed)?;
                if !objects.is_empty() {
                    return Err(NoCommit::Ambiguous);
                }
            }
            match commit(repo, &format!("{full}{rest}")) {
                // The ref is there, so what it names should be.
                Err(NoCommit::Missing) if rest.is_empty() => Err(NoCommit::Failed),
                answer => answer,
            }
        }
        [] if id => {
            if !commit(repo, name)?.starts_with(&name.to_ascii_lowercase()) {
                return Err(NoCommit::Missing);
            }
            commit(repo, rev)
        }
        [] => Err(NoCommit::Missing),
        _ => Err(NoCommit::Ambiguous),
    }
}

/// The commit `rev` names in `repo`.
pub(crate) fn commit(repo: &Path, rev: &str) -> Result<String, NoCommit> {
    top(repo)?;
    if rev.starts_with('-') {
        return Err(NoCommit::Missing);
    }
    let rev = format!("{rev}^{{commit}}");
    let out =
        run(repo, &["rev-parse", "--verify", "--end-of-options", &rev]).ok_or(NoCommit::Failed)?;
    let said = String::from_utf8_lossy(&out.stderr);
    if said.contains("is ambiguous") {
        return Err(NoCommit::Ambiguous);
    }
    if !out.status.success() {
        // Asked again with `--quiet`, apart since that also silences the warning of an ambiguous
        // ref. It exits 1 for a rev that is not there, and for one it could not read, which it
        // says on stderr. So a rev is missing only when git says nothing at all.
        let asked = ["rev-parse", "--verify", "--quiet", "--end-of-options", &rev];
        return Err(match run(repo, &asked) {
            Some(out) if out.status.code() == Some(1) && out.stderr.is_empty() => NoCommit::Missing,
            _ => NoCommit::Failed,
        });
    }
    let oid = String::from_utf8(out.stdout).map_err(|_| NoCommit::Failed)?;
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
