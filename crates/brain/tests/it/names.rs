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
        &["status", "--word"],
        &["accept", folder],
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
    forget(&h);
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
        forget(&h);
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
    // A name gone from a list, and what each door says of it.
    toml(&h, &listed);
    forget(&h);
    fs::remove_dir(clients.join("vantablue")).unwrap();
    check(&h, &[], "a job");
    let list = clients.join("quillon").join("names.txt");
    fs::write(&list, "Vantablue Partners\n").unwrap();
    let ran = check(&h, &[], "a job");
    answers(&ran, 3, "");
    said.push(ran.out + &ran.err);
    for args in [["status"], ["accept"]] {
        let ran = run(h.command(), &args, "");
        said.push(ran.out + &ran.err);
    }
    said.push(h.run(&["status"]));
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
fn a_domain_guarded_only_as_written_is_counted_by_check_and_status() {
    let h = records_home();
    add_client(&h, "ysolde", "Ysolde Partners");
    let hours = brain_hours::Hours::open(&h.home.path().join("data")).unwrap();
    hours
        .domain_add("ysolde", "https://vantor.example/en")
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
        assert!(said.contains("1 domain guarded only as written"), "{said}");
        assert!(!said.contains("vantor"), "{said}");
    }
}

/// The count of contacts with no name is of records that were read whole.
#[test]
fn the_no_name_count_stands_beside_a_memory_stop_and_not_beside_an_unusable_source() {
    let h = records_home();
    add_client(&h, "ysolde", "Ysolde Partners");
    let hours = brain_hours::Hours::open(&h.home.path().join("data")).unwrap();
    hours
        .contact_add("ysolde", "Vantor quill@vantor.example")
        .unwrap();
    drop(hours);
    let list = h.home.path().join("list");
    let both = format!(
        "[[source]]\nrecords = true\n[[source]]\nfiles = '{}'\n",
        list.display()
    );
    toml(&h, &both);
    put(
        &h.home.path().join("config/rooms-guard.toml"),
        "guarded = [\"bot-*\"]\n",
    );
    put(&list, "Zorblat Widgets\nQuill Vantor\n");
    answers(&check(&h, &[], "a job"), 0, "clean\n");

    put(&list, "Quill Vantor\n");
    let status = h.run(&["status"]);
    assert!(status.contains("waits for your answer"), "{status}");
    assert!(status.contains("1 contact gave no name"), "{status}");

    fs::remove_file(&list).unwrap();
    let status = h.run(&["status"]);
    assert!(status.contains("no post goes into them"), "{status}");
    assert!(!status.contains("gave no name"), "{status}");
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

/// Rewrites the one list of `home()`.
fn listed(h: &Home, names: &str) {
    put(&h.home.path().join("clients/quillon/names.txt"), names);
}

fn request_left(h: &Home) -> bool {
    h.home.path().join("data/requests/names").is_file()
}

/// A home whose list held two names at its last check, and holds one now.
fn one_gone() -> Home {
    let h = home();
    listed(&h, "Zorblat Widgets\nQuill Vantor\n");
    answers(&check(&h, &[], "a job"), 0, "clean\n");
    listed(&h, "Quill Vantor\n");
    h
}

#[test]
fn a_name_swapped_for_another_stops_every_check() {
    let h = home();
    answers(&check(&h, &[], "a job"), 0, "clean\n");
    assert!(!request_left(&h));
    listed(&h, "Quill Vantor\n");
    for text in ["a job", "the Quill Vantor job"] {
        let ran = check(&h, &[], text);
        answers(&ran, 3, "");
        assert!(ran.err.contains("is gone"), "{}", ran.err);
    }
    assert!(request_left(&h));
    listed(&h, "Zorblat Widgets\nQuill Vantor\n");
    answers(&check(&h, &[], "a job"), 0, "clean\n");
}

#[test]
fn a_removed_name_in_a_read_only_data_folder_exits_3() {
    let h = one_gone();
    let data = h.home.path().join("data");
    let mut paths: Vec<_> = fs::read_dir(&data)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file())
        .collect();
    paths.push(data);
    let before: Vec<_> = paths
        .iter()
        .map(|p| fs::metadata(p).unwrap().permissions())
        .collect();
    for (path, mode) in paths.iter().zip(&before) {
        let mut shut = mode.clone();
        shut.set_readonly(true);
        fs::set_permissions(path, shut).unwrap();
    }
    let ran = check(&h, &[], "a job");
    // Put back before any assert, so the folder can be removed.
    for (path, mode) in paths.iter().zip(before).rev() {
        fs::set_permissions(path, mode).unwrap();
    }
    answers(&ran, 3, "");
}

