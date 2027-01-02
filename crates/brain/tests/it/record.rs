//! brain's own record of the notes: made, or upgraded from an older release, by a writer.

use std::fs;
use std::path::{Path, PathBuf};

use brain_index::files;
use rusqlite::Connection;
use serde_json::json;

use crate::Home;
use crate::daemon::{Daemon, until};
use crate::mcp::Mcp;

const ID: &str = "0195f2e0-0000-7000-8000-0000000000c1";

/// What every reply that finds no daemon ends with: the offer where brain can start one, and the
/// command for a person who asks where it cannot.
pub(crate) fn stopped_tail() -> &'static str {
    if brain_platform::service::SUPPORTED {
        "Do not start it yourself, and give no command. Ask the person once, in plain words, \
         whether brain should turn it back on: on their yes call turn_updating_on with agreed \
         true, on their no call it with agreed false, and do not ask again."
    } else {
        "Do not start it yourself, and give no command unless the person asks how to turn it \
         back on; then they can run brain daemon in a terminal."
    }
}

/// A home as a release before the store left it: notes, and an `index.db` that holds their ids.
pub(crate) fn old_home() -> Home {
    let h = Home::new();
    h.init();
    h.put("plan.md", &format!("---\nid: {ID}\n---\nthe quince plan\n"));
    let data = h.home.path().join("data");
    for name in [files::BRAIN, files::BRAIN_MADE, files::CACHE] {
        fs::remove_file(data.join(name)).unwrap();
    }
    let fixtures =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../brain-index/tests/fixtures/index-0.6.0");
    let c = Connection::open(data.join(files::OLD_INDEX)).unwrap();
    for sql in ["0001_notes.sql", "0002_dates.sql"] {
        c.execute_batch(&fs::read_to_string(fixtures.join(sql)).unwrap())
            .unwrap();
    }
    c.execute(
        "INSERT INTO notes(note_uuid, path, hash, size, mtime_ns, title, tags, kind, place,
                           disclosure)
         VALUES (?1, 'plan.md', x'00', 0, 0, 'plan', '', 'knowledge', 'kept', 'shared')",
        [ID],
    )
    .unwrap();
    h
}

/// Whether the store or the new index exists in the home's data folder.
fn made_any(h: &Home) -> bool {
    let data = h.home.path().join("data");
    data.join(files::BRAIN).exists() || data.join(files::CACHE).exists()
}

#[test]
fn a_reader_before_the_migration_creates_no_store() {
    let h = old_home();
    let search = h.run(&["search", "x"]);
    assert!(
        search.contains("brain needs to update its record"),
        "{search}"
    );
    // With no daemon there is none to say is retrying, and `--json` is still JSON.
    let status = h.run(&["status"]);
    assert!(
        status.contains("brain needs to update its record"),
        "{status}"
    );
    assert!(!status.contains("not started yet"), "{status}");
    let status = h.json(&["status", "--json"]);
    assert_eq!(status["daemon"], false, "{status}");
    assert_eq!(status["daemon_retrying"], false, "{status}");
    h.brain().args(["due"]).output().unwrap();
    let mut m = Mcp::start(&h);
    let (text, _) = m.text("search_my_brain", json!({"query": "x"}));
    assert!(text.contains("brain needs to update its record"), "{text}");
    drop(m);
    assert!(!made_any(&h), "a reader made a data file");
}

#[test]
fn search_before_the_upgrade_says_brain_is_updating() {
    let h = old_home();
    h.install();
    let mut m = Mcp::start(&h);
    let (text, error) = m.text("search_my_brain", json!({"query": "quince"}));
    let tail = stopped_tail();
    assert_eq!(
        text,
        format!(
            "brain needs to update its record of your notes before it can answer, and its \
             background updating is not running. Say so in plain words. {tail}"
        )
    );
    assert!(!error, "the answer is not an error");
    // A writer at work is waited for.
    let _writer =
        brain_platform::fs::Lock::acquire(&h.home.path().join("data").join(files::WRITER_LOCK))
            .unwrap();
    let (text, _) = m.text("search_my_brain", json!({"query": "quince"}));
    assert_eq!(
        text,
        "brain is updating its record of your notes; ask again in a moment"
    );
}

#[test]
fn with_no_writer_running_brain_says_how_to_update() {
    let h = Home::new();
    h.init();
    let data = h.home.path().join("data");
    for name in [files::BRAIN, files::BRAIN_MADE, files::CACHE] {
        fs::remove_file(data.join(name)).unwrap();
    }
    let out = h.run(&["search", "x"]);
    assert!(out.contains("run `brain index`"), "{out}");
    // `brain start` is offered only where it runs.
    assert_eq!(
        out.contains("brain start"),
        brain_platform::service::SUPPORTED,
        "{out}"
    );
    // A writer at work is waited for, not started again.
    let _writer = brain_platform::fs::Lock::acquire(&data.join(files::WRITER_LOCK)).unwrap();
    let out = h.run(&["search", "x"]);
    assert!(
        out.contains("brain is updating its record of your notes; ask again in a moment"),
        "{out}"
    );
}

