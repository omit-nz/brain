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
        "[[source]]\nrecords = true\nfiles = '/n'\n".to_string(),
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
        &["check", "--paths", "--allow"],
        &["check", "--paths", "--allow", "x", "--allow", "y"],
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
    // A client record, by itself and in `brain status` under a room guard.
    add_client(&h, "ysolde", "Ysolde Partners");
    let records = "[[source]]\nrecords = true\n";
    toml(&h, records);
    let ran = check(&h, &[], "the ysolde partners job");
    answers(&ran, 1, "1\n");
    said.push(ran.out + &ran.err);
    put(
        &h.home.path().join("config/rooms-guard.toml"),
        "guarded = [\"bot-*\"]\n",
    );
    let status = h.run(&["status"]);
    assert!(status.contains("brain refuses listed names"), "{status}");
    said.push(status);
    toml(&h, &format!("{records}{listed}"));
    let status = h.run(&["status"]);
    assert!(status.contains("no post goes into them"), "{status}");
    said.push(status);
    // A file that is named, and one that cannot be read.
    let named = h.home.path().join("zorblat.txt");
    fs::write(&named, "Ysolde Partners").unwrap();
    for (text, code) in [
        (format!("{}\0", named.display()), 1),
        (
            format!("{}\0", h.home.path().join("ysolde-gone").display()),
            3,
        ),
    ] {
        toml(&h, records);
        let ran = check(&h, &["--paths"], &text);
        assert_eq!(ran.code, code, "{}", ran.err);
        said.push(ran.out + &ran.err);
    }
    for (text, code) in [
        (batch(&[("zorblat", "Ysolde Partners")]), 1),
        ("9 zorblat\n".into(), 3),
    ] {
        let ran = check(&h, &["--batch"], &text);
        assert_eq!(ran.code, code, "{}", ran.err);
        said.push(ran.out + &ran.err);
    }
    // An allow file that is used, one of another shape and one that is not there.
    let allow = h.home.path().join("zorblat-allow.txt");
    for (text, code) in [
        (Some("ysolde\tYsolde Partners\n"), 0),
        (Some("ysolde"), 3),
        (None, 3),
    ] {
        match text {
            Some(text) => fs::write(&allow, text).unwrap(),
            None => fs::remove_file(&allow).unwrap(),
        }
        let args = ["--batch", "--allow", allow.to_str().unwrap()];
        let ran = check(&h, &args, &batch(&[("ysolde", "Ysolde Partners")]));
        assert_eq!(ran.code, code, "{}", ran.err);
        said.push(ran.out + &ran.err);
    }
    for said in said {
        let low = said.to_lowercase();
        for secret in ["zorblat", "quillon", "vantablue", "ysolde"] {
            assert!(!low.contains(secret), "{said}");
        }
    }
}

/// A home whose one source is the client records.
fn records_home() -> Home {
    let h = Home::new();
    h.init();
    toml(&h, "[[source]]\nrecords = true\n");
    h
}

fn add_client(h: &Home, id: &str, name: &str) {
    let hours = brain_hours::Hours::open(&h.home.path().join("data")).unwrap();
    hours
        .client_add(&brain_hours::Client {
            id: id.into(),
            name: name.into(),
            active: true,
        })
        .unwrap();
}

#[test]
fn a_contact_that_gives_no_name_is_counted_by_check_and_status() {
    let h = records_home();
    add_client(&h, "ysolde", "Ysolde Partners");
    let hours = brain_hours::Hours::open(&h.home.path().join("data")).unwrap();
    hours
        .contact_add("ysolde", "Vantor quill@vantor.example")
        .unwrap();
    drop(hours);
    put(
        &h.home.path().join("config/rooms-guard.toml"),
        "guarded = [\"bot-*\"]\n",
    );
    let ran = check(&h, &[], "a job");
    answers(&ran, 0, "clean\n");
    let status = h.run(&["status"]);
    for said in [&ran.err, &status] {
        assert!(said.contains("1 contact gave no name"), "{said}");
        assert!(said.contains("Name <address>"), "{said}");
        assert!(!said.contains("Vantor"), "{said}");
    }
}

