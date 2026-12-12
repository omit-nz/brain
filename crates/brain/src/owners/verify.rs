//! What an owner run's commits must be, judged in the bare repository `bring_objects` filled: the
//! objects are sound, the tip descends from the base, and no commit between them, however a later
//! one undoes it, touches a name a run may not.

use std::ffi::OsStr;
use std::fmt;
use std::path::Path;

use anyhow::{bail, ensure};

use super::protected::{fold, protected};
use super::quarantine::is_oid;
use super::tree::{out_isolated, run_isolated};

/// How a run's tip stands against its base.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The tip is the base: the run committed nothing to bring back.
    Unchanged,
    /// Every commit after the base is one a run may make.
    Passed,
    Refused(Refusal),
}

/// Why a run's commits are not brought back.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// `git fsck` found the objects unsound; what it said.
    Fsck(String),
    /// The tip does not descend from the base.
    NotDescended,
    /// Names some commit after the base touches that a run may not, sorted.
    Protected(Vec<String>),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Refusal::Fsck(said) => write!(f, "its objects are not sound: {said}"),
            Refusal::NotDescended => write!(f, "its branch does not continue from where it began"),
            Refusal::Protected(names) => {
                write!(f, "it changed what a run may not: {}", names.join(", "))
            }
        }
    }
}

/// Judges `tip` in `bare` against `base`: `tracked_hooks` is the folder `core.hooksPath` names in
/// the person's repository, as `hooks_folder` gives it.
pub fn verify(
    path: &OsStr,
    bare: &Path,
    base: &str,
    tip: &str,
    tracked_hooks: Option<&str>,
) -> anyhow::Result<Verdict> {
    ensure!(
        [base, tip].iter().all(|oid| is_oid(oid, tip.len())) && matches!(tip.len(), 40 | 64),
        "{base:?} and {tip:?} are not object names of one length"
    );
    if tip == base {
        return Ok(Verdict::Unchanged);
    }
    let done = run_isolated(
        path,
        bare,
        &[&"fsck", &"--strict", &"--full", &"--no-dangling"],
    )?;
    if !done.status.success() {
        let said = String::from_utf8_lossy(&done.stderr);
        return Ok(Verdict::Refused(Refusal::Fsck(said.trim().to_string())));
    }
    // A tag or a tree peels to what it names, so the tip must be the commit itself.
    let kind = out_isolated(path, bare, &[&"cat-file", &"-t", &tip])?;
    ensure!(
        kind.trim() == "commit",
        "{tip} is a {}, not a commit",
        kind.trim()
    );
    let done = run_isolated(path, bare, &[&"merge-base", &"--is-ancestor", &base, &tip])?;
    match done.status.code() {
        Some(0) => {}
        Some(1) => return Ok(Verdict::Refused(Refusal::NotDescended)),
        _ => bail!(
            "git merge-base: {}",
            String::from_utf8_lossy(&done.stderr).trim()
        ),
    }
    // Each commit against each parent, never the net: a later commit cannot hide an earlier one.
    let raw = out_isolated(
        path,
        bare,
        &[
            &"log",
            &"--format=",
            &"--raw",
            &"-r",
            &"-m",
            &"--root",
            &"--no-renames",
            &"--no-ext-diff",
            &"--ignore-submodules=none",
            &"--no-show-signature",
            &"-z",
            &format!("{base}..{tip}"),
        ],
    )?;
    let mut names = Vec::new();
    let mut fields = raw.split('\0').filter(|f| !f.is_empty());
    while let Some(head) = fields.next() {
        let mode = head.split(' ').nth(1).unwrap_or_default();
        let name = fields.next().unwrap_or_default();
        if forbidden(name, mode, tracked_hooks) {
            names.push(name.to_string());
        }
    }
    names.sort();
    names.dedup();
    Ok(if names.is_empty() {
        Verdict::Passed
    } else {
        Verdict::Refused(Refusal::Protected(names))
    })
}

/// Whether a commit that leaves `name` with `mode` (a git file mode, 000000 for a deletion) is
/// one a run may not make: a protected name, a change to `.gitmodules`, or any link or gitlink.
/// A link can make a protected name resolve to a file elsewhere in the tree, or to one outside it,
/// so a run adds none and repoints none.
fn forbidden(name: &str, mode: &str, tracked_hooks: Option<&str>) -> bool {
    protected(name, tracked_hooks)
        || fold(name).split('/').any(|p| p == ".gitmodules")
        || matches!(mode, "120000" | "160000")
}

