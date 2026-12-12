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
    for args in [&["status"][..], &["due"]] {
        h.brain().args(args).output().unwrap();
    }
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
                "robin".into(),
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
    h.run(&["init", "--me", "robin", "--vault", old.to_str().unwrap()]);
    h.usage("send = false");
    for word in ["alpha", "beta", "gamma", "delta", "epsilon"] {
        fs::write(old.join(format!("{word}.md")), format!("{word} words\n")).unwrap();
    }
    h.run(&["index"]);
    root
}

fn init_in(h: &Home, root: &Path, stdin: &str) -> std::process::Output {
    h.brain()
        .args(["init", "--me", "robin", "--vault", root.to_str().unwrap()])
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
    h.run(&["init", "--me", "robin", "--vault", old.to_str().unwrap()]);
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
    h.run(&["init", "--me", "robin", "--vault", notes.to_str().unwrap()]);
    h.usage("send = false");
    h.run(&["index"]);
    let c = Connection::open(h.store_db()).unwrap();
    c.execute("UPDATE vaults SET shared_folder = 'work'", [])
        .unwrap();
    drop(c);
    h.run(&["init", "--me", "robin", "--vault", real.to_str().unwrap()]);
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
    h.run(&["init", "--me", "robin", "--vault", real.to_str().unwrap()]);
    h.usage("send = false");
    h.run(&["index"]);
    let moved = vault_rows(&h)[0][..36].to_string();
    h.run(&["init", "--me", "robin", "--vault", notes.to_str().unwrap()]);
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

#[test]
fn daemon_copies_hours_daily_and_status_names_set_aside_hours_store() {
    let h = Home::new();
    h.init();
    h.put("a.md", "alpha\n");
    let data = h.home.path().join("data");

    // Before hours exist, the daemon makes no hours.db and no hours-copies folder.
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_EMBEDDER", "1")]);
    d.wait_for_passes(1);
    drop(d);
    assert!(!data.join(files::HOURS).exists());
    assert!(!data.join(files::HOURS_COPIES).exists());

    // Once hours exist, the daemon snapshots hours.db into hours-copies/.
    h.run(&["clients", "add", "c1", "Acme"]);
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_EMBEDDER", "1")]);
    d.wait_for_passes(1);
    until(
        "an hours daily copy written",
        || hours_copies(&data) > 0,
        || d.stderr(),
    );
    drop(d);

    // Corrupting hours.db sets it aside, restores Acme from hours-copies/, and shows up in status.
    let hours = data.join(files::HOURS);
    for end in ["-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", hours.display()));
    }
    fs::write(&hours, "not a database").unwrap();

    let list = h.run(&["clients"]);
    assert!(list.contains("c1  Acme"), "{list}");

    let name = fs::read_dir(&data)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .find(|n| n.starts_with("hours.db.unreadable-"))
        .expect("the unreadable hours store is kept");
    let said = format!(
        "brain could not read its record of your hours and set it aside as {name}; \
         it went on from the newest copy that read, or a fresh record; once you do not need it, \
         delete the files in {} whose names start with {name}",
        data.display()
    );
    let text = h.run(&["status"]);
    assert!(text.contains(&said), "{text}");
    let json: serde_json::Value = serde_json::from_str(&h.run(&["status", "--json"])).unwrap();
    assert_eq!(json["hours_unreadable"], json!([name]));
}

/// The finished daily copies of hours: a copy being made is a `.tmp` file until it is whole.
fn hours_copies(data: &Path) -> usize {
    fs::read_dir(data.join(files::HOURS_COPIES)).map_or(0, |entries| {
        entries
            .filter(|e| {
                e.as_ref()
                    .is_ok_and(|e| e.file_name().to_string_lossy().ends_with(".db"))
            })
            .count()
    })
}

/// Hours kept, with a copy of 30 November.
fn keep_hours(h: &Home) -> PathBuf {
    let data = h.home.path().join("data");
    h.run(&["clients", "add", "c1", "Acme"]);
    assert!(brain_hours::copy_today(&data, jiff::civil::date(2026, 11, 30)).unwrap());
    data
}

/// Hours kept, with a copy, and the record then deleted with its logs.
fn lose_hours(h: &Home) -> PathBuf {
    let data = keep_hours(h);
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(data.join(format!("{}{end}", files::HOURS)));
    }
    data
}

