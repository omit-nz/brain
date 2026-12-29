//! The sources `names.toml` and `--list` name. Every name here is made up.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use brain_names::{Edge, NoGitSource, Record, SOURCES_FILE, Source, Wanted, load};
use tempfile::TempDir;

fn unread() -> Result<Vec<Record>, &'static str> {
    Err("x")
}

struct Home(TempDir);

impl Home {
    fn new() -> Home {
        let home = Home(tempfile::tempdir().unwrap());
        fs::create_dir_all(home.config()).unwrap();
        home
    }

    fn path(&self, rel: &str) -> PathBuf {
        rel.split('/')
            .fold(self.0.path().to_path_buf(), |at, part| at.join(part))
    }

    fn config(&self) -> PathBuf {
        self.path("config")
    }

    fn put(&self, rel: &str, text: &str) -> PathBuf {
        let at = self.path(rel);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(&at, text).unwrap();
        at
    }

    fn toml(&self, text: &str) {
        self.put("config/names.toml", text);
    }

    /// A repo at `rel` holding `files`, committed on `main`.
    fn repo(&self, rel: &str, files: &[(&str, &str)]) -> PathBuf {
        let repo = self.path(rel);
        fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        for (file, text) in files {
            self.put(&format!("{rel}/{file}"), text);
        }
        commit(&repo);
        repo
    }

    fn load(&self, lists: &[PathBuf], rev: Option<&str>) -> anyhow::Result<Vec<Source>> {
        let config = self.config();
        load(&Wanted {
            config: Some(&config),
            lists,
            rev,
            records: &unread,
        })
    }
}

/// git with nothing a hook hands down, or the tests fail inside one.
fn plain_git() -> Command {
    let listed = Command::new("git")
        .args(["rev-parse", "--local-env-vars"])
        .output()
        .unwrap();
    let mut command = Command::new("git");
    for name in String::from_utf8(listed.stdout).unwrap().lines() {
        command.env_remove(name);
    }
    command.env_remove("GIT_NAMESPACE");
    command
}

