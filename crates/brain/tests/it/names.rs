//! `brain names check`, run as a guard runs it. Every name here is made up.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use super::Home;

fn put(at: &Path, text: &str) {
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    fs::write(at, text).unwrap();
}

fn toml(h: &Home, text: &str) {
    put(&h.home.path().join("config/names.toml"), text);
}

fn files(pattern: &Path) -> String {
    format!("[[source]]\nfiles = '{}'\n", pattern.display())
}

/// A home whose one source is a list in each client folder.
fn home() -> Home {
    let h = Home::new();
    h.init();
    let clients = h.home.path().join("clients");
    put(
        &clients.join("quillon").join("names.txt"),
        "Zorblat Widgets\n",
    );
    toml(&h, &files(&clients.join("*").join("names.txt")));
    h
}

struct Ran {
    code: i32,
    out: String,
    err: String,
}

fn run(mut command: Command, args: &[&str], text: &str) -> Ran {
    let mut child = command
        .arg("names")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A call refused before it reads closes the pipe first.
    let _ = child.stdin.take().unwrap().write_all(text.as_bytes());
    let out = child.wait_with_output().unwrap();
    Ran {
        code: out.status.code().unwrap(),
        out: String::from_utf8(out.stdout).unwrap(),
        err: String::from_utf8(out.stderr).unwrap(),
    }
}

fn check(h: &Home, args: &[&str], text: &str) -> Ran {
    let mut all = vec!["check"];
    all.extend_from_slice(args);
    run(h.command(), &all, text)
}

fn answers(ran: &Ran, code: i32, out: &str) {
    assert_eq!((ran.code, ran.out.as_str()), (code, out), "{}", ran.err);
}

#[test]
fn a_listed_name_exits_1_with_its_lines() {
    let h = home();
    let text = "ok\nthe Zorblat-Widgets job\nok\nZorblatWidgets\n";
    answers(&check(&h, &[], text), 1, "2\n4\n");
    answers(&check(&h, &[], "ok"), 0, "clean\n");
    answers(&check(&h, &[], ""), 0, "clean\n");
}

#[test]
fn word_matches_whole_words_only() {
    let h = home();
    let text = "megazorblat widgetsco";
    answers(&check(&h, &[], text), 1, "1\n");
    answers(&check(&h, &["--word"], text), 0, "clean\n");
}

#[test]
fn only_lists_reads_no_config_and_needs_no_home() {
    let h = home();
    let list = h.home.path().join("extra.txt");
    put(&list, "Globex\n");
    let list = list.to_str().unwrap();
    toml(&h, "[[source]");
    let args = ["--only-lists", "--list", list];
    answers(&check(&h, &args, "globex"), 1, "1\n");
    answers(&check(&h, &args, "zorblat widgets"), 0, "clean\n");
    let mut homeless = h.command();
    homeless.env("BRAIN_HOME", "relative");
    let ran = run(
        homeless,
        &["check", "--only-lists", "--list", list],
        "globex",
    );
    answers(&ran, 1, "1\n");
    answers(&check(&h, &["--list", list], "globex"), 3, "");
}

#[test]
fn every_source_that_cannot_be_used_exits_3() {
    let h = home();
    let missing = h.home.path().join("gone.txt");
    for text in [
        files(&missing),
        "[[source]".to_string(),
        "[[source]]\nrecords = true\n".to_string(),
    ] {
        toml(&h, &text);
        for said in ["a job", ""] {
            let ran = check(&h, &[], said);
            answers(&ran, 3, "");
            assert!(
                ran.err.contains("names.toml") || ran.err.contains("gone.txt"),
                "{}",
                ran.err
            );
        }
    }
    fs::remove_file(h.home.path().join("config/names.toml")).unwrap();
    answers(&check(&h, &[], "a job"), 3, "");
}

#[test]
fn a_text_too_long_to_read_exits_3() {
    let h = home();
    let ran = check(&h, &[], &"a".repeat((8 << 20) + 1));
    answers(&ran, 3, "");
    assert!(ran.err.contains("8 MiB"), "{}", ran.err);
}

#[test]
fn a_failed_write_exits_3() {
    let h = home();
    for text in ["zorblat widgets", "a job"] {
        assert_eq!(code_with_stdout_closed(&h, text), Some(3), "{text}");
    }
}