#[test]
fn only_lists_reads_no_memory() {
    let h = one_gone();
    let list = h.home.path().join("clients/quillon/names.txt");
    let args = ["--only-lists", "--list", list.to_str().unwrap()];
    answers(&check(&h, &args, "a job"), 0, "clean\n");
    assert!(!request_left(&h));
}

#[test]
fn status_says_what_waits() {
    let h = home();
    answers(&run(h.command(), &["status"], ""), 0, "ready\n");
    let h = one_gone();
    let ran = run(h.command(), &["status"], "");
    assert_eq!(ran.code, 3, "{}", ran.err);
    assert!(
        ran.out
            .contains("1 name listed before is gone and waits for your answer (source 1)"),
        "{}",
        ran.out
    );
    assert!(!request_left(&h), "status asks nothing");
    let status = h.run(&["status"]);
    assert!(status.contains("waits for your answer"), "{status}");
    fs::remove_file(h.home.path().join("clients/quillon/names.txt")).unwrap();
    let ran = run(h.command(), &["status"], "");
    assert_eq!(ran.code, 3);
    assert!(ran.out.contains("files = "), "{}", ran.out);
}

#[test]
fn accept_with_nothing_waiting_exits_0() {
    let h = home();
    answers(
        &run(h.command(), &["accept"], ""),
        0,
        "nothing waits for an answer\n",
    );
    assert!(!request_left(&h));
}

#[test]
fn accept_with_no_daemon_exits_3() {
    let h = one_gone();
    let mut command = h.command();
    command.env("BRAIN_TEST_DIALOG", "unused");
    let ran = run(command, &["accept"], "");
    answers(&ran, 3, "");
    assert!(ran.err.contains("brain start"), "{}", ran.err);
    assert!(!request_left(&h));
}

/// A daemon between tries of a start that fails opens no window either.
#[test]
fn accept_with_a_daemon_that_has_not_started_exits_3() {
    let h = one_gone();
    let _d = crate::daemon::between_tries(&h);
    let mut command = h.command();
    command.env("BRAIN_TEST_DIALOG", "unused");
    let ran = run(command, &["accept"], "");
    answers(&ran, 3, "");
    assert!(ran.err.contains("tries again by itself"), "{}", ran.err);
    assert!(!ran.err.contains("brain start"), "{}", ran.err);
    assert!(!request_left(&h));
}

#[test]
fn no_refusal_names_the_memory_file() {
    let h = one_gone();
    let memory = h.home.path().join("data/names-seen");
    let mut said = Vec::new();
    for damaged in [false, true] {
        if damaged {
            fs::write(&memory, "other").unwrap();
        }
        let ran = check(&h, &[], "a job");
        answers(&ran, 3, "");
        said.push(ran.err);
        for args in [["status"], ["accept"]] {
            let ran = run(h.command(), &args, "");
            assert_eq!(ran.code, 3, "{}", ran.err);
            said.push(ran.out + &ran.err);
        }
    }
    for said in said {
        assert!(!said.contains("names-seen"), "{said}");
    }
}

/// Drops what was remembered, for a test that changes its sources at will.
fn forget(h: &Home) {
    let _ = fs::remove_file(h.home.path().join("data/names-seen"));
}

#[test]
fn brain_status_says_nothing_of_names_with_no_sources() {
    let h = Home::new();
    h.init();
    let status = h.run(&["status"]);
    assert!(!status.contains("names"), "{status}");
}

/// Guards a room by the sources alone, so `brain status` speaks of names through the guard.
fn guard_a_room(h: &Home) {
    put(
        &h.home.path().join("config/rooms-guard.toml"),
        "guarded = ['bot-inbox']\n",
    );
}