#[test]
fn search_finds_a_note_after_it_is_renamed_with_no_daemon() {
    let h = Home::new();
    h.init();
    h.put("a.md", "the quince orchard plan\n");
    h.run(&["index"]);
    let before = h.json(&["search", "quince", "--json"]);
    fs::rename(h.vault.path().join("a.md"), h.vault.path().join("b.md")).unwrap();
    h.run(&["index"]);
    let after = h.json(&["search", "quince", "--json"]);
    let hits = after["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 1, "{after}");
    assert_eq!(hits[0]["path"], "b.md");
    assert_eq!(hits[0]["id"], before["hits"][0]["id"]);
}

#[test]
fn a_running_daemon_keeps_a_copy_of_the_store() {
    let h = Home::new();
    h.init();
    h.put("a.md", "alpha\n");
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_EMBEDDER", "1")]);
    d.wait_for_passes(1);
    let copies = h.home.path().join("data").join(files::BRAIN_COPIES);
    until(
        "a copy of the store",
        || fs::read_dir(&copies).is_ok_and(|mut d| d.next().is_some()),
        || d.stderr(),
    );
}

#[test]
fn a_restored_store_is_said() {
    let h = Home::new();
    h.init();
    h.put("a.md", "alpha\n");
    h.run(&["index"]);
    let data = h.home.path().join("data");
    let store = data.join(files::BRAIN);
    fs::create_dir(data.join(files::BRAIN_COPIES)).unwrap();
    let copy = data.join(files::BRAIN_COPIES).join("1.2026-11-30.db");
    Connection::open(&store)
        .unwrap()
        .execute("VACUUM INTO ?1", [copy.to_str().unwrap()])
        .unwrap();
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", store.display()));
    }
    let out = h.brain().args(["index"]).output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(
        said.contains("brain restored its record of your notes from its copy of 2026-11-30"),
        "{said}"
    );
}

#[test]
fn a_lost_store_with_no_copy_is_said() {
    let h = Home::new();
    h.init();
    h.put("a.md", "alpha\n");
    h.run(&["index"]);
    let store = h.home.path().join("data").join(files::BRAIN);
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", store.display()));
    }
    let out = h.brain().args(["index"]).output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(
        said.contains("brain could not read its record of your notes and started a fresh one"),
        "{said}"
    );
    assert!(store.is_file());
}

#[test]
fn status_says_a_store_was_set_aside() {
    let h = Home::new();
    h.init();
    h.put("a.md", "alpha\n");
    h.run(&["index"]);
    let data = h.home.path().join("data");
    let store = data.join(files::BRAIN);
    for end in ["-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", store.display()));
    }
    fs::write(&store, "not a database").unwrap();
    h.run(&["index"]);
    let name = fs::read_dir(&data)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .find(|n| n.starts_with("brain.db.unreadable-"))
        .expect("the unreadable store is kept");
    let said = format!(
        "brain could not read its record of your notes and set it aside as {name}; \
         it went on from the newest copy that read, or a fresh record; once you do not need it, \
         delete the files in {} whose names start with {name}",
        data.display()
    );
    let text = h.run(&["status"]);
    assert!(text.contains(&said), "{text}");
    let json: serde_json::Value = serde_json::from_str(&h.run(&["status", "--json"])).unwrap();
    assert_eq!(json["store_unreadable"], json!([name]));
    // The index still holds the old notes folder when the config names another.
    let config = h.home.path().join("config/config.toml");
    let other = tempfile::tempdir().unwrap();
    let mut table: toml::Table = fs::read_to_string(&config).unwrap().parse().unwrap();
    table.insert("vault".into(), other.path().to_str().unwrap().into());
    fs::write(&config, table.to_string()).unwrap();
    let text = h.run(&["status"]);
    assert!(text.contains(&said), "{text}");
}

#[test]
fn a_session_over_another_folders_index_is_handed_no_command() {
    let h = Home::new();
    h.init();
    h.install();
    h.put("a.md", "quokka\n");
    h.run(&["index"]);
    let config = h.home.path().join("config/config.toml");
    let other = tempfile::tempdir().unwrap();
    let mut table: toml::Table = fs::read_to_string(&config).unwrap().parse().unwrap();
    table.insert("vault".into(), other.path().to_str().unwrap().into());
    fs::write(&config, table.to_string()).unwrap();
    let mut m = Mcp::start(&h);
    let (text, error) = m.text("search_my_brain", json!({"query": "quokka"}));
    assert!(error, "{text}");
    assert!(text.starts_with("brain's index still holds "), "{text}");
    assert!(
        text.ends_with(&format!(
            "before it can answer. brain's background updating is not running. Say so in plain \
             words. {}",
            stopped_tail()
        )),
        "{text}"
    );
    assert!(!text.contains("brain index"), "{text}");
    // Any writer at work may be the rebuild, a daemon or `brain index`.
    let _writer =
        brain_platform::fs::Lock::acquire(&h.home.path().join("data").join(files::WRITER_LOCK))
            .unwrap();
    let (text, _) = m.text("search_my_brain", json!({"query": "quokka"}));
    assert!(
        text.ends_with(
            "before it can answer. Ask again in a moment; if this stays the same, say that brain \
             could not rebuild it."
        ),
        "{text}"
    );
    // The command line keeps its command.
    let out = h.brain().args(["search", "quokka"]).output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("run `brain index`"), "{said}");
}