fn code_with_stdout_closed(h: &Home, text: &str) -> Option<i32> {
    let mut child = h
        .command()
        .args(["names", "check"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    child.wait().unwrap().code()
}

#[test]
fn usage_is_exit_2() {
    let h = home();
    let folder = h.home.path().join("clients/quillon");
    let folder = folder.to_str().unwrap();
    for args in [
        &[][..],
        &["chek"],
        &["check", "--allow", "x"],
        &["check", "--paths"],
        &["check", "--batch"],
        &["check", "--only-lists"],
        &["check", "--list"],
        &["check", "--list", "--only-lists"],
        &["check", "--ref", "--word"],
        &[
            "check",
            "--ref",
            "0000000000000000000000000000000000000000",
            "--ref",
            "1111111111111111111111111111111111111111",
        ],
        &["check", folder],
    ] {
        let ran = run(h.command(), args, "a job");
        answers(&ran, 2, "");
        assert!(!ran.err.contains("quillon"), "{args:?}: {}", ran.err);
    }
}

#[test]
fn a_flag_is_not_taken_as_a_value() {
    let h = home();
    let listed = h.home.path().join("repo");
    fs::create_dir_all(&listed).unwrap();
    repo(&listed, "Zorblat\n");
    toml(&h, &from_git(&listed, "main"));
    // A taken `--word` would be a list file that is not there, which is exit 3.
    answers(&check(&h, &["--list", "--word"], "a job"), 2, "");
}

#[test]
fn an_extra_line_from_git_does_not_hide_that_a_repo_lacks_the_rev() {
    let h = home();
    let listed = h.home.path().join("repo");
    fs::create_dir_all(&listed).unwrap();
    repo(&listed, "Zorblat\n");
    let other = h.home.path().join("other");
    fs::create_dir_all(&other).unwrap();
    repo(&other, "Quillon\n");
    toml(
        &h,
        &format!("{}{}", from_git(&listed, "main"), from_git(&other, "main")),
    );
    let id = git(&listed, &["rev-parse", "main"]);
    // git traces on stderr, which must not read as something gone wrong.
    for trace in ["GIT_TRACE", "GIT_TRACE2", "GIT_TRACE_PERFORMANCE"] {
        let mut command = h.command();
        command.env(trace, "1");
        let ran = run(command, &["check", "--ref", id.trim()], "a job");
        answers(&ran, 0, "clean\n");
    }
}

#[test]
fn a_rev_that_is_not_a_full_commit_id_is_usage() {
    let h = home();
    let listed = h.home.path().join("repo");
    fs::create_dir_all(&listed).unwrap();
    repo(&listed, "Zorblat\n");
    toml(&h, &from_git(&listed, "main"));
    let ran = run(h.command(), &["check", "--ref", "main"], "a job");
    answers(&ran, 2, "");
    assert!(ran.err.contains("git rev-parse"), "{}", ran.err);
}

#[test]
fn rev_with_no_git_source_is_usage() {
    let h = home();
    answers(&check(&h, &["--ref", &"0".repeat(40)], "a job"), 2, "");
}

/// git with nothing a hook hands down, or the tests fail inside one. What it printed.
fn git(repo: &Path, args: &[&str]) -> String {
    let listed = Command::new("git")
        .args(["rev-parse", "--local-env-vars"])
        .output()
        .unwrap();
    let mut command = Command::new("git");
    for name in String::from_utf8(listed.stdout).unwrap().lines() {
        command.env_remove(name);
    }
    let out = command
        .env_remove("GIT_NAMESPACE")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

fn repo(at: &Path, list: &str) {
    put(&at.join("names.txt"), list);
    git(at, &["init", "-q", "-b", "main"]);
    git(at, &["add", "-A"]);
    git(at, &["commit", "-q", "-m", "c"]);
}

fn from_git(repo: &Path, rev: &str) -> String {
    format!(
        "[[source]]\ngit = '{}'\nref = '{rev}'\nfiles = 'names.txt'\n",
        repo.display()
    )
}

#[test]
fn a_hooks_git_variables_are_not_followed() {
    let h = home();
    let (ours, theirs) = (h.home.path().join("ours"), h.home.path().join("theirs"));
    repo(&ours, "Zorblat\n");
    repo(&theirs, "Globex\n");
    toml(&h, &from_git(&ours, "main"));
    let dot = theirs.join(".git");
    for (name, value) in [
        ("GIT_DIR", dot.clone()),
        ("GIT_WORK_TREE", theirs.clone()),
        ("GIT_COMMON_DIR", dot.clone()),
        ("GIT_OBJECT_DIRECTORY", dot.join("objects")),
        ("GIT_INDEX_FILE", dot.join("index")),
        ("GIT_NAMESPACE", "other".into()),
    ] {
        let mut hooked = h.command();
        hooked.env(name, value);
        let ran = run(hooked, &["check"], "zorblat");
        assert_eq!(
            (ran.code, ran.out.as_str()),
            (1, "1\n"),
            "{name}: {}",
            ran.err
        );
    }
}

#[test]
fn no_output_names_an_entry_or_a_folder() {
    let h = home();
    let clients = h.home.path().join("clients");
    let plain = h.home.path().join("plain");
    fs::create_dir_all(&plain).unwrap();
    let ours = h.home.path().join("ours");
    repo(&ours, "Zorblat Widgets\n");
    let listed = files(&clients.join("*").join("names.txt"));
    let mut said = Vec::new();
    for text in [
        listed.clone(),
        from_git(&plain, "main"),
        from_git(&ours, "nope"),
    ] {
        toml(&h, &text);
        let ran = check(&h, &[], "zorblat widgets");
        said.push(ran.out + &ran.err);
    }
    // A client folder whose list is gone.
    toml(&h, &listed);
    fs::create_dir_all(clients.join("vantablue")).unwrap();
    let ran = check(&h, &[], "zorblat widgets");
    assert_eq!(ran.code, 3, "{}", ran.err);
    said.push(ran.out + &ran.err);
    for said in said {
        let low = said.to_lowercase();
        for secret in ["zorblat", "quillon", "vantablue"] {
            assert!(!low.contains(secret), "{said}");
        }
    }
}