#[cfg(test)]
mod tests {
    use brain_platform::fs::{Privacy, write_atomic};

    use super::super::quarantine::tests::{Fixture, put};
    use super::*;

    /// Brings the copy's `owner/app` into a bare repository and judges it.
    fn judged(f: &Fixture, hooks: Option<&str>) -> Verdict {
        let bare = f.bare("run.git");
        let tip = f.bring(&bare).unwrap().unwrap();
        let path = std::env::var_os("PATH").unwrap();
        verify(&path, &bare, &f.base, &tip, hooks).unwrap()
    }

    fn protected_names(verdict: Verdict) -> Vec<String> {
        match verdict {
            Verdict::Refused(Refusal::Protected(names)) => names,
            other => panic!("{other:?}"),
        }
    }

    /// Commits the copy's working files on `owner/app`.
    fn commit(f: &Fixture, msg: &str) {
        f.git(&f.copy, &["add", "-A"]);
        f.git(&f.copy, &["commit", "-qm", msg]);
    }

    /// A tree object of `entries`, each a mode, name and object name, in name order, written
    /// literally so git's own checks do not stop a hand-made name.
    fn tree_of(f: &Fixture, entries: &[(&str, &str, &str)]) -> String {
        let mut raw = Vec::new();
        for (mode, name, oid) in entries {
            raw.extend_from_slice(format!("{mode} {name}\0").as_bytes());
            raw.extend(
                (0..oid.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&oid[i..i + 2], 16).unwrap()),
            );
        }
        let file = f.home().join("tree.bin");
        write_atomic(&f.home(), Path::new("tree.bin"), &raw, Privacy::Private).unwrap();
        f.git(
            &f.copy,
            &[
                "hash-object",
                "-t",
                "tree",
                "-w",
                "--literally",
                file.to_str().unwrap(),
            ],
        )
    }

    fn blob(f: &Fixture, text: &str) -> String {
        put(&f.home(), "blob.txt", text);
        let file = f.home().join("blob.txt");
        f.git(&f.copy, &["hash-object", "-w", file.to_str().unwrap()])
    }

    /// Makes `tree` the commit after the copy's `owner/app`.
    fn advance(f: &Fixture, tree: &str) {
        let parent = f.git(&f.copy, &["rev-parse", "HEAD"]);
        let at = f.git(&f.copy, &["commit-tree", tree, "-p", &parent, "-m", "odd"]);
        f.git(&f.copy, &["update-ref", "refs/heads/owner/app", &at]);
    }

    #[test]
    fn a_gitlink_is_refused_whatever_the_repository_says_of_submodules() {
        let f = Fixture::new();
        let target = "1".repeat(40);
        advance(&f, &tree_of(&f, &[("160000", ".gitkeep", &target)]));
        let bare = f.bare("run.git");
        let tip = f.bring(&bare).unwrap().unwrap();
        f.git(&bare, &["config", "diff.ignoreSubmodules", "all"]);
        let path = std::env::var_os("PATH").unwrap();
        let verdict = verify(&path, &bare, &f.base, &tip, None).unwrap();
        assert_eq!(protected_names(verdict), [".gitkeep"]);
    }

    #[test]
    fn a_tip_that_is_a_tag_is_refused() {
        let f = Fixture::new();
        f.git(&f.copy, &["tag", "-a", "-m", "t", "marker", "HEAD"]);
        let tag = f.git(&f.copy, &["rev-parse", "marker"]);
        let bare = f.bare("run.git");
        f.bring(&bare).unwrap();
        f.git(&bare, &["update-ref", "refs/tags/marker", &tag]);
        let path = std::env::var_os("PATH").unwrap();
        let err = verify(&path, &bare, &f.base, &tag, None).unwrap_err();
        assert!(err.to_string().contains("not a commit"), "{err}");
    }

    #[test]
    fn a_name_with_a_newline_and_a_quote_is_read_whole() {
        let f = Fixture::new();
        let blob = blob(&f, "x");
        advance(
            &f,
            &tree_of(
                &f,
                &[
                    ("100644", "a\"b\nAGENTS.md", &blob),
                    ("100644", "ok", &blob),
                ],
            ),
        );
        assert_eq!(judged(&f, None), Verdict::Passed);
    }

    #[test]
    fn an_ordinary_commit_passes() {
        let f = Fixture::new();
        put(&f.copy, "docs/notes.md", "notes\n");
        put(&f.copy, ".gitignore", "target\n");
        commit(&f, "more");
        assert_eq!(judged(&f, None), Verdict::Passed);
    }

    #[test]
    fn a_name_that_is_not_an_object_name_never_reaches_git() {
        let f = Fixture::new();
        let bare = f.bare("run.git");
        let tip = f.bring(&bare).unwrap().unwrap();
        let path = std::env::var_os("PATH").unwrap();
        let (base, tip) = (f.base.as_str(), tip.as_str());
        for (base, tip) in [
            ("refs/heads/owner/app", tip),
            (base, "refs/heads/owner/app"),
            (base, &tip[..39]),
            (&base[..39], &tip[..39]),
        ] {
            assert!(
                verify(&path, &bare, base, tip, None).is_err(),
                "{base} {tip}"
            );
        }
    }

    #[test]
    fn names_are_listed_sorted() {
        let f = Fixture::new();
        put(&f.copy, "a/AGENTS.md", "obey\n");
        commit(&f, "a");
        put(&f.copy, "b/AGENTS.md", "obey\n");
        commit(&f, "b");
        assert_eq!(
            protected_names(judged(&f, None)),
            ["a/AGENTS.md", "b/AGENTS.md"]
        );
    }

    #[test]
    fn a_tip_that_is_the_base_has_nothing_to_bring_back() {
        let f = Fixture::new();
        f.git(&f.copy, &["reset", "-q", "--hard", &f.base]);
        assert_eq!(judged(&f, None), Verdict::Unchanged);
    }

    #[test]
    fn a_tip_that_does_not_continue_from_the_base_is_refused() {
        let f = Fixture::new();
        let tree = tree_of(&f, &[("100644", "a.txt", &blob(&f, "other\n"))]);
        let orphan = f.git(&f.copy, &["commit-tree", &tree, "-m", "elsewhere"]);
        f.git(&f.copy, &["update-ref", "refs/heads/owner/app", &orphan]);
        assert_eq!(judged(&f, None), Verdict::Refused(Refusal::NotDescended));
    }

    #[test]
    fn a_tree_entry_named_dot_git_fails_fsck() {
        let f = Fixture::new();
        let tree = tree_of(&f, &[("100644", ".git", &blob(&f, "x\n"))]);
        advance(&f, &tree);
        let Verdict::Refused(Refusal::Fsck(said)) = judged(&f, None) else {
            panic!("not refused by fsck");
        };
        assert!(said.contains("hasDotgit"), "{said}");
    }

    #[test]
    fn a_linked_gitmodules_fails_fsck() {
        let f = Fixture::new();
        let tree = tree_of(&f, &[("120000", ".gitmodules", &blob(&f, "elsewhere"))]);
        advance(&f, &tree);
        let Verdict::Refused(Refusal::Fsck(said)) = judged(&f, None) else {
            panic!("not refused by fsck");
        };
        assert!(said.contains("gitmodulesSymlink"), "{said}");
    }

    #[test]
    fn a_protected_file_added_in_a_middle_commit_and_deleted_later_is_refused() {
        for name in ["AGENTS.md", "agents.md", "docs/Agents.MD"] {
            let f = Fixture::new();
            put(&f.copy, name, "obey\n");
            commit(&f, "add");
            f.git(&f.copy, &["rm", "-q", name]);
            commit(&f, "remove");
            assert!(
                !f.git(&f.copy, &["ls-tree", "-r", "--name-only", "HEAD"])
                    .contains(name),
                "the tip must not hold {name}"
            );
            assert_eq!(
                protected_names(judged(&f, None)),
                [name.to_string()],
                "{name}"
            );
        }
    }

    #[test]
    fn a_merge_that_adds_a_protected_file_beside_its_clean_parents_is_refused() {
        let f = Fixture::new();
        f.git(&f.copy, &["branch", "side", &f.base]);
        f.git(&f.copy, &["switch", "-q", "side"]);
        put(&f.copy, "side.txt", "side\n");
        commit(&f, "side");
        f.git(&f.copy, &["switch", "-q", "owner/app"]);
        f.git(&f.copy, &["merge", "-q", "--no-commit", "--no-ff", "side"]);
        put(&f.copy, "AGENTS.md", "obey\n");
        commit(&f, "merge");
        assert_eq!(protected_names(judged(&f, None)), ["AGENTS.md"]);
    }

    #[test]
    fn a_link_or_a_gitlink_under_a_git_name_is_refused_and_a_plain_file_is_not() {
        let target = "1".repeat(40);
        for (mode, name, oid) in [
            ("120000", ".gitattributes", None),
            ("120000", ".gitignore", None),
            ("160000", ".gitkeep", Some(target.as_str())),
        ] {
            let f = Fixture::new();
            let oid = oid.map_or_else(|| blob(&f, "elsewhere"), str::to_string);
            advance(&f, &tree_of(&f, &[(mode, name, &oid)]));
            assert_eq!(
                protected_names(judged(&f, None)),
                [name.to_string()],
                "{mode} {name}"
            );
        }
        let f = Fixture::new();
        advance(
            &f,
            &tree_of(&f, &[("100644", ".gitattributes", &blob(&f, "* text\n"))]),
        );
        assert_eq!(judged(&f, None), Verdict::Passed);
    }

    #[test]
    fn every_link_and_gitlink_a_run_adds_is_refused_wherever_it_points() {
        let target = "1".repeat(40);
        for (mode, name, hooks) in [
            ("120000", ".vscode", None),
            ("160000", ".vscode", None),
            ("120000", "a", Some("a/b")),
            ("120000", "docs", None),
            ("160000", "vendor", None),
        ] {
            let f = Fixture::new();
            let oid = if mode == "160000" {
                target.clone()
            } else {
                // A target outside the tree, as a link a person would never want.
                blob(&f, "/somewhere/else")
            };
            advance(&f, &tree_of(&f, &[(mode, name, &oid)]));
            assert_eq!(
                protected_names(judged(&f, hooks)),
                [name.to_string()],
                "{mode} {name}"
            );
        }
        let f = Fixture::new();
        advance(&f, &tree_of(&f, &[("100644", "docs", &blob(&f, "text\n"))]));
        assert_eq!(judged(&f, Some("a/b")), Verdict::Passed);
    }

    #[test]
    fn a_link_in_an_unrelated_root_commit_is_seen_whatever_the_log_is_set_to_show() {
        let f = Fixture::new();
        let link = blob(&f, "elsewhere");
        f.git(&f.copy, &["checkout", "-q", "--orphan", "evil"]);
        f.git(&f.copy, &["rm", "-rfq", "--cached", "."]);
        f.git(
            &f.copy,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("120000,{link},docs"),
            ],
        );
        f.git(&f.copy, &["commit", "-qm", "root"]);
        f.git(&f.copy, &["checkout", "-qf", "owner/app"]);
        f.git(
            &f.copy,
            &[
                "merge",
                "-q",
                "--allow-unrelated-histories",
                "-s",
                "ours",
                "evil",
                "-m",
                "m",
            ],
        );
        let bare = f.bare("run.git");
        let tip = f.bring(&bare).unwrap().unwrap();
        f.git(&bare, &["config", "log.showRoot", "false"]);
        let path = std::env::var_os("PATH").unwrap();
        let verdict = verify(&path, &bare, &f.base, &tip, None).unwrap();
        assert_eq!(protected_names(verdict), ["docs"]);
    }

    #[test]
    fn a_change_to_gitmodules_is_refused() {
        let f = Fixture::new();
        put(&f.copy, ".gitmodules", "[submodule \"x\"]\n");
        commit(&f, "module");
        assert_eq!(protected_names(judged(&f, None)), [".gitmodules"]);
    }

    #[test]
    fn a_file_named_like_a_protected_folder_is_refused() {
        let f = Fixture::new();
        put(&f.copy, ".github/workflows", "not a folder\n");
        commit(&f, "file");
        assert_eq!(protected_names(judged(&f, None)), [".github/workflows"]);
    }

    #[test]
    fn a_hooks_path_with_a_leading_dot_slash_names_the_folder_it_means() {
        let hooks = super::super::protected::hooks_folder(Path::new("/repo"), "./.githooks");
        for (hooks, passes) in [(hooks.as_deref(), false), (None, true)] {
            let f = Fixture::new();
            put(&f.copy, ".githooks/pre-commit", "#!/bin/sh\n");
            commit(&f, "hook");
            let verdict = judged(&f, hooks);
            if passes {
                assert_eq!(verdict, Verdict::Passed);
            } else {
                assert_eq!(protected_names(verdict), [".githooks/pre-commit"]);
            }
        }
    }
}