fn record_ids(h: &Home) -> Vec<String> {
    let c = Connection::open(h.home.path().join("data").join(files::BRAIN)).unwrap();
    let mut st = c.prepare("SELECT id FROM notes").unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn the_daemon_upgrades_before_its_first_pass() {
    let h = old_home();
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_EMBEDDER", "1")]);
    d.wait_for_passes(1);
    let data = h.home.path().join("data");
    until(
        "the old index removed",
        || !data.join(files::OLD_INDEX).exists(),
        || d.stderr(),
    );
    assert!(data.join(files::BRAIN).is_file());
    assert!(
        d.stderr().contains("brain upgraded its record"),
        "{}",
        d.stderr()
    );
    assert_eq!(record_ids(&h), [ID]);
}

/// Each command that takes `writer.lock` upgrades an old home before it writes the index.
#[test]
fn every_writer_upgrades_an_old_home() {
    let source = tempfile::tempdir().unwrap();
    fs::write(source.path().join("a.md"), "egret nests\n").unwrap();
    let projects = tempfile::tempdir().unwrap();
    let memory = projects.path().join("-proj/memory/one.md");
    fs::create_dir_all(memory.parent().unwrap()).unwrap();
    fs::write(
        &memory,
        "---\nname: one\ndescription: egret\ntype: project\n---\n",
    )
    .unwrap();
    type Args<'a> = &'a dyn Fn(&Home) -> Vec<String>;
    let writers: [Args; 5] = [
        &|_| vec!["index".into()],
        &|h| {
            let vault = h.vault.path().to_string_lossy().into_owned();
            vec![
                "init".into(),
                "--me".into(),
                "riley".into(),
                "--vault".into(),
                vault,
            ]
        },
        &|_| {
            let projects = projects.path().to_string_lossy().into_owned();
            vec!["memory".into(), "follow".into(), projects]
        },
        &|_| {
            let from = source.path().to_string_lossy().into_owned();
            ["import", "learning-loop", "--from", &from, "--no-ll-config"]
                .map(String::from)
                .to_vec()
        },
        &|_| {
            [
                "import",
                "clear-review-dates",
                "--imported-on",
                "2026-01-01",
                "--apply",
            ]
            .map(String::from)
            .to_vec()
        },
    ];
    for args in writers {
        let h = old_home();
        let args = args(&h);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        h.run(&args);
        assert!(record_ids(&h).contains(&ID.to_string()), "{args:?}");
        assert!(
            !h.home.path().join("data").join(files::OLD_INDEX).exists(),
            "{args:?}"
        );
    }
}

#[test]
fn a_setup_over_an_old_index_upgrades_it() {
    let h = old_home();
    let out = h
        .command()
        .env("GIT_CONFIG_GLOBAL", {
            let path = h.user.path().join(".gitconfig");
            fs::write(&path, "[user]\nname = Test Person\n").unwrap();
            path
        })
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["setup", "--auto"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(record_ids(&h), [ID], "no id lost to an empty store");
}

#[test]
fn search_company_with_an_unreadable_store_returns_no_note() {
    let h = Home::new();
    h.init();
    h.put("kept.md", "quokka in the open\n");
    h.run(&["index"]);
    h.share_all();
    fs::write(h.store_db(), b"0123456789").unwrap();
    // The server refuses to start over a store it cannot read, so no tool can answer from it.
    let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                      "params": {"name": "search_company", "arguments": {"query": "quokka"}}});
    let out = h
        .brain()
        .args(["mcp", "--door", "claude-code"])
        .write_stdin(format!("{call}\n"))
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(!String::from_utf8_lossy(&out.stdout).contains("quokka in the open"));
}

const OTHER: &str = "0193b000-0000-7000-8000-0000000000ee";

/// A vault with a record, marked.
fn marked() -> Home {
    let h = Home::new();
    h.init();
    h.put("kept.md", "quokka first\n");
    h.run(&["index"]);
    h
}

fn mark_path(h: &Home) -> std::path::PathBuf {
    h.vault.path().join(".brain")
}

fn two_ids() -> String {
    format!("id = \"{OTHER}\"\nid = \"{OTHER}\"\nmade = true\n")
}

#[test]
fn a_pass_with_a_bad_mark_still_indexes_and_says_so() {
    let h = marked();
    fs::write(mark_path(&h), two_ids()).unwrap();
    let d = Daemon::start_with(&h, &[]);
    h.put("kept.md", "wombat after\n");
    until(
        "the edit found",
        || h.run(&["search", "wombat"]).contains("kept.md"),
        || d.stderr(),
    );
    assert_eq!(fs::read_to_string(mark_path(&h)).unwrap(), two_ids());
    assert_eq!(
        d.stderr().matches("brain cannot read .brain").count(),
        1,
        "{}",
        d.stderr()
    );
}

#[test]
fn a_pass_writes_the_mark_once_and_never_again() {
    let h = marked();
    let first = fs::metadata(mark_path(&h)).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    h.put("kept.md", "wombat after\n");
    h.run(&["index"]);
    assert_eq!(
        fs::metadata(mark_path(&h)).unwrap().modified().unwrap(),
        first
    );
}

#[test]
fn status_reports_a_mark_it_cannot_read() {
    let h = marked();
    fs::write(mark_path(&h), two_ids()).unwrap();
    let said = h.run(&["status"]);
    assert!(
        said.contains("brain cannot read .brain in") && said.contains("two ids"),
        "{said}"
    );
    let json = h.json(&["status", "--json"]);
    assert!(json["mark"].as_str().unwrap().contains(".brain"));
}

#[test]
fn a_mark_naming_another_vault_is_reported_not_overwritten() {
    let h = marked();
    let other = format!("id = \"{OTHER}\"\nmade = true\n");
    fs::write(mark_path(&h), &other).unwrap();
    h.run(&["index"]);
    assert_eq!(fs::read_to_string(mark_path(&h)).unwrap(), other);
    let said = h.run(&["status"]);
    assert!(said.contains("names another vault"), "{said}");
}

#[cfg(unix)]
#[test]
fn a_mark_that_cannot_be_written_does_not_stop_a_pass() {
    use std::os::unix::fs::PermissionsExt;
    let h = marked();
    fs::remove_file(mark_path(&h)).unwrap();
    let vault = h.vault.path();
    let mode = fs::metadata(vault).unwrap().permissions().mode();
    fs::set_permissions(vault, fs::Permissions::from_mode(0o555)).unwrap();
    if fs::write(vault.join("probe"), "x").is_ok() {
        println!("skipped: this user writes a folder with no write permission");
        fs::set_permissions(vault, fs::Permissions::from_mode(mode)).unwrap();
        return;
    }
    let out = h.brain().args(["index"]).output().unwrap();
    fs::set_permissions(vault, fs::Permissions::from_mode(mode)).unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(!mark_path(&h).exists());
}

