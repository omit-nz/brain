//! `brain hook pre-write` as the plugin's own hook entry runs it: a write by hand into the vault
//! or a memory folder is refused, and a brain command is not.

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

#[test]
fn a_new_file_in_a_memory_folder_is_refused_and_the_person_told() {
    let h = Home::new();
    h.init();
    let out = write(&h, &memory(&h).join("x.md"));
    refused(&out);
    let reason = String::from_utf8_lossy(&out.stdout);
    assert!(reason.contains("Tell the person"), "{reason}");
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
fn an_edit_and_a_write_over_a_file_pass_and_leave_nothing_in_the_data_folder() {
    let h = Home::new();
    h.init();
    let folder = memory(&h);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("x.md"), "words").unwrap();
    let data = || {
        let files = fs::read_dir(h.home.path().join("data")).unwrap();
        let mut names: Vec<_> = files.map(|f| f.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let before = data();
    passed(&pre_write(
        &h,
        "Edit",
        json!({"file_path": folder.join("x.md")}),
    ));
    passed(&write(&h, &folder.join("x.md")));
    assert_eq!(data(), before);
}

#[test]
fn a_hand_edit_of_memory_md_is_refused() {
    let h = Home::new();
    h.init();
    let folder = memory(&h);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("MEMORY.md"), "- [a](a.md)\n").unwrap();
    let index = folder.join("MEMORY.md");
    refused(&pre_write(&h, "Edit", json!({"file_path": index})));
    refused(&pre_write(&h, "MultiEdit", json!({"file_path": index})));
    refused(&write(&h, &index));
}

/// A `Write` over a file is told from a new one where the file system puts it: behind a link,
/// `..` leaves the folder the link leads to.
#[cfg(unix)]
#[test]
fn a_write_over_a_file_behind_a_link_passes() {
    let h = Home::new();
    h.init();
    let folder = memory(&h);
    fs::create_dir_all(folder.join("a/b")).unwrap();
    fs::write(folder.join("a/x.md"), "words").unwrap();
    super::import::link_dir(&folder.join("a/b"), &folder.join("l"));
    passed(&write(&h, &folder.join("l/../x.md")));
}

/// A folder the walk skips is open, but a link in it can lead to a note: one to a file that is not
/// there yet, or to a folder that `..` then leaves.
#[cfg(unix)]
#[test]
fn a_link_in_a_skipped_folder_is_judged_where_it_leads() {
    let h = Home::new();
    h.init();
    let vault = h.vault.path();
    fs::create_dir_all(vault.join("x/y")).unwrap();
    fs::create_dir(vault.join("_ops")).unwrap();
    let link = |target: &str, name: &str| {
        std::os::unix::fs::symlink(target, vault.join("_ops").join(name)).unwrap();
    };
    link("../x/new.md", "note.md");
    link("note.md", "twice.md");
    link("other.md", "open.md");
    link("../x/y", "folder");
    link("loop.md", "loop.md");
    for path in ["note.md", "twice.md", "folder/../a.md"] {
        let path = vault.join("_ops").join(path);
        refused(&write(&h, &path));
        refused(&bash(&h, &format!("echo x > {}", path.display())));
    }
    for path in ["a.md", "open.md", "loop.md", "../_ops/a.md"] {
        let path = vault.join("_ops").join(path);
        passed(&write(&h, &path));
        passed(&bash(&h, &format!("echo x > {}", path.display())));
    }
}

/// The hook also exits 0 and says nothing on standard output when it runs over its budget, so the
/// error output tells the two apart: without a limit on links this one never comes back.
#[cfg(unix)]
#[test]
fn a_link_to_itself_ends_within_the_budget() {
    let h = Home::new();
    h.init();
    let path = h.vault.path().join("_ops/loop.md");
    fs::create_dir(h.vault.path().join("_ops")).unwrap();
    std::os::unix::fs::symlink("loop.md", &path).unwrap();
    let payload = json!({"tool_name": "Write", "tool_input": {"file_path": path}});
    let out = h
        .brain()
        .env("BRAIN_TEST_HOOK_BUDGET_MS", "10000")
        .args(["hook", "pre-write"])
        .write_stdin(payload.to_string())
        .output()
        .unwrap();
    passed(&out);
    assert!(out.stderr.is_empty(), "{out:?}");
}

/// A link can name a path too long for any disk, from a folder deep enough that looking for each
/// part of it takes many times the budget. Only Linux takes paths this long.
#[cfg(target_os = "linux")]
#[test]
fn a_link_to_a_path_too_long_to_open_is_not_looked_for() {
    let h = Home::new();
    h.init();
    let deep = h.vault.path().join("_ops").join("b/".repeat(1000));
    fs::create_dir_all(&deep).unwrap();
    let link = deep.join("a.md");
    std::os::unix::fs::symlink("a/".repeat(2000), &link).unwrap();
    let payload = json!({"tool_name": "Write", "tool_input": {"file_path": link}});
    let out = h
        .brain()
        .env("BRAIN_TEST_HOOK_BUDGET_MS", "5000")
        .args(["hook", "pre-write"])
        .write_stdin(payload.to_string())
        .output()
        .unwrap();
    passed(&out);
    assert!(out.stderr.is_empty(), "{out:?}");
}

/// Claude Code's config folder can be anywhere: `CLAUDE_CONFIG_DIR` names it.
#[test]
fn the_memory_folders_of_the_config_folder_claude_code_runs_on_are_kept() {
    let h = Home::new();
    h.init();
    let seat = h.user.path().join("seats/kiln");
    let payload = json!({"tool_name": "Write",
        "tool_input": {"file_path": seat.join("projects/p/memory/x.md")}});
    let said = |config: &Path| {
        h.brain()
            .env("CLAUDE_CONFIG_DIR", config)
            .args(["hook", "pre-write"])
            .write_stdin(payload.to_string())
            .output()
            .unwrap()
    };
    refused(&said(&seat));
    passed(&said(&h.user.path().join("seats/other")));
}

/// The projects folder brain follows holds memory folders too, wherever it is; a code folder
/// with the same words in its path is never kept.
#[test]
fn the_followed_projects_folder_is_kept_and_a_code_folder_is_not() {
    let h = Home::new();
    h.init();
    let followed = h.user.path().join("cc/projects");
    let config = h.home.path().join("config/config.toml");
    let text = fs::read_to_string(&config).unwrap();
    let folder = followed.to_str().unwrap().replace('\\', "/");
    fs::write(
        &config,
        format!("{text}\n[memory]\nprojects = \"{folder}\"\n"),
    )
    .unwrap();
    refused(&write(&h, &followed.join("p/memory/x.md")));
    passed(&write(
        &h,
        &h.user.path().join("dev/projects/foo/memory/cache.rs"),
    ));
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
    passed(&bash(&h, "printf words | brain add --title T"));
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

/// A `..` below a folder that is not there yet still names the folder above it.
#[test]
fn a_path_with_two_dots_is_judged_where_it_lands() {
    let h = Home::new();
    h.init();
    let project = h.user.path().join(".claude/projects/-shop");
    refused(&write(&h, &project.join("other/../memory/x.md")));
    refused(&write(&h, &h.vault.path().join("new/../a.md")));
    passed(&write(&h, &h.vault.path().join("new/../../a.md")));
}

#[test]
fn a_config_that_does_not_parse_leaves_the_memory_folders_kept() {
    let h = Home::new();
    h.init();
    fs::write(h.home.path().join("config/config.toml"), "not = [toml").unwrap();
    refused(&write(&h, &memory(&h).join("x.md")));
    refused(&bash(&h, "rm ~/.claude/projects/-shop/memory/x.md"));
}

#[test]
fn a_vault_reached_through_a_link_is_kept_under_both_names() {
    let h = Home::new();
    let notes = h.vault.path().join("notes");
    fs::create_dir(&notes).unwrap();
    let via = h.user.path().join("via");
    super::import::link_dir(h.vault.path(), &via);
    let linked = via.join("notes");
    h.init_at(&linked);
    h.set_up();
    let real = notes.canonicalize().unwrap();
    for folder in [linked.as_path(), real.as_path()] {
        refused(&write(&h, &folder.join("a.md")));
        let text = folder.to_str().unwrap().replace('\\', "/");
        refused(&bash(&h, &format!("rm '{text}/a.md'")));
    }
}