/// Writes `text` as a blob of `repo`, and gives its id.
fn blob(repo: &Path, text: &str) -> String {
    let mut child = plain_git()
        .arg("-C")
        .arg(repo)
        .args(["hash-object", "-w", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn git(repo: &Path, args: &[&str]) -> String {
    let out = plain_git()
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn commit(repo: &Path) {
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "--allow-empty", "-m", "c"]);
}

/// Puts `path` in the index with `mode`, its blob holding `text`, and commits it.
fn commit_as(repo: &Path, mode: &str, path: &str, text: &str) {
    let oid = blob(repo, text);
    let oid = if mode == "160000" {
        git(repo, &["rev-parse", "HEAD"])
    } else {
        oid
    };
    let entry = format!("{mode},{oid},{path}");
    git(repo, &["update-index", "--add", "--cacheinfo", &entry]);
    git(repo, &["commit", "-q", "-m", "c"]);
}

/// Puts bytes git cannot read where `repo` keeps the loose object `id`.
fn corrupt(repo: &Path, id: &str) {
    let object = repo.join(".git/objects").join(&id[..2]).join(&id[2..]);
    fs::create_dir_all(object.parent().unwrap()).unwrap();
    // git writes its objects read only.
    if object.exists() {
        fs::remove_file(&object).unwrap();
    }
    fs::write(&object, "not an object").unwrap();
}

fn files(pattern: &Path) -> String {
    format!("[[source]]\nfiles = '{}'\n", pattern.display())
}

fn from_git(repo: &Path, rev: &str, files: &str) -> String {
    format!(
        "[[source]]\ngit = '{}'\nref = '{rev}'\nfiles = '{files}'\n",
        repo.display()
    )
}

/// The lines of `text` any source names, every source usable.
fn named(sources: &[Source], text: &str) -> Vec<u32> {
    let mut lines: Vec<u32> = sources
        .iter()
        .flat_map(|s| {
            s.names
                .as_ref()
                .unwrap_or_else(|why| panic!("{}: {why}", s.shown))
                .find(text.as_bytes(), Edge::Inside)
                .expect("a short text")
        })
        .collect();
    lines.sort_unstable();
    lines.dedup();
    lines
}

/// Everything said about what could not be used, one failure or one line a source.
fn failures(loaded: anyhow::Result<Vec<Source>>) -> Vec<String> {
    match loaded {
        Err(e) => vec![format!("{e:#}")],
        Ok(sources) => sources
            .iter()
            .filter_map(|s| Some(format!("{}: {}", s.shown, s.names.as_ref().err()?)))
            .collect(),
    }
}

#[test]
fn every_file_of_every_source_is_one_set_of_names() {
    let h = Home::new();
    h.put("clients/one/names.txt", "Zorblat\n");
    h.put("clients/two/names.txt", "Quillon\n");
    h.put("clients/readme.md", "not a client folder");
    let repo = h.repo("repo", &[("clients/three/names.txt", "Vantablue\n")]);
    let extra = h.put("extra.txt", "Globex\n");
    h.toml(&format!(
        "{}{}",
        files(&h.path("clients/*/names.txt")),
        from_git(&repo, "main", "clients/*/names.txt")
    ));
    let sources = h.load(&[extra], None).unwrap();
    let text = "zorblat\nquillon\nno\nvantablue\nglobex";
    assert_eq!(named(&sources, text), [1, 2, 4, 5]);
    assert_eq!(sources.len(), 3);
    assert!(
        sources[0].shown.starts_with("files = "),
        "{}",
        sources[0].shown
    );
    assert!(
        sources[1].shown.starts_with("git = "),
        "{}",
        sources[1].shown
    );
    assert!(
        sources[2].shown.starts_with("--list "),
        "{}",
        sources[2].shown
    );
}

#[test]
fn a_git_source_knows_what_the_working_tree_lost() {
    let h = Home::new();
    let repo = h.repo("repo", &[("names.txt", "Zorblat\n")]);
    fs::remove_file(repo.join("names.txt")).unwrap();
    h.toml(&from_git(&repo, "main", "names.txt"));
    assert_eq!(named(&h.load(&[], None).unwrap(), "zorblat"), [1]);
}

#[test]
fn the_configured_ref_is_read_not_head_and_rev_adds_to_it() {
    let h = Home::new();
    let repo = h.repo("repo", &[("names.txt", "Zorblat\n")]);
    git(&repo, &["checkout", "-q", "-b", "next"]);
    h.put("repo/names.txt", "Quillon\n");
    commit(&repo);
    let other = h.repo("other", &[("names.txt", "Globex\n")]);
    h.toml(&format!(
        "{}{}",
        from_git(&repo, "main", "names.txt"),
        from_git(&other, "main", "names.txt")
    ));
    let text = "zorblat\nquillon\nglobex";
    assert_eq!(named(&h.load(&[], None).unwrap(), text), [1, 3]);
    let next = git(&repo, &["rev-parse", "next"]);
    assert_eq!(named(&h.load(&[], Some(&next)).unwrap(), text), [1, 2, 3]);
}

#[test]
fn a_rev_no_repo_has_or_that_no_source_can_read_is_an_error() {
    let h = Home::new();
    let repo = h.repo("repo", &[("names.txt", "Zorblat\n")]);
    h.toml(&from_git(&repo, "main", "names.txt"));
    let absent = "0".repeat(40);
    let error = h.load(&[], Some(&absent)).err().expect("no repo has it");
    assert!(error.to_string().contains("has the rev"), "{error}");
    let list = h.put("clients/one/names.txt", "Zorblat\n");
    h.toml(&files(&list));
    let error = h.load(&[], Some("main")).err().expect("no git source");
    assert!(error.is::<NoGitSource>(), "{error}");
}

#[test]
fn a_tag_on_a_file_named_ambiguous_is_not_called_ambiguous() {
    let h = Home::new();
    let repo = h.repo("repo", &[("names.txt", "Zorblat\n")]);
    let file = blob(&repo, "x\n");
    git(&repo, &["update-ref", "refs/tags/fix/ambiguous", &file]);
    h.toml(&from_git(&repo, "fix/ambiguous", "names.txt"));
    let said = format!("{:?}", failures(h.load(&[], None)));
    assert!(said.contains("cannot be read by git"), "{said}");
}

#[test]
fn a_rev_that_is_not_a_full_commit_id_is_refused() {
    let h = Home::new();
    let repo = h.repo("repo", &[("names.txt", "Zorblat\n")]);
    h.toml(&from_git(&repo, "main", "names.txt"));
    let id = git(&repo, &["rev-parse", "main"]);
    let short = git(&repo, &["rev-parse", "--short", "main"]);
    let parent = format!("{id}^0");
    for rev in ["main", "HEAD", "head", "-x", "", &short, &parent] {
        let error = h.load(&[], Some(rev)).err().expect(rev);
        assert!(
            error.to_string().contains("git rev-parse"),
            "{rev}: {error}"
        );
    }
    assert!(h.load(&[], Some(&id)).is_ok());
}

#[test]
fn an_id_git_takes_elsewhere_or_cannot_read_is_an_error() {
    let h = Home::new();
    let repo = h.repo("repo", &[("names.txt", "Zorblat\n")]);
    git(&repo, &["tag", "-a", "v1", "-m", "v1"]);
    h.toml(&from_git(&repo, "main", "names.txt"));
    let tag = git(&repo, &["rev-parse", "v1"]);
    let said = format!("{:?}", failures(h.load(&[], Some(&tag))));
    assert!(said.contains("cannot be read by git"), "{said}");
    let id = git(&repo, &["rev-parse", "main"]);
    h.put("repo/x.txt", "x\n");
    commit(&repo);
    corrupt(&repo, &id);
    let said = format!("{:?}", failures(h.load(&[], Some(&id))));
    assert!(said.contains("cannot be read by git"), "{said}");
}

#[test]
fn an_id_from_a_linked_worktree_reads_what_that_branch_added() {
    let h = Home::new();
    let repo = h.repo("repo", &[("names.txt", "Zorblat\n")]);
    let linked = h.path("linked");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "next",
            linked.to_str().unwrap(),
        ],
    );
    h.put("linked/names.txt", "Zorblat\nQuillon\n");
    commit(&linked);
    let id = git(&linked, &["rev-parse", "HEAD"]);
    h.toml(&from_git(&repo, "main", "names.txt"));
    assert_eq!(named(&h.load(&[], Some(&id)).unwrap(), "quillon"), [1]);
}

