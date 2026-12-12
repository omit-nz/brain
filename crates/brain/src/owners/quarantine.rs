//! What an owner run's copy hands back: the objects its branch needs, read as plain files into a
//! bare repository brain made. Git never runs in the copy and none of its config, hooks, ignore
//! file or alternates is read, so a run that rewrote them gains nothing; only the bare repository
//! is looked at with git afterwards.

use std::ffi::OsStr;
use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};
use brain_platform::fs::{Privacy, create_dir_private, create_new};

use super::tree::{out, out_isolated};
use crate::room::check_room;

/// Seeds the bare repository `bare` from `person_repo` with `base`, then brings into it the
/// objects of the copy's `owner/<room>` and the ref itself. The tip it returns is the copy's own
/// word and is checked by nothing here: `None` when the copy has no such branch. The bare
/// repository must not exist; an error leaves it behind, part made, for the caller to delete.
pub fn bring_objects(
    path: &OsStr,
    person_repo: &Path,
    base: &str,
    copy: &Path,
    room: &str,
    bare: &Path,
) -> anyhow::Result<Option<String>> {
    check_room(room)?;
    let len = seed(path, person_repo, base, bare)?;
    let refname = format!("refs/heads/owner/{room}");
    let Some(tip) = read_ref(copy, &refname, len)? else {
        return Ok(None);
    };
    bring(&copy.join(".git/objects"), &bare.join("objects"), len)?;
    out_isolated(path, bare, &[&"update-ref", &refname, &tip])?;
    Ok(Some(tip))
}

/// A bare repository at `bare`, made by brain with no template, hooks or hooks path, holding
/// `base` and its history from `person_repo`; the length of an object name in it.
fn seed(path: &OsStr, person_repo: &Path, base: &str, bare: &Path) -> anyhow::Result<usize> {
    let format = out(path, person_repo, &[&"rev-parse", &"--show-object-format"])?;
    let (format, len) = match format.trim() {
        "sha1" => ("sha1", 40),
        "sha256" => ("sha256", 64),
        other => bail!("object format {other:?} is not one brain reads"),
    };
    ensure!(is_oid(base, len), "{base:?} is not one object name");
    ensure!(
        fs::symlink_metadata(bare).is_err_and(|e| e.kind() == ErrorKind::NotFound),
        "{} exists",
        bare.display()
    );
    let parent = bare.parent().context("the bare repository has no folder")?;
    create_dir_private(parent)?;
    out(
        path,
        parent,
        &[
            &"init",
            &"-q",
            &"--bare",
            &"--template=",
            &format!("--object-format={format}"),
            &bare,
        ],
    )?;
    out(
        path,
        bare,
        &[
            &"fetch",
            &"-q",
            &"--no-tags",
            &"--no-write-fetch-head",
            &person_repo,
            &base,
        ],
    )?;
    Ok(len)
}

/// The most a copy's packed-refs may hold, read: more is not a list of one person's branches.
const PACKED_REFS_MAX: u64 = 8 << 20;

/// One lower-case object name of `len` hex digits.
pub(super) fn is_oid(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The file at `names` below `top`, `None` when a name on the way is missing; every name on the
/// way must be a plain folder, and the last a plain file, never a link.
fn plain_file(top: &Path, names: &[&str]) -> anyhow::Result<Option<PathBuf>> {
    let mut at = top.to_path_buf();
    for (i, name) in names.iter().enumerate() {
        at.push(name);
        let meta = match fs::symlink_metadata(&at) {
            Ok(m) => m,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).with_context(|| at.display().to_string()),
        };
        let file = i + 1 == names.len();
        ensure!(
            if file { meta.is_file() } else { meta.is_dir() },
            "{} is not a plain {}",
            at.display(),
            if file { "file" } else { "folder" }
        );
    }
    Ok(Some(at))
}

