//! The repository a folder is in, read from its files: no git is run.

use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    /// The top folder; a worktree's is its main repository's.
    pub top: PathBuf,
    /// Its origin, in the form `remote_form` gives.
    pub remote: Option<String>,
}

/// The repository `cwd` is in. A worktree resolves to its main repository and a submodule is its
/// own; a folder in none, or whose `.git` file points nowhere, is `None`.
pub fn resolve(cwd: &Path) -> Option<Repo> {
    let top = cwd.ancestors().find(|a| a.join(".git").exists())?;
    let dot = top.join(".git");
    if dot.is_dir() {
        return Some(repo(top.to_path_buf(), &dot));
    }
    let pointer = fs::read_to_string(&dot).ok()?;
    let gitdir = plain(&top.join(pointer.strip_prefix("gitdir:")?.trim()));
    if !gitdir.is_dir() {
        return None;
    }
    let Ok(common) = fs::read_to_string(gitdir.join("commondir")) else {
        return Some(repo(top.to_path_buf(), &gitdir));
    };
    let common = plain(&gitdir.join(common.trim()));
    // A bare repository's worktrees have no folder above their git folder.
    let main = match common.file_name() {
        Some(name) if name == ".git" => common.parent().unwrap_or(&common).to_path_buf(),
        _ => common.clone(),
    };
    Some(repo(main, &common))
}

fn repo(top: PathBuf, gitdir: &Path) -> Repo {
    let config = fs::read_to_string(gitdir.join("config")).unwrap_or_default();
    Repo {
        top,
        remote: origin(&config).map(remote_form),
    }
}

/// The url of `origin` in a git config.
fn origin(config: &str) -> Option<&str> {
    let mut lines = config.lines().map(str::trim);
    lines.find(|l| l.split_whitespace().eq(["[remote", "\"origin\"]"]))?;
    lines
        .take_while(|l| !l.starts_with('['))
        .find_map(|l| l.strip_prefix("url")?.trim_start().strip_prefix('='))
        .map(str::trim)
}

/// `path` with every `.` and `..` taken out by its text alone.
fn plain(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

/// A remote in one form however it was written: host and path in lowercase, with no scheme,
/// user, port or `.git`.
pub fn remote_form(url: &str) -> String {
    let url = url.trim().to_lowercase();
    let rest = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, rest)| rest);
    let (host, path) = rest.split_once(['/', ':']).unwrap_or((rest, ""));
    // After a host and a colon, a port is digits up to the next slash; anything else is the path.
    let path = match path.split_once('/') {
        Some((port, path)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => path,
        _ => path,
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    format!("{host}/{path}")
}