#[test]
fn brain_clients_brings_back_a_deleted_hours_db_with_no_daemon() {
    let h = Home::new();
    h.init();
    h.put("a.md", "alpha\n");
    h.run(&["index"]);
    lose_hours(&h);
    let list = h.run(&["clients"]);
    assert!(list.contains("c1  Acme"), "{list}");
    let said = "brain lost its record of your hours and brought back its copy of 2026-11-30";
    let text = h.run(&["status"]);
    assert!(text.contains(said), "{text}");
    assert!(!h.run(&["status"]).contains(said));
}

#[test]
fn daemon_brings_back_lost_hours_while_it_runs() {
    let h = Home::new();
    h.init();
    h.put("a.md", "alpha\n");
    let data = keep_hours(&h);
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_EMBEDDER", "1"),
            ("BRAIN_TEST_FOLLOW_EVERY_MS", "100"),
        ],
    );
    d.wait_for_passes(1);
    // Past the daemon's first hourly look, which would bring a lost record back on its own.
    until(
        "the daemon's own copy",
        || hours_copies(&data) == 2,
        || d.stderr(),
    );
    let hours = data.join(files::HOURS);
    until(
        "hours.db deleted",
        || fs::remove_file(&hours).is_ok(),
        || d.stderr(),
    );
    let said = std::cell::RefCell::new(Vec::new());
    until(
        "the client back while the daemon runs",
        || {
            let list = h.run(&["clients"]);
            let back = list.contains("c1  Acme");
            said.borrow_mut().push(list);
            back
        },
        || d.stderr(),
    );
    let said = said.into_inner();
    assert!(said.iter().all(|s| !s.contains("notes")), "{said:?}");
}

/// Hours are not the notes: a record of hours that cannot come back keeps no note from serving.
#[cfg(unix)]
#[test]
fn daemon_starts_when_hours_cannot_be_restored() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new();
    h.init();
    h.put("a.md", "alpha\n");
    let data = h.home.path().join("data");
    fs::write(data.join(files::HOURS_MADE), "").unwrap();
    let copies = data.join(files::HOURS_COPIES);
    fs::create_dir(&copies).unwrap();
    fs::set_permissions(&copies, fs::Permissions::from_mode(0o000)).unwrap();
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_EMBEDDER", "1")]);
    d.wait_for_passes(1);
    let hits = found(&h, "alpha");
    let status = h.json(&["status", "--json"]);
    let text = h.run(&["status"]);
    fs::set_permissions(&copies, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(hits["hits"][0]["path"], "a.md", "{hits}");
    assert_eq!(status["hours_lost"], json!(true), "{status}");
    assert!(
        text.contains("brain lost its record of your hours and has not brought it back"),
        "{text}"
    );
}

fn set_aside_hours(data: &Path) -> bool {
    fs::read_dir(data).unwrap().any(|e| {
        e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("hours.db.unreadable-")
    })
}

#[test]
fn brain_index_brings_back_an_unreadable_hours_db() {
    let h = Home::new();
    h.init();
    h.put("a.md", "alpha\n");
    let data = keep_hours(&h);
    fs::write(data.join(files::HOURS), "not a database").unwrap();
    h.run(&["index"]);
    assert!(set_aside_hours(&data));
    let n: i64 = Connection::open(data.join(files::HOURS))
        .unwrap()
        .query_row("SELECT count(*) FROM clients", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1);
}

#[test]
fn daemon_brings_back_an_unreadable_hours_db_while_it_runs() {
    let h = Home::new();
    h.init();
    h.put("a.md", "alpha\n");
    let data = keep_hours(&h);
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_EMBEDDER", "1"),
            ("BRAIN_TEST_FOLLOW_EVERY_MS", "100"),
        ],
    );
    d.wait_for_passes(1);
    let hours = data.join(files::HOURS);
    until(
        "hours.db spoiled",
        // Renamed in whole: a write that truncates first shows the daemon an empty file, which it
        // deletes as lost, and the spoil then lands on a file that is gone.
        || {
            let spoiled = data.join("spoiled");
            fs::write(&spoiled, "not a database").is_ok() && fs::rename(&spoiled, &hours).is_ok()
        },
        || d.stderr(),
    );
    until(
        "hours.db set aside",
        || set_aside_hours(&data),
        || d.stderr(),
    );
    until(
        "the client back while the daemon runs",
        || h.run(&["clients"]).contains("c1  Acme"),
        || d.stderr(),
    );
}