#[test]
fn a_rev_git_cannot_read_in_one_repo_is_not_a_rev_it_lacks() {
    let h = Home::new();
    let good = h.repo("good", &[("names.txt", "Globex\n")]);
    let id = git(&good, &["rev-parse", "HEAD"]);
    // A branch by the id's name, which git calls ambiguous, and an object by that id it cannot read.
    let unclear = h.repo("unclear", &[("names.txt", "Zorblat\n")]);
    git(&unclear, &["branch", &id]);
    let failing = h.repo("failing", &[("names.txt", "Zorblat\n")]);
    corrupt(&failing, &id);
    for (second, why) in [
        (unclear, "more than one"),
        (failing, "cannot be read by git"),
    ] {
        h.toml(&format!(
            "{}{}",
            from_git(&good, "main", "names.txt"),
            from_git(&second, "main", "names.txt")
        ));
        let said = failures(h.load(&[], Some(&id)));
        assert_eq!(said.len(), 1, "{second:?}: {said:?}");
        assert!(said[0].contains(why), "{second:?}: {said:?}");
    }
}

#[test]
fn a_link_under_the_star_of_a_git_source_is_refused() {
    let h = Home::new();
    let repo = h.repo("repo", &[("clients/one/names.txt", "Zorblat\n")]);
    commit_as(&repo, "120000", "clients/two", "one");
    h.toml(&from_git(&repo, "main", "clients/*/names.txt"));
    let said = failures(h.load(&[], None));
    assert_eq!(said.len(), 1, "{said:?}");
}