#[test]
fn status_says_what_it_cannot_remember() {
    let h = home();
    fs::create_dir_all(h.home.path().join("data/names-seen.lock")).unwrap();
    answers(&check(&h, &[], "a job"), 0, "clean\n");
    let ran = run(h.command(), &["status"], "");
    assert_eq!(ran.code, 3, "{}", ran.err);
    assert!(ran.out.contains("cannot be remembered"), "{}", ran.out);
    for guarded in [false, true] {
        if guarded {
            guard_a_room(&h);
        }
        let status = h.run(&["status"]);
        assert!(status.contains("cannot be remembered"), "{status}");
        // It stops no check, so no room is said to be closed.
        assert!(!status.contains("no post goes into them"), "{status}");
    }
}

#[test]
fn brain_status_says_what_waits_beside_a_broken_guard() {
    let h = one_gone();
    put(&h.home.path().join("config/rooms-guard.toml"), "nonsense");
    let status = h.run(&["status"]);
    assert!(status.contains("brain posts in no room"), "{status}");
    assert!(status.contains("waits for your answer"), "{status}");
}

/// Each load of a `git` source runs git, so the runs count the loads.
#[cfg(unix)]
#[test]
fn brain_status_loads_the_sources_once_for_a_guard() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new();
    h.init();
    let repo = h.home.path().join("repo");
    put(&repo.join("names.txt"), "Zorblat Widgets\n");
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["add", "."],
        &["commit", "-q", "-m", "c"],
    ] {
        let out = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }
    toml(
        &h,
        &format!(
            "[[source]]\ngit = '{}'\nref = \"main\"\nfiles = \"names.txt\"\n",
            repo.display()
        ),
    );
    guard_a_room(&h);
    let (stubs, log) = (h.home.path().join("stubs"), h.home.path().join("runs"));
    let real = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|dir| dir.join("git"))
        .find(|git| git.is_file())
        .unwrap();
    put(
        &stubs.join("git"),
        &format!(
            "#!/bin/sh\necho run >> '{}'\nexec '{}' \"$@\"\n",
            log.display(),
            real.display()
        ),
    );
    fs::set_permissions(stubs.join("git"), fs::Permissions::from_mode(0o755)).unwrap();
    let runs = |args: &[&str]| {
        let _ = fs::remove_file(&log);
        let mut command = h.command();
        let path = std::env::var("PATH").unwrap();
        command.env("PATH", format!("{}:{path}", stubs.display()));
        let out = command.args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        fs::read_to_string(&log).unwrap().lines().count()
    };
    assert_eq!(runs(&["status"]), runs(&["names", "status"]));
}

/// macOS can always open one, so only the other systems reach this.
#[cfg(not(target_os = "macos"))]
#[test]
fn accept_where_no_window_opens_says_so() {
    let h = one_gone();
    // Unset, so it is the system that opens none and not the test setting.
    let mut command = h.command();
    command.env_remove("BRAIN_TEST_DIALOG");
    let ran = run(command, &["accept"], "");
    answers(&ran, 3, "");
    assert!(ran.err.contains("no window can open"), "{}", ran.err);
    assert!(!request_left(&h));
}

/// macOS can always open one, so only the other systems reach this.
#[cfg(not(target_os = "macos"))]
#[test]
fn no_window_is_tried_where_none_opens() {
    use crate::daemon::{Daemon, until};

    let h = one_gone();
    let d = Daemon::start_without(
        &h,
        "BRAIN_TEST_DIALOG",
        &[
            ("BRAIN_TEST_REQUEST_EVERY_MS", "50"),
            ("BRAIN_TEST_LOOKS", "1"),
        ],
    );
    answers(&check(&h, &[], "a job"), 3, "");
    until("the request taken", || !request_left(&h), || d.stderr());
    let polls = || d.stderr().matches("looked: poll").count();
    let then = polls();
    until("two more looks", || polls() >= then + 2, || d.stderr());
    assert!(!d.stderr().contains("names: "), "{}", d.stderr());
}

/// The daemon's window, stood in for by a script that notes its words and answers by status.
#[cfg(unix)]
mod window {
    use std::fs;

    use super::{Home, answers, check, home, listed, one_gone, request_left, run};
    use crate::daemon::{Daemon, until};
    use crate::memory_trim::Claude;

    const YES: i32 = 0;
    const NO: i32 = 1;
    const BROKEN: i32 = 2;

    fn daemon(h: &Home, answer: i32) -> Daemon {
        daemon_doing(h, &format!("exit {answer}"))
    }