#[test]
fn the_unreadable_mark_message_is_the_one_a_person_can_act_on() {
    let h = Home::new();
    h.init();
    h.put("kept.md", "quokka\n");
    h.run(&["index"]);
    let data = h.home.path().join("data");
    for name in [files::BRAIN, files::BRAIN_MADE, files::CACHE] {
        fs::remove_file(data.join(name)).unwrap();
    }
    fs::write(mark_path(&h), "id = \"x\"\nmade = true\n").unwrap();
    let out = h.brain().args(["index"]).output().unwrap();
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        said.contains("brain cannot read .brain in") && said.contains("its id is not a UUID"),
        "{said}"
    );
    fs::remove_file(mark_path(&h)).unwrap();
    h.run(&["index"]);
    assert!(data.join(files::BRAIN).exists());
}

#[cfg(target_os = "macos")]
const SILENT: &str = "1 of your notes counted as shared only because they said nothing about it. \
    Nothing is shared now. To share a folder, ask your AI to share it; a window on your screen \
    asks you to say yes.";
#[cfg(not(target_os = "macos"))]
const SILENT: &str = "1 of your notes counted as shared only because they said nothing about it. \
    Nothing is shared now. Sharing a folder is macOS only at first.";

#[test]
fn status_says_the_upgrade_notice_once() {
    let h = old_home();
    h.run(&["index"]);
    let first = h.run(&["status"]);
    assert!(first.contains(SILENT), "{first}");
    let second = h.run(&["status"]);
    assert!(!second.contains("counted as shared"), "{second}");
}

#[test]
fn status_as_json_says_the_upgrade_notice_once() {
    let h = old_home();
    h.run(&["index"]);
    assert_eq!(h.json(&["status", "--json"])["notices"], json!([SILENT]));
    assert_eq!(h.json(&["status", "--json"])["notices"], json!([]));
}

// A notes folder that moved.

/// brain set up over `old` inside the home's vault folder, which can then be renamed, holding
/// five notes with no ids, as brain leaves a person's own.
fn init_over_old(h: &Home) -> PathBuf {
    let root = h.vault.path().canonicalize().unwrap();
    let old = root.join("old");
    h.run(&["init", "--me", "riley", "--vault", old.to_str().unwrap()]);
    h.usage("send = false");
    for word in ["alpha", "beta", "gamma", "delta", "epsilon"] {
        fs::write(old.join(format!("{word}.md")), format!("{word} words\n")).unwrap();
    }
    h.run(&["index"]);
    root
}

fn init_in(h: &Home, root: &Path, stdin: &str) -> std::process::Output {
    h.brain()
        .args(["init", "--me", "riley", "--vault", root.to_str().unwrap()])
        .write_stdin(stdin)
        .output()
        .unwrap()
}

fn config_text(h: &Home) -> String {
    fs::read_to_string(h.home.path().join("config/config.toml")).unwrap()
}

fn vault_rows(h: &Home) -> Vec<String> {
    let c = Connection::open(h.store_db()).unwrap();
    let mut st = c.prepare("SELECT id || ' ' || path FROM vaults").unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn found(h: &Home, word: &str) -> serde_json::Value {
    h.json(&["search", word, "--json"])
}

#[test]
fn init_in_the_new_place_recognises_the_mark_with_no_question() {
    let h = Home::new();
    let root = init_over_old(&h);
    let before = (record_ids(&h), found(&h, "gamma")["hits"][0]["id"].clone());
    assert!(before.1.is_string(), "{}", found(&h, "gamma"));
    fs::rename(root.join("old"), root.join("new")).unwrap();
    let out = init_in(&h, &root.join("new"), "");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(said.contains("kept your record of these notes"), "{said}");
    assert_eq!(found(&h, "gamma")["hits"][0]["id"], before.1);
    assert_eq!(record_ids(&h), before.0);
    // With no daemon, init rebinds the record itself, before any pass.
    let rows = vault_rows(&h);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].ends_with("new"), "{rows:?}");
}

#[test]
fn init_asks_before_taking_a_folder_by_overlap() {
    let h = Home::new();
    let root = init_over_old(&h);
    let copy = root.join("copy");
    fs::create_dir(&copy).unwrap();
    for word in ["alpha", "beta", "gamma"] {
        let name = format!("{word}.md");
        fs::copy(root.join("old").join(&name), copy.join(&name)).unwrap();
    }
    fs::remove_dir_all(root.join("old")).unwrap();
    let before = (config_text(&h), vault_rows(&h), record_ids(&h));
    for stdin in ["", "\n"] {
        let out = init_in(&h, &copy, stdin);
        let said = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.code(), Some(1), "{stdin:?}: {said}");
        assert!(said.contains("Is this your notes folder, moved?"), "{said}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("left everything as it was"), "{err}");
        assert_eq!((config_text(&h), vault_rows(&h), record_ids(&h)), before);
        assert_eq!(fs::read_dir(&copy).unwrap().count(), 3, "nothing is made");
    }
    let out = init_in(&h, &copy, "yes\n");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(config_text(&h).contains("copy"));
    let rows = vault_rows(&h);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].ends_with("copy"), "{rows:?}");
}