#[test]
fn a_source_that_cannot_be_used_is_an_error() {
    let h = Home::new();
    h.put("clients/one/names.txt", "Zorblat\n");
    h.put("clients/two/other.txt", "Zorblat\n");
    h.put("comments.txt", "# Zorblat\n");
    h.put("nul.txt", "Zorblat\0");
    fs::write(h.path("latin.txt"), b"Zorbl\xe4t\n").unwrap();
    let repo = h.repo(
        "repo",
        &[
            ("clients/one/names.txt", "Zorblat\n"),
            ("clients/two/other.txt", "Zorblat\n"),
            ("comments.txt", "# Zorblat\n"),
        ],
    );
    let held = h.repo("held", &[("clients/one/names.txt", "Zorblat\n")]);
    commit_as(&held, "160000", "clients/two", "");
    fs::create_dir_all(h.path("plain")).unwrap();
    let all = |rel: &str| files(&h.path(rel));
    let cases: Vec<(String, &str)> = vec![
        (all("missing.txt"), "missing.txt"),
        (all("comments.txt"), "comments.txt"),
        (all("nul.txt"), "nul.txt"),
        (all("latin.txt"), "latin.txt"),
        (all("plain"), "plain"),
        (all("clients/*/names.txt"), "*"),
        (all("nobody/*/names.txt"), "*"),
        (all("clients/o*/names.txt"), "o*"),
        (all("*/*/names.txt"), "*"),
        (all("clients/*"), "*"),
        ("[[source]]\nfiles = 'names.txt'\n".into(), "names.txt"),
        (from_git(&repo, "main", "clients/*/names.txt"), "git = "),
        (from_git(&repo, "main", "missing.txt"), "git = "),
        (from_git(&repo, "main", "comments.txt"), "git = "),
        (from_git(&repo, "main", "clients"), "git = "),
        (from_git(&repo, "main", "clients/*"), "git = "),
        (from_git(&repo, "main", "/clients/one/names.txt"), "git = "),
        (from_git(&repo, "main", "clients/../comments.txt"), "git = "),
        (from_git(&repo, "nope", "clients/one/names.txt"), "git = "),
        (from_git(&repo, "-x", "clients/one/names.txt"), "git = "),
        (from_git(&h.path("plain"), "main", "names.txt"), "git = "),
        (from_git(Path::new("repo"), "main", "names.txt"), "git = "),
        (from_git(&held, "main", "clients/*/names.txt"), "git = "),
        ("".into(), SOURCES_FILE),
        ("[[source]]\n".into(), SOURCES_FILE),
        ("[[source]]\ngit = '/r'\nfiles = 'n'\n".into(), SOURCES_FILE),
        (
            "[[source]]\nfiles = '/n'\nref = 'main'\n".into(),
            SOURCES_FILE,
        ),
        ("[[source]]\nrecords = false\n".into(), SOURCES_FILE),
        (
            "[[source]]\nrecords = true\nfiles = '/n'\n".into(),
            SOURCES_FILE,
        ),
        (
            "[[source]]\nrecords = true\nref = 'main'\n".into(),
            SOURCES_FILE,
        ),
        ("[[source]\nfiles = 'Zorblat".into(), SOURCES_FILE),
    ];
    for (toml, want) in cases {
        h.toml(&toml);
        let said = failures(h.load(&[], None));
        assert_eq!(said.len(), 1, "{toml}: {said:?}");
        assert!(said[0].contains(want), "{toml}: {said:?}");
        let low = said[0].to_lowercase();
        assert!(!low.contains("zorblat"), "{toml}: {said:?}");
        assert!(!low.contains("clients/two"), "{toml}: {said:?}");
        assert!(!low.starts_with("refused"), "{toml}: {said:?}");
    }
    fs::remove_file(h.config().join(SOURCES_FILE)).unwrap();
    assert!(!failures(h.load(&[], None)).is_empty(), "no names.toml");
    let relative = [PathBuf::from("extra.txt")];
    let only = load(&Wanted {
        config: None,
        lists: &relative,
        rev: None,
        records: &unread,
    });
    assert!(!failures(only).is_empty(), "a relative --list");
}