/// The object name the copy's `refname` holds: its loose file, else its line in packed-refs.
fn read_ref(copy: &Path, refname: &str, len: usize) -> anyhow::Result<Option<String>> {
    let mut names = vec![".git"];
    names.extend(refname.split('/'));
    if let Some(file) = plain_file(copy, &names)? {
        let mut text = Vec::new();
        fs::File::open(&file)?
            .take(len as u64 + 2)
            .read_to_end(&mut text)?;
        let text = String::from_utf8(text).unwrap_or_default();
        let oid = text.strip_suffix('\n').unwrap_or(&text);
        ensure!(
            is_oid(oid, len),
            "{} is not one object name",
            file.display()
        );
        return Ok(Some(oid.to_string()));
    }
    let Some(file) = plain_file(copy, &[".git", "packed-refs"])? else {
        return Ok(None);
    };
    let mut lines = BufReader::new(fs::File::open(&file)?.take(PACKED_REFS_MAX + 1));
    let mut found = None;
    let mut seen = 0u64;
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = lines.read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        seen += n as u64;
        let text = line.strip_suffix(b"\n").unwrap_or(&line);
        // Header and peeled lines have no name after a space, or another one.
        let Some(space) = text.iter().position(|b| *b == b' ') else {
            continue;
        };
        if &text[space + 1..] == refname.as_bytes() {
            let oid = String::from_utf8_lossy(&text[..space]).into_owned();
            ensure!(
                is_oid(&oid, len),
                "{} is not one object name",
                file.display()
            );
            ensure!(
                found.replace(oid).is_none(),
                "{refname} is in packed-refs twice"
            );
        }
    }
    ensure!(
        seen <= PACKED_REFS_MAX,
        "{} is larger than any list of branches",
        file.display()
    );
    Ok(found)
}

/// What `dir` holds, each a name and whether it is a folder, `None` when `dir` is missing. A link,
/// pipe or device is an error, named or not: it is never opened.
fn listing(dir: &Path) -> anyhow::Result<Option<Vec<(String, PathBuf, bool)>>> {
    match fs::symlink_metadata(dir) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| dir.display().to_string()),
        Ok(m) => ensure!(m.is_dir(), "{} is not a plain folder", dir.display()),
    }
    let mut found = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        ensure!(
            kind.is_dir() || kind.is_file(),
            "{} is not a plain file or folder",
            entry.path().display()
        );
        found.push((
            entry.file_name().to_string_lossy().into_owned(),
            entry.path(),
            kind.is_dir(),
        ));
    }
    Ok(Some(found))
}

/// Copies the loose objects and packs of `objects`, the copy's, into `into`, the bare
/// repository's; every other name stays where it is.
fn bring(objects: &Path, into: &Path, len: usize) -> anyhow::Result<()> {
    for (name, folder, is_folder) in listing(objects)?.unwrap_or_default() {
        if !is_folder {
            continue;
        }
        let packs = name == "pack";
        if !packs && !(name.len() == 2 && is_oid(&name, 2)) {
            continue;
        }
        for (file, from, is_folder) in listing(&folder)?.unwrap_or_default() {
            let wanted = if packs {
                file.strip_prefix("pack-")
                    .and_then(|s| s.strip_suffix(".pack").or(s.strip_suffix(".idx")))
                    .is_some_and(|hash| is_oid(hash, len))
            } else {
                is_oid(&file, len - 2)
            };
            if wanted {
                ensure!(!is_folder, "{} is a folder", from.display());
                place(&from, into, &Path::new(&name).join(&file))?;
            }
        }
    }
    Ok(())
}