    /// A daemon whose windows each note their words and then run `then`.
    fn daemon_doing(h: &Home, then: &str) -> Daemon {
        use std::os::unix::fs::PermissionsExt;
        let stub = h.home.path().join("window");
        let shown = h.home.path().join("shown");
        let script = format!(
            "#!/bin/sh\nwords=$(printf '%s' \"$2\" | tr '\\n' ' ')\necho \"$words\" >> '{}'\n{then}\n",
            shown.display()
        );
        fs::write(&stub, script).unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
        Daemon::start_with(
            h,
            &[
                ("BRAIN_TEST_DIALOG", stub.to_str().unwrap()),
                ("BRAIN_TEST_REQUEST_EVERY_MS", "50"),
                ("BRAIN_TEST_FOLLOW_EVERY_MS", "100"),
                ("BRAIN_TEST_LOOKS", "1"),
            ],
        )
    }

    /// Windows that stay open while the gate file is there, then answer no.
    fn daemon_waiting(h: &Home) -> (std::path::PathBuf, Daemon) {
        let gate = h.home.path().join("gate");
        fs::write(&gate, "").unwrap();
        let d = daemon_doing(
            h,
            &format!(
                "n=0; while [ -f '{}' ] && [ $n -lt 600 ]; do sleep 0.05; n=$((n+1)); done; exit 1",
                gate.display()
            ),
        );
        (gate, d)
    }

    fn count(d: &Daemon, told: &str) -> usize {
        d.stderr().matches(told).count()
    }

    /// Two more polls and two more follow looks, so that whatever was due has been acted on, with
    /// never a second window.
    fn looks(d: &Daemon) {
        let then = (count(d, "looked: poll"), count(d, "looked: follow"));
        until(
            "more looks",
            || count(d, "looked: poll") >= then.0 + 2 && count(d, "looked: follow") >= then.1 + 2,
            || d.stderr(),
        );
        for open in 2..=4 {
            assert_eq!(count(d, &format!("{open} open")), 0, "{}", d.stderr());
        }
    }

    /// Asks for a yes and waits for the window of its own, which a set still held never gets.
    fn asked_again(h: &Home, d: &Daemon) {
        until(
            "asked again",
            || {
                check(h, &[], "a job");
                shown(h).len() >= 2
            },
            || d.stderr(),
        );
    }

