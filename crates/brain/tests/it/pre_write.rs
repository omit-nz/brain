//! `brain hook pre-write` as the plugin's own hook entry runs it: a write by hand into the vault
//! or a memory folder is refused, and the brain command that does it is not.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::{Value, json};

use super::Home;

fn memory(h: &Home) -> PathBuf {
    h.user.path().join(".claude/projects/-shop/memory")
}

fn pre_write(h: &Home, tool: &str, input: Value) -> Output {
    let payload = json!({"tool_name": tool, "tool_input": input, "cwd": h.user.path()});
    h.brain()
        .args(["hook", "pre-write"])
        .write_stdin(payload.to_string())
        .output()
        .unwrap()
}

fn write(h: &Home, path: &Path) -> Output {
    pre_write(h, "Write", json!({"file_path": path}))
}

fn bash(h: &Home, command: &str) -> Output {
    pre_write(h, "Bash", json!({"command": command}))
}

fn refused(out: &Output) {
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let said: Value = serde_json::from_slice(&out.stdout).expect("a decision");
    assert_eq!(said["hookSpecificOutput"]["permissionDecision"], "deny");
    assert_eq!(said["hookSpecificOutput"]["hookEventName"], "PreToolUse");
}

fn passed(out: &Output) {
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
}

/// The plugin runs the hook on `Write`, `Edit` and `Bash` and the command it names is the one
/// these tests run: a hook that is not in the file never fires.
#[test]
fn the_plugin_runs_the_hook_on_every_tool_that_writes() {
    let hooks: Value = serde_json::from_str(include_str!("../../../../plugin/hooks.json")).unwrap();
    let entry = &hooks["hooks"]["PreToolUse"][0];
    let matcher = entry["matcher"].as_str().unwrap();
    for tool in ["Write", "Edit", "Bash"] {
        assert!(matcher.split('|').any(|t| t == tool), "{matcher}");
    }
    let command = entry["hooks"][0]["command"].as_str().unwrap();
    assert!(command.contains("hook{{caller}} pre-write"), "{command}");
}

#[test]
fn a_new_file_in_a_memory_folder_is_refused_with_the_command_to_use() {
    let h = Home::new();
    h.init();
    let out = write(&h, &memory(&h).join("x.md"));
    refused(&out);
    let reason = String::from_utf8_lossy(&out.stdout);
    assert!(reason.contains("brain memory add"), "{reason}");
}

#[test]
fn a_memory_folder_is_kept_before_brain_is_set_up() {
    let h = Home::new();
    refused(&write(&h, &memory(&h).join("x.md")));
}

#[test]
fn a_new_note_in_the_vault_is_refused_and_one_outside_it_is_not() {
    let h = Home::new();
    h.init();
    refused(&write(&h, &h.vault.path().join("a.md")));
    passed(&write(&h, &h.user.path().join("shop/a.md")));
}

#[test]
fn an_edit_and_a_write_over_a_file_pass_and_are_counted() {
    let h = Home::new();
    h.init();
    let folder = memory(&h);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("x.md"), "words").unwrap();
    passed(&pre_write(
        &h,
        "Edit",
        json!({"file_path": folder.join("x.md")}),
    ));
    passed(&write(&h, &folder.join("x.md")));
    let counts = fs::read_to_string(h.home.path().join("data/hand-edits.json")).unwrap();
    let counts: Value = serde_json::from_str(&counts).unwrap();
    assert_eq!(counts, json!({"memory": 2}));
}

#[test]
fn a_shell_write_is_refused_and_the_brain_command_passes() {
    let h = Home::new();
    h.init();
    let folder = memory(&h);
    let folder = folder.to_str().unwrap().replace('\\', "/");
    refused(&bash(&h, &format!("echo x >> {folder}/MEMORY.md")));
    refused(&bash(&h, &format!("rm {folder}/x.md")));
    passed(&bash(&h, &format!("cat {folder}/x.md")));
    passed(&bash(
        &h,
        &format!(
            "printf words | brain memory add --type user --name pat --title T --description D --folder {folder}"
        ),
    ));
}

/// The config names more folders and paths that stay open; it has no way to turn the refusal off.
#[test]
fn the_config_adds_folders_and_open_paths() {
    let h = Home::new();
    h.init();
    let extra = h.user.path().join("extra");
    let config = h.home.path().join("config/config.toml");
    let text = fs::read_to_string(&config).unwrap();
    let toml = |p: &Path| p.to_str().unwrap().replace('\\', "/");
    fs::write(
        &config,
        format!(
            "{text}\n[hand_writes]\nfolders = [\"{}\"]\nexcept = [\"{}\"]\n",
            toml(&extra),
            toml(&extra.join("scratch"))
        ),
    )
    .unwrap();
    refused(&write(&h, &extra.join("a.md")));
    passed(&write(&h, &extra.join("scratch/a.md")));
    refused(&write(&h, &h.vault.path().join("a.md")));
}

/// A call it cannot read is no refusal: it exits 0 and says nothing.
#[test]
fn a_payload_of_another_shape_passes() {
    let h = Home::new();
    h.init();
    for payload in ["", "not json", r#"{"tool_name":"Glob"}"#] {
        let out = h
            .brain()
            .args(["hook", "pre-write"])
            .write_stdin(payload)
            .output()
            .unwrap();
        passed(&out);
    }
}