#[test]
fn setup_in_the_new_place_keeps_the_record() {
    let h = Home::new();
    let root = init_over_old(&h);
    let ids = record_ids(&h);
    fs::rename(root.join("old"), root.join("new")).unwrap();
    let new = root.join("new");
    let out = crate::setup::setup(&h, &["--auto", "--vault", new.to_str().unwrap()], "");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(said.contains("kept your record of these notes"), "{said}");
    assert_eq!(record_ids(&h), ids);
    assert_eq!(vault_rows(&h).len(), 1);
}

/// Puts the home's record back into the files of 0.14.1: `store.db` holds it and nothing of
/// `brain.db` or `cache.db` is left.
pub(crate) fn as_0_14_1(h: &Home) {
    let data = h.home.path().join("data");
    // What this release leaves under the old names to refuse that one.
    for name in files::TRUTH {
        let _ = fs::remove_file(data.join(name));
    }
    let old = Connection::open(data.join(files::STORE)).unwrap();
    let store = brain_index::fold::STORE;
    for (_, step) in store.steps.steps {
        old.execute_batch(step).unwrap();
    }
    old.execute("ATTACH ?1 AS new", [h.store_db().to_str().unwrap()])
        .unwrap();
    for (_, table) in store.tables.iter().filter(|(_, old)| *old != "meta") {
        let columns: Vec<String> = old
            .prepare("SELECT name FROM pragma_table_info(?1)")
            .unwrap()
            .query_map([table], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let columns = columns.join(", ");
        old.execute_batch(&format!(
            "DELETE FROM main.{table};
             INSERT INTO main.{table}({columns}) SELECT {columns} FROM new.{table};"
        ))
        .unwrap();
    }
    let count = store.steps.steps.len();
    old.execute_batch(&format!(
        "DETACH new;
         INSERT OR REPLACE INTO meta(key, value) VALUES ('schema_version', '{count}')"
    ))
    .unwrap();
    drop(old);
    for name in [files::BRAIN, files::CACHE] {
        for end in ["", "-wal", "-shm"] {
            let _ = fs::remove_file(data.join(format!("{name}{end}")));
        }
    }
    fs::remove_file(data.join(files::BRAIN_MADE)).unwrap();
    let _ = fs::remove_dir_all(data.join(files::BRAIN_COPIES));
}

/// What setup and init say when they have taken the record up and then stop.
const UPDATED: &str =
    "brain updated its record of your notes and left only the notes folder as it was";

/// The record is read once it is taken up, so a folder moved before the update is asked about as
/// any other, by setup and by init.
#[test]
fn a_folder_moved_before_the_upgrade_is_asked_about() {
    for command in ["setup", "init"] {
        let h = Home::new();
        let root = init_over_old(&h);
        let ids = record_ids(&h);
        let copy = root.join("copy");
        fs::create_dir(&copy).unwrap();
        for word in ["alpha", "beta", "gamma"] {
            let name = format!("{word}.md");
            fs::copy(root.join("old").join(&name), copy.join(&name)).unwrap();
        }
        fs::remove_dir_all(root.join("old")).unwrap();
        as_0_14_1(&h);
        let before = config_text(&h);
        let take = |stdin: &str| match command {
            "setup" => {
                crate::setup::setup(&h, &["--auto", "--vault", copy.to_str().unwrap()], stdin)
            }
            _ => init_in(&h, &copy, stdin),
        };

        let out = take("");

        let said = String::from_utf8_lossy(&out.stdout);
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{command}: {said}{err}");
        let asks = "Is this your notes folder, moved?";
        assert!(said.contains(asks), "{command}: {said}{err}");
        // The record is brought up to date by now, so it is not said to be as it was.
        assert!(err.contains(UPDATED), "{command}: {err}");
        assert!(!err.contains("everything"), "{command}: {err}");
        assert!(h.store_db().exists(), "{command}");
        assert_eq!(config_text(&h), before, "{command}");
        assert_eq!(fs::read_dir(&copy).unwrap().count(), 3, "nothing is made");

        // The answer is taken on the run that takes the record up, too.
        as_0_14_1(&h);
        let out = take("yes\n");
        let said = String::from_utf8_lossy(&out.stdout);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{command}: {said}{err}");
        assert!(
            said.contains("kept your record of these notes"),
            "{command}: {said}"
        );
        assert!(config_text(&h).contains("copy"), "{command}");
        let rows = vault_rows(&h);
        assert_eq!(rows.len(), 1, "{command}: {rows:?}");
        assert!(rows[0].ends_with("copy"), "{command}: {rows:?}");
        assert_eq!(record_ids(&h), ids, "{command}");
    }
}

/// A folder that carries its mark is known for the one that moved with nothing asked, and one
/// that is not brain's is refused with nothing made in it or recorded of it.
#[test]
fn a_folder_named_before_the_upgrade_is_told_from_one_brain_never_had() {
    let h = Home::new();
    let root = init_over_old(&h);
    let ids = record_ids(&h);
    let (new, other) = (root.join("new"), root.join("other"));
    fs::rename(root.join("old"), &new).unwrap();
    fs::create_dir(&other).unwrap();
    fs::write(other.join("zeta.md"), "zeta words\n").unwrap();
    as_0_14_1(&h);

    let out = crate::setup::setup(&h, &["--auto", "--vault", other.to_str().unwrap()], "");
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("notes you already keep"), "{err}");
    assert!(err.contains(UPDATED), "{err}");
    assert_eq!(fs::read_dir(&other).unwrap().count(), 1, "nothing is made");
    // Once it is up to date, a refusal changes nothing and says nothing of an update.
    let out = crate::setup::setup(&h, &["--auto", "--vault", other.to_str().unwrap()], "");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("notes you already keep"), "{err}");
    assert!(!err.contains("updated"), "{err}");
    let rows = vault_rows(&h);
    assert!(rows.len() == 1 && rows[0].ends_with("old"), "{rows:?}");

    as_0_14_1(&h);
    let out = crate::setup::setup(&h, &["--auto", "--vault", new.to_str().unwrap()], "");
    let said = String::from_utf8_lossy(&out.stdout);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}{err}");
    assert!(said.contains("kept your record of these notes"), "{said}");
    let rows = vault_rows(&h);
    assert!(rows.len() == 1 && rows[0].ends_with("new"), "{rows:?}");
    assert_eq!(record_ids(&h), ids);
}

