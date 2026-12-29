//! The files of a `git` source, read at a ref of its repo.

use std::collections::HashMap;
use std::path::Path;

use crate::git::{self, NoCommit};
use crate::list::Names;
use crate::sources::{LINK, Loaded, NOTHING, RELATIVE, UNREADABLE, add, star, values};

const NO_COMMIT: &str = "has a ref that names no commit of a repo there";
const GIT_FAILED: &str = "cannot be read by git";
const AMBIGUOUS: &str = "has a ref or short id that more than one thing goes by";

pub(crate) fn of_git(
    repo: &Path,
    rev: &str,
    also: Option<&str>,
    files: &str,
    had_also: &mut bool,
) -> Loaded {
    if !repo.is_absolute() {
        return Err(RELATIVE);
    }
    let parts: Vec<&str> = files.split('/').collect();
    if parts.iter().any(|p| matches!(*p, "" | "." | "..")) {
        return Err("names files that are not a path under the repo root");
    }
    let star = star(&parts)?;
    let mut commits = vec![git::commit(repo, rev).map_err(|why| match why {
        NoCommit::Missing => NO_COMMIT,
        NoCommit::Ambiguous => AMBIGUOUS,
        NoCommit::Failed => GIT_FAILED,
    })?];
    match also.map(|id| (id, git::commit(repo, id))) {
        // git takes the id of a tag, or of a ref by that name, to another commit.
        Some((id, Ok(also))) if !also.eq_ignore_ascii_case(id) => return Err(GIT_FAILED),
        Some((_, Ok(also))) => {
            *had_also = true;
            if !commits.contains(&also) {
                commits.push(also);
            }
        }
        Some((_, Err(NoCommit::Ambiguous))) => return Err(AMBIGUOUS),
        Some((_, Err(NoCommit::Failed))) => return Err(GIT_FAILED),
        Some((_, Err(NoCommit::Missing))) | None => {}
    }
    let mut names = Names::empty();
    // The configured rev is first, and its values alone are remembered.
    let mut configured = Vec::new();
    for (place, commit) in commits.iter().enumerate() {
        let tree = git::tree(repo, commit).ok_or(GIT_FAILED)?;
        for oid in matched(&tree, &parts, star)? {
            add(&mut names, git::blob(repo, oid).ok_or(GIT_FAILED)?)?;
        }
        if place == 0 {
            configured = values(&names);
        }
    }
    Ok((names, configured))
}

/// The blobs `parts` names in `tree`.
fn matched<'a>(
    tree: &'a [git::Entry],
    parts: &[&str],
    star: Option<usize>,
) -> Result<Vec<&'a str>, &'static str> {
    let modes: HashMap<&[u8], &git::Entry> = tree.iter().map(|e| (&e.path[..], e)).collect();
    let folders: Vec<Vec<u8>> = match star {
        None => vec![parts.join("/").into_bytes()],
        Some(at) => {
            let mut prefix = parts[..at].join("/").into_bytes();
            if !prefix.is_empty() {
                prefix.push(b'/');
            }
            let mut found = Vec::new();
            for entry in tree {
                let child = entry.path.strip_prefix(&prefix[..]);
                if child.is_none_or(|name| name.contains(&b'/')) {
                    continue;
                }
                match &entry.mode[..] {
                    b"040000" => {
                        let mut file = entry.path.clone();
                        file.push(b'/');
                        file.extend_from_slice(parts[at + 1..].join("/").as_bytes());
                        found.push(file);
                    }
                    b"100644" | b"100755" => {}
                    _ => return Err(LINK),
                }
            }
            found
        }
    };
    if folders.is_empty() {
        return Err(NOTHING);
    }
    folders
        .iter()
        .map(|path| {
            // A link or a submodule part way has nothing under it, so it reads as missing.
            let entry = modes.get(&path[..]).ok_or(UNREADABLE)?;
            match &entry.mode[..] {
                b"100644" | b"100755" => Ok(entry.oid.as_str()),
                _ => Err(LINK),
            }
        })
        .collect()
}
