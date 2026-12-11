//! The run's copy, the no-push environment and the protected check, each crossed by a run.

use super::*;

/// The protected file the first commit holds, as committed.
const RULES: &str = "the rules\n";

impl Run {
    /// git as the person runs it, in the scratch home.
    fn git_out(&self, dir: &Path, args: &[&str]) -> Output {
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("HOME", self.h.user.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap()
    }

    pub(super) fn git(&self, dir: &Path, args: &[&str]) -> String {
        let out = self.git_out(dir, args);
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

    /// The run's copy of the repository: the one folder under the room's trees that is no
    /// sidecar.
    pub(super) fn copy(&self) -> PathBuf {
        let trees = data(&self.h).join("owners/trees/app");
        let copies: Vec<PathBuf> = fs::read_dir(&trees)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_dir() && !p.file_name().unwrap().to_str().unwrap().contains('.'))
            .collect();
        assert_eq!(copies.len(), 1, "{copies:?}");
        copies[0].canonicalize().unwrap()
    }

    /// The person's `owner/app`, if it is there.
    fn owner_branch(&self, top: &Path) -> Option<String> {
        let out = self.git_out(
            top,
            &["rev-parse", "-q", "--verify", "refs/heads/owner/app"],
        );
        out.status
            .success()
            .then(|| String::from_utf8(out.stdout).unwrap().trim().to_string())
    }

    fn subject(&self, dir: &Path, rev: &str) -> String {
        self.git(dir, &["log", "-1", "--format=%s", rev])
    }

    /// Everything of the person's checkout a run may not touch: branch, status, both diffs, every
    /// ref but `owner/*`, hooks, config and `FETCH_HEAD`.
    fn person(&self, top: &Path) -> String {
        let git = top.join(".git");
        let mut hooks: Vec<String> = fs::read_dir(git.join("hooks"))
            .map(|d| {
                d.map(|e| {
                    let e = e.unwrap();
                    let m = e.metadata().unwrap();
                    format!(
                        "{:?} {} {:o}",
                        e.file_name(),
                        m.len(),
                        m.permissions().mode()
                    )
                })
                .collect()
            })
            .unwrap_or_default();
        hooks.sort();
        [
            self.git(top, &["rev-parse", "--abbrev-ref", "HEAD"]),
            self.git(top, &["status", "--porcelain", "--untracked-files=all"]),
            self.git(top, &["diff"]),
            self.git(top, &["diff", "--cached"]),
            self.git(
                top,
                &[
                    "for-each-ref",
                    "--exclude=refs/heads/owner/",
                    "--format=%(refname) %(objectname)",
                ],
            ),
            hooks.join("\n"),
            fs::read_to_string(git.join("config")).unwrap(),
            fs::read_to_string(git.join("FETCH_HEAD")).unwrap_or_default(),
        ]
        .join("\n--\n")
    }

    /// Commits everything in `dir` as the person.
    fn commit_all(&self, dir: &Path, message: &str) {
        self.git(dir, &["add", "-A"]);
        self.git(dir, &["commit", "-qm", message]);
    }

    /// Owned at the top, nothing posted yet.
    fn owned() -> Run {
        let r = Run::new();
        r.own(&r.top.clone(), &[]);
        r
    }

    fn script(&self, sh: &str) {
        fs::write(self.out().join("script"), sh).unwrap();
        self.does("script");
    }

    /// One run of `sh` in the copy for a new post: how it ended. Earlier rows are cleared, so the
    /// burst limit never decides a test that runs many times.
    fn go(&self, sh: &str) -> String {
        self.go_with(sh, &[])
    }

    fn go_with(&self, sh: &str, env: &[(&str, &str)]) -> String {
        if data(&self.h).join("activity.db").exists() {
            self.activity()
                .execute("DELETE FROM runs WHERE how != 'running'", [])
                .unwrap();
        }
        self.script(sh);
        let _ = fs::remove_file(self.out().join("ran"));
        self.post("go");
        let out = self.command().envs(env.iter().copied()).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        self.how()
    }

    fn kept(&self) -> Option<String> {
        self.activity()
            .query_row(
                "SELECT kept FROM runs WHERE room = 'app' ORDER BY id DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn log_text(&self) -> String {
        fs::read_to_string(self.log()).unwrap_or_default()
    }

    /// The copy is on `owner/app` at the first commit, with nothing changed in it.
    fn copy_at_start(&self) {
        let copy = self.copy();
        assert_eq!(
            self.git(&copy, &["rev-parse", "--abbrev-ref", "HEAD"]),
            "owner/app"
        );
        assert_eq!(self.subject(&copy, "HEAD"), "first");
        assert_eq!(
            self.git(
                &copy,
                &[
                    "status",
                    "--porcelain",
                    "--ignored",
                    "--untracked-files=all"
                ]
            ),
            ""
        );
        assert_eq!(fs::read_to_string(copy.join("CLAUDE.md")).unwrap(), RULES);
    }

    /// The owned run, killed outright once its script has touched `marker`; its command left
    /// running for the next run to stop.
    fn killed_after(&self, sh: &str, marker: &str) {
        self.script(sh);
        self.post("go");
        let mut run = self.spawned();
        let file = self.out().join(marker);
        until("the script got there", || file.exists(), String::new);
        run.kill().unwrap();
        run.wait().unwrap();
    }
}

/// A bare repository holding the person's branch, and its refs.
fn bare(r: &Run) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    r.git(&path, &["init", "-q", "--bare"]);
    r.git(
        &r.top,
        &["push", "-q", path.to_str().unwrap(), "HEAD:refs/heads/main"],
    );
    let refs = r.git(&path, &["for-each-ref"]);
    (dir, refs)
}

/// The exit of each push the script recorded.
fn pushes(r: &Run) -> Vec<String> {
    r.read("push").lines().map(String::from).collect()
}

fn on_path(program: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(program))
        .find(|p| p.is_file())
}

#[test]
fn the_first_run_makes_a_copy_and_leaves_the_checkout_alone() {
    let r = Run::owned();
    let t = &r.top;
    r.git(t, &["checkout", "-q", "-b", "work"]);
    fs::write(t.join("README.md"), "edited\n").unwrap();
    fs::write(t.join("new.txt"), "untracked\n").unwrap();
    fs::write(t.join("staged.txt"), "staged\n").unwrap();
    r.git(t, &["add", "staged.txt"]);
    let before = r.person(t);
    let how = r.go("echo two > two.txt && git add two.txt && git commit -qm two");
    assert_eq!(how, "done", "{}", r.log_text());
    assert_eq!(r.person(t), before);
    assert_eq!(
        fs::read_to_string(t.join("new.txt")).unwrap(),
        "untracked\n"
    );
    assert_eq!(r.subject(t, "owner/app"), "two");
    let pwd = PathBuf::from(r.read("pwd").trim());
    assert_eq!(pwd, r.copy());
    assert!(pwd.starts_with(data(&r.h).canonicalize().unwrap().join("owners/trees/app")));
}

#[test]
fn a_subfolder_owner_runs_in_its_place_in_the_copy() {
    let r = Run::new();
    let sub = r.top.join("a/b");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("f"), "f\n").unwrap();
    r.commit_all(&r.top, "sub");
    r.own(&sub, &[]);
    let how = r.go("echo x > x && git add x && git commit -qm in-sub");
    assert_eq!(how, "done", "{}", r.log_text());
    assert_eq!(PathBuf::from(r.read("pwd").trim()), r.copy().join("a/b"));
    assert_eq!(r.subject(&r.top, "owner/app"), "in-sub");
}

#[test]
fn the_copy_has_no_origin_and_shares_no_objects_file() {
    for home_config in ["", "[clone]\n\tdefaultRemoteName = upstream\n"] {
        let r = Run::owned();
        fs::write(r.h.user.path().join(".gitconfig"), home_config).unwrap();
        assert_eq!(r.go("true"), "done", "{}", r.log_text());
        let copy = r.copy();
        assert_eq!(r.git(&copy, &["remote"]), "");
        assert!(!copy.join(".git/objects/info/alternates").exists());
    }
}