#[test]
fn a_check_reads_records_with_no_daemon_and_a_read_only_data_folder() {
    let h = records_home();
    add_client(&h, "zorblat", "Zorblat Widgets");
    let data = h.home.path().join("data");
    let mut paths: Vec<_> = fs::read_dir(&data)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file())
        .collect();
    paths.push(data);
    let modes = || -> Vec<fs::Permissions> {
        paths
            .iter()
            .map(|p| fs::metadata(p).unwrap().permissions())
            .collect()
    };
    let before = modes();
    for (path, mut mode) in paths.iter().zip(modes()) {
        mode.set_readonly(true);
        fs::set_permissions(path, mode).unwrap();
    }
    let shut = modes();
    let ran = check(&h, &[], "the Zorblat Widgets job");
    let left = modes();
    // Put back before any assert, so the folder can be removed.
    for (path, mode) in paths.iter().zip(before).rev() {
        fs::set_permissions(path, mode).unwrap();
    }
    answers(&ran, 1, "1\n");
    assert!(left == shut, "a mode was changed");
}

#[test]
fn records_that_were_never_made_exit_3() {
    let h = Home::new();
    toml(&h, "[[source]]\nrecords = true\n");
    let ran = check(&h, &[], "a job");
    answers(&ran, 3, "");
    assert!(ran.err.contains("records = true"), "{}", ran.err);
    assert!(ran.err.contains("daemon"), "{}", ran.err);
    let h = records_home();
    drop(brain_hours::Hours::open(&h.home.path().join("data")).unwrap());
    let ran = check(&h, &[], "a job");
    answers(&ran, 3, "");
    assert!(
        ran.err.contains("records = true holds no name"),
        "{}",
        ran.err
    );
}

#[test]
fn a_store_from_a_newer_brain_exits_3() {
    let h = records_home();
    add_client(&h, "zorblat", "Zorblat Widgets");
    // Opened as a brain opens it, so the store keeps its log files when this closes.
    brain_index::db::open(
        &h.home.path().join("data/brain.db"),
        brain_hours::BRAIN_HOURS_MIGRATIONS,
        brain_index::db::Durability::Full,
    )
    .unwrap()
    .execute(
        "INSERT INTO schema_migrations (namespace, id, applied_at) \
         VALUES ('hours', '9999_future', '2026-12-11T00:00:00Z')",
        [],
    )
    .unwrap();
    let ran = check(&h, &[], "a job");
    answers(&ran, 3, "");
    assert!(ran.err.contains("newer brain"), "{}", ran.err);
}

/// The `--batch` form of `records`, each a label and a content.
fn batch(records: &[(&str, &str)]) -> String {
    records
        .iter()
        .map(|(label, content)| format!("{} {}\n{label}{content}", label.len(), content.len()))
        .collect()
}

/// The `--paths` form of `paths`, with the trailing NUL `git diff -z` writes.
fn nul_ended(paths: &[&Path]) -> String {
    paths.iter().map(|p| format!("{}\0", p.display())).collect()
}

#[test]
fn paths_name_each_file_by_content_and_by_path() {
    let h = home();
    let clean = h.home.path().join("a.txt");
    let inside = h.home.path().join("b.txt");
    let by_name = h.home.path().join("zorblat-widgets.txt");
    put(&clean, "a job");
    put(&inside, "the Zorblat Widgets job");
    put(&by_name, "a job");
    let ran = check(&h, &["--paths"], &nul_ended(&[&clean, &inside, &by_name]));
    answers(&ran, 1, "0 clean\n1 named\n2 named\nchecked 3\n");
}

#[test]
fn batch_names_each_record() {
    let h = home();
    let text = batch(&[("a.txt", "a job"), ("zorblat-widgets.txt", "")]);
    answers(
        &check(&h, &["--batch"], &text),
        1,
        "0 clean\n1 named\nchecked 2\n",
    );
    let text = batch(&[("a.txt", "a job"), ("b.txt", "two\nlines\n")]);
    answers(
        &check(&h, &["--batch"], &text),
        0,
        "0 clean\n1 clean\nchecked 2\n",
    );
}

