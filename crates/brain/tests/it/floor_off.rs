//! The folder floor surface off, as a release build has it: a floor file, in the vault or beside a
//! memory index, changes nothing any door says.

use std::fs;

use brain_reflex::TRACES;
use brain_reflex::trace::Store;
use serde_json::{Value, json};

use super::Home;
use super::brief::Claude;
use super::mcp::Mcp;

/// What `brain args` prints for `stdin`, out and errors.
fn said(h: &Home, args: &[&str], stdin: &str) -> String {
    let out = h
        .brain()
        .args(args)
        .write_stdin(stdin.to_string())
        .output()
        .unwrap();
    format!(
        "{:?} {}{}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn every_door(h: &Home) -> Vec<String> {
    let session = json!({ "session_id": "s-1", "cwd": h.vault.path() }).to_string();
    let write = json!({
        "tool_name": "Write",
        "tool_input": { "file_path": h.vault.path().join("retainers/fees.md") },
        "tool_response": { "type": "create", "originalFile": null, "structuredPatch": [] },
    })
    .to_string();
    let mut m = Mcp::through(h, "other", &[], &[]);
    let status: Value = serde_json::from_str(&h.run(&["status", "--json"])).unwrap();
    vec![
        said(h, &["index"], ""),
        said(h, &["due"], ""),
        said(h, &["hook", "session-start"], &session),
        said(h, &["hook", "post-write"], &write),
        said(h, &["share", "retainers"], ""),
        said(h, &["share", "retainers/fees.md"], ""),
        m.text("room_list", json!({})).0,
        m.text("due", json!({})).0,
        status["notes"].to_string(),
        status["floors"].to_string(),
    ]
}

#[test]
fn with_the_surface_off_a_floor_file_changes_nothing_a_door_says() {
    let claude = Claude::new();
    let memory = claude.memory("-matters", "- [wombat](wombat.md): the merger\n");
    let h = Home::new();
    h.init();
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        format!(
            "{config}\n[session]\nindexes = [{}]\n\n[guards]\ndashes = true\n",
            json!(memory)
        ),
    )
    .unwrap();
    h.put(
        "retainers/fees.md",
        "---\nowner: riley\nreview: 2020-01-01\n---\nPaid monthly \u{2014} in full.\n",
    );
    h.run(&["index"]);
    let before = every_door(&h);
    for said in &before[1..4] {
        assert!(said.contains("retainers/fees.md"), "{said}");
    }
    assert!(before[2].contains("wombat"), "{}", before[2]);
    let floor = "id = \"f1\"\nmin_tier = \"owner\"\n";
    h.put("retainers/.brain-floor.toml", floor);
    fs::write(memory.join(".brain-floor.toml"), floor).unwrap();
    assert_eq!(every_door(&h), before);
}

/// Floors off, no door waits on the index to say what it says, not even one holding another
/// vault's notes.
#[test]
fn with_the_surface_off_a_door_answers_while_the_index_holds_another_vault() {
    let h = Home::new();
    h.init();
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    let other = tempfile::tempdir().unwrap();
    let other = other.path().canonicalize().unwrap();
    // The line is replaced whole: however init escaped the path, the key is the same.
    let kept: Vec<&str> = config
        .lines()
        .filter(|line| !line.starts_with("vault = "))
        .collect();
    assert_eq!(kept.len() + 1, config.lines().count(), "{config}");
    let config = format!("vault = {}\n{}", json!(other), kept.join("\n"));
    fs::write(&path, format!("{config}\n[guards]\ndashes = true\n")).unwrap();
    fs::create_dir(other.join("suppliers")).unwrap();
    let note = other.join("suppliers/roses.md");
    fs::write(&note, "Sent monthly \u{2014} in full.\n").unwrap();
    let write = json!({
        "tool_name": "Write",
        "tool_input": { "file_path": note },
        "tool_response": { "type": "create", "originalFile": null, "structuredPatch": [] },
    })
    .to_string();
    let wrote = said(&h, &["hook", "post-write"], &write);
    assert!(wrote.contains("suppliers/roses.md"), "{wrote}");
    let shared = said(&h, &["share", "suppliers"], "");
    let refused = ["brain is not running", "macOS only"];
    assert!(refused.iter().any(|r| shared.contains(r)), "{shared}");
}