/// While another process holds a record that cannot be read, a folder named in place of the
/// configured one may be that one moved, so it is not taken unasked. Once it is let go the same
/// command is.
#[test]
fn another_folder_is_not_taken_while_the_record_cannot_be_read() {
    type Plant = fn(&Home);
    let junk: Plant = |h| {
        for end in ["-wal", "-shm"] {
            let _ = fs::remove_file(format!("{}{end}", h.store_db().display()));
        }
        fs::write(h.store_db(), "not a database ".repeat(400)).unwrap();
    };
    let cases: [(&str, Plant); 2] = [("before the upgrade", as_0_14_1), ("damaged", junk)];
    for (what, plant) in cases {
        for command in ["setup", "init"] {
            let h = Home::new();
            let root = init_over_old(&h);
            let new = root.join("new");
            // Notes with ids, which nothing but the record tells from a folder brain may take.
            for word in ["alpha", "beta", "gamma", "delta", "epsilon"] {
                let id = uuid::Uuid::now_v7();
                let text = format!("---\nid: {id}\n---\n{word} words\n");
                fs::write(root.join(format!("old/{word}.md")), text).unwrap();
            }
            h.run(&["index"]);
            fs::rename(root.join("old"), &new).unwrap();
            plant(&h);
            let lock = h.home.path().join("data").join(files::WRITER_LOCK);
            let held = brain_platform::fs::Lock::try_acquire(&lock).unwrap();
            assert!(held.is_some());
            let before = (config_text(&h), fs::read_dir(&new).unwrap().count());
            let take = || match command {
                "setup" => {
                    crate::setup::setup(&h, &["--auto", "--vault", new.to_str().unwrap()], "")
                }
                _ => init_in(&h, &new, ""),
            };

            let out = take();

            let said = String::from_utf8_lossy(&out.stdout);
            let err = String::from_utf8_lossy(&out.stderr);
            assert_eq!(out.status.code(), Some(1), "{what}, {command}: {said}{err}");
            for words in ["notes folder was not changed", "Restart brain"] {
                assert!(err.contains(words), "{what}, {command}: {err}");
            }
            let after = (config_text(&h), fs::read_dir(&new).unwrap().count());
            assert_eq!(after, before, "{what}, {command}");

            drop(held);
            let out = take();
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "{what}, {command}: {err}");
            assert!(config_text(&h).contains("new"), "{what}, {command}");
        }
    }
}

/// A daemon started over a notes folder that is not there, once it waits for it.
fn daemon_without_its_folder(h: &Home) -> Daemon {
    let d = Daemon::start(h);
    let data = h.home.path().join("data");
    // Where brain follows a moved folder it may never say that it waits.
    until(
        "the daemon to wait for its folder",
        || d.stderr().contains("waiting for it") || data.join(files::BRAIN_MADE).exists(),
        || d.stderr(),
    );
    d
}

/// A daemon that waits for a folder moved before the update holds the lock all the while, so it
/// takes up the record itself and the new place can be named with it running.
#[test]
fn a_folder_moved_before_the_upgrade_is_taken_while_a_daemon_waits_for_it() {
    for command in ["setup", "init"] {
        let h = Home::new();
        let root = init_over_old(&h);
        let ids = record_ids(&h);
        let new = root.join("new");
        fs::rename(root.join("old"), &new).unwrap();
        as_0_14_1(&h);
        let d = daemon_without_its_folder(&h);

        let out = match command {
            "setup" => crate::setup::setup(&h, &["--auto", "--vault", new.to_str().unwrap()], ""),
            _ => init_in(&h, &new, ""),
        };

        let said = String::from_utf8_lossy(&out.stdout);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{command}: {said}{err}");
        assert!(
            said.contains("kept your record of these notes"),
            "{command}: {said}"
        );
        assert!(config_text(&h).contains("new"), "{command}");
        until(
            "the daemon to take the new place",
            || {
                let rows = vault_rows(&h);
                rows.len() == 1 && rows[0].ends_with("new")
            },
            || d.stderr(),
        );
        assert_eq!(record_ids(&h), ids, "{command}");
    }
}

/// A record the waiting daemon cannot take is said and waited with. No restart helps the person
/// then, so the refusal says to stop brain, and the command run after that says what is wrong.
#[test]
fn a_daemon_waiting_for_its_folder_says_what_it_cannot_take_and_goes_on() {
    let h = Home::new();
    let root = init_over_old(&h);
    let new = root.join("new");
    fs::rename(root.join("old"), &new).unwrap();
    as_0_14_1(&h);
    let activity = h.home.path().join("data").join(files::ACTIVITY);
    fs::write(activity, "not a database ".repeat(400)).unwrap();
    let mut d = daemon_without_its_folder(&h);
    let fault = "not-a-database in activity.db";

    let out = init_in(&h, &new, "");

    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("`brain stop`"), "{err}");
    assert!(d.stderr().contains("waiting for it"), "{}", d.stderr());
    assert_eq!(d.stderr().matches(fault).count(), 1, "{}", d.stderr());
    d.kill();
    let out = init_in(&h, &new, "");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && err.contains(fault), "{err}");
}