/// The limit is on each input: a stream cut at it would pass over what came after.
#[test]
fn many_inputs_longer_than_one_text_together_are_all_read() {
    let h = home();
    let half = "a job\n".repeat(800_000);
    let text = batch(&[
        ("a.txt", &half),
        ("b.txt", &half),
        ("c.txt", "Zorblat Widgets"),
    ]);
    assert!(text.len() > brain_names::MOST_BYTES);
    let ran = check(&h, &["--batch"], &text);
    answers(&ran, 1, "0 clean\n1 clean\n2 named\nchecked 3\n");
}

#[test]
fn an_input_that_cannot_be_checked_exits_3() {
    let h = home();
    let good = h.home.path().join("a.txt");
    put(&good, "a job");
    let folder = h.home.path().join("clients");
    let gone = h.home.path().join("gone");
    for text in [
        nul_ended(&[&good, &folder]),
        nul_ended(&[&good, &gone]),
        format!("{}\0\0", good.display()),
        "\0".to_string(),
    ] {
        answers(&check(&h, &["--paths"], &text), 3, "");
    }
    let whole = batch(&[("a.txt", "a job")]);
    for text in [
        "5\n".to_string(),
        format!("{whole}5 5\na.txtjob"),
        format!("{whole}5 5"),
        "+1 0\na".to_string(),
        "1 0 0\na".to_string(),
        "18446744073709551615 1\na".to_string(),
    ] {
        answers(&check(&h, &["--batch"], &text), 3, "");
    }
}

#[test]
fn empty_input_is_checked_0() {
    let h = home();
    for how in ["--paths", "--batch"] {
        answers(&check(&h, &[how], ""), 0, "checked 0\n");
    }
}

#[test]
fn paths_and_batch_together_are_wrong_usage() {
    let h = home();
    answers(&check(&h, &["--paths", "--batch"], ""), 2, "");
}

/// Writes an allow file and gives its path.
fn allow(h: &Home, text: &str) -> String {
    let at = h.home.path().join("allow.txt");
    put(&at, text);
    at.to_str().unwrap().to_string()
}

#[test]
fn an_allow_line_clears_one_input() {
    let h = home();
    let at = allow(&h, "a.txt\tZorblat Widgets\n");
    let text = batch(&[
        ("a.txt", "the Zorblat Widgets job"),
        ("b.txt", "the Zorblat Widgets job"),
    ]);
    let ran = check(&h, &["--batch", "--allow", &at], &text);
    answers(&ran, 1, "0 clean\n1 named\nchecked 2\n");
    let file = h.home.path().join("c.txt");
    put(&file, "the Zorblat Widgets job");
    let at = allow(&h, &format!("{}\tZorblat Widgets\n", file.display()));
    let ran = check(&h, &["--paths", "--allow", &at], &nul_ended(&[&file]));
    answers(&ran, 0, "0 clean\nchecked 1\n");
}

#[test]
fn an_allow_file_that_cannot_be_read_exits_3() {
    let h = home();
    let gone = h.home.path().join("gone");
    let bad = allow(&h, "Zorblat Widgets\n");
    let folder = h.home.path().join("clients");
    let latin = h.home.path().join("latin.txt");
    fs::write(&latin, b"a\tZo\xeb\n").unwrap();
    for at in [&gone, Path::new(&bad), &folder, &latin] {
        let ran = check(&h, &["--batch", "--allow", at.to_str().unwrap()], "");
        answers(&ran, 3, "");
        assert!(ran.err.contains("--allow"), "{}", ran.err);
    }
}

#[test]
fn a_broken_source_with_allow_exits_3() {
    let h = home();
    let at = allow(&h, "a.txt\tZorblat Widgets\n");
    toml(&h, &files(&h.home.path().join("gone.txt")));
    let text = batch(&[("a.txt", "a job")]);
    answers(&check(&h, &["--batch", "--allow", &at], &text), 3, "");
}

#[test]
fn allow_without_inputs_is_wrong_usage() {
    let h = home();
    let at = allow(&h, "a.txt\tZorblat Widgets\n");
    answers(&check(&h, &["--allow", &at], "a job"), 2, "");
}
