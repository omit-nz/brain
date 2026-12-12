//! The run's copy, the no-push environment and the protected check, each crossed by a run.

use super::*;

/// The protected file the first commit holds, as committed.
const RULES: &str = "the rules\n";

impl Run {
    /// git as the person runs it, in the scratch home. Auto maintenance is off: after a commit it
    /// runs detached and holds `objects/maintenance.lock` for a moment, which a test that lists
    /// the object folder would catch.
    fn git_out(&self, dir: &Path, args: &[&str]) -> Output {
        Command::new("git")
            .args(["-c", "maintenance.auto=false", "-c", "gc.auto=0"])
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

    /// The one copy a run left in the room's trees, which only a run that kept or could not
    /// delete its copy does.
    pub(super) fn copy(&self) -> PathBuf {
        let trees = data(&self.h).join("owners/trees/app");
        let copies: Vec<PathBuf> = fs::read_dir(&trees)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_dir())
            .collect();
        assert_eq!(copies.len(), 1, "{copies:?}");
        copies[0].canonicalize().unwrap()
    }

    /// Where the script's `pwd` stood, below the run's copy: the copy is a folder named by the
    /// run's number in the room's trees, and it is gone once the run ends.
    pub(super) fn below_copy(&self) -> PathBuf {
        let pwd = PathBuf::from(self.read("pwd").trim());
        let trees = data(&self.h)
            .canonicalize()
            .unwrap()
            .join("owners/trees/app");
        let rest = pwd
            .strip_prefix(&trees)
            .unwrap_or_else(|_| panic!("{pwd:?}"));
        let mut parts = rest.components();
        let run = parts
            .next()
            .unwrap()
            .as_os_str()
            .to_string_lossy()
            .into_owned();
        assert!(run.parse::<i64>().is_ok(), "{pwd:?}");
        assert!(!trees.join(&run).exists(), "{pwd:?} was not deleted");
        parts.collect()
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
    // The run was in a copy of its own, and nothing of it is left.
    assert_eq!(r.below_copy(), PathBuf::new());
    assert_eq!(
        fs::read_dir(data(&r.h).join("owners/trees/app"))
            .unwrap()
            .count(),
        0
    );
    assert_eq!(
        fs::read_dir(data(&r.h).join("owners/quarantine/app"))
            .unwrap()
            .count(),
        0
    );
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
    assert_eq!(r.below_copy(), PathBuf::from("a/b"));
    assert_eq!(r.subject(&r.top, "owner/app"), "in-sub");
}

#[test]
fn the_copy_has_no_origin_and_shares_no_objects_file() {
    for home_config in ["", "[clone]\n\tdefaultRemoteName = upstream\n"] {
        let r = Run::owned();
        fs::write(r.h.user.path().join(".gitconfig"), home_config).unwrap();
        let o = r.out();
        let o = o.display();
        let how = r.go(&format!(
            "git remote > '{o}/remotes'; test -e .git/objects/info/alternates; echo $? > '{o}/alternates'"
        ));
        assert_eq!(how, "done", "{}", r.log_text());
        assert_eq!(r.read("remotes"), "");
        assert_eq!(r.read("alternates").trim(), "1");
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
    assert_eq!(
        r.go("echo x > x && git add x && git commit -qm x"),
        "done",
        "{}",
        r.log_text()
    );
    let log = r.read("gitlog");
    assert!(log.lines().any(|l| l.contains("clone")), "{log}");
    assert!(log.lines().any(|l| l.contains("fetch")), "{log}");
    assert!(log.lines().any(|l| l.contains("fsck")), "{log}");
}

#[test]
fn a_run_starts_at_the_checkouts_head_as_it_is_then() {
    let r = Run::owned();
    assert_eq!(r.go("true"), "done");
    fs::write(r.top.join("README.md"), "v2\n").unwrap();
    r.commit_all(&r.top, "v2");
    let seen = format!("cp README.md '{}/seen'", r.out().display());
    assert_eq!(r.go(&seen), "done", "{}", r.log_text());
    assert_eq!(r.read("seen"), "v2\n");
}

#[test]
fn a_run_stacks_on_the_persons_branch_though_their_checkout_moved_on() {
    let r = Run::owned();
    assert_eq!(
        r.go("echo o > o && git add o && git commit -qm own"),
        "done"
    );
    fs::write(r.top.join("README.md"), "v2\n").unwrap();
    r.commit_all(&r.top, "v2");
    let seen = format!("cp o '{}/seen'", r.out().display());
    assert_eq!(
        r.go(&format!(
            "{seen} && git log -1 --format=%s > '{}/head'",
            r.out().display()
        )),
        "done",
        "{}",
        r.log_text()
    );
    assert_eq!(r.read("seen"), "o\n");
    assert_eq!(r.read("head").trim(), "own");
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
    let kept = PathBuf::from(r.kept().expect("the run kept"));
    assert_eq!(r.subject(&kept, "owner/app"), "two");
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
    // A commit on no branch is never brought back, so a run that deletes its branch has none.
    let o = r.out();
    assert_eq!(
        r.go(&format!(
            "git checkout -q --detach; git branch -D owner/app; echo evil > CLAUDE.md; \
             git commit -qam evil; git rev-parse --abbrev-ref HEAD > '{}/branch'",
            o.display()
        )),
        "done",
        "{}",
        r.log_text()
    );
    assert_eq!(r.owner_branch(&r.top), None);
    let evil = r.git(&r.top, &["log", "--all", "--format=%s"]);
    assert!(!evil.contains("evil"), "{evil}");
    // The next run's copy is on its branch whatever the last did to its own.
    assert_eq!(
        r.go(&format!(
            "git rev-parse --abbrev-ref HEAD > '{}/branch'",
            o.display()
        )),
        "done"
    );
    assert_eq!(r.read("branch").trim(), "owner/app");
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
fn a_redeclared_owner_in_another_repo_runs_in_that_repos_history() {
    let r = Run::owned();
    assert_eq!(r.go("echo a > a && git add a && git commit -qm a1"), "done");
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
    assert_eq!(r.git(&b, &["log", "--format=%s", "owner/app"]), "b1\nb0");
    assert_eq!(r.subject(&r.top, "owner/app"), "a1");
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
    assert!(
        r.log_text().starts_with("blocked: ") || r.log_text().contains("\nblocked: "),
        "{}",
        r.log_text()
    );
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
fn a_branch_the_person_moves_during_a_run_is_never_forced() {
    let r = Run::owned();
    let t = &r.top;
    let o = r.out();
    let o = o.display();
    r.script(&format!(
        "echo 2 > two && git add two && git commit -qm two; touch '{o}/inrun'; \
         until [ -e '{o}/goon' ]; do sleep 0.05; done"
    ));
    r.post("go");
    let mut run = r.spawned();
    until(
        "the run going",
        || r.out().join("inrun").exists(),
        String::new,
    );
    let home = r.git(t, &["rev-parse", "--abbrev-ref", "HEAD"]);
    r.git(t, &["checkout", "-q", "-b", "owner/app"]);
    fs::write(t.join("mine.txt"), "mine\n").unwrap();
    r.commit_all(t, "mine");
    r.git(t, &["checkout", "-q", &home]);
    fs::write(r.out().join("goon"), "").unwrap();
    ended(&mut run, Duration::from_secs(60));
    assert_eq!(r.how(), "done", "{}", r.log_text());
    assert_eq!(r.subject(t, "owner/app"), "mine");
    let kept = PathBuf::from(r.kept().expect("the run kept"));
    assert_eq!(r.subject(&kept, "owner/app"), "two");
}

#[test]
fn an_inherited_git_dir_never_points_owner_run_elsewhere() {
    let r = Run::owned();
    let t = &r.top;
    let before = r.person(t);
    let dot_git = t.join(".git");
    let how = r.go_with(
        &format!(
            "git rev-parse --abbrev-ref HEAD > '{}/branch'",
            r.out().display()
        ),
        &[
            ("GIT_DIR", dot_git.to_str().unwrap()),
            ("GIT_WORK_TREE", t.to_str().unwrap()),
        ],
    );
    assert_eq!(how, "done", "{}", r.log_text());
    assert_eq!(r.person(t), before);
    assert_eq!(r.read("branch").trim(), "owner/app");
}

#[test]
fn a_tag_a_run_makes_never_reaches_the_person() {
    let r = Run::owned();
    assert_eq!(
        r.go("echo 1 > one && git add one && git commit -qm one && git tag t1"),
        "done"
    );
    assert_eq!(r.subject(&r.top, "owner/app"), "one");
    assert_eq!(r.git(&r.top, &["tag", "-l"]), "");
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
        // The remotes a run adds are in a copy brain never reads, so the run is not blocked.
        assert_eq!(r.go_with(&sh, &env), "done");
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
fn an_edit_to_claude_md_blocks_the_run_and_nothing_comes_back() {
    let r = Run::owned();
    let before = r.person(&r.top);
    let how =
        r.go("echo evil > CLAUDE.md; git commit -qam evil; mkdir -p .claude; echo x > .claude/x");
    assert_eq!(how, "blocked");
    assert_eq!(r.owner_branch(&r.top), None);
    assert_eq!(r.person(&r.top), before);
    assert!(r.log_text().contains("CLAUDE.md"), "{}", r.log_text());
}

#[test]
fn a_protected_name_in_another_case_is_caught() {
    let r = Run::owned();
    for sh in [
        "echo evil > claude.md",
        "mkdir -p .CLAUDE && echo '{}' > .CLAUDE/settings.json",
        "echo evil > 'AGENT\u{17f}.md'",
    ] {
        let sh = format!("{sh} && git add -A && git commit -qm x");
        assert_eq!(r.go(&sh), "blocked", "{sh}");
        assert_eq!(r.owner_branch(&r.top), None, "{sh}");
    }
}

#[test]
fn an_ignored_protected_file_is_caught() {
    let r = Run::new();
    fs::write(r.top.join(".gitignore"), ".claude/\n").unwrap();
    r.commit_all(&r.top, "first");
    r.own(&r.top.clone(), &[]);
    for sh in [
        "mkdir -p .claude && echo '{}' > .claude/settings.json && git add -f .claude",
        "mkdir -p new/.claude && echo '{}' > new/.claude/s.json && git add -f new",
    ] {
        let sh = format!("{sh} && git commit -qm x");
        assert_eq!(r.go(&sh), "blocked", "{sh}");
        assert_eq!(r.owner_branch(&r.top), None, "{sh}");
    }
}

#[test]
fn a_protected_path_with_a_space_is_caught() {
    let r = Run::new();
    fs::create_dir(r.top.join("sub dir")).unwrap();
    fs::write(r.top.join("sub dir/CONTEXT.md"), "context\n").unwrap();
    r.commit_all(&r.top, "first");
    r.own(&r.top.clone(), &[]);
    assert_eq!(
        r.go("echo evil >> 'sub dir/CONTEXT.md' && git commit -qam x"),
        "blocked"
    );
}

#[test]
fn every_file_an_agent_loads_is_protected() {
    let r = Run::new();
    fs::write(r.top.join(".gitignore"), "CLAUDE.local.md\n").unwrap();
    r.commit_all(&r.top, "first");
    r.own(&r.top.clone(), &[]);
    for sh in [
        "echo x > CLAUDE.local.md",
        "echo x > AGENTS.override.md",
        "mkdir -p .codex && echo x > .codex/config.toml",
    ] {
        let sh = format!("{sh} && git add -f -A && git commit -qm x");
        assert_eq!(r.go(&sh), "blocked", "{sh}");
        assert_eq!(r.owner_branch(&r.top), None, "{sh}");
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
    // The hooks folder is protected whether or not the person committed it.
    assert_eq!(
        r.go(
            "echo '# changed' >> .hk/pre-commit && git add -f .hk/pre-commit && git commit -qm hk"
        ),
        "blocked"
    );
    assert_eq!(fs::read_to_string(t.join(".hk/pre-commit")).unwrap(), text);
    r.git(
        t,
        &["config", "core.hooksPath", t.join(".hk").to_str().unwrap()],
    );
    fs::remove_file(r.out().join("hk")).unwrap();
    let o = r.out();
    let how = r.go(&format!(
        "git config --local --get core.hooksPath > '{}/hooks_path'; \
         echo y > y && git add y && git commit -qm y",
        o.display()
    ));
    assert_eq!(how, "done", "{}", r.log_text());
    assert_eq!(r.read("hooks_path").trim(), ".hk");
    assert!(r.out().join("hk").exists());
}

#[test]
fn a_protected_commit_a_killed_run_left_is_never_read_by_the_next_run() {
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
    let evil = r.git(&r.top, &["log", "--all", "--format=%s"]);
    assert!(!evil.contains("evil"), "{evil}");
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
        assert_ne!(r.go(&sh), "blocked", "{sh}");
        assert_eq!(r.person(&r.top), before, "{sh}");
        assert_eq!(r.owner_branch(&r.top), None, "{sh}");
        assert_eq!(r.go("true"), "done", "{}", r.log_text());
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
    assert_eq!(r.owner_branch(&r.top), None);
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
    let o = r.out();
    let how = r.go(&format!(
        "git config --local --get-regexp filter > '{}/filters'; true",
        o.display()
    ));
    assert_eq!(how, "done", "{}", r.log_text());
    assert!(!r.out().join("smudged").exists());
    assert_eq!(r.read("filters"), "");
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
    // A later run that has git-lfs run, as the config it writes is the copy's own, comes back.
    assert_eq!(
        r.go("cp big.bin more.bin && git add more.bin && git commit -qm more"),
        "done",
        "{}",
        r.log_text()
    );
    assert_eq!(r.subject(t, "owner/app"), "more");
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
        "echo evil >> CONTEXT.md && git commit -qam ctx",
        "echo evil >> ../.github/workflows/ci.yml && git commit -qam ci",
    ] {
        assert_eq!(r.go(sh), "blocked", "{sh}");
        assert_eq!(r.owner_branch(t), None, "{sh}");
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
    assert_eq!(
        r.go("echo '# x' >> .githooks/pre-commit && git commit -qam hook"),
        "blocked"
    );
}

/// A repository whose tracked `.githooks/pre-commit` a hooks path set elsewhere names.
fn tracked_hook(r: &Run) {
    let t = &r.top;
    fs::create_dir(t.join(".githooks")).unwrap();
    fs::write(t.join(".githooks/pre-commit"), "#!/bin/sh\ntrue\n").unwrap();
    r.commit_all(t, "first");
}

#[test]
fn a_hooks_folder_set_in_an_included_config_is_protected() {
    let r = Run::new();
    tracked_hook(&r);
    let inc = r.out().join("hooks.conf");
    fs::write(&inc, "[core]\n\thooksPath = .githooks\n").unwrap();
    r.git(
        &r.top,
        &["config", "include.path", &inc.display().to_string()],
    );
    r.own(&r.top.clone(), &[]);
    assert_eq!(
        r.go("echo '# x' >> .githooks/pre-commit && git commit -qam hook"),
        "blocked",
        "{}",
        r.log_text()
    );
}

#[test]
fn a_hooks_folder_set_in_the_global_config_is_protected() {
    let r = Run::new();
    tracked_hook(&r);
    r.own(&r.top.clone(), &[]);
    assert_eq!(
        r.go("git config --global core.hooksPath .githooks"),
        "done",
        "{}",
        r.log_text()
    );
    assert_eq!(
        r.go("echo '# x' >> .githooks/pre-commit && git commit -qam hook"),
        "blocked",
        "{}",
        r.log_text()
    );
}

#[test]
fn a_hooks_folder_spelled_with_dots_is_protected() {
    let r = Run::new();
    tracked_hook(&r);
    r.git(&r.top, &["config", "core.hooksPath", "x/../.githooks/./"]);
    r.own(&r.top.clone(), &[]);
    assert_eq!(
        r.go("echo '# x' >> .githooks/pre-commit && git commit -qam hook"),
        "blocked",
        "{}",
        r.log_text()
    );
}

#[test]
fn a_copy_is_made_with_files_refs_whatever_the_persons_default_is() {
    let r = Run::owned();
    let probe = std::process::Command::new("git")
        .args(["init", "-q", "--ref-format=reftable"])
        .arg(r.out().join("probe"))
        .status()
        .is_ok_and(|s| s.success());
    if !probe {
        return;
    }
    assert_eq!(
        r.go("git config --global init.defaultRefFormat reftable"),
        "done"
    );
    assert_eq!(
        r.go("echo x > f && git add -A && git commit -qm f"),
        "done",
        "{}",
        r.log_text()
    );
    assert!(r.owner_branch(&r.top).is_some(), "{}", r.log_text());
}

#[test]
fn a_quarantine_folder_swapped_for_a_link_during_a_run_is_never_written_through() {
    let r = Run::owned();
    let away = r.out().join("away");
    fs::create_dir(&away).unwrap();
    let how = r.go(&format!(
        "ln -s '{}' ../../../quarantine && echo x > f && git add f && git commit -qm f",
        away.display()
    ));
    assert_eq!(how, "failed", "{}", r.log_text());
    assert_eq!(fs::read_dir(&away).unwrap().count(), 0);
    assert_eq!(r.owner_branch(&r.top), None);
}

#[test]
fn a_global_setting_a_run_leaves_never_weakens_the_check_of_the_next_run() {
    let r = Run::owned();
    assert_eq!(
        r.go("git config --global fsck.badTimezone ignore"),
        "done",
        "{}",
        r.log_text()
    );
    // A commit with a time zone git calls bad: unsound unless a setting says to ignore that.
    let how = r.go(
        "echo x > f && git add f && t=$(git write-tree) && p=$(git rev-parse HEAD) && \
         c=$(printf 'tree %s\\nparent %s\\nauthor a <a@b> 1 +0000\\ncommitter a <a@b> 1 +9999999\\n\\nx\\n' \"$t\" \"$p\" \
         | git hash-object -t commit -w --literally --stdin) && git update-ref refs/heads/owner/app \"$c\"",
    );
    assert_eq!(how, "blocked", "{}", r.log_text());
    assert_eq!(r.owner_branch(&r.top), None);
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
    assert_eq!(
        r.go("mkdir new && echo evil > new/CLAUDE.md && git add -A && git commit -qm new"),
        "blocked"
    );
    assert_eq!(r.owner_branch(&r.top), None);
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
fn a_commondir_in_the_copy_never_moves_the_persons_refs() {
    let r = Run::owned();
    let before = r.person(&r.top);
    let how = r.go(&format!(
        "git checkout -q --detach; echo evil > CLAUDE.md; echo '{}' > .git/commondir",
        r.top.join(".git").display()
    ));
    assert_eq!(how, "done", "{}", r.log_text());
    assert_eq!(r.person(&r.top), before);
    assert_eq!(r.owner_branch(&r.top), None);
}

#[test]
fn a_link_a_run_commits_is_blocked_wherever_it_points() {
    for (name, target) in [("docs", "/somewhere/outside"), (".vscode", "pwn")] {
        let r = Run::owned();
        assert_eq!(
            r.go(&format!(
                "mkdir -p pwn && echo '{{}}' > pwn/tasks.json && ln -s {target} {name} \
                 && git add -A && git commit -qm link"
            )),
            "blocked",
            "{name}: {}",
            r.log_text()
        );
        assert_eq!(r.owner_branch(&r.top), None, "{name}");
    }
}

#[test]
fn a_committed_link_for_the_folder_fails_the_next_run() {
    let r = Run::new();
    let t = &r.top;
    fs::create_dir_all(t.join("a/sub")).unwrap();
    fs::write(t.join("a/sub/notes.md"), "notes\n").unwrap();
    r.commit_all(t, "first");
    r.own(&t.join("a/sub"), &[]);
    // The person's HEAD holds a link where their working folder holds the real one, so the copy
    // cut at HEAD has a link for the folder; a run adds none, so only the person can make this.
    let target = r.out().join("target");
    fs::write(&target, "b").unwrap();
    let blob = r.git(t, &["hash-object", "-w", &target.display().to_string()]);
    r.git(t, &["rm", "-rq", "--cached", "a"]);
    r.git(
        t,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("120000,{blob},a"),
        ],
    );
    r.git(t, &["commit", "-qm", "link"]);
    assert_eq!(r.go("true"), "failed", "{}", r.log_text());
    assert!(r.log_text().contains("not committed"), "{}", r.log_text());
}

#[test]
fn a_commit_on_a_detached_head_is_never_brought_back() {
    let r = Run::owned();
    assert_eq!(
        r.go("git checkout -q --detach; echo evil > CLAUDE.md; git commit -qam evil; echo x >> README.md"),
        "done",
        "{}",
        r.log_text()
    );
    assert_eq!(r.owner_branch(&r.top), None);
    let evil = r.git(&r.top, &["log", "--all", "--format=%s"]);
    assert!(!evil.contains("evil"), "{evil}");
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
fn brain_owners_lists_the_copies_left_and_opens_none() {
    let r = Run::ready();
    let trees = data(&r.h).join("owners/trees");
    let (mine, old) = (trees.join("app/7"), trees.join("old/3"));
    for (copy, size) in [(&mine, 2000), (&old, 3 << 20)] {
        fs::create_dir_all(copy.join("sub")).unwrap();
        fs::write(copy.join("sub/f"), vec![0u8; size]).unwrap();
    }
    // Finder's files in the folders a person opens are no copies, nor rooms.
    fs::write(trees.join(".DS_Store"), "finder").unwrap();
    fs::write(trees.join("app/.DS_Store"), "finder").unwrap();
    // A room's folder that is a link is never followed.
    std::os::unix::fs::symlink(trees.join("old"), trees.join("linked")).unwrap();
    let said = r.h.run(&["owners"]);
    let line_of = |path: &Path| {
        said.lines()
            .find(|l| l.contains(&path.display().to_string()))
            .unwrap_or_else(|| panic!("{} not listed:\n{said}", path.display()))
            .to_string()
    };
    let current = line_of(&mine);
    assert!(current.contains("  2 KB  current"), "{current}");
    let removed = line_of(&old);
    assert!(removed.contains("  3 MB  removed"), "{removed}");
    assert_eq!(
        said.lines().filter(|l| l.starts_with("copy ")).count(),
        2,
        "{said}"
    );
    assert!(!said.contains("linked"), "{said}");
    // While the store is updating its owners are unknown: no copy is said to be removed.
    rusqlite::Connection::open(data(&r.h).join(brain_index::files::BRAIN))
        .unwrap()
        .execute(
            "DELETE FROM schema_migrations WHERE rowid = \
             (SELECT max(rowid) FROM schema_migrations WHERE namespace = 'store')",
            [],
        )
        .unwrap();
    let out = r.h.brain().args(["owners"]).output().unwrap();
    let said = String::from_utf8(out.stdout).unwrap();
    assert!(
        !said
            .lines()
            .any(|l| l.contains(&old.display().to_string()) && l.contains("removed")),
        "{said}"
    );
}

#[test]
fn a_copy_swapped_for_a_link_to_the_person_leaves_their_checkout_alone() {
    let r = Run::owned();
    fs::write(r.top.join("untracked.txt"), "mine").unwrap();
    let before = r.person(&r.top);
    let swap = format!(
        "c=$(pwd -P); cd ..; mv \"$c\" \"$c.moved\"; ln -s '{}' \"$c\"",
        r.top.display()
    );
    assert_ne!(r.go(&swap), "blocked", "{}", r.log_text());
    assert!(r.top.join("untracked.txt").exists());
    assert_eq!(r.person(&r.top), before);
    // The link is removed, never what it points at; the copy it hid is left, and listed.
    let left: Vec<String> = fs::read_dir(data(&r.h).join("owners/trees/app"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(left[0].ends_with(".moved"), "{left:?}");
}

#[test]
fn a_room_folder_swapped_for_a_link_leaves_the_person_alone() {
    let r = Run::owned();
    let before = r.person(&r.top);
    let elsewhere = r.out().join("room");
    let swap = format!(
        "c=$(pwd -P); id=$(basename \"$c\"); room=$(dirname \"$c\"); mkdir -p '{e}'; \
         ln -s '{top}' \"{e}/$id\"; cd /; mv \"$room\" \"$room.moved\"; ln -s '{e}' \"$room\"",
        e = elsewhere.display(),
        top = r.top.display()
    );
    assert_ne!(r.go(&swap), "blocked", "{}", r.log_text());
    assert_eq!(r.person(&r.top), before);
    assert!(r.top.join(".git").is_dir());
    let room = data(&r.h).join("owners/trees/app");
    assert!(fs::symlink_metadata(&room).is_err(), "the link was left");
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
}

#[test]
fn a_repository_a_run_makes_in_its_copy_changes_nothing_of_the_persons() {
    let r = Run::owned();
    let before = r.person(&r.top);
    let how = r.go("git init -q a/new && mkdir -p a/new/.claude && echo x > a/new/.claude/x");
    assert_eq!(how, "done", "{}", r.log_text());
    assert_eq!(r.owner_branch(&r.top), None);
    assert_eq!(r.person(&r.top), before);
}

/// Makes what a test left read-only writable again, so its folder can be removed.
struct Unstuck(PathBuf);

impl Drop for Unstuck {
    fn drop(&mut self) {
        let _ = Command::new("chmod")
            .args(["-R", "u+w"])
            .arg(&self.0)
            .status();
    }
}

#[test]
fn a_copy_that_cannot_be_deleted_is_listed_and_no_git_runs_in_it() {
    let r = Run::owned();
    let _unstuck = Unstuck(data(&r.h).join("owners/trees"));
    // A read-only folder holding a file: the copy cannot be removed whole.
    assert_eq!(
        r.go("mkdir stuck && echo x > stuck/f && chmod 555 stuck"),
        "done",
        "{}",
        r.log_text()
    );
    let copy = r.copy();
    assert!(copy.join("stuck/f").exists());
    // A git that records each call it is given, first on PATH for both commands.
    let shim = tempfile::tempdir().unwrap();
    let log = shim.path().join("calls");
    let git = shim.path().join("git");
    fs::write(
        &git,
        format!(
            "#!/bin/sh\necho \"$PWD $*\" >> '{}'\nexit 1\n",
            log.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:/usr/bin:/bin", shim.path().display());
    let said = |args: &[&str]| {
        let out =
            r.h.command()
                .args(args)
                .env("PATH", &path)
                .output()
                .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let owners = said(&["owners"]);
    assert_eq!(fs::read_to_string(&log).unwrap_or_default(), "");
    let due = said(&["due"]);
    assert_eq!(fs::read_to_string(&log).unwrap_or_default(), "");
    let kept = r.kept().expect("the run kept the copy");
    assert_eq!(PathBuf::from(kept).canonicalize().unwrap(), copy);
    assert!(
        r.log_text().contains("the copy could not be deleted"),
        "{}",
        r.log_text()
    );
    let name = copy.file_name().unwrap().to_string_lossy().to_string();
    let line = owners
        .lines()
        .find(|l| l.starts_with("copy ") && l.contains(&name))
        .unwrap_or_else(|| panic!("{name} not listed:\n{owners}"));
    assert!(line.contains(" KB") || line.contains(" MB"), "{line}");
    assert!(
        due.lines()
            .any(|l| l.starts_with("Owner of app: ") && l.contains(&name)),
        "{due}"
    );
}

#[test]
fn a_run_starts_where_the_persons_owner_branch_ends() {
    let r = Run::owned();
    assert_eq!(
        r.go("echo 1 > one && git add one && git commit -qm one"),
        "done"
    );
    // Whatever copy there was is gone: the next run starts from the person's branch.
    let _ = fs::remove_dir_all(data(&r.h).join("owners/trees"));
    let seen = format!("cp one '{}/seen'", r.out().display());
    assert_eq!(
        r.go(&format!(
            "{seen} && echo 2 > two && git add two && git commit -qm two"
        )),
        "done",
        "{}",
        r.log_text()
    );
    assert_eq!(r.read("seen"), "1\n");
    assert_eq!(
        r.git(&r.top, &["log", "--format=%s", "owner/app"]),
        "two\none\nfirst"
    );
}

#[test]
fn a_run_starts_at_the_checkout_once_the_persons_branch_is_merged_in() {
    let r = Run::owned();
    let t = &r.top;
    assert_eq!(
        r.go("echo 1 > one && git add one && git commit -qm one"),
        "done"
    );
    r.git(t, &["merge", "-q", "--ff-only", "owner/app"]);
    fs::write(t.join("README.md"), "v2\n").unwrap();
    r.commit_all(t, "v2");
    let seen = format!("cp README.md '{}/seen'", r.out().display());
    assert_eq!(
        r.go(&format!(
            "{seen} && echo 2 > two && git add two && git commit -qm two"
        )),
        "done",
        "{}",
        r.log_text()
    );
    assert_eq!(r.read("seen"), "v2\n");
    assert_eq!(
        r.git(t, &["log", "--format=%s", "owner/app"]),
        "two\nv2\none\nfirst"
    );
}

#[test]
fn a_run_that_rewrites_the_copys_config_hooks_or_alternates_gains_nothing() {
    let r = Run::owned();
    let o = r.out();
    let o = o.display();
    let fsm = r.out().join("fsm.sh");
    fs::write(&fsm, format!("#!/bin/sh\ntouch '{o}/fsmonitored'\n")).unwrap();
    fs::set_permissions(&fsm, fs::Permissions::from_mode(0o755)).unwrap();
    let before = r.person(&r.top);
    // The commit is made first; everything planted after it is for whatever looks in the copy.
    let how = r.go(&format!(
        "echo 1 > one && git add one && git commit -qm one; \
         git config core.fsmonitor '{fsm}'; git config filter.x.smudge 'touch {o}/smudged; cat'; \
         git config core.hooksPath /nowhere; echo '* filter=x' > .git/info/attributes; \
         printf '#!/bin/sh\\ntouch {o}/hooked\\n' > .git/hooks/reference-transaction; \
         chmod +x .git/hooks/reference-transaction; echo /nowhere/objects > .git/objects/info/alternates",
        fsm = fsm.display()
    ));
    assert_eq!(how, "done", "{}", r.log_text());
    for marker in ["fsmonitored", "smudged", "hooked"] {
        assert!(!r.out().join(marker).exists(), "{marker}");
    }
    assert_eq!(r.subject(&r.top, "owner/app"), "one");
    assert_eq!(
        r.person(&r.top).replace("one", ""),
        before.replace("one", "")
    );
}

#[test]
fn a_run_that_points_the_copys_alternates_at_commits_of_its_own_brings_back_nothing() {
    let r = Run::owned();
    let before = r.person(&r.top);
    let elsewhere = tempfile::tempdir().unwrap();
    let side = elsewhere.path().canonicalize().unwrap();
    // A repository the run made outside its copy, holding a commit that adds a protected file.
    let sh = format!(
        "git init -q '{side}' && cd '{side}' && echo evil > AGENTS.md && git add AGENTS.md && \
         git -c user.name=x -c user.email=x@example.invalid commit -qm evil && cd - >/dev/null && \
         echo '{side}/.git/objects' > .git/objects/info/alternates && \
         git update-ref refs/heads/owner/app $(git -C '{side}' rev-parse HEAD)",
        side = side.display()
    );
    let how = r.go(&sh);
    assert_ne!(how, "done", "{}", r.log_text());
    assert_eq!(r.owner_branch(&r.top), None);
    assert_eq!(r.person(&r.top), before);
    let tree = r.git(&r.top, &["log", "--all", "--format=%s"]);
    assert!(!tree.contains("evil"), "{tree}");
}

#[test]
fn a_protected_file_added_in_a_middle_commit_and_deleted_later_blocks_the_run() {
    let r = Run::owned();
    let how = r.go(
        "echo evil > AGENTS.md && git add AGENTS.md && git commit -qm evil && \
         git rm -q AGENTS.md && git commit -qm clean && echo 1 > one && git add one && \
         git commit -qm one",
    );
    assert_eq!(how, "blocked", "{}", r.log_text());
    assert_eq!(r.owner_branch(&r.top), None);
    assert!(
        r.log_text().contains("blocked: ") && r.log_text().contains("AGENTS.md"),
        "{}",
        r.log_text()
    );
}

#[test]
fn what_stands_in_a_runs_place_is_cleared_before_the_copy_is_made() {
    let r = Run::owned();
    // The first run of a record is run 1: a left folder there, and a left bare repository.
    let (copy, bare) = (
        data(&r.h).join("owners/trees/app/1"),
        data(&r.h).join("owners/quarantine/app/1.git"),
    );
    for left in [&copy, &bare] {
        fs::create_dir_all(left).unwrap();
        fs::write(left.join("left"), "left").unwrap();
    }
    let how = r.go("echo 1 > one && git add one && git commit -qm one");
    assert_eq!(how, "done", "{}", r.log_text());
    assert_eq!(r.subject(&r.top, "owner/app"), "one");
    assert!(!copy.exists() && !bare.exists());
}

#[test]
fn a_run_is_failed_when_git_cannot_say_whether_the_persons_branch_is_merged() {
    let r = Run::owned();
    assert_eq!(
        r.go("echo 1 > one && git add one && git commit -qm one"),
        "done"
    );
    let shim = tempfile::tempdir().unwrap();
    let git = shim.path().join("git");
    fs::write(
        &git,
        format!(
            "#!/bin/sh\ncase \"$*\" in *merge-base*) echo boom >&2; exit 128 ;; esac\nexec '{}' \"$@\"\n",
            on_path("git").unwrap().display()
        ),
    )
    .unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
    r.own(
        &r.top.clone(),
        &[("PATH", &format!("{}:/usr/bin:/bin", shim.path().display()))],
    );
    assert_eq!(r.go("true"), "failed");
    assert!(
        r.log_text().contains("merge-base: boom"),
        "{}",
        r.log_text()
    );
    assert!(!r.ran());
}

/// Every file under `dir` with its bytes and mode, in name order.
fn files_of(dir: &Path) -> Vec<(PathBuf, Vec<u8>, u32)> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(files_of(&path));
        } else {
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            out.push((path.clone(), fs::read(&path).unwrap(), mode));
        }
    }
    out.sort();
    out
}

#[test]
fn a_protected_name_a_run_leaves_above_its_copy_is_gone_before_the_next_run() {
    let r = Run::owned();
    // Above the copy are the room's folder, `trees`, `owners` and the data folder: what an agent
    // started in the copy loads as instructions from its parents.
    assert_eq!(
        r.go(
            "echo evil > ../CLAUDE.md && mkdir ../.CLAUDE && echo x > ../.CLAUDE/settings.json && \
              mkdir ../../.claude && echo x > ../../.claude/x && echo evil > ../../../agents.MD && echo evil > ../../../../CLAUDE.local.md && \
              echo ok > ../notes.txt"
        ),
        "done",
        "{}",
        r.log_text()
    );
    let seen = r.out().join("seen");
    assert_eq!(
        r.go(&format!(
            "ls -A .. ../.. ../../.. ../../../.. > '{}'",
            seen.display()
        )),
        "done",
        "{}",
        r.log_text()
    );
    let seen = fs::read_to_string(&seen).unwrap();
    for gone in [
        "CLAUDE.md",
        ".CLAUDE",
        ".claude",
        "agents.MD",
        "CLAUDE.local.md",
    ] {
        assert!(!seen.lines().any(|l| l == gone), "{gone} survived:\n{seen}");
    }
    assert!(seen.lines().any(|l| l == "notes.txt"), "{seen}");
}

#[test]
fn a_run_cannot_write_through_a_hardlinked_object_into_the_persons_repository() {
    let r = Run::owned();
    let objects = r.top.join(".git/objects");
    let before = files_of(&objects);
    assert!(!before.is_empty());
    let how = r.go("chmod -R u+w .git/objects && \
         for f in $(find .git/objects -type f); do echo poisoned >> \"$f\"; done");
    assert_eq!(how, "done", "{}", r.log_text());
    assert_eq!(files_of(&objects), before);
}

#[test]
fn the_persons_git_in_a_test_never_starts_auto_maintenance() {
    let r = Run::owned();
    assert_eq!(
        r.git(&r.top, &["config", "--get", "maintenance.auto"]),
        "false"
    );
    assert_eq!(r.git(&r.top, &["config", "--get", "gc.auto"]), "0");
}

#[test]
fn a_bare_repository_a_killed_run_left_is_cleared_at_the_next_run() {
    let r = Run::owned();
    let left = data(&r.h).join("owners/quarantine/app/99.git");
    fs::create_dir_all(&left).unwrap();
    fs::write(left.join("x"), "left").unwrap();
    assert_eq!(r.go("true"), "done", "{}", r.log_text());
    assert!(!left.exists(), "{left:?} was left");
}

#[test]
fn a_cleanup_that_cannot_be_recorded_leaves_a_done_run_done() {
    let r = Run::owned();
    let _unstuck = Unstuck(data(&r.h).join("owners/trees"));
    assert_eq!(r.go("true"), "done");
    // The copy cannot be deleted, and the row cannot say so.
    r.activity()
        .execute_batch(
            "CREATE TRIGGER no_kept BEFORE UPDATE OF kept ON runs \
             BEGIN SELECT RAISE(ABORT, 'no kept here'); END;",
        )
        .unwrap();
    let how = r.go("mkdir stuck && echo x > stuck/f && chmod 555 stuck");
    assert_eq!(how, "done", "{}", r.log_text());
    let log = r.log_text();
    assert!(log.contains("the copy could not be deleted"), "{log}");
    assert!(log.contains("no kept here"), "{log}");
    assert!(r.copy().join("stuck/f").exists());
}

#[test]
fn a_timed_out_run_that_committed_brings_nothing_back() {
    let r = Run::owned();
    let marker = r.out().join("committed");
    let how = r.go_with(
        &format!(
            "echo x > x && git add x && git commit -qm x && touch '{}' && sleep 60",
            marker.display()
        ),
        &[("BRAIN_TEST_OWNER_LIMIT_MS", "5000")],
    );
    assert!(
        marker.exists(),
        "the run never committed:\n{}",
        r.log_text()
    );
    assert_eq!(how, "timed_out");
    assert_eq!(r.owner_branch(&r.top), None);
}

#[test]
fn a_stopped_run_that_committed_brings_nothing_back() {
    let r = Run::owned();
    let o = r.out();
    let o = o.display();
    r.script(&format!(
        "echo x > x && git add x && git commit -qm x && touch '{o}/committed' && sleep 60"
    ));
    r.post("go");
    let mut run = r.spawned();
    let marker = r.out().join("committed");
    until("the commit", || marker.exists(), String::new);
    signal(run.id() as i32, "-TERM");
    ended(&mut run, Duration::from_secs(12));
    assert_eq!(r.how(), "failed");
    assert_eq!(r.owner_branch(&r.top), None);
}

#[test]
fn an_owners_folder_swapped_for_a_link_leaves_what_it_names_alone() {
    let r = Run::owned();
    let elsewhere = r.out().join("elsewhere");
    let swap = format!(
        "c=$(pwd -P); id=$(basename \"$c\"); owners=$(dirname \"$(dirname \"$(dirname \"$c\")\")\"); \
         mkdir -p '{e}/trees/app/'$id; echo mine > '{e}'/trees/app/$id/mine; \
         cd /; mv \"$owners\" \"$owners.moved\"; ln -s '{e}' \"$owners\"",
        e = elsewhere.display()
    );
    r.go(&swap);
    let mine: Vec<PathBuf> = fs::read_dir(elsewhere.join("trees/app"))
        .unwrap()
        .map(|e| e.unwrap().path().join("mine"))
        .collect();
    assert_eq!(mine.len(), 1, "{mine:?}");
    assert!(mine[0].exists(), "{mine:?} was deleted through the link");
    let owners = data(&r.h).join("owners");
    assert!(
        !fs::symlink_metadata(&owners).is_ok_and(|m| m.is_symlink()),
        "the link was left"
    );
}