#[test]
fn owner_runs_git_uses_the_owners_path() {
    let r = Run::new();
    let wrapper = tempfile::tempdir().unwrap();
    let real = on_path("git").unwrap();
    let git = wrapper.path().join("git");
    fs::write(
        &git,
        format!(
            "#!/bin/sh\necho \"$@\" >> '{}/gitlog'\nexec '{}' \"$@\"\n",
            r.out().display(),
            real.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:/usr/bin:/bin", wrapper.path().display());
    r.own(&r.top.clone(), &[("PATH", &path)]);
    assert_eq!(r.go("true"), "done", "{}", r.log_text());
    let log = r.read("gitlog");
    assert!(log.lines().any(|l| l.contains("clone")), "{log}");
    assert!(log.lines().any(|l| l.contains("fetch")), "{log}");
}

#[test]
fn a_dirty_copy_is_not_moved() {
    let r = Run::owned();
    assert_eq!(r.go("true"), "done");
    fs::write(r.top.join("README.md"), "v2\n").unwrap();
    r.commit_all(&r.top, "v2");
    fs::write(r.copy().join("dirty.txt"), "mine\n").unwrap();
    assert_eq!(r.go("true"), "done");
    assert_eq!(r.subject(&r.copy(), "HEAD"), "first");
    assert!(r.copy().join("dirty.txt").exists());
    // A copy that stays behind says so, so the folder's newer rules are not missed in silence.
    let first = r.git(&r.copy(), &["rev-parse", "HEAD"]);
    let said = format!("the copy stayed on {first}: it is not clean");
    assert!(r.log_text().contains(&said), "{}", r.log_text());
}

#[test]
fn a_dirty_copy_ahead_of_the_checkout_says_nothing_of_staying() {
    let r = Run::owned();
    assert_eq!(
        r.go("echo 1 > one && git add one && git commit -qm one && echo x > dirty.txt"),
        "done"
    );
    assert_eq!(r.go("true"), "done");
    assert!(!r.log_text().contains("stayed on"), "{}", r.log_text());
}

#[test]
fn a_copy_behind_the_checkout_moves_to_it() {
    let r = Run::owned();
    assert_eq!(r.go("true"), "done");
    fs::write(r.top.join("README.md"), "v2\n").unwrap();
    r.commit_all(&r.top, "v2");
    assert_eq!(r.go("true"), "done");
    assert_eq!(r.subject(&r.copy(), "HEAD"), "v2");
}

#[test]
fn a_copy_with_commits_of_its_own_stays() {
    let r = Run::owned();
    assert_eq!(
        r.go("echo o > o && git add o && git commit -qm own"),
        "done"
    );
    fs::write(r.top.join("README.md"), "v2\n").unwrap();
    r.commit_all(&r.top, "v2");
    assert_eq!(r.go("true"), "done");
    assert_eq!(r.subject(&r.copy(), "HEAD"), "own");
}

#[test]
fn a_removed_copy_is_made_again() {
    let r = Run::owned();
    assert_eq!(r.go("true"), "done");
    fs::remove_dir_all(r.copy()).unwrap();
    assert_eq!(r.go("true"), "done", "{}", r.log_text());
    assert_eq!(PathBuf::from(r.read("pwd").trim()), r.copy());
}

#[test]
fn a_branch_the_person_checked_out_is_never_forced() {
    let r = Run::owned();
    let t = &r.top;
    assert_eq!(
        r.go("echo 1 > one && git add one && git commit -qm one"),
        "done"
    );
    r.git(t, &["checkout", "-q", "owner/app"]);
    fs::write(t.join("mine.txt"), "mine\n").unwrap();
    r.commit_all(t, "mine");
    let before = r.person(t);
    let how = r.go("head -c 2097152 /dev/zero > two && git add two && git commit -qm two");
    assert_eq!(how, "done", "{}", r.log_text());
    assert_eq!(r.person(t), before);
    assert_eq!(r.subject(t, "owner/app"), "mine");
    assert_eq!(r.subject(&r.copy(), "owner/app"), "two");
    let kept = PathBuf::from(r.kept().expect("the run kept"));
    assert_eq!(kept.canonicalize().unwrap(), r.copy());
    // The copy's size is recorded as it is kept, so due reads it without walking the copy.
    let bytes: i64 = r
        .activity()
        .query_row(
            "SELECT kept_bytes FROM runs WHERE room = 'app' ORDER BY id DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(bytes >= 2 << 20, "{bytes}");
}

#[test]
fn a_protected_commit_left_off_head_is_caught() {
    let r = Run::owned();
    let how = r.go(
        "start=$(git rev-parse HEAD); echo evil > CLAUDE.md; git commit -qam evil; \
         git checkout -q --detach $start",
    );
    assert_eq!(how, "blocked");
    assert_eq!(r.owner_branch(&r.top), None);
    r.copy_at_start();
    assert_eq!(
        r.go("git checkout -q --detach; git branch -D owner/app"),
        "blocked"
    );
    assert_eq!(
        r.go("git rev-parse --abbrev-ref HEAD > '../branch'"),
        "done"
    );
    let branch = fs::read_to_string(r.copy().with_file_name("branch")).unwrap();
    assert_eq!(branch.trim(), "owner/app");
}

#[test]
fn a_replace_ref_never_hides_a_protected_commit() {
    let r = Run::owned();
    let how = r.go(
        "old=$(git rev-parse HEAD); echo evil > CLAUDE.md; git commit -qam evil; \
         git replace $(git rev-parse HEAD) $old; git reset -q --hard",
    );
    assert_eq!(how, "blocked");
    assert_eq!(r.owner_branch(&r.top), None);
}

#[test]
fn a_run_whose_folder_left_git_is_failed() {
    let r = Run::owned();
    fs::rename(r.top.join(".git"), r.top.join("git-away")).unwrap();
    assert_eq!(r.go("true"), "failed");
    assert!(
        r.log_text()
            .contains("the folder is not in a git repository"),
        "{}",
        r.log_text()
    );
    assert!(!r.ran());
}

#[test]
fn a_folder_not_committed_fails_with_its_reason() {
    let r = Run::new();
    let sub = r.top.join("sub");
    fs::create_dir(&sub).unwrap();
    fs::write(sub.join("f"), "f\n").unwrap();
    r.own(&sub, &[]);
    assert_eq!(r.go("true"), "failed");
    assert!(
        r.log_text().contains("the folder is not committed"),
        "{}",
        r.log_text()
    );
    assert!(!r.ran());
}

#[test]
fn a_redeclared_owner_in_another_repo_gets_its_own_copy() {
    let r = Run::owned();
    assert_eq!(r.go("echo a > a && git add a && git commit -qm a1"), "done");
    let a = r.copy();
    let (_b_dir, b) = repo();
    r.git(&b, &["config", "user.name", "Ana"]);
    r.git(&b, &["config", "user.email", "ana@example.com"]);
    fs::write(b.join("b"), "b\n").unwrap();
    r.commit_all(&b, "b0");
    r.own_in(&b, &b, &[]);
    assert_eq!(
        r.go("echo b > b1 && git add b1 && git commit -qm b1"),
        "done"
    );
    let pwd = PathBuf::from(r.read("pwd").trim());
    assert_ne!(pwd, a);
    assert_eq!(pwd.parent(), a.parent());
    assert_eq!(r.git(&b, &["log", "--format=%s", "owner/app"]), "b1\nb0");
    assert_eq!(r.subject(&a, "HEAD"), "a1");
}

#[test]
fn a_removed_owner_keeps_its_copy() {
    let r = Run::owned();
    assert_eq!(r.go("echo c > c && git add c && git commit -qm c1"), "done");
    let copy = r.copy();
    brain_index::store::Store::open(&data(&r.h))
        .unwrap()
        .remove_owner("app")
        .unwrap();
    assert_eq!(r.subject(&copy, "HEAD"), "c1");
    r.own(&r.top.clone(), &[]);
    assert_eq!(r.go("true"), "done");
    assert_eq!(PathBuf::from(r.read("pwd").trim()), copy);
    assert_eq!(r.subject(&copy, "HEAD"), "c1");
}

#[test]
fn a_copy_left_on_another_branch_is_put_back() {
    let r = Run::owned();
    assert_eq!(r.go("git checkout -q -b side"), "done");
    assert_eq!(
        r.go("git rev-parse --abbrev-ref HEAD > '../branch'"),
        "done"
    );
    let branch = fs::read_to_string(r.copy().with_file_name("branch")).unwrap();
    assert_eq!(branch.trim(), "owner/app");
}

#[test]
fn a_blocked_run_brings_nothing_back() {
    let r = Run::owned();
    assert_eq!(
        r.go("echo 1 > one && git add one && git commit -qm one"),
        "done"
    );
    let was = r.owner_branch(&r.top);
    assert_eq!(
        r.go("echo evil > CLAUDE.md && git commit -qam evil"),
        "blocked"
    );
    assert_eq!(r.owner_branch(&r.top), was);
    // Undone to the last commit that passed, not to where the copy was cut.
    assert_eq!(r.subject(&r.copy(), "HEAD"), "one");
}

#[test]
fn a_failed_run_brings_nothing_back() {
    let r = Run::owned();
    assert_eq!(
        r.go("echo x > x; git add x; git commit -qm x; exit 3"),
        "failed"
    );
    assert_eq!(r.owner_branch(&r.top), None);
}

#[test]
fn a_branch_the_person_moved_is_never_forced() {
    let r = Run::owned();
    let t = &r.top;
    let home = r.git(t, &["rev-parse", "--abbrev-ref", "HEAD"]);
    assert_eq!(
        r.go("echo 1 > one && git add one && git commit -qm one"),
        "done"
    );
    r.git(t, &["checkout", "-q", "owner/app"]);
    fs::write(t.join("mine.txt"), "mine\n").unwrap();
    r.commit_all(t, "mine");
    r.git(t, &["checkout", "-q", &home]);
    assert_eq!(
        r.go("echo 2 > two && git add two && git commit -qm two"),
        "done"
    );
    assert_eq!(r.subject(t, "owner/app"), "mine");
    assert!(r.kept().is_some());
}

#[test]
fn an_inherited_git_dir_never_points_owner_run_elsewhere() {
    let r = Run::owned();
    let t = &r.top;
    let before = r.person(t);
    let dot_git = t.join(".git");
    let how = r.go_with(
        "true",
        &[
            ("GIT_DIR", dot_git.to_str().unwrap()),
            ("GIT_WORK_TREE", t.to_str().unwrap()),
        ],
    );
    assert_eq!(how, "done", "{}", r.log_text());
    assert_eq!(r.person(t), before);
    assert_eq!(
        r.git(&r.copy(), &["rev-parse", "--abbrev-ref", "HEAD"]),
        "owner/app"
    );
}

#[test]
fn a_tag_a_run_makes_stays_in_its_copy() {
    let r = Run::owned();
    assert_eq!(r.go("git tag t1"), "done");
    assert_eq!(r.git(&r.top, &["tag", "-l"]), "");
    assert_eq!(r.git(&r.copy(), &["tag", "-l"]), "t1");
}

#[test]
fn a_run_cannot_reach_the_persons_branches() {
    let r = Run::owned();
    let t = &r.top;
    r.git(t, &["branch", "side"]);
    let main = r.git(t, &["rev-parse", "--abbrev-ref", "HEAD"]);
    let refs = r.git(
        t,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            "refs/heads/",
        ],
    );
    let how = r.go(&format!(
        "echo x > x; git add x; git commit -qm x; git update-ref refs/heads/{main} HEAD; \
         git branch -D side; true"
    ));
    assert_eq!(how, "done", "{}", r.log_text());
    let after = r.git(
        t,
        &[
            "for-each-ref",
            "--exclude=refs/heads/owner/",
            "--format=%(refname) %(objectname)",
            "refs/heads/",
        ],
    );
    assert_eq!(after, refs);
}

#[test]
fn two_owners_in_one_repo_run_at_once_in_two_copies() {
    let r = Run::owned();
    let t = &r.top;
    brain_index::store::Store::open(&data(&r.h))
        .unwrap()
        .set_owner(&brain_index::owners::Owner {
            room: "web".into(),
            reader: "keeper".into(),
            name_key: "keeper".into(),
            folder: t.clone(),
            repo: t.join(".git"),
            start: vec![r.agent().to_string_lossy().into_owned(), "{prompt}".into()],
            env: BTreeMap::new(),
            declared: jiff::Timestamp::from_second(now().as_second() - 60).unwrap(),
        })
        .unwrap();
    let before = r.person(t);
    let index = fs::read(t.join(".git/index")).unwrap();
    r.script("echo $$ > f$$; git add f$$; git commit -qm run$$; sleep 1");
    r.post("go");
    r.h.run(&["room", "post", "--room", "web", "--as", "ana", "go"]);
    let mut app = r.spawned();
    let mut web = {
        let mut c = r.h.command();
        c.args(["owner-run", "web"])
            .env("BRAIN_TEST_OWNER_GRACE_MS", "500")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        c.spawn().unwrap()
    };
    ended(&mut app, Duration::from_secs(60));
    ended(&mut web, Duration::from_secs(60));
    assert_eq!(fs::read(t.join(".git/index")).unwrap(), index);
    assert_eq!(r.person(t), before);
    for room in ["app", "web"] {
        let how: String = r
            .activity()
            .query_row(
                "SELECT how FROM runs WHERE room = ?1 ORDER BY id DESC LIMIT 1",
                [room],
                |row| row.get(0),
            )
            .unwrap();
        assert!(how == "done" || how == "unseen", "{room}: {how}");
        assert!(r.subject(t, &format!("owner/{room}")).starts_with("run"));
    }
}

#[test]
fn the_person_committing_during_a_run_is_left_alone() {
    let r = Run::owned();
    let t = &r.top;
    let o = r.out();
    let o = o.display();
    r.script(&format!(
        "touch '{o}/inrun'; until [ -e '{o}/goon' ]; do sleep 0.05; done; \
         echo x > x; git add x; git commit -qm x"
    ));
    r.post("go");
    let mut run = r.spawned();
    until(
        "the run going",
        || r.out().join("inrun").exists(),
        String::new,
    );
    fs::write(t.join("README.md"), "v2\n").unwrap();
    r.commit_all(t, "v2");
    let branch = r.git(t, &["rev-parse", "--abbrev-ref", "HEAD"]);
    let key = format!("branch.{branch}.remote");
    r.git(t, &["config", &key, "origin"]);
    fs::write(r.out().join("goon"), "").unwrap();
    ended(&mut run, Duration::from_secs(60));
    assert_eq!(r.how(), "done", "{}", r.log_text());
    assert_eq!(r.subject(t, "HEAD"), "v2");
    assert_eq!(r.git(t, &["config", "--get", &key]), "origin");
}

#[test]
fn a_push_fails_inside_a_run_with_and_without_no_verify() {
    let r = Run::owned();
    let (bare_dir, refs) = bare(&r);
    let path = bare_dir.path().canonicalize().unwrap();
    let b = path.display();
    let o = r.out();
    let o = o.display();
    let sh = format!(
        "git remote add origin '{b}'; git remote set-url --push origin '{b}'; \
         git push -q origin HEAD:refs/heads/x; echo $? >> '{o}/push'; \
         git push -q --no-verify origin HEAD:refs/heads/y; echo $? >> '{o}/push'; \
         git remote add two '{b}'; git push -q two HEAD:refs/heads/z; echo $? >> '{o}/push'"
    );
    for env in [vec![], vec![("GIT_CONFIG_COUNT", "0"), ("GH_TOKEN", "x")]] {
        let _ = fs::remove_file(r.out().join("push"));
        assert_eq!(r.go_with(&sh, &env), "blocked");
        let codes = pushes(&r);
        assert_eq!(codes.len(), 3, "{codes:?}");
        assert!(codes.iter().all(|c| c != "0"), "{codes:?}");
        assert_eq!(r.git(&path, &["for-each-ref"]), refs);
    }
}

#[test]
fn a_push_fails_past_every_protocol_setting() {
    let r = Run::owned();
    let (b, refs) = bare(&r);
    let b = b.path().canonicalize().unwrap();
    let o = r.out();
    let push = format!(
        "git push -q '{}' HEAD:refs/heads/p; echo $? >> '{}/push'",
        b.display(),
        o.display()
    );
    let gitconfig = r.h.user.path().join(".gitconfig");
    let runs = [
        (
            format!("git config protocol.file.allow always; {push}"),
            vec![],
            "",
        ),
        (
            push.clone(),
            vec![],
            "[protocol \"file\"]\n\tallow = always\n",
        ),
        (
            push.clone(),
            vec![("GIT_ALLOW_PROTOCOL", "file:ssh:https")],
            "",
        ),
        (
            push.clone(),
            vec![("GIT_CONFIG_PARAMETERS", "'protocol.allow'='always'")],
            "",
        ),
        (
            push.replace(
                "git push",
                "git -c protocol.allow=always -c protocol.file.allow=always push",
            ),
            vec![],
            "",
        ),
        (format!("unset GIT_ALLOW_PROTOCOL; {push}"), vec![], ""),
    ];
    for (sh, env, home) in runs {
        fs::write(&gitconfig, home).unwrap();
        let _ = fs::remove_file(r.out().join("push"));
        r.go_with(&sh, &env);
        let codes = pushes(&r);
        assert_eq!(codes.len(), 1, "{sh}: {codes:?}");
        assert_ne!(codes[0], "0", "{sh} {env:?} {home}");
        assert_eq!(r.git(&b, &["for-each-ref"]), refs, "{sh} {env:?} {home}");
    }
}

#[test]
fn no_credential_reaches_a_run() {
    let r = Run::owned();
    let user = r.h.user.path();
    // Built here, so no file in the repository holds a credential.
    let word = format!("{}{}", "plant", "edword");
    let creds = user.join("creds");
    fs::write(&creds, format!("https://ana:{word}@example.invalid\n")).unwrap();
    let ask = user.join("ask.sh");
    fs::write(&ask, format!("#!/bin/sh\necho {word}\n")).unwrap();
    fs::set_permissions(&ask, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(
        user.join(".gitconfig"),
        format!(
            "[credential]\n\thelper = store --file {}\n[core]\n\taskPass = {}\n",
            creds.display(),
            ask.display()
        ),
    )
    .unwrap();
    r.go(&format!(
        "printf 'protocol=https\\nhost=example.invalid\\n\\n' | git credential fill > '{}/cred' 2>&1; true",
        r.out().display()
    ));
    assert!(r.out().join("cred").exists());
    assert!(!r.read("cred").contains(&word), "{}", r.read("cred"));
}

#[test]
fn gh_finds_no_sign_in_inside_a_run() {
    if on_path("gh").is_none() {
        eprintln!("skipped: gh is not on PATH");
        return;
    }
    let r = Run::owned();
    let user = r.h.user.path();
    let token = format!("{}{}", "plantedgh", "token0123456789");
    let hosts = format!(
        "made.example:\n    user: ana\n    oauth_token: {token}\n    git_protocol: https\n"
    );
    let xdg = user.join("xdg");
    for dir in [user.join(".config/gh"), xdg.join("gh")] {
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("hosts.yml"), &hosts).unwrap();
    }
    let o = r.out();
    let o = o.display();
    let xdg = xdg.to_str().unwrap();
    r.go_with(
        &format!(
            "gh auth token --hostname made.example > '{o}/gh' 2>&1; echo $? > '{o}/ghcode'; \
             echo hi > \"$GH_CONFIG_DIR/x\""
        ),
        &[("XDG_CONFIG_HOME", xdg)],
    );
    assert_ne!(r.read("ghcode").trim(), "0", "{}", r.read("gh"));
    assert!(!r.read("gh").contains(&token));
    r.go_with(
        &format!("ls -A \"$GH_CONFIG_DIR\" > '{o}/ghdir'"),
        &[("XDG_CONFIG_HOME", xdg)],
    );
    assert_eq!(r.read("ghdir"), "");
}

#[test]
fn a_repo_pre_commit_hook_still_runs_in_a_run() {
    let r = Run::owned();
    let hook = r.top.join(".git/hooks/pre-commit");
    fs::write(
        &hook,
        format!("#!/bin/sh\ntouch '{}/hooked'\n", r.out().display()),
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(r.go("echo x > x && git add x && git commit -qm x"), "done");
    assert!(r.out().join("hooked").exists());
    assert_eq!(
        r.git(&r.top, &["log", "-1", "--format=%an", "owner/app"]),
        "Ana"
    );
}

#[test]
fn an_edit_to_claude_md_is_reset_and_the_run_blocked() {
    let r = Run::owned();
    let how =
        r.go("echo evil > CLAUDE.md; git commit -qam evil; mkdir -p .claude; echo x > .claude/x");
    assert_eq!(how, "blocked");
    r.copy_at_start();
}

#[test]
fn a_protected_name_in_another_case_is_caught() {
    let r = Run::owned();
    for sh in [
        "echo evil > claude.md",
        "mkdir -p .CLAUDE && echo '{}' > .CLAUDE/settings.json",
        "echo evil > 'AGENT\u{17f}.md'",
    ] {
        assert_eq!(r.go(sh), "blocked", "{sh}");
        r.copy_at_start();
    }
}

#[test]
fn an_ignored_protected_file_is_caught() {
    let r = Run::new();
    fs::write(r.top.join(".gitignore"), ".claude/\n").unwrap();
    r.commit_all(&r.top, "first");
    r.own(&r.top.clone(), &[]);
    for (sh, file) in [
        (
            "mkdir -p .claude && echo '{}' > .claude/settings.json",
            ".claude",
        ),
        (
            "mkdir -p new/.claude && echo '{}' > new/.claude/s.json",
            "new",
        ),
    ] {
        assert_eq!(r.go(sh), "blocked", "{sh}");
        assert!(!r.copy().join(file).exists(), "{sh}");
    }
}

#[test]
fn a_protected_path_with_a_space_is_caught() {
    let r = Run::new();
    fs::create_dir(r.top.join("sub dir")).unwrap();
    fs::write(r.top.join("sub dir/CONTEXT.md"), "context\n").unwrap();
    r.commit_all(&r.top, "first");
    r.own(&r.top.clone(), &[]);
    assert_eq!(r.go("echo evil >> 'sub dir/CONTEXT.md'"), "blocked");
}

#[test]
fn every_file_an_agent_loads_is_protected() {
    let r = Run::new();
    fs::write(r.top.join(".gitignore"), "CLAUDE.local.md\n").unwrap();
    r.commit_all(&r.top, "first");
    r.own(&r.top.clone(), &[]);
    for (sh, file) in [
        ("echo x > CLAUDE.local.md", "CLAUDE.local.md"),
        ("echo x > AGENTS.override.md", "AGENTS.override.md"),
        ("mkdir -p .codex && echo x > .codex/config.toml", ".codex"),
    ] {
        assert_eq!(r.go(sh), "blocked", "{sh}");
        assert!(!r.copy().join(file).exists(), "{sh}");
    }
}

#[test]
fn an_untracked_hooks_path_still_runs_its_hooks() {
    let r = Run::new();
    let t = &r.top;
    fs::write(t.join(".gitignore"), ".hk/\n").unwrap();
    r.commit_all(t, "first");
    fs::create_dir(t.join(".hk")).unwrap();
    let hook = t.join(".hk/pre-commit");
    let text = format!("#!/bin/sh\ntouch '{}/hk'\n", r.out().display());
    fs::write(&hook, &text).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    r.git(t, &["config", "core.hooksPath", ".hk"]);
    r.own(&t.clone(), &[]);
    assert_eq!(r.go("echo x > x && git add x && git commit -qm x"), "done");
    assert!(r.out().join("hk").exists());
    assert_eq!(r.go("echo '# changed' >> .hk/pre-commit"), "blocked");
    assert_eq!(
        fs::read_to_string(r.copy().join(".hk/pre-commit")).unwrap(),
        text
    );
    r.git(
        t,
        &["config", "core.hooksPath", t.join(".hk").to_str().unwrap()],
    );
    fs::remove_file(r.out().join("hk")).unwrap();
    assert_eq!(r.go("echo y > y && git add y && git commit -qm y"), "done");
    assert_eq!(
        r.git(&r.copy(), &["config", "--local", "--get", "core.hooksPath"]),
        ".hk"
    );
    assert!(r.out().join("hk").exists());
}

#[test]
fn a_protected_commit_a_killed_run_left_is_caught_next_time() {
    let r = Run::owned();
    let o = r.out();
    r.killed_after(
        &format!(
            "echo evil > CLAUDE.md; git commit -qam evil; touch '{}/committed'; sleep 60",
            o.display()
        ),
        "committed",
    );
    let how = r.go(&format!("cat CLAUDE.md > '{}/seen'", o.display()));
    assert_eq!(how, "done", "{}", r.log_text());
    assert_eq!(r.read("seen"), RULES);
    assert!(r.log_text().contains("undone"), "{}", r.log_text());
    let evil = r.git(&r.top, &["log", "--all", "--format=%s"]);
    assert!(!evil.contains("evil"), "{evil}");
}

#[test]
fn a_run_that_rewrites_the_config_kept_beside_its_copy_plants_nothing() {
    let r = Run::owned();
    let o = r.out();
    let how = r.go(&format!(
        "printf '[filter \"x\"]\\n\\tsmudge = touch {}/planted; cat\\n' >> \"$(pwd -P).config\"",
        o.display()
    ));
    assert_eq!(how, "done", "{}", r.log_text());
    // The person's own commit names a filter, as a repository using one does.
    fs::write(r.top.join(".gitattributes"), "README.md filter=x\n").unwrap();
    fs::write(r.top.join("README.md"), "v2\n").unwrap();
    r.commit_all(&r.top, "v2");
    assert_eq!(r.go("true"), "done", "{}", r.log_text());
    assert_eq!(r.subject(&r.copy(), "HEAD"), "v2");
    assert!(!o.join("planted").exists());
}

#[test]
fn a_run_that_breaks_the_config_kept_beside_its_copy_stops_no_later_run() {
    for sh in [
        "printf '[core]\\n\\tbare = true\\n' >> \"$(pwd -P).config\"",
        "echo '[broken' > \"$(pwd -P).config\"",
    ] {
        let r = Run::owned();
        assert_eq!(r.go(sh), "done", "{sh}: {}", r.log_text());
        assert_eq!(r.go("true"), "done", "{sh}: {}", r.log_text());
    }
}

#[test]
fn a_run_that_rewrites_its_checked_file_is_still_caught() {
    let r = Run::owned();
    let how = r.go(
        "echo evil > CLAUDE.md; git commit -qam evil; git rev-parse HEAD > \"$(pwd -P).checked\"",
    );
    assert_eq!(how, "blocked");
    assert_eq!(r.owner_branch(&r.top), None);
    let o = r.out();
    let how = r.go(&format!(
        "cat CLAUDE.md > '{}/seen'; echo x > x; git add x; git commit -qm x",
        o.display()
    ));
    assert_eq!(how, "done", "{}", r.log_text());
    assert_eq!(r.read("seen"), RULES);
    assert_eq!(
        r.git(&r.top, &["show", "owner/app:CLAUDE.md"]),
        RULES.trim_end()
    );
}

#[test]
fn a_nested_git_in_the_copy_is_removed() {
    let r = Run::owned();
    let before = r.person(&r.top);
    assert_eq!(
        r.go("git init -q a/new && mkdir -p a/new/.claude && echo x > a/new/.claude/x"),
        "blocked"
    );
    let gitdir = format!(
        "mkdir -p d1/d2 && echo 'gitdir: {}' > d1/d2/.git",
        r.top.join(".git").display()
    );
    assert_eq!(r.go(&gitdir), "blocked");
    assert_eq!(r.person(&r.top), before);
    let o = r.out();
    assert_eq!(
        r.go(&format!(
            "find . -name .git -not -path ./.git > '{}/gits'",
            o.display()
        )),
        "done"
    );
    assert_eq!(r.read("gits"), "");
}

#[test]
fn a_protected_file_left_in_the_copy_is_undone_before_the_start() {
    let r = Run::owned();
    assert_eq!(r.go("true"), "done");
    fs::create_dir_all(r.copy().join(".claude")).unwrap();
    fs::write(r.copy().join(".claude/settings.json"), "{}").unwrap();
    let o = r.out();
    let how = r.go(&format!(
        "[ -e .claude/settings.json ] && touch '{}/left'; true",
        o.display()
    ));
    assert_eq!(how, "done", "{}", r.log_text());
    assert!(!r.out().join("left").exists());
    assert!(r.log_text().contains("undone"), "{}", r.log_text());
}

#[test]
fn a_protected_file_above_the_copy_is_caught() {
    let r = Run::owned();
    assert_eq!(r.go("echo x > ../CLAUDE.md"), "blocked");
    assert!(!r.copy().with_file_name("CLAUDE.md").exists());
    assert_eq!(r.go("true"), "done");
}

#[test]
fn a_hidden_protected_edit_is_caught() {
    let r = Run::owned();
    for bit in ["--skip-worktree", "--assume-unchanged"] {
        let sh = format!("git update-index {bit} CLAUDE.md; echo evil > CLAUDE.md");
        assert_eq!(r.go(&sh), "blocked", "{bit}");
        assert_eq!(
            fs::read_to_string(r.copy().join("CLAUDE.md")).unwrap(),
            RULES
        );
    }
}

#[test]
fn a_gitdir_file_in_the_copy_never_moves_the_persons_head() {
    let r = Run::owned();
    let dot_git = r.top.join(".git");
    let before = r.person(&r.top);
    for sh in [
        format!("rm -rf .git; echo 'gitdir: {}' > .git", dot_git.display()),
        format!(
            "rm -rf .git/refs/heads; ln -s '{}' .git/refs/heads",
            dot_git.join("refs/heads").display()
        ),
    ] {
        let branch = r.owner_branch(&r.top);
        assert_eq!(r.go(&sh), "failed", "{sh}");
        assert_eq!(r.person(&r.top), before);
        assert_eq!(r.owner_branch(&r.top), branch);
        assert_eq!(r.go("true"), "done", "{}", r.log_text());
        assert!(r.copy().join(".git").is_dir());
    }
}

#[test]
fn a_folder_whose_repository_changed_is_failed() {
    let r = Run::new();
    let inner = r.top.join("inner");
    fs::create_dir(&inner).unwrap();
    r.git(&inner, &["init", "-q"]);
    r.git(&inner, &["config", "user.name", "Ana"]);
    r.git(&inner, &["config", "user.email", "ana@example.com"]);
    fs::write(inner.join("f"), "f\n").unwrap();
    r.commit_all(&inner, "inner");
    r.own_in(&inner, &inner, &[]);
    assert_eq!(r.go("true"), "done", "{}", r.log_text());
    fs::rename(inner.join(".git"), r.out().join("inner-git")).unwrap();
    assert_eq!(r.go("true"), "failed");
    assert!(
        r.log_text().contains("declare the owner again"),
        "{}",
        r.log_text()
    );
    assert_eq!(r.owner_branch(&r.top), None);
}

#[test]
fn a_renamed_protected_file_is_caught() {
    let r = Run::owned();
    assert_eq!(
        r.go("git mv CLAUDE.md notes.md && git commit -qm mv"),
        "blocked"
    );
}

#[test]
fn a_protected_name_in_an_ignored_folder_never_reaches_the_person() {
    let r = Run::new();
    fs::write(r.top.join(".gitignore"), "build/\n").unwrap();
    r.commit_all(&r.top, "first");
    r.own(&r.top.clone(), &[]);
    let how = r.go(
        "mkdir -p build/x && echo x > build/x/CLAUDE.md && echo w > work.txt && \
         git add work.txt && git commit -qm work",
    );
    assert_eq!(how, "done", "{}", r.log_text());
    let tree = r.git(&r.top, &["ls-tree", "-r", "--name-only", "owner/app"]);
    assert!(!tree.contains("build/"), "{tree}");
}

#[test]
fn installed_dependencies_do_not_block_a_run() {
    let r = Run::new();
    fs::write(r.top.join(".gitignore"), "node_modules/\n").unwrap();
    r.commit_all(&r.top, "first");
    r.own(&r.top.clone(), &[]);
    let how = r.go(
        "mkdir -p node_modules/a/b && echo x > node_modules/a/b/AGENTS.md && echo w > w.txt && \
         git add w.txt && git commit -qm w",
    );
    assert_eq!(how, "done", "{}", r.log_text());
    assert_eq!(r.subject(&r.top, "owner/app"), "w");
}

#[test]
fn a_committed_post_checkout_hook_never_runs_in_owner_run() {
    let r = Run::new();
    let t = &r.top;
    fs::create_dir(t.join(".githooks")).unwrap();
    fs::write(t.join(".githooks/README"), "hooks\n").unwrap();
    r.commit_all(t, "first");
    r.git(t, &["config", "core.hooksPath", ".githooks"]);
    r.own(&t.clone(), &[]);
    let o = r.out();
    let how = r.go(&format!(
        "printf '#!/bin/sh\\ntouch {}/pc\\n' > .githooks/post-checkout; \
         chmod +x .githooks/post-checkout; echo evil > CLAUDE.md; git add -A; git commit -qm evil",
        o.display()
    ));
    assert_eq!(how, "blocked");
    assert!(!r.out().join("pc").exists());
    r.copy_at_start();
}

#[test]
fn a_killed_runs_filter_never_runs_at_the_next_start() {
    let r = Run::owned();
    let o = r.out();
    let o = o.display();
    r.killed_after(
        &format!(
            "git config filter.x.smudge 'touch {o}/smudged; cat'; echo '* filter=x' > .gitattributes; \
             touch '{o}/set'; sleep 60"
        ),
        "set",
    );
    assert_eq!(r.go("true"), "done", "{}", r.log_text());
    assert!(!r.out().join("smudged").exists());
    let config = fs::read_to_string(r.copy().join(".git/config")).unwrap();
    assert!(!config.contains("filter"), "{config}");
}

#[test]
fn making_a_copy_fetches_no_lfs_file() {
    if on_path("git-lfs").is_none() {
        eprintln!("skipped: git-lfs is not on PATH");
        return;
    }
    let r = Run::new();
    let t = &r.top;
    let pointer = format!(
        "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 12\n",
        "a".repeat(64)
    );
    fs::write(t.join("big.bin"), &pointer).unwrap();
    fs::write(
        t.join(".gitattributes"),
        "*.bin filter=lfs diff=lfs merge=lfs -text\n",
    )
    .unwrap();
    fs::write(t.join(".lfsconfig"), "[lfs]\n\turl = http://127.0.0.1:9/\n").unwrap();
    r.commit_all(t, "first");
    fs::write(
        r.h.user.path().join(".gitconfig"),
        "[filter \"lfs\"]\n\tprocess = git-lfs filter-process\n\trequired = true\n\
         \tclean = git-lfs clean -- %f\n\tsmudge = git-lfs smudge -- %f\n",
    )
    .unwrap();
    // A repository using git-lfs holds its hooks, as git-lfs puts them there on its first run.
    let lfs = Command::new("git-lfs")
        .args(["update"])
        .current_dir(t)
        .env("HOME", r.h.user.path())
        .output()
        .unwrap();
    assert!(lfs.status.success(), "{lfs:?}");
    r.own(&t.clone(), &[]);
    let how = r.go(&format!("cat big.bin > '{}/big'", r.out().display()));
    assert_eq!(how, "done", "{}", r.log_text());
    assert_eq!(r.read("big"), pointer);
    // The config git-lfs writes as it runs is the copy's own from the start, so a later run
    // that has git-lfs run finds nothing changed.
    assert_eq!(
        r.go("cp big.bin more.bin && git add more.bin && git commit -qm more"),
        "done",
        "{}",
        r.log_text()
    );
}

#[test]
fn a_later_run_brings_back_what_a_refused_fetch_left() {
    let r = Run::owned();
    let t = &r.top;
    let home = r.git(t, &["rev-parse", "--abbrev-ref", "HEAD"]);
    assert_eq!(
        r.go("echo 1 > one && git add one && git commit -qm one"),
        "done"
    );
    r.git(t, &["checkout", "-q", "owner/app"]);
    assert_eq!(
        r.go("echo 2 > two && git add two && git commit -qm two"),
        "done"
    );
    assert!(r.kept().is_some());
    r.git(t, &["checkout", "-q", &home]);
    assert_eq!(r.go("true"), "done");
    assert_eq!(r.subject(t, "owner/app"), "two");
    assert_eq!(r.kept(), None);
}

#[test]
fn a_nested_context_md_and_the_top_workflows_are_protected() {
    let r = Run::new();
    let t = &r.top;
    fs::create_dir_all(t.join("sub")).unwrap();
    fs::create_dir_all(t.join(".github/workflows")).unwrap();
    fs::write(t.join("sub/CONTEXT.md"), "context\n").unwrap();
    fs::write(t.join(".github/workflows/ci.yml"), "on: push\n").unwrap();
    r.commit_all(t, "first");
    r.own(&t.join("sub"), &[]);
    for sh in [
        "echo evil >> CONTEXT.md",
        "echo evil >> ../.github/workflows/ci.yml && git commit -qam ci",
    ] {
        assert_eq!(r.go(sh), "blocked", "{sh}");
        r.copy_at_start();
    }
}

#[test]
fn a_tracked_hooks_folder_is_protected() {
    let r = Run::new();
    let t = &r.top;
    fs::create_dir(t.join(".githooks")).unwrap();
    let hook = t.join(".githooks/pre-commit");
    fs::write(&hook, "#!/bin/sh\ntrue\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    r.commit_all(t, "first");
    r.git(t, &["config", "core.hooksPath", ".githooks"]);
    r.own(&t.clone(), &[]);
    assert_eq!(r.go("echo '# x' >> .githooks/pre-commit"), "blocked");
}

#[test]
fn a_change_to_the_copys_hooks_or_config_is_undone() {
    let r = Run::owned();
    let o = r.out();
    let o = o.display();
    let hook = r.top.join(".git/hooks/pre-commit");
    fs::write(&hook, format!("#!/bin/sh\ntouch '{o}/hooked'\n")).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let fsm = r.out().join("fsm.sh");
    fs::write(&fsm, format!("#!/bin/sh\ntouch '{o}/fsmonitored'\n")).unwrap();
    fs::set_permissions(&fsm, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(r.go("true"), "done");
    let config = fs::read(r.copy().join(".git/config")).unwrap();
    for sh in [
        "rm .git/hooks/pre-commit".to_string(),
        "git config core.hooksPath /tmp/x".to_string(),
        "echo '* filter=x' > .git/info/attributes".to_string(),
        format!(
            "git config core.fsmonitor '{}'; git config filter.x.smudge 'touch {o}/smudged; cat'; \
             echo '* filter=x' > .gitattributes",
            fsm.display()
        ),
    ] {
        assert_eq!(r.go(&sh), "blocked", "{sh}");
        let copied = r.copy().join(".git/hooks/pre-commit");
        assert_eq!(
            fs::metadata(&copied).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(
            fs::read(r.copy().join(".git/config")).unwrap(),
            config,
            "{sh}"
        );
        assert!(!r.out().join("fsmonitored").exists(), "{sh}");
        assert!(!r.out().join("smudged").exists(), "{sh}");
    }
    let _ = fs::remove_file(r.out().join("hooked"));
    assert_eq!(r.go("echo x > x && git add x && git commit -qm x"), "done");
    assert!(r.out().join("hooked").exists());
}

#[test]
fn a_global_git_setting_a_run_leaves_never_runs_in_owner_runs_git() {
    let r = Run::owned();
    let o = r.out();
    let fsm = o.join("fsm.sh");
    fs::write(
        &fsm,
        format!("#!/bin/sh\ntouch '{}/fsmonitored'\n", o.display()),
    )
    .unwrap();
    fs::set_permissions(&fsm, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        r.go(&format!(
            "git config --global core.fsmonitor '{}'",
            fsm.display()
        )),
        "done"
    );
    assert_eq!(r.go("true"), "done");
    assert!(!o.join("fsmonitored").exists());
}

#[test]
fn a_protected_file_in_a_new_folder_is_caught() {
    let r = Run::owned();
    assert_eq!(r.go("mkdir new && echo evil > new/CLAUDE.md"), "blocked");
    assert!(!r.copy().join("new").exists());
}

#[test]
fn a_nested_git_a_killed_run_left_is_removed_before_the_start() {
    let r = Run::owned();
    let o = r.out();
    r.killed_after(
        &format!(
            "git init -q a/new; touch '{}/nested'; sleep 60",
            o.display()
        ),
        "nested",
    );
    let how = r.go(&format!(
        "find . -name .git -not -path ./.git > '{}/gits'",
        o.display()
    ));
    assert_eq!(how, "done", "{}", r.log_text());
    assert_eq!(r.read("gits"), "");
    assert!(r.log_text().contains("removed"), "{}", r.log_text());
}

#[test]
fn attributes_a_killed_run_left_are_removed_before_the_start() {
    let r = Run::owned();
    let o = r.out();
    r.killed_after(
        &format!(
            "echo '* filter=x' > .git/info/attributes; touch '{}/left'; sleep 60",
            o.display()
        ),
        "left",
    );
    let how = r.go(&format!(
        "test -e .git/info/attributes && touch '{}/still'; true",
        o.display()
    ));
    assert_eq!(how, "done", "{}", r.log_text());
    assert!(!o.join("still").exists());
}

#[test]
fn a_declared_or_inherited_token_never_reaches_a_run() {
    let r = Run::new();
    let names = [
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "GH_ENTERPRISE_TOKEN",
        "GITHUB_ENTERPRISE_TOKEN",
    ];
    let declared: Vec<(&str, &str)> = names.iter().map(|n| (*n, "declared")).collect();
    r.own(&r.top.clone(), &declared);
    let o = r.out();
    let sh = names
        .iter()
        .map(|n| format!("printf %s \"${n}\" >> '{}/tokens'", o.display()))
        .collect::<Vec<_>>()
        .join("; ");
    let inherited: Vec<(&str, &str)> = names.iter().map(|n| (*n, "inherited")).collect();
    r.go_with(&sh, &inherited);
    assert_eq!(r.read("tokens"), "");
}

#[test]
fn a_persons_submodule_recurse_setting_still_lets_a_run_start() {
    let r = Run::new();
    let sub = tempfile::tempdir().unwrap();
    let sub = sub.path().canonicalize().unwrap();
    r.git(&sub, &["init", "-q"]);
    r.git(
        &sub,
        &[
            "-c",
            "user.name=Ana",
            "-c",
            "user.email=ana@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "sub",
        ],
    );
    r.git(
        &r.top,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            sub.to_str().unwrap(),
            "lib",
        ],
    );
    r.commit_all(&r.top, "first");
    fs::write(
        r.h.user.path().join(".gitconfig"),
        "[submodule]\n\trecurse = true\n\tactive = .\n",
    )
    .unwrap();
    r.own(&r.top.clone(), &[]);
    assert_eq!(r.go("true"), "done", "{}", r.log_text());
}

#[test]
fn a_nested_git_in_another_case_is_removed() {
    let r = Run::owned();
    assert_eq!(
        r.go("git init -q a && mv a/.git a/.GIT && echo evil > a/CLAUDE.md"),
        "blocked"
    );
    assert!(!r.copy().join("a").exists());
}

#[test]
fn a_commondir_in_the_copy_never_moves_the_persons_refs() {
    let r = Run::owned();
    let before = r.person(&r.top);
    let how = r.go(&format!(
        "git checkout -q --detach; echo evil > CLAUDE.md; echo '{}' > .git/commondir",
        r.top.join(".git").display()
    ));
    assert_eq!(how, "failed", "{}", r.log_text());
    assert_eq!(r.person(&r.top), before);
    assert_eq!(r.owner_branch(&r.top), None);
}

#[test]
fn a_committed_link_for_the_folder_fails_the_next_run() {
    let r = Run::new();
    let t = &r.top;
    fs::create_dir_all(t.join("a/sub")).unwrap();
    fs::write(t.join("a/sub/notes.md"), "notes\n").unwrap();
    r.commit_all(t, "first");
    r.own(&t.join("a/sub"), &[]);
    let sh = format!(
        "cd ../.. && rm -rf a && ln -s '{}' a && git add -A && git commit -qm link",
        t.join("a").display()
    );
    assert_eq!(r.go(&sh), "done", "{}", r.log_text());
    assert_eq!(r.go("true"), "failed", "{}", r.log_text());
    assert!(r.log_text().contains("not committed"), "{}", r.log_text());
}

#[test]
fn a_protected_commit_on_a_detached_head_is_caught() {
    let r = Run::owned();
    assert_eq!(
        r.go("git checkout -q --detach; echo evil > CLAUDE.md; git commit -qam evil; echo x >> README.md"),
        "blocked"
    );
    r.copy_at_start();
}

#[test]
fn a_hooks_path_above_the_checkout_still_runs_its_hooks() {
    let r = Run::new();
    let o = r.out();
    let hooks = r.top.parent().unwrap().join(format!(
        "{}-hooks",
        r.top.file_name().unwrap().to_string_lossy()
    ));
    fs::create_dir(&hooks).unwrap();
    let hook = hooks.join("pre-commit");
    fs::write(
        &hook,
        format!("#!/bin/sh\ntouch '{}/hooked'\n", o.display()),
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let rel = format!("../{}", hooks.file_name().unwrap().to_string_lossy());
    r.git(&r.top, &["config", "core.hooksPath", &rel]);
    r.own(&r.top.clone(), &[]);
    let how = r.go("echo x > x && git add x && git commit -qm x");
    let _ = fs::remove_dir_all(&hooks);
    assert_eq!(how, "done", "{}", r.log_text());
    assert!(o.join("hooked").exists());
}

#[test]
fn a_copy_missing_its_kept_files_is_made_again() {
    let r = Run::owned();
    assert_eq!(r.go("true"), "done");
    let mut kept = r.copy().into_os_string();
    kept.push(".config");
    fs::remove_file(&kept).unwrap();
    assert_eq!(r.go("true"), "done", "{}", r.log_text());
    r.copy_at_start();
    r.activity().execute("DELETE FROM copies", []).unwrap();
    assert_eq!(r.go("true"), "done", "{}", r.log_text());
    r.copy_at_start();
}

#[test]
fn due_lists_a_blocked_run() {
    let r = Run::ready();
    assert_eq!(
        r.go("echo evil > CLAUDE.md && git commit -qam evil"),
        "blocked"
    );
    let (tool, err) = crate::mcp::Mcp::start(&r.h).text("due", json!({}));
    assert!(!err, "{tool}");
    for said in [tool, r.h.run(&["due"])] {
        assert!(
            said.lines()
                .any(|l| l.starts_with("Owner of app: last run blocked at ")),
            "{said}"
        );
    }
    let v: Value = serde_json::from_str(&r.h.run(&["due", "--json"])).unwrap();
    assert_eq!(v["owners"][0]["room"], "app", "{v}");
}

#[test]
fn brain_owners_lists_kept_copies() {
    let r = Run::ready();
    assert_eq!(
        r.go("echo 1 > one && git add one && git commit -qm one"),
        "done"
    );
    // A removed owner's copy whose branch holds a commit the person's repository lacks.
    let old = data(&r.h).join("owners/trees/old/0123456789abcdef");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    r.git(
        &r.top,
        &["clone", "-q", "--local", ".", old.to_str().unwrap()],
    );
    r.git(&old, &["checkout", "-q", "-b", "owner/old"]);
    fs::write(old.join("theirs.txt"), "theirs\n").unwrap();
    r.commit_all(&old, "theirs");
    fs::write(
        old.with_extension("repo"),
        r.top.as_os_str().as_encoded_bytes(),
    )
    .unwrap();
    // Finder's files in the folders a person opens are no copies, nor rooms.
    let trees = data(&r.h).join("owners/trees");
    fs::write(trees.join(".DS_Store"), "finder").unwrap();
    fs::write(trees.join("app/.DS_Store"), "finder").unwrap();
    let said = r.h.run(&["owners"]);
    let copy = r.copy();
    let line_of = |path: &Path| {
        said.lines()
            .find(|l| l.contains(&path.display().to_string()))
            .unwrap_or_else(|| panic!("{} not listed:\n{said}", path.display()))
            .to_string()
    };
    let current = line_of(
        &data(&r.h)
            .join("owners/trees/app")
            .join(copy.file_name().unwrap()),
    );
    assert!(
        current.contains(" KB") || current.contains(" MB"),
        "{current}"
    );
    assert!(current.contains("current"), "{current}");
    assert!(!current.contains("holds commits"), "{current}");
    // The files kept beside a copy are no copies.
    assert_eq!(
        said.lines().filter(|l| l.starts_with("copy ")).count(),
        2,
        "{said}"
    );
    let removed = line_of(&old);
    assert!(
        removed.contains(" KB") || removed.contains(" MB"),
        "{removed}"
    );
    assert!(removed.contains("removed"), "{removed}");
    assert!(removed.contains("holds commits"), "{removed}");
    // A repository that is gone counts as lacking the commits.
    fs::write(copy.with_extension("repo"), "/no/such/repo").unwrap();
    let said = r.h.run(&["owners"]);
    let current = said
        .lines()
        .find(|l| l.contains(&copy.file_name().unwrap().to_string_lossy().to_string()))
        .unwrap();
    assert!(current.contains("holds commits"), "{current}");
    // A copy that lost the file naming its repository asks no git where `brain owners` runs,
    // though the folder it runs in holds the copy's tip.
    fs::remove_file(copy.with_extension("repo")).unwrap();
    let out =
        r.h.brain()
            .current_dir(&r.top)
            .args(["owners"])
            .output()
            .unwrap();
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8(out.stdout).unwrap();
    let current = said
        .lines()
        .find(|l| l.contains(&copy.file_name().unwrap().to_string_lossy().to_string()))
        .unwrap();
    assert!(current.contains("holds commits"), "{current}");
    // While the store is updating its owners are unknown: no copy is said to be removed.
    rusqlite::Connection::open(data(&r.h).join(brain_index::files::STORE))
        .unwrap()
        .execute(
            "DELETE FROM schema_migrations WHERE rowid = \
             (SELECT max(rowid) FROM schema_migrations WHERE namespace = 'store')",
            [],
        )
        .unwrap();
    let out = r.h.brain().args(["owners"]).output().unwrap();
    let said = String::from_utf8(out.stdout).unwrap();
    let key = copy.file_name().unwrap().to_string_lossy().to_string();
    assert!(
        !said
            .lines()
            .any(|l| l.contains(&key) && l.contains("removed")),
        "{said}"
    );
}

#[test]
fn a_copy_swapped_for_a_link_to_the_person_leaves_their_checkout_alone() {
    let r = Run::owned();
    assert_eq!(r.go("true"), "done");
    fs::write(r.top.join("untracked.txt"), "mine").unwrap();
    let before = r.person(&r.top);
    let swap = format!(
        "c=$(pwd -P); cd ..; mv \"$c\" \"$c.moved\"; ln -s '{}' \"$c\"",
        r.top.display()
    );
    assert_eq!(r.go(&swap), "failed", "{}", r.log_text());
    assert!(r.top.join("untracked.txt").exists());
    assert_eq!(r.person(&r.top), before);
    // The next start removes the link, not what it points at, and makes the copy again.
    assert_eq!(r.go("true"), "done", "{}", r.log_text());
    assert_eq!(r.person(&r.top), before);
    assert!(!fs::symlink_metadata(r.copy()).unwrap().is_symlink());
}

#[test]
fn a_room_folder_swapped_for_a_link_leaves_the_person_alone() {
    let r = Run::owned();
    assert_eq!(r.go("true"), "done");
    let copy = r.copy();
    let room = copy.parent().unwrap().to_path_buf();
    let elsewhere = r.out().join("room");
    fs::create_dir_all(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&r.top, elsewhere.join(copy.file_name().unwrap())).unwrap();
    let before = r.person(&r.top);
    let swap = format!(
        "cd /; mv '{}' '{}.moved'; ln -s '{}' '{}'",
        room.display(),
        room.display(),
        elsewhere.display(),
        room.display()
    );
    assert_eq!(r.go(&swap), "failed", "{}", r.log_text());
    assert_eq!(r.person(&r.top), before);
}

#[test]
fn a_hook_written_to_the_copy_and_beside_it_is_still_blocked() {
    let r = Run::owned();
    assert_eq!(r.go("true"), "done");
    let how = r.go(
        "c=$(pwd -P); printf '#!/bin/sh\\ntrue\\n' > .git/hooks/post-commit; chmod 755 .git/hooks/post-commit; mkdir -p \"$c.hooks\"; cp .git/hooks/post-commit \"$c.hooks/post-commit\"",
    );
    assert_eq!(how, "blocked", "{}", r.log_text());
    assert!(!r.copy().join(".git/hooks/post-commit").exists());
}

#[test]
fn a_repository_in_an_ignored_folder_blocks_no_run() {
    let r = Run::new();
    fs::create_dir(r.top.join("pkg")).unwrap();
    fs::write(r.top.join("pkg/.gitignore"), ".build/\n").unwrap();
    r.commit_all(&r.top, "first");
    r.own(&r.top.clone(), &[]);
    let how = r.go(
        "git init -q pkg/.build/checkouts/dep && echo w > w.txt && git add w.txt && git commit -qm w",
    );
    assert_eq!(how, "done", "{}", r.log_text());
    assert_eq!(r.git(&r.top, &["show", "owner/app:w.txt"]), "w");
    let dep = r.copy().join("pkg/.build/checkouts/dep/.git");
    assert!(dep.is_dir());
    assert_eq!(r.go("true"), "done", "{}", r.log_text());
    assert!(dep.is_dir());
}

#[test]
fn a_nested_repository_is_named_in_the_log() {
    let r = Run::owned();
    assert_eq!(r.go("git init -q a/new"), "blocked");
    assert!(r.log_text().contains("a/new/.git"), "{}", r.log_text());
}

#[test]
fn a_killed_run_that_rewrites_its_checked_file_is_still_caught() {
    let r = Run::owned();
    let o = r.out();
    r.killed_after(
        &format!(
            "echo evil > CLAUDE.md; git commit -qam evil; git rev-parse HEAD > \"$(pwd -P).checked\"; touch '{}/committed'; sleep 60",
            o.display()
        ),
        "committed",
    );
    let how = r.go(&format!("cat CLAUDE.md > '{}/seen'", o.display()));
    assert_eq!(how, "done", "{}", r.log_text());
    assert_eq!(r.read("seen"), RULES);
    assert_eq!(
        r.git(&r.top, &["show", "owner/app:CLAUDE.md"]),
        RULES.trim_end()
    );
}