#[test]
fn what_is_no_error() {
    let h = Home::new();
    h.put("clients/one/names.txt", "Zorblat\n");
    h.put("clients/two/names.txt", "Zorblat\n");
    h.put("clients/notes.md", "a plain file");
    let repo = h.repo(
        "repo",
        &[
            ("clients/one/names.txt", "Zorblat\n"),
            ("clients/two/names.txt", "Zorblat\n"),
            ("clients/notes.md", "a plain file"),
        ],
    );
    h.toml(&format!(
        "{}{}",
        files(&h.path("clients/*/names.txt")),
        from_git(&repo, "main", "clients/*/names.txt")
    ));
    assert_eq!(named(&h.load(&[], None).unwrap(), "zorblat"), [1]);
}

#[test]
fn a_linked_file_in_a_git_source_is_refused() {
    let h = Home::new();
    let repo = h.repo("repo", &[("real.txt", "Zorblat\n")]);
    commit_as(&repo, "120000", "names.txt", "real.txt");
    h.toml(&from_git(&repo, "main", "names.txt"));
    let said = failures(h.load(&[], None));
    assert_eq!(said.len(), 1, "{said:?}");
}

fn link_dir(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let ok = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .status()
            .unwrap()
            .success();
        assert!(ok, "mklink /J failed");
    }
}

#[test]
fn a_link_under_the_star_is_refused() {
    let h = Home::new();
    h.put("elsewhere/names.txt", "Zorblat\n");
    h.put("clients/one/names.txt", "Zorblat\n");
    h.toml(&files(&h.path("clients/*/names.txt")));
    link_dir(&h.path("elsewhere"), &h.path("clients/two"));
    assert_eq!(failures(h.load(&[], None)).len(), 1);
}