/// Where only the notes can give the record, a daemon that waits for them cannot make it. The
/// refusal says to stop brain, and the same command then goes through.
#[test]
fn a_record_only_the_notes_can_give_is_made_once_brain_is_stopped() {
    let h = Home::new();
    let root = init_over_old(&h);
    let (old, new) = (root.join("old"), root.join("new"));
    fs::remove_dir_all(&old).unwrap();
    fs::create_dir(&new).unwrap();
    fs::write(
        new.join("plan.md"),
        format!("---\nid: {ID}\n---\nthe quince plan\n"),
    )
    .unwrap();
    // A release before the store kept counts, and no record of the notes.
    as_0_14_1(&h);
    let data = h.home.path().join("data");
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(data.join(format!("{}{end}", files::STORE)));
    }
    fs::write(data.join(files::ACTIVITY), "").unwrap();
    let mut d = daemon_without_its_folder(&h);

    let out = init_in(&h, &new, "");

    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("`brain stop`"), "{err}");
    d.kill();
    let out = init_in(&h, &new, "");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert!(
        record_ids(&h).iter().any(|id| id.contains(ID)),
        "{:?}",
        record_ids(&h)
    );
}

#[test]
fn a_rebind_keeps_traces_and_the_ledger_records() {
    let h = Home::new();
    let root = init_over_old(&h);
    let mut mcp = Mcp::start(&h);
    mcp.call("search_my_brain", json!({ "query": "gamma" }));
    super::calls::written(&h, 1);
    drop(mcp);
    let ledger = h.home.path().join("data/import-ledger.json");
    fs::write(&ledger, "{}").unwrap();
    let before = h.json(&["calls", "--json"]);
    assert!(!before.as_array().unwrap().is_empty());
    fs::rename(root.join("old"), root.join("new")).unwrap();
    assert!(init_in(&h, &root.join("new"), "").status.success());
    h.run(&["index"]);
    assert_eq!(h.json(&["calls", "--json"]), before);
    assert_eq!(fs::read_to_string(&ledger).unwrap(), "{}");
}

/// brain set up as `init_over_old` does, its notes carrying ids as the ones brain writes do, and
/// then thrown away, leaving `copy` with three of the five.
fn mostly_copied(h: &Home) -> (PathBuf, PathBuf) {
    let root = h.vault.path().canonicalize().unwrap();
    let old = root.join("old");
    h.run(&["init", "--me", "riley", "--vault", old.to_str().unwrap()]);
    h.usage("send = false");
    for (n, word) in ["alpha", "beta", "gamma", "delta", "epsilon"]
        .iter()
        .enumerate()
    {
        let text = format!("---\nid: 0193b000-0000-7000-8000-00000000000{n}\n---\n{word} words\n");
        fs::write(old.join(format!("{word}.md")), text).unwrap();
    }
    h.run(&["index"]);
    let copy = root.join("copy");
    fs::create_dir(&copy).unwrap();
    for word in ["alpha", "beta", "gamma"] {
        let name = format!("{word}.md");
        fs::copy(old.join(&name), copy.join(&name)).unwrap();
    }
    fs::remove_dir_all(&old).unwrap();
    (old, copy)
}

#[test]
fn a_no_to_the_moved_question_starts_a_fresh_record() {
    let h = Home::new();
    let (old, copy) = mostly_copied(&h);
    let before = (vault_rows(&h), record_ids(&h));
    let out = init_in(&h, &copy, "no\n");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{said}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!said.contains("kept your record"), "{said}");
    assert!(config_text(&h).contains("copy"));
    let rows = vault_rows(&h);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows.contains(&before.0[0]), "the old record: {rows:?}");
    assert!(rows[0].ends_with(old.to_str().unwrap()), "{rows:?}");
    let ids = record_ids(&h);
    assert!(before.1.iter().all(|id| ids.contains(id)), "{ids:?}");
    let c = Connection::open(h.store_db()).unwrap();
    let shared: i64 = c
        .query_row(
            "SELECT count(*) FROM vaults WHERE shared_folder IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(shared, 0);
    // Asked once: the folder is on record now.
    let again = init_in(&h, &copy, "");
    let said = String::from_utf8_lossy(&again.stdout);
    assert!(again.status.success() && !said.contains("moved?"), "{said}");
}

#[test]
fn a_no_over_notes_without_ids_gets_the_usual_answer() {
    let h = Home::new();
    let root = init_over_old(&h);
    let copy = root.join("copy");
    fs::create_dir(&copy).unwrap();
    for word in ["alpha", "beta", "gamma"] {
        let name = format!("{word}.md");
        fs::copy(root.join("old").join(&name), copy.join(&name)).unwrap();
    }
    fs::remove_dir_all(root.join("old")).unwrap();
    let before = (config_text(&h), vault_rows(&h), record_ids(&h));
    let out = init_in(&h, &copy, "no\n");
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("notes you already keep"), "{err}");
    assert_eq!((config_text(&h), vault_rows(&h), record_ids(&h)), before);
    assert_eq!(fs::read_dir(&copy).unwrap().count(), 3, "nothing is made");
}

#[test]
fn a_folder_moved_onto_another_vaults_path_shares_nothing() {
    let h = Home::new();
    let root = h.vault.path().canonicalize().unwrap();
    let (notes, real) = (root.join("notes"), root.join("real"));
    h.run(&["init", "--me", "riley", "--vault", notes.to_str().unwrap()]);
    h.usage("send = false");
    h.run(&["index"]);
    let c = Connection::open(h.store_db()).unwrap();
    c.execute("UPDATE vaults SET shared_folder = 'work'", [])
        .unwrap();
    drop(c);
    h.run(&["init", "--me", "riley", "--vault", real.to_str().unwrap()]);
    fs::create_dir(real.join("work")).unwrap();
    fs::write(real.join("work/salary.md"), "egret salary\n").unwrap();
    h.run(&["index"]);
    fs::remove_dir_all(&notes).unwrap();
    fs::rename(&real, &notes).unwrap();
    let out = init_in(&h, &notes, "");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    h.run(&["index"]);
    assert_eq!(found(&h, "egret")["hits"].as_array().unwrap().len(), 1);
    let shared = h.json(&["search", "egret", "--shared-only", "--json"]);
    assert_eq!(shared["hits"].as_array().map_or(0, Vec::len), 0, "{shared}");
}