    fn shown(h: &Home) -> Vec<String> {
        fs::read_to_string(h.home.path().join("shown"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn windows(h: &Home, d: &Daemon, count: usize) {
        until("the window", || shown(h).len() >= count, || d.stderr());
    }

    /// Leaves a request and waits until what it started has ended.
    fn handled(h: &Home, d: &Daemon) {
        let then = count(d, "looked: names done");
        fs::write(h.home.path().join("data/requests/names"), "").unwrap();
        until(
            "the request handled",
            || count(d, "looked: names done") > then,
            || d.stderr(),
        );
    }

    fn clean(h: &Home, d: &Daemon) {
        until(
            "a clean check",
            || check(h, &[], "a job").code == 0,
            || d.stderr(),
        );
    }

    #[test]
    fn a_yes_lets_checks_through_again() {
        let h = one_gone();
        let d = daemon(&h, YES);
        answers(&check(&h, &[], "a job"), 3, "");
        clean(&h, &d);
        assert_eq!(
            shown(&h),
            [
                "1 name that brain checked for before is gone from source 1 of names.toml. brain \
              cannot say which. Forget it? Until you answer yes, nothing is checked."
            ]
        );
    }

    #[test]
    fn a_no_is_not_asked_again_until_accept() {
        let h = one_gone();
        let d = daemon(&h, NO);
        answers(&check(&h, &[], "a job"), 3, "");
        windows(&h, &d, 1);
        until(
            "the no taken",
            || count(&d, "looked: names done") >= 1,
            || d.stderr(),
        );
        answers(&check(&h, &[], "a job"), 3, "");
        assert!(!request_left(&h));
        let mut command = h.command();
        command.env("BRAIN_TEST_DIALOG", h.home.path().join("window"));
        answers(
            &run(command, &["accept"], ""),
            0,
            "brain is asking in a window on your screen\n",
        );
        windows(&h, &d, 2);
        until(
            "the second no taken",
            || count(&d, "looked: names done") >= 2,
            || d.stderr(),
        );
        answers(&check(&h, &[], "a job"), 3, "");
        assert!(!request_left(&h));
        handled(&h, &d);
        assert_eq!(shown(&h).len(), 2, "{:?}", shown(&h));
    }

    #[test]
    fn a_second_removal_is_asked_about_as_two() {
        let h = home();
        listed(&h, "Zorblat Widgets\nQuill Vantor\nYsolde Fennimore\n");
        answers(&check(&h, &[], "a job"), 0, "clean\n");
        listed(&h, "Quill Vantor\nYsolde Fennimore\n");
        let d = daemon(&h, NO);
        answers(&check(&h, &[], "a job"), 3, "");
        windows(&h, &d, 1);
        listed(&h, "Ysolde Fennimore\n");
        answers(&check(&h, &[], "a job"), 3, "");
        windows(&h, &d, 2);
        assert!(shown(&h)[1].starts_with("2 names that"), "{:?}", shown(&h));
    }

    #[test]
    fn a_window_that_fails_holds_nothing() {
        let h = one_gone();
        let d = daemon(&h, BROKEN);
        answers(&check(&h, &[], "a job"), 3, "");
        windows(&h, &d, 1);
        until(
            "asked again",
            || {
                check(&h, &[], "a job");
                shown(&h).len() >= 2
            },
            || d.stderr(),
        );
    }

    #[test]
    fn no_window_while_a_source_is_unusable() {
        let h = one_gone();
        answers(&check(&h, &[], "a job"), 3, "");
        let list = h.home.path().join("clients/quillon/names.txt");
        fs::remove_file(&list).unwrap();
        let d = daemon(&h, NO);
        until(
            "the request handled",
            || count(&d, "looked: names done") >= 1,
            || d.stderr(),
        );
        assert!(shown(&h).is_empty(), "{:?}", shown(&h));
        listed(&h, "Quill Vantor\n");
        answers(&check(&h, &[], "a job"), 3, "");
        windows(&h, &d, 1);
        // The second is the window's own end, which `handled` must not count as its request's.
        until(
            "the no taken",
            || count(&d, "looked: names done") >= 2,
            || d.stderr(),
        );
        answers(&check(&h, &[], "a job"), 3, "");
        handled(&h, &d);
        assert_eq!(shown(&h).len(), 1, "{:?}", shown(&h));
    }

    #[test]
    fn a_yes_keeps_a_name_put_back_while_the_window_was_open() {
        let h = one_gone();
        let list = h.home.path().join("clients/quillon/names.txt");
        let back = format!(
            "printf 'Zorblat Widgets\\nQuill Vantor\\n' > '{}'; exit {YES}",
            list.display()
        );
        let d = daemon_doing(&h, &back);
        answers(&check(&h, &[], "a job"), 3, "");
        windows(&h, &d, 1);
        // Nothing but the yes writes the memory now.
        let memory = h.home.path().join("data/names-seen");
        until(
            "the yes taken",
            || !fs::read_to_string(&memory).unwrap().contains("\nheld "),
            || d.stderr(),
        );
        listed(&h, "Quill Vantor\n");
        answers(&check(&h, &[], "a job"), 3, "");
    }

    #[test]
    fn a_yes_with_a_list_missing_is_asked_again() {
        let h = one_gone();
        fs::write(h.home.path().join("data/names-seen"), "other").unwrap();
        let list = h.home.path().join("clients/quillon/names.txt");
        let d = daemon_doing(&h, &format!("rm -f '{}'; exit {YES}", list.display()));
        answers(&check(&h, &[], "a job"), 3, "");
        until(
            "the yes refused",
            || d.stderr().contains("names: "),
            || d.stderr(),
        );
        listed(&h, "Quill Vantor\n");
        asked_again(&h, &d);
    }

    #[test]
    fn a_yes_that_cannot_be_written_is_asked_again() {
        let h = one_gone();
        let lock = h.home.path().join("data/names-seen.lock");
        let once = h.home.path().join("once");
        // A folder where the lock file goes stops every write of the memory. A folder mode would
        // not: brain sets its data folder private again.
        let block = format!(
            "[ -e '{once}' ] || {{ touch '{once}'; rm -f '{lock}'; mkdir '{lock}'; }}; exit {YES}",
            once = once.display(),
            lock = lock.display()
        );
        let d = daemon_doing(&h, &block);
        answers(&check(&h, &[], "a job"), 3, "");
        until(
            "the yes refused",
            || d.stderr().contains("names: "),
            || d.stderr(),
        );
        // Looks go by with nothing written, then the memory takes writes again.
        looks(&d);
        let memory = fs::read_to_string(h.home.path().join("data/names-seen")).unwrap();
        assert!(memory.contains("\nheld "), "still held");
        fs::remove_dir(&lock).unwrap();
        asked_again(&h, &d);
        clean(&h, &d);
    }

    /// Leaves the names request while another window is open, and sees it wait.
    fn waits_for(h: &Home, gate: &std::path::Path, d: &Daemon) {
        windows(h, d, 1);
        answers(&check(h, &[], "a job"), 3, "");
        looks(d);
        assert_eq!(shown(h).len(), 1, "{:?}", shown(h));
        assert!(request_left(h), "the request waits its turn");
        fs::remove_file(gate).unwrap();
        windows(h, d, 2);
        assert!(shown(h)[1].starts_with("1 name that"), "{:?}", shown(h));
    }

    // `brain share` asks on macOS only, so nowhere else is there a share window to wait for.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_window_waits_for_a_share_window() {
        let h = one_gone();
        h.put("work/a.md", "quokka\n");
        let (gate, d) = daemon_waiting(&h);
        until(
            "the daemon runs",
            || d.stderr().contains("pass 1:"),
            || d.stderr(),
        );
        let mut share = h.command();
        share.env("BRAIN_TEST_DIALOG", h.home.path().join("window"));
        let out = share.args(["share", "work"]).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        waits_for(&h, &gate, &d);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_share_window_waits_for_the_names_window() {
        another_waits_for_it(|h| {
            h.put("work/a.md", "quokka\n");
            let mut share = h.command();
            share.env("BRAIN_TEST_DIALOG", h.home.path().join("window"));
            let out = share.args(["share", "work"]).output().unwrap();
            assert!(out.status.success(), "{out:?}");
        });
    }

    fn follow(h: &Home, claude: &Claude) {
        h.run(&["memory", "follow", claude.projects.path().to_str().unwrap()]);
    }

    /// Anything to count from, which is when the daemon asks to turn hours on.
    fn capture(h: &Home) {
        let old = h.home.path().join("old.db");
        fs::write(&old, "").unwrap();
        let at = h.home.path().join("config/config.toml");
        let config = fs::read_to_string(&at).unwrap();
        fs::write(
            &at,
            format!("{config}\n[hours]\nold_capture = '{}'\n", old.display()),
        )
        .unwrap();
    }

    #[test]
    fn the_window_waits_for_a_trim_window() {
        let h = one_gone();
        let claude = Claude::new(200);
        follow(&h, &claude);
        let (gate, d) = daemon_waiting(&h);
        waits_for(&h, &gate, &d);
    }

    #[test]
    fn the_window_waits_for_an_hours_window() {
        let h = one_gone();
        capture(&h);
        let (gate, d) = daemon_waiting(&h);
        waits_for(&h, &gate, &d);
    }

    /// The names window is open when `due` gives the daemon another question to ask.
    fn another_waits_for_it(due: impl Fn(&Home)) {
        let h = one_gone();
        let (gate, d) = daemon_waiting(&h);
        answers(&check(&h, &[], "a job"), 3, "");
        windows(&h, &d, 1);
        due(&h);
        looks(&d);
        assert_eq!(shown(&h).len(), 1, "{:?}", shown(&h));
        fs::remove_file(gate).unwrap();
        windows(&h, &d, 2);
    }

    #[test]
    fn a_trim_window_waits_for_the_names_window() {
        let claude = Claude::new(200);
        another_waits_for_it(|h| follow(h, &claude));
    }

    #[test]
    fn an_hours_window_waits_for_the_names_window() {
        another_waits_for_it(capture);
    }

    #[test]
    fn a_damaged_memory_is_asked_and_yes_starts_again() {
        let h = one_gone();
        fs::write(h.home.path().join("data/names-seen"), "other").unwrap();
        let d = daemon(&h, YES);
        answers(&check(&h, &[], "a job"), 3, "");
        clean(&h, &d);
        assert_eq!(
            shown(&h),
            [
                "What brain remembers of the names it checks for cannot be read. Start again from \
              the lists as they are now?"
            ]
        );
    }
}