/// Removed in the order docs/traces.md gives, hours stay removed while the daemon runs.
#[test]
fn daemon_leaves_hours_removed_in_the_documented_order() {
    let h = Home::new();
    h.init();
    h.put("a.md", "alpha\n");
    let data = keep_hours(&h);
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_EMBEDDER", "1"),
            ("BRAIN_TEST_FOLLOW_EVERY_MS", "100"),
        ],
    );
    d.wait_for_passes(1);
    // The usage line ends the hourly look, after the daemon's copy.
    until(
        "the daemon's hourly look done",
        || d.stderr().contains("usage: "),
        || d.stderr(),
    );
    assert_eq!(hours_copies(&data), 2, "{}", d.stderr());
    fs::remove_dir_all(data.join(files::HOURS_COPIES)).unwrap();
    fs::remove_file(data.join(files::HOURS_MADE)).unwrap();
    until(
        "hours.db removed",
        || {
            ["", "-wal", "-shm"].iter().all(|end| {
                let p = data.join(format!("{}{end}", files::HOURS));
                fs::remove_file(&p).is_ok() || !p.exists()
            })
        },
        || d.stderr(),
    );
    // Each pass comes after a turn's look at hours.
    h.put("b.md", "beta\n");
    d.wait_for_passes(2);
    assert!(!data.join(files::HOURS).exists(), "{}", d.stderr());
    assert!(!data.join(files::HOURS_COPIES).exists());
}

/// The record of hours is back whatever the notes' record says.
#[test]
fn a_restore_beside_an_unreadable_notes_record_still_answers() {
    let h = Home::new();
    h.init();
    h.put("a.md", "alpha\n");
    h.run(&["index"]);
    let data = lose_hours(&h);
    let store = data.join(files::BRAIN);
    for end in ["-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{end}", store.display()));
    }
    fs::write(&store, "not a database").unwrap();
    let list = h.run(&["clients"]);
    assert!(list.contains("c1  Acme"), "{list}");
}

#[cfg(unix)]
#[test]
fn brain_clients_remove_run_again_finishes_the_copies() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new();
    h.init();
    let data = keep_hours(&h);
    let copy = data.join(files::HOURS_COPIES).join("1.2026-11-30.db");
    fs::set_permissions(&copy, fs::Permissions::from_mode(0o400)).unwrap();
    let out = h
        .brain()
        .args(["clients", "remove", "c1"])
        .output()
        .unwrap();
    fs::set_permissions(&copy, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(!out.status.success());
    let said = h.run(&["clients", "remove", "c1"]);
    assert!(said.contains("c1 is off the list"), "{said}");
    let n: i64 = Connection::open(&copy)
        .unwrap()
        .query_row("SELECT count(*) FROM clients", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
}

/// A record of hours whose first pages read and whose last does not.
fn spoil_a_page(hours: &Path) -> bool {
    let Ok(mut bytes) = fs::read(hours) else {
        return false;
    };
    let at = bytes.len() - 4096;
    bytes[at..].fill(0xAB);
    fs::write(hours, bytes).is_ok()
}

#[test]
fn daemon_brings_back_a_record_of_hours_with_a_bad_page_within_the_hour() {
    let h = Home::new();
    h.init();
    h.put("a.md", "alpha\n");
    let data = keep_hours(&h);
    let hours = data.join(files::HOURS);
    let conn = Connection::open(&hours).unwrap();
    for n in 0..400 {
        conn.execute(
            "INSERT INTO clients(id, name, active) VALUES (?1, ?2, 1)",
            [format!("x{n}"), format!("Client number {n} of many")],
        )
        .unwrap();
    }
    drop(conn);
    let d = Daemon::start_with(
        &h,
        &[
            ("BRAIN_TEST_EMBEDDER", "1"),
            ("BRAIN_TEST_SEND_EVERY_MS", "200"),
        ],
    );
    d.wait_for_passes(1);
    until("a page spoiled", || spoil_a_page(&hours), || d.stderr());
    until(
        "hours.db set aside",
        || set_aside_hours(&data),
        || d.stderr(),
    );
    until(
        "the client back while the daemon runs",
        || {
            let out = h.brain().arg("clients").output().unwrap();
            String::from_utf8_lossy(&out.stdout).contains("c1  Acme")
        },
        || d.stderr(),
    );
}
