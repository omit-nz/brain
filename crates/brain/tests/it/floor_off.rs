//! The folder floor surface off, as a release build has it: a floor file, in the vault or beside a
//! memory index, changes nothing any door says.

use std::fs;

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