#[test]
fn a_ref_that_a_branch_or_tag_shadows_is_refused() {
    let h = Home::new();
    let repo = h.repo("repo", &[("names.txt", "Zorblat\n")]);
    git(&repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    h.toml(&from_git(&repo, "origin/main", "names.txt"));
    assert_eq!(named(&h.load(&[], None).unwrap(), "zorblat"), [1]);
    for shadow in ["branch", "tag"] {
        git(&repo, &[shadow, "origin/main"]);
        assert_eq!(failures(h.load(&[], None)).len(), 1, "{shadow}");
        git(&repo, &[shadow, "-d", "origin/main"]);
    }
}

#[test]
fn a_large_file_pointer_is_no_list() {
    let pointer = "version https://git-lfs.github.com/spec/v1\noid sha256:00\nsize 9\n";
    let h = Home::new();
    let repo = h.repo("repo", &[("names.txt", pointer)]);
    let tree = h.put("tree.txt", pointer);
    h.toml(&format!(
        "{}{}",
        from_git(&repo, "main", "names.txt"),
        files(&tree)
    ));
    assert_eq!(failures(h.load(&[], None)).len(), 2);
}

#[test]
fn an_encrypted_file_is_no_list() {
    let h = Home::new();
    for stored in [
        "U2FsdGVkX19abc\n",
        "$ANSIBLE_VAULT;1.1;AES256\n00\n",
        "-----BEGIN AGE ENCRYPTED FILE-----\n",
        "age-encryption.org/v1\n",
        "-----BEGIN PGP MESSAGE-----\n",
    ] {
        let list = h.put("list.txt", stored);
        h.toml(&files(&list));
        assert_eq!(failures(h.load(&[], None)).len(), 1, "{stored:?}");
    }
}

#[test]
fn a_stand_in_behind_a_byte_order_mark_is_no_list() {
    for stored in [
        "\u{feff}version https://git-lfs.github.com/spec/v1\noid sha256:00\nsize 9\n",
        "\u{feff}U2FsdGVkX19abc\n",
        "\u{feff}-----BEGIN AGE ENCRYPTED FILE-----\n",
    ] {
        let h = Home::new();
        let repo = h.repo("repo", &[("names.txt", stored)]);
        let list = h.put("list.txt", stored);
        h.toml(&format!(
            "{}{}",
            from_git(&repo, "main", "names.txt"),
            files(&list)
        ));
        assert_eq!(failures(h.load(&[], None)).len(), 2, "{stored:?}");
    }
    // A list of names may start with the mark.
    let h = Home::new();
    let list = h.put("list.txt", "\u{feff}Zorblat\n");
    h.toml(&files(&list));
    assert_eq!(named(&h.load(&[], None).unwrap(), "zorblat"), [1]);
}

#[test]
fn a_replaced_commit_is_still_read_as_it_is() {
    let h = Home::new();
    let repo = h.repo("repo", &[("names.txt", "Globex\n")]);
    h.put("repo/names.txt", "Zorblat\n");
    commit(&repo);
    git(&repo, &["replace", "HEAD", "HEAD~1"]);
    h.toml(&from_git(&repo, "main", "names.txt"));
    assert_eq!(named(&h.load(&[], None).unwrap(), "zorblat"), [1]);
}

#[test]
fn a_folder_inside_a_repo_is_not_that_repo() {
    let h = Home::new();
    let repo = h.repo("repo", &[("names.txt", "Zorblat\n")]);
    fs::create_dir_all(repo.join("inner")).unwrap();
    h.toml(&from_git(&repo.join("inner"), "main", "names.txt"));
    assert_eq!(failures(h.load(&[], None)).len(), 1);
    for inside in [".git/objects", ".git/refs"] {
        h.toml(&from_git(&repo.join(inside), "main", "names.txt"));
        assert_eq!(failures(h.load(&[], None)).len(), 1, "{inside}");
    }
}

#[test]
fn a_bare_clone_beside_a_git_file_is_that_repo() {
    let h = Home::new();
    let origin = h.repo("origin", &[("names.txt", "Zorblat\n")]);
    let project = h.path("project");
    fs::create_dir_all(&project).unwrap();
    git(
        &project,
        &[
            "clone",
            "-q",
            "--bare",
            &origin.display().to_string(),
            ".bare",
        ],
    );
    fs::write(project.join(".git"), "gitdir: ./.bare\n").unwrap();
    h.toml(&from_git(&project, "main", "names.txt"));
    assert!(failures(h.load(&[], None)).is_empty());
}

#[test]
fn a_partial_clone_is_not_fetched_into() {
    let h = Home::new();
    let origin = h.repo("origin", &[("names.txt", "Zorblat\n")]);
    git(&origin, &["config", "uploadpack.allowfilter", "true"]);
    let path = origin.display().to_string().replace('\\', "/");
    let url = format!("file:///{}", path.trim_start_matches('/'));
    let clone = h.path("clone");
    let to = clone.display().to_string();
    git(
        &h.path(""),
        &[
            "clone",
            "-q",
            "--no-checkout",
            "--filter=blob:none",
            &url,
            &to,
        ],
    );
    h.toml(&from_git(&clone, "main", "names.txt"));
    assert_eq!(failures(h.load(&[], None)).len(), 1);
}

#[test]
fn a_list_given_to_one_call_is_named_by_its_place() {
    let h = Home::new();
    let empty = h.put("clients/quillon/names.txt", "");
    let loaded = load(&Wanted {
        config: None,
        lists: &[empty],
        rev: None,
        records: &unread,
    });
    let said = failures(loaded);
    assert!(said[0].starts_with("--list number 1"), "{said:?}");
    assert!(!said[0].contains("quillon"), "{said:?}");
}

#[test]
fn every_kind_of_line_break_parts_two_names() {
    let h = Home::new();
    for parted in ["\u{2028}", "\u{2029}", "\u{b}", "\u{c}", "\u{85}"] {
        let list = h.put("list.txt", &format!("Zorblat{parted}Quillon"));
        h.toml(&files(&list));
        let sources = h.load(&[], None).unwrap();
        assert_eq!(named(&sources, "quillon"), [1], "{parted:?}");
    }
}

fn client(name: &str, contacts: &[&str], projects: &[&str]) -> Record {
    Record {
        name: name.into(),
        domains: Vec::new(),
        contacts: contacts.iter().map(|c| c.to_string()).collect(),
        projects: projects.iter().map(|p| p.to_string()).collect(),
    }
}

impl Home {
    fn load_records(&self, records: &[Record]) -> anyhow::Result<Vec<Source>> {
        let config = self.config();
        let read = || Ok(records.to_vec());
        load(&Wanted {
            config: Some(&config),
            lists: &[],
            rev: None,
            records: &read,
        })
    }
}

#[test]
fn except_clears_a_record_entry_and_no_list_line() {
    let h = Home::new();
    let list = h.put("list.txt", "Bluefin\n");
    h.toml(&format!(
        "except = ['ysolde', 'BLUEFIN']\n[[source]]\nrecords = true\n{}",
        files(&list)
    ));
    let records = [client("Zorblat", &["Ysolde"], &["Bluefin"])];
    let sources = h.load_records(&records).unwrap();
    assert_eq!(sources[0].shown, "records = true");
    assert_eq!(named(&sources[..1], "zorblat\nysolde\nbluefin"), [1]);
    assert_eq!(named(&sources, "ysolde\nbluefin"), [2]);
}

#[test]
fn except_clears_one_line_of_a_record_value() {
    let h = Home::new();
    h.toml("except = ['Quillon']\n[[source]]\nrecords = true\n");
    let records = [client("Zorblat", &[], &["Quillon\nVantablue"])];
    let sources = h.load_records(&records).unwrap();
    assert_eq!(named(&sources, "quillon\nvantablue"), [2]);
}

#[test]
fn a_legal_word_on_its_own_line_of_a_name_is_no_entry() {
    let h = Home::new();
    h.toml("[[source]]\nrecords = true\n");
    let records = [client("Zorblat Widgets\nLtd", &[], &[])];
    let sources = h.load_records(&records).unwrap();
    assert_eq!(named(&sources, "ltd\nzorblat widgets"), [2]);
}

#[test]
fn records_left_with_no_entry_are_an_empty_source() {
    let h = Home::new();
    h.toml("except = ['Zorblat']\n[[source]]\nrecords = true\n");
    for records in [vec![client("Zorblat", &[], &[])], Vec::new()] {
        let said = failures(h.load_records(&records));
        assert_eq!(said, ["records = true: holds no name"], "{records:?}");
    }
}

#[test]
fn records_that_cannot_be_read_say_why() {
    let h = Home::new();
    h.toml("[[source]]\nrecords = true\n");
    assert_eq!(failures(h.load(&[], None)), ["records = true: x"]);
}

#[test]
fn a_record_value_is_an_entry_whatever_it_starts_with_and_each_line_of_it_is() {
    let h = Home::new();
    h.toml("[[source]]\nrecords = true\n");
    let records = [client(
        "Zorblat",
        &[],
        &["#zorb-launch", "Quillon\u{2028}Vantablue"],
    )];
    let sources = h.load_records(&records).unwrap();
    assert_eq!(
        named(&sources, "#zorb-launch\nquillon\nvantablue"),
        [1, 2, 3]
    );
}

#[test]
fn a_record_value_with_a_nul_is_an_error() {
    let h = Home::new();
    h.toml("[[source]]\nrecords = true\n");
    let records = [client("Zorblat\0", &[], &[])];
    assert_eq!(
        failures(h.load_records(&records)),
        ["records = true: holds a NUL byte"]
    );
}