/// Floors off, a tool's shell reads the lists, the inbox and a path as it always did, and a call's
/// record holds no asker.
#[test]
fn with_the_surface_off_the_side_stores_answer_a_shell_in_full() {
    let h = Home::new();
    h.init();
    h.put("retainers/fees.md", "Paid monthly.\n");
    h.put("0-inbox/clients/draft.md", "quokkadraft\n");
    h.run(&["index"]);
    let floor = "id = \"f1\"\nmin_tier = \"owner\"\n";
    for folder in ["retainers", "0-inbox/clients", "1-fleeting"] {
        h.put(&format!("{folder}/.brain-floor.toml"), floor);
    }
    h.share(Some("retainers"));
    brain_index::store::Store::open(&h.home.path().join("data"))
        .unwrap()
        .set_meta("share.result", "failed: retainers is gone")
        .unwrap();
    let mut m = Mcp::through(&h, "other", &[], &[]);
    m.text("search_my_brain", json!({"query": "zebrafinch"}));
    let (reply, err) = m.text(
        "report_miss",
        json!({"kind": "missing", "query": "quokkaclientquery", "expected": "x",
               "truth": "y", "source": "retainers/fees.md"}),
    );
    assert!(!err, "{reply}");
    let (tutorial, _) = m.text("tutorial", json!({"step": 4}));
    assert!(tutorial.contains("In the inbox: 1."), "{tutorial}");
    assert!(h.run(&["gaps"]).contains("zebrafinch"));
    // A miss may quote a note tagged `no-ai` in words no door can judge, so its words are the
    // person's alone, floors on or off: a shell is told how many.
    assert_eq!(h.run(&["misses"]), "1 miss reported\n");
    assert!(!h.run(&["misses", "cases"]).contains("quokkaclientquery"));
    for args in [["misses", "--json"], ["misses", "cases"]] {
        let mut c = h.command();
        c.args(args);
        assert!(super::at_terminal(c).contains("quokkaclientquery"));
    }
    assert!(h.run(&["calls"]).contains("zebrafinch"));
    assert_eq!(h.run(&["show", "retainers/fees.md"]), "Paid monthly.\n");
    let status = h.run(&["status"]);
    assert!(
        status.contains("shared folder: retainers")
            && status.contains("the last window did not work: retainers is gone"),
        "{status}"
    );
    assert!(h.run(&["inbox"]).contains("draft.md"));
    let kept = h.run(&[
        "inbox",
        "keep",
        "0-inbox/clients/draft.md",
        "--to",
        "fleeting",
    ]);
    assert_eq!(kept, "kept: 1-fleeting/draft.md\n");
    drop(m);
    let traces = Store::open(&h.home.path().join("data").join(TRACES)).unwrap();
    let requests: Vec<Value> = traces
        .runs()
        .unwrap()
        .iter()
        .flat_map(|run| traces.spans(&run.id).unwrap())
        .filter_map(|span| span.request)
        .collect();
    assert!(!requests.is_empty());
    for request in requests {
        assert_eq!(request.get("by"), None, "{request}");
    }
}

/// Floors off, the client list and the hours are read with no config at all, and a `floors` entry
/// in one is nothing brain reads.
#[test]
fn with_the_surface_off_the_clients_and_hours_read_no_floor() {
    let h = Home::new();
    h.run(&["clients"]);
    h.run(&["hours"]);
    h.init();
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("floors = 1\n{config}")).unwrap();
    h.run(&["clients"]);
    h.run(&["hours"]);
    let mut m = Mcp::through(&h, "other", &[], &[]);
    let (reply, err) = m.text("clients", json!({"action": "list"}));
    assert!(!err, "{reply}");
    // A save of the config keeps it, and reads back.
    h.person(&["memory", "unfollow"]);
    h.run(&["clients"]);
}

#[test]
fn with_the_surface_off_a_memory_pass_floors_no_copy_and_names_what_it_did() {
    let claude = Claude::new();
    let memory = claude.memory("-matters", "- [wombat](wombat.md): the merger\n");
    fs::write(memory.join("wombat.md"), "the wombat merger\n").unwrap();
    let mut h = Home::with_floors();
    h.init();
    let path = h.home.path().join("config/config.toml");
    let config = fs::read_to_string(&path).unwrap();
    let indexes = format!("{config}\n[session]\nindexes = {}\n", json!([memory]));
    fs::write(&path, indexes).unwrap();
    let typed = memory.to_str().unwrap();
    h.brain()
        .env("BRAIN_TEST_TERMINAL", "1")
        .args(["floor", "set", typed, "--min-tier", "commercial"])
        .write_stdin(format!("yes {typed}\n"))
        .assert()
        .success();
    h.floors = false;
    let projects = claude.projects();
    let told = h.person(&["memory", "follow", projects.to_str().unwrap()]);
    assert!(told.contains("1 copied"), "{told}");
    let copy = h.vault.path().join("working-memory/-matters");
    assert!(copy.join("wombat.md").is_file());
    assert!(!copy.join(".brain-floor.toml").exists());
    fs::remove_file(memory.join("wombat.md")).unwrap();
    fs::write(memory.join("other.md"), "other\n").unwrap();
    // A tool's shell is told only that it ran: a copy may be tagged `no-ai`.
    let told = said(&h, &["memory", "run"], "");
    assert!(told.contains("said only at your terminal"), "{told}");
    let told = h.person(&["memory", "run"]);
    assert!(
        told.contains("archived: working-memory/-matters/wombat.md"),
        "{told}"
    );
    let archived = "_archive/working-memory/-matters/wombat.md";
    assert!(said(&h, &["show", archived], "").contains("the wombat merger"));
}