#[test]
fn init_in_the_new_place_moves_the_guards_with_the_folder() {
    let h = Home::new();
    let root = init_over_old(&h);
    let (old, new) = (root.join("old"), root.join("new"));
    let guards = format!(
        "\n[guards]\nrequire = [\"owner\"]\nrequire_in = ['{}', 'plain']\n",
        old.join("work").display()
    );
    let config = h.home.path().join("config/config.toml");
    fs::write(&config, config_text(&h) + &guards).unwrap();
    fs::rename(&old, &new).unwrap();
    assert!(init_in(&h, &new, "").status.success());
    let text = config_text(&h);
    let moved = new.join("work");
    assert!(text.contains(moved.to_str().unwrap()), "{text}");
    assert!(!text.contains(old.to_str().unwrap()), "{text}");
    assert!(text.contains("plain"), "{text}");
    // Another vault is not the same one moved: what names the one left behind stays.
    let other = root.join("other");
    assert!(init_in(&h, &other, "").status.success());
    assert!(config_text(&h).contains(moved.to_str().unwrap()));
}

#[test]
fn a_pass_over_a_folder_moved_onto_another_vaults_path_writes_its_own_mark() {
    let h = Home::new();
    let root = h.vault.path().canonicalize().unwrap();
    let (notes, real) = (root.join("notes"), root.join("real"));
    h.run(&["init", "--me", "riley", "--vault", real.to_str().unwrap()]);
    h.usage("send = false");
    h.run(&["index"]);
    let moved = vault_rows(&h)[0][..36].to_string();
    h.run(&["init", "--me", "riley", "--vault", notes.to_str().unwrap()]);
    h.run(&["index"]);
    fs::remove_dir_all(&notes).unwrap();
    fs::remove_file(real.join(".brain")).unwrap();
    fs::rename(&real, &notes).unwrap();
    h.run(&["index"]);
    let mark = fs::read_to_string(notes.join(".brain")).unwrap();
    assert!(mark.contains(&moved), "{moved}: {mark}");
}

#[test]
fn a_no_between_two_folders_leaves_everything() {
    let h = Home::new();
    let root = init_over_old(&h);
    let copy = root.join("copy");
    fs::create_dir(&copy).unwrap();
    for entry in fs::read_dir(root.join("old")).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            fs::copy(entry.path(), copy.join(entry.file_name())).unwrap();
        }
    }
    // Neither folder has the identity on record, so only the person can say.
    let c = Connection::open(h.store_db()).unwrap();
    c.execute("UPDATE vaults SET fs_identity = NULL", [])
        .unwrap();
    drop(c);
    let before = (config_text(&h), vault_rows(&h), record_ids(&h));
    let out = init_in(&h, &copy, "no\n");
    assert_eq!(out.status.code(), Some(1));
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("is this the one?"), "{said}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("left everything as it was"), "{err}");
    assert_eq!((config_text(&h), vault_rows(&h), record_ids(&h)), before);
}

/// Adds a guard over `folder` to the config.
fn guard(h: &Home, folder: &std::path::Path) {
    let guards = format!(
        "\n[guards]\nrequire = [\"owner\"]\nrequire_in = ['{}']\n",
        folder.display()
    );
    let config = h.home.path().join("config/config.toml");
    fs::write(&config, config_text(h) + &guards).unwrap();
}

#[test]
fn another_vault_at_a_path_this_one_used_keeps_its_guards() {
    let h = Home::new();
    let root = init_over_old(&h);
    let (p1, p2, p3) = (root.join("old"), root.join("p2"), root.join("p3"));
    fs::rename(&p1, &p2).unwrap();
    assert!(init_in(&h, &p2, "").status.success());
    assert!(init_in(&h, &p1, "").status.success());
    h.run(&["index"]);
    let theirs = p1.join("clients");
    guard(&h, &theirs);
    fs::rename(&p2, &p3).unwrap();
    assert!(init_in(&h, &p3, "").status.success());
    let text = config_text(&h);
    assert!(text.contains(theirs.to_str().unwrap()), "{text}");
}

#[test]
fn init_after_the_record_moved_alone_moves_the_guards() {
    let h = Home::new();
    let root = init_over_old(&h);
    let (old, new) = (root.join("old"), root.join("new"));
    guard(&h, &old.join("work"));
    let id = vault_rows(&h)[0][..36].to_string();
    fs::rename(&old, &new).unwrap();
    brain_index::store::Store::open(&h.home.path().join("data"))
        .unwrap()
        .move_vault(&id, &new)
        .unwrap();
    assert!(init_in(&h, &new, "").status.success());
    let text = config_text(&h);
    assert!(text.contains(new.join("work").to_str().unwrap()), "{text}");
}

#[test]
fn the_moved_question_says_only_where_brain_last_had_the_notes() {
    let h = Home::new();
    let (old, copy) = mostly_copied(&h);
    let out = init_in(&h, &copy, "");
    let said =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    let asked = format!("brain last had your notes at {}.", old.display());
    assert!(said.contains(&asked), "{said}");
    assert!(!said.contains("is gone"), "{said}");
}