/// Writes the file at `from` to `rel` below `root`. A name is its content's hash, so one already
/// there is left as it is, and nothing in the bare repository is replaced; `fsck` there judges what
/// came. `listing` has checked `from` is a plain file, and a process the run left behind could
/// still swap it before it is read, which only changes what `fsck` is given.
fn place(from: &Path, root: &Path, rel: &Path) -> anyhow::Result<()> {
    let bytes = fs::read(from).with_context(|| from.display().to_string())?;
    match create_new(root, rel, &bytes, Privacy::Normal) {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        done => done?,
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use PathBuf;
    use std::fs;
    use std::process::Command;

    use brain_platform::fs::{Privacy, create_dir_private, is_link, remove, write_atomic};

    use super::*;

    /// A person's repository with one commit, a run's copy of it with `owner/app` one commit on,
    /// and a scratch home for git; nothing here touches the real one.
    pub(in crate::owners) struct Fixture {
        dir: tempfile::TempDir,
        person: PathBuf,
        pub copy: PathBuf,
        pub base: String,
        tip: String,
    }

    pub fn git_in(dir: &Path, home: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "a")
            .env("GIT_AUTHOR_EMAIL", "a@example.test")
            .env("GIT_COMMITTER_NAME", "a")
            .env("GIT_COMMITTER_EMAIL", "a@example.test")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout)
            .unwrap()
            .trim_end()
            .to_string()
    }

    pub fn put(root: &Path, rel: &str, text: &str) {
        write_atomic(root, Path::new(rel), text.as_bytes(), Privacy::Normal).unwrap();
    }

    /// Makes `at` a named pipe; false where this machine cannot make one (a `mkfifo` that leaves
    /// a plain file, as the one shipped with Git for Windows does, makes none).
    fn fifo(at: &Path) -> bool {
        let made = Command::new("mkfifo")
            .arg(at)
            .status()
            .is_ok_and(|s| s.success());
        made && fs::symlink_metadata(at).is_ok_and(|m| {
            let t = m.file_type();
            !t.is_file() && !t.is_dir() && !t.is_symlink()
        })
    }

    /// Makes `link` a link to `target`; false where this machine cannot make one.
    fn link(target: &Path, link: &Path) -> bool {
        let made = Command::new("ln")
            .arg("-s")
            .arg(target)
            .arg(link)
            .status()
            .is_ok_and(|s| s.success());
        made && is_link(link)
    }

    impl Fixture {
        pub fn new() -> Fixture {
            Fixture::with(&[])
        }

        fn with(init: &[&str]) -> Fixture {
            let dir = tempfile::tempdir().unwrap();
            let home = dir.path().join("home");
            let person = dir.path().join("person");
            let copy = dir.path().join("copy");
            create_dir_private(&home).unwrap();
            git_in(
                dir.path(),
                &home,
                &[&["init", "-q"], init, &[person.to_str().unwrap()]].concat(),
            );
            put(&person, "README.md", "hello\n");
            git_in(&person, &home, &["add", "-A"]);
            git_in(&person, &home, &["commit", "-qm", "first"]);
            let base = git_in(&person, &home, &["rev-parse", "HEAD"]);
            git_in(
                dir.path(),
                &home,
                &[
                    "clone",
                    "-q",
                    "--local",
                    "--no-checkout",
                    person.to_str().unwrap(),
                    copy.to_str().unwrap(),
                ],
            );
            git_in(&copy, &home, &["checkout", "-q", "-b", "owner/app", &base]);
            put(&copy, "work.txt", "the run's work\n");
            git_in(&copy, &home, &["add", "-A"]);
            git_in(&copy, &home, &["commit", "-qm", "work"]);
            let tip = git_in(&copy, &home, &["rev-parse", "HEAD"]);
            Fixture {
                dir,
                person,
                copy,
                base,
                tip,
            }
        }

        pub fn home(&self) -> PathBuf {
            self.dir.path().join("home")
        }

        pub fn git(&self, dir: &Path, args: &[&str]) -> String {
            git_in(dir, &self.home(), args)
        }

        pub fn bare(&self, name: &str) -> PathBuf {
            self.dir.path().join("quarantine/app").join(name)
        }

        pub fn bring(&self, bare: &Path) -> anyhow::Result<Option<String>> {
            let path = std::env::var_os("PATH").unwrap();
            bring_objects(&path, &self.person, &self.base, &self.copy, "app", bare)
        }

        /// The copy's loose file for `oid`.
        fn loose(&self, oid: &str) -> PathBuf {
            self.copy
                .join(".git/objects")
                .join(&oid[..2])
                .join(&oid[2..])
        }

        fn has(&self, bare: &Path, oid: &str) -> bool {
            Command::new("git")
                .arg("-C")
                .arg(bare)
                .args(["cat-file", "-e", oid])
                .env("HOME", self.home())
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap()
                .success()
        }
    }

    /// Moves `dir` out of the way so a link can stand where it was.
    fn move_aside(dir: &Path) {
        let aside = dir.with_extension("aside");
        assert!(
            Command::new("mv")
                .arg(dir)
                .arg(aside)
                .status()
                .unwrap()
                .success()
        );
    }

    /// Every file under `dir`, relative, sorted.
    fn files(dir: &Path) -> Vec<String> {
        fn walk(dir: &Path, rel: &str, out: &mut Vec<String>) {
            for e in fs::read_dir(dir).unwrap() {
                let e = e.unwrap();
                let name = format!("{rel}{}", e.file_name().to_string_lossy());
                if e.file_type().unwrap().is_dir() {
                    walk(&e.path(), &format!("{name}/"), out);
                } else {
                    out.push(name);
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, "", &mut out);
        out.sort();
        out
    }

    #[test]
    fn a_loose_object_comes_across_and_the_ref_is_written_there() {
        let f = Fixture::new();
        let bare = f.bare("run.git");
        assert!(
            f.loose(&f.tip).is_file(),
            "the tip must be loose in the copy"
        );
        assert_eq!(f.bring(&bare).unwrap(), Some(f.tip.clone()));
        assert!(f.has(&bare, &f.tip));
        assert!(f.has(&bare, &f.base));
        assert_eq!(f.git(&bare, &["rev-parse", "refs/heads/owner/app"]), f.tip);
        assert_eq!(f.git(&bare, &["rev-parse", "--is-bare-repository"]), "true");
    }

    #[test]
    fn the_bare_repository_has_no_hooks_and_no_hooks_path() {
        let f = Fixture::new();
        let bare = f.bare("run.git");
        f.bring(&bare).unwrap();
        let hooks: Vec<String> = files(&bare)
            .into_iter()
            .filter(|n| n.starts_with("hooks/"))
            .collect();
        assert!(hooks.is_empty(), "{hooks:?}");
        let config = fs::read_to_string(bare.join("config")).unwrap();
        assert!(!config.contains("hooksPath"), "{config}");
    }

    #[test]
    fn a_pack_comes_across() {
        let f = Fixture::new();
        f.git(&f.copy, &["repack", "-adq"]);
        assert!(!f.loose(&f.tip).exists(), "the tip must be only in a pack");
        let bare = f.bare("run.git");
        assert_eq!(f.bring(&bare).unwrap(), Some(f.tip.clone()));
        assert!(f.has(&bare, &f.tip));
        assert!(
            files(&bare.join("objects/pack"))
                .iter()
                .any(|n| n.ends_with(".pack"))
        );
    }

    #[test]
    fn a_sha256_repository_comes_across() {
        let f = Fixture::with(&["--object-format=sha256"]);
        assert_eq!(f.tip.len(), 64);
        let bare = f.bare("run.git");
        assert_eq!(f.bring(&bare).unwrap(), Some(f.tip.clone()));
        assert!(f.has(&bare, &f.tip));
        assert_eq!(
            f.git(&bare, &["rev-parse", "--show-object-format"]),
            "sha256"
        );
    }

    #[test]
    fn a_link_under_objects_is_refused() {
        // A link to a folder or a file, standing in for a loose folder, an object and a pack.
        let object = "0".repeat(38);
        let pack = format!("pack/pack-{}.pack", "0".repeat(40));
        for place in ["ab".to_string(), format!("ab/{object}"), pack] {
            let f = Fixture::new();
            let outside = f.dir.path().join("outside");
            put(f.dir.path(), "outside", "not an object\n");
            let objects = f.copy.join(".git/objects");
            let at = objects.join(&place);
            create_dir_private(at.parent().unwrap()).unwrap();
            if place == "ab" && at.exists() {
                // The fan folder itself, replaced by the link.
                move_aside(&at);
            }
            if !link(&outside, &at) {
                return;
            }
            let bare = f.bare("run.git");
            let err = f.bring(&bare).unwrap_err().to_string();
            assert!(err.contains("not a plain"), "{place}: {err}");
            assert!(f.git(&bare, &["for-each-ref"]).is_empty(), "{place}");
        }
    }

    #[test]
    fn a_folder_named_like_an_object_is_refused() {
        let f = Fixture::new();
        let fan = &f.tip[..2];
        create_dir_private(&f.copy.join(".git/objects").join(fan).join("0".repeat(38))).unwrap();
        let err = f.bring(&f.bare("loose.git")).unwrap_err().to_string();
        assert!(err.contains("is a folder"), "{err}");

        let f = Fixture::new();
        let pack = format!("pack-{}.idx", "0".repeat(40));
        create_dir_private(&f.copy.join(".git/objects/pack").join(pack)).unwrap();
        let err = f.bring(&f.bare("pack.git")).unwrap_err().to_string();
        assert!(err.contains("is a folder"), "{err}");
    }

    #[test]
    fn an_objects_folder_that_is_a_link_is_refused() {
        let f = Fixture::new();
        let objects = f.copy.join(".git/objects");
        let moved = f.dir.path().join("objects-moved");
        assert!(
            Command::new("mv")
                .arg(&objects)
                .arg(&moved)
                .status()
                .unwrap()
                .success()
        );
        if !link(&moved, &objects) {
            return;
        }
        let err = f.bring(&f.bare("run.git")).unwrap_err().to_string();
        assert!(err.contains("not a plain"), "{err}");
    }

    #[test]
    fn a_fifo_under_objects_is_refused_unread() {
        let f = Fixture::new();
        let fan = &f.tip[..2];
        let at = f.copy.join(".git/objects").join(fan).join("odd-pipe");
        if !fifo(&at) {
            return;
        }
        let err = f.bring(&f.bare("run.git")).unwrap_err().to_string();
        assert!(err.contains("not a plain"), "{err}");
    }

    #[test]
    fn everything_but_objects_and_packs_stays_behind() {
        let f = Fixture::new();
        let outside = f.dir.path().join("outside-objects");
        create_dir_private(&outside).unwrap();
        let marker = f.dir.path().join("marker");
        let git = f.copy.join(".git");
        put(
            &git,
            "objects/info/alternates",
            &format!("{}\n", outside.display()),
        );
        put(&git, "objects/info/commit-graph", "graph");
        put(&git, "objects/ab/not-an-object", "odd name");
        put(
            &git,
            "objects/zz/00000000000000000000000000000000000000",
            "not a fan folder",
        );
        put(&git, "objects/tmp_obj_1", "temporary");
        put(
            &git,
            "objects/pack/pack-0000000000000000000000000000000000000000.bitmap",
            "bitmap",
        );
        put(&git, "objects/pack/pack-short.pack", "short name");
        put(&git, "objects/pack/tmp_pack_1", "temporary");
        put(&git, "hooks/reference-transaction", "exit 1\n");
        let script = f.dir.path().join("fsmonitor.sh");
        put(
            f.dir.path(),
            "fsmonitor.sh",
            &format!("echo ran > '{}'\n", marker.display()),
        );
        let config = fs::read_to_string(git.join("config")).unwrap();
        put(
            &git,
            "config",
            &format!(
                "{config}[core]\n\thooksPath = {}\n\tfsmonitor = sh '{}'\n[alias]\n\tpoison = !true\n",
                outside.display(),
                script.display()
            ),
        );
        let bare = f.bare("run.git");
        assert_eq!(f.bring(&bare).unwrap(), Some(f.tip.clone()));
        let kept = files(&bare);
        for name in [
            "alternates",
            "commit-graph",
            "not-an-object",
            "zz/",
            "tmp_",
            ".bitmap",
            "short",
            "reference-transaction",
        ] {
            assert!(
                !kept.iter().any(|n| n.contains(name)),
                "{name} came across: {kept:?}"
            );
        }
        let config = fs::read_to_string(bare.join("config")).unwrap();
        for word in ["hooksPath", "fsmonitor", "poison", "outside"] {
            assert!(!config.contains(word), "{word}: {config}");
        }
        assert!(!marker.exists(), "git ran in the copy");
    }

    #[test]
    fn a_ref_that_is_not_one_object_name_is_refused() {
        let f = Fixture::new();
        let upper = f.tip.to_uppercase();
        let short = &f.tip[1..];
        let long = format!("{}0", f.tip);
        let two = format!("{}\n{}\n", f.tip, f.base);
        let extra = format!("{} refs/heads/main\n", f.tip);
        for (what, text) in [
            ("symref", "ref: refs/heads/main\n".to_string()),
            ("words", "not an object name at all\n".to_string()),
            ("upper case", format!("{upper}\n")),
            ("odd length", format!("{short}\n")),
            ("too long", format!("{long}\n")),
            ("two lines", two),
            ("extra text", extra),
            ("empty", String::new()),
        ] {
            put(&f.copy, ".git/refs/heads/owner/app", &text);
            let bare = f.bare(&format!("{}.git", what.replace(' ', "-")));
            assert!(f.bring(&bare).is_err(), "{what} was accepted");
            assert!(
                !bare.join("refs/heads/owner/app").exists(),
                "{what} wrote a ref"
            );
        }
    }

    #[test]
    fn a_ref_reached_through_a_link_is_refused() {
        let f = Fixture::new();
        let refs = f.copy.join(".git/refs/heads/owner/app");
        let elsewhere = f.dir.path().join("elsewhere");
        put(f.dir.path(), "elsewhere", &format!("{}\n", f.tip));
        remove(&refs).unwrap();
        if !link(&elsewhere, &refs) {
            return;
        }
        let err = f.bring(&f.bare("file.git")).unwrap_err().to_string();
        assert!(err.contains("not a plain"), "{err}");

        // A folder on the way, moved aside and linked to where the ref would be.
        let f = Fixture::new();
        let owner = f.copy.join(".git/refs/heads/owner");
        let moved = f.dir.path().join("owner-moved");
        assert!(
            Command::new("mv")
                .arg(&owner)
                .arg(&moved)
                .status()
                .unwrap()
                .success()
        );
        assert!(link(&moved, &owner));
        let err = f.bring(&f.bare("folder.git")).unwrap_err().to_string();
        assert!(err.contains("not a plain"), "{err}");
    }

    #[test]
    fn the_ref_is_read_from_packed_refs() {
        let f = Fixture::new();
        f.git(&f.copy, &["pack-refs", "--all", "--prune"]);
        assert!(!f.copy.join(".git/refs/heads/owner/app").exists());
        let packed = fs::read_to_string(f.copy.join(".git/packed-refs")).unwrap();
        assert!(
            packed.contains(&format!("{} refs/heads/owner/app", f.tip)),
            "{packed}"
        );
        let bare = f.bare("run.git");
        assert_eq!(f.bring(&bare).unwrap(), Some(f.tip.clone()));
        assert_eq!(f.git(&bare, &["rev-parse", "refs/heads/owner/app"]), f.tip);
    }

    #[test]
    fn a_packed_ref_that_is_not_one_object_name_is_refused() {
        let f = Fixture::new();
        f.git(&f.copy, &["pack-refs", "--all", "--prune"]);
        let packed = fs::read_to_string(f.copy.join(".git/packed-refs")).unwrap();
        let wrong = packed.replace(&f.tip, &f.tip[1..]);
        put(&f.copy, ".git/packed-refs", &wrong);
        let err = f.bring(&f.bare("run.git")).unwrap_err().to_string();
        assert!(err.contains("not one object name"), "{err}");
    }

    #[test]
    fn a_packed_refs_larger_than_any_branch_list_is_refused() {
        let f = Fixture::new();
        let filler = "#".repeat(1 << 20);
        let text = (0..9).map(|_| format!("{filler}\n")).collect::<String>();
        put(&f.copy, ".git/packed-refs", &text);
        remove(&f.copy.join(".git/refs/heads/owner/app")).unwrap();
        let err = f.bring(&f.bare("run.git")).unwrap_err().to_string();
        assert!(err.contains("larger than any list"), "{err}");
    }

    #[test]
    fn a_packed_refs_that_is_a_link_is_refused() {
        let f = Fixture::new();
        remove(&f.copy.join(".git/refs/heads/owner/app")).unwrap();
        put(
            f.dir.path(),
            "elsewhere",
            &format!("{} refs/heads/owner/app\n", f.tip),
        );
        if !link(
            &f.dir.path().join("elsewhere"),
            &f.copy.join(".git/packed-refs"),
        ) {
            return;
        }
        let err = f.bring(&f.bare("run.git")).unwrap_err().to_string();
        assert!(err.contains("not a plain"), "{err}");
    }

    #[test]
    fn a_dot_git_that_is_a_link_is_refused() {
        let f = Fixture::new();
        let moved = f.dir.path().join("git-moved");
        assert!(
            Command::new("mv")
                .arg(f.copy.join(".git"))
                .arg(&moved)
                .status()
                .unwrap()
                .success()
        );
        if !link(&moved, &f.copy.join(".git")) {
            return;
        }
        let err = f.bring(&f.bare("run.git")).unwrap_err().to_string();
        assert!(err.contains("not a plain"), "{err}");
    }

    #[test]
    fn a_fifo_as_the_ref_is_refused_unread() {
        let f = Fixture::new();
        let at = f.copy.join(".git/refs/heads/owner/app");
        remove(&at).unwrap();
        if !fifo(&at) {
            return;
        }
        let err = f.bring(&f.bare("run.git")).unwrap_err().to_string();
        assert!(err.contains("not a plain"), "{err}");
    }

    #[test]
    fn a_ref_packed_twice_is_refused() {
        let f = Fixture::new();
        f.git(&f.copy, &["pack-refs", "--all", "--prune"]);
        let packed = fs::read_to_string(f.copy.join(".git/packed-refs")).unwrap();
        let line = format!("{} refs/heads/owner/app\n", f.tip);
        put(&f.copy, ".git/packed-refs", &format!("{packed}{line}"));
        let err = f.bring(&f.bare("run.git")).unwrap_err().to_string();
        assert!(err.contains("twice"), "{err}");
    }

    #[test]
    fn a_base_object_the_copy_names_otherwise_is_never_overwritten() {
        let f = Fixture::new();
        let theirs = f.loose(&f.base);
        let bytes = fs::read(&theirs).unwrap();
        // Git leaves a loose object read-only, which Windows will not rename over.
        remove(&theirs).unwrap();
        put(
            &f.copy,
            &format!(".git/objects/{}/{}", &f.base[..2], &f.base[2..]),
            "not the base commit",
        );
        let bare = f.bare("run.git");
        assert_eq!(f.bring(&bare).unwrap(), Some(f.tip.clone()));
        let there = bare.join("objects").join(&f.base[..2]).join(&f.base[2..]);
        assert_eq!(fs::read(there).unwrap(), bytes);
    }

    #[test]
    fn a_copy_with_no_ref_gives_none() {
        let f = Fixture::new();
        f.git(&f.copy, &["checkout", "-q", "--detach"]);
        f.git(&f.copy, &["branch", "-D", "owner/app"]);
        let bare = f.bare("run.git");
        assert_eq!(f.bring(&bare).unwrap(), None);
        assert!(f.git(&bare, &["for-each-ref"]).is_empty());
    }

    #[test]
    fn a_bare_repository_that_exists_is_refused() {
        let f = Fixture::new();
        let bare = f.bare("run.git");
        create_dir_private(&bare).unwrap();
        put(&bare, "mine", "keep");
        let err = f.bring(&bare).unwrap_err().to_string();
        assert!(err.contains("exists"), "{err}");
        assert_eq!(files(&bare), ["mine"]);
    }

    #[test]
    fn a_room_that_is_not_one_name_is_refused() {
        let f = Fixture::new();
        let path = std::env::var_os("PATH").unwrap();
        for room in ["", "..", "a/b", "a\\b", "../app"] {
            let bare = f.bare("run.git");
            let err = bring_objects(&path, &f.person, &f.base, &f.copy, room, &bare);
            assert!(err.is_err(), "{room:?}");
            assert!(!bare.exists(), "{room:?} made a repository");
        }
    }

    #[test]
    fn a_base_that_is_not_an_object_name_is_refused() {
        let f = Fixture::new();
        let path = std::env::var_os("PATH").unwrap();
        for base in ["", "--upload-pack=true", "main", &f.base[1..]] {
            let bare = f.bare("run.git");
            let r = bring_objects(&path, &f.person, base, &f.copy, "app", &bare);
            assert!(r.is_err(), "{base:?}");
        }
    }
}
