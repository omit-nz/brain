//! `brain hook pre-write` as the plugin's own hook entry runs it: a `Write` or an `Edit` by hand
//! into the vault or a memory folder is refused, and every other call passes.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::{Value, json};

use super::Home;
use super::import::link_dir;

fn memory(h: &Home) -> PathBuf {
    h.user.path().join(".claude/projects/-shop/memory")
}

fn hook(h: &Home, payload: &str) -> Output {
    h.brain()
        .args(["hook", "pre-write"])
        .write_stdin(payload)
        .output()
        .unwrap()
}

fn call(h: &Home, tool: &str, path: impl AsRef<Path>) -> Output {
    let input = json!({"file_path": path.as_ref(), "content": "words"});
    let payload = json!({"tool_name": tool, "tool_input": input, "cwd": h.vault.path()});
    hook(h, &payload.to_string())
}

fn write(h: &Home, path: impl AsRef<Path>) -> Output {
    call(h, "Write", path)
}

/// Refused, with a reason that holds `says`.
fn refused(out: &Output, says: &str) {
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let said: Value = serde_json::from_slice(&out.stdout).expect("a decision");
    let said = &said["hookSpecificOutput"];
    assert_eq!(said["permissionDecision"], "deny");
    assert_eq!(said["hookEventName"], "PreToolUse");
    let reason = said["permissionDecisionReason"].as_str().unwrap();
    assert!(reason.contains(says), "{reason}");
}

/// Let through, and not for want of time: a hook that runs over its budget says so.
fn passed(out: &Output) {
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
}

const MEMORY: &str = "this memory folder";
const VAULT: &str = "this notes folder";

#[test]
fn a_new_file_in_the_vault_or_a_memory_folder_is_refused() {
    let h = Home::new();
    h.init();
    for tool in ["Write", "Edit"] {
        refused(&call(&h, tool, memory(&h).join("x.md")), MEMORY);
        refused(&call(&h, tool, h.vault.path().join("a.md")), VAULT);
        passed(&call(&h, tool, h.user.path().join("shop/a.md")));
    }
}

#[test]
fn a_change_to_a_file_passes_and_one_to_a_memory_index_does_not() {
    let h = Home::new();
    h.init();
    let folder = memory(&h);
    fs::create_dir_all(&folder).unwrap();
    let (note, index) = (folder.join("x.md"), folder.join("MEMORY.md"));
    let kept = h.vault.path().join("a.md");
    for path in [&note, &index, &kept] {
        fs::write(path, "words").unwrap();
    }
    for tool in ["Write", "Edit"] {
        passed(&call(&h, tool, &note));
        passed(&call(&h, tool, &kept));
        refused(&call(&h, tool, &index), MEMORY);
    }
}

#[test]
fn the_hook_records_nothing() {
    let h = Home::new();
    h.init();
    let data = || {
        let files = fs::read_dir(h.home.path().join("data")).unwrap();
        let mut names: Vec<_> = files.map(|f| f.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let before = data();
    refused(&write(&h, h.vault.path().join("a.md")), VAULT);
    passed(&write(&h, h.user.path().join("a.md")));
    assert_eq!(data(), before);
}

/// A shell line is not read, whatever it says, and neither is a tool that is not one of the two.
#[test]
fn a_call_of_another_tool_or_of_another_shape_passes() {
    let h = Home::new();
    h.init();
    let note = h.vault.path().join("a.md");
    passed(&call(&h, "NotebookEdit", &note));
    let input = json!({"command": format!("echo x > '{}'", note.display())});
    let bash = json!({"tool_name": "Bash", "tool_input": input, "cwd": h.vault.path()});
    passed(&hook(&h, &bash.to_string()));
    let no_path = r#"{"tool_name":"Write","tool_input":{}}"#;
    for payload in ["", "not json", r#"{"tool_name":"Write"}"#, no_path] {
        passed(&hook(&h, payload));
    }
}

#[test]
fn a_path_with_no_root_is_from_the_folder_of_the_call_and_a_tilde_is_home() {
    let h = Home::new();
    h.init();
    refused(&write(&h, "x/a.md"), VAULT);
    refused(&write(&h, "~/.claude/projects/-shop/memory/x.md"), MEMORY);
    passed(&write(&h, "~/a.md"));
    // With no folder to start from, it names nothing.
    passed(&hook(
        &h,
        r#"{"tool_name":"Write","tool_input":{"file_path":"x/a.md"}}"#,
    ));
}

#[test]
fn memory_folders_are_kept_with_no_config_and_with_one_that_does_not_parse() {
    let h = Home::new();
    let path = memory(&h).join("x.md");
    refused(&write(&h, &path), MEMORY);
    h.init();
    fs::write(h.home.path().join("config/config.toml"), "not = [toml").unwrap();
    let out = write(&h, &path);
    refused(&out, MEMORY);
    assert!(!out.stderr.is_empty(), "{out:?}");
}

/// Claude Code's config folder can be anywhere: `CLAUDE_CONFIG_DIR` names it.
#[test]
fn the_config_folder_claude_code_runs_on_is_kept() {
    let h = Home::new();
    h.init();
    let seat = h.user.path().join("seats/kiln");
    let input = json!({"file_path": seat.join("projects/p/memory/x.md")});
    let payload = json!({"tool_name": "Write", "tool_input": input}).to_string();
    let under = |config: &Path| {
        h.brain()
            .env("CLAUDE_CONFIG_DIR", config)
            .args(["hook", "pre-write"])
            .write_stdin(payload.as_str())
            .output()
            .unwrap()
    };
    refused(&under(&seat), MEMORY);
    passed(&under(&h.user.path().join("seats/other")));
}

fn follow(h: &Home, projects: &Path) {
    let config = h.home.path().join("config/config.toml");
    let text = fs::read_to_string(&config).unwrap();
    let folder = projects.to_str().unwrap().replace('\\', "/");
    let text = format!("{text}\n[memory]\nprojects = \"{folder}\"\n");
    fs::write(&config, text).unwrap();
}

/// The projects folder brain follows holds memory folders wherever it is; a code folder with the
/// same words in its path is never kept.
#[test]
fn the_followed_projects_folder_is_kept_and_a_code_folder_is_not() {
    let h = Home::new();
    h.init();
    let followed = h.user.path().join("cc/projects");
    follow(&h, &followed);
    refused(&write(&h, followed.join("p/memory/x.md")), MEMORY);
    let code = h.user.path().join("dev/projects/foo/memory/cache.rs");
    passed(&write(&h, code));
}

#[test]
fn a_vault_reached_through_a_link_is_kept_under_both_names() {
    let h = Home::new();
    let notes = h.vault.path().join("notes");
    fs::create_dir(&notes).unwrap();
    let via = h.user.path().join("via");
    link_dir(h.vault.path(), &via);
    h.init_at(&via.join("notes"));
    h.set_up();
    for folder in [via.join("notes"), notes.canonicalize().unwrap()] {
        refused(&write(&h, folder.join("a.md")), VAULT);
    }
}

/// The walk follows no link, so what one in the vault leads to outside it is not brain's; one from
/// outside, or from a folder the walk skips, can lead to a note.
#[test]
fn a_linked_folder_is_judged_where_it_leads() {
    let h = Home::new();
    h.init();
    let (vault, user) = (h.vault.path(), h.user.path());
    for folder in ["x", "_ops"] {
        fs::create_dir(vault.join(folder)).unwrap();
    }
    fs::create_dir(user.join("shop")).unwrap();
    link_dir(&vault.join("x"), &user.join("shop/in"));
    link_dir(&vault.join("x"), &vault.join("_ops/in"));
    link_dir(&vault.join("_ops"), &vault.join("x/ops"));
    link_dir(&user.join("shop"), &vault.join("x/out"));
    refused(&write(&h, user.join("shop/in/a.md")), VAULT);
    refused(&write(&h, vault.join("_ops/in/a.md")), VAULT);
    passed(&write(&h, vault.join("x/ops/a.md")));
    passed(&write(&h, vault.join("x/out/a.md")));
}

#[test]
fn a_memory_folder_is_kept_under_its_name_and_where_it_leads() {
    let h = Home::new();
    h.init();
    let (user, folder) = (h.user.path(), memory(&h));
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("MEMORY.md"), "words").unwrap();
    // A link to one, from the vault.
    link_dir(&folder, &h.vault.path().join("mem"));
    for name in ["x.md", "MEMORY.md"] {
        refused(&write(&h, h.vault.path().join("mem").join(name)), MEMORY);
    }
    // One that is itself a link out of Claude Code's own place.
    let away = user.join("away");
    fs::create_dir(&away).unwrap();
    for name in ["memory.md", "x.md"] {
        fs::write(away.join(name), "words").unwrap();
    }
    let linked = user.join(".claude/projects/-kiln/memory");
    fs::create_dir_all(linked.parent().unwrap()).unwrap();
    link_dir(&away, &linked);
    refused(&write(&h, linked.join("new.md")), MEMORY);
    refused(&call(&h, "Edit", linked.join("memory.md")), MEMORY);
    passed(&call(&h, "Edit", linked.join("x.md")));
}

/// A followed projects folder named through a link, with a memory folder in it that is a link too:
/// a path by the written name lands in neither.
#[test]
fn a_followed_folder_named_through_a_link_is_kept_under_both_names() {
    let h = Home::new();
    h.init();
    let user = h.user.path();
    let (real, away, via) = (user.join("cc"), user.join("away"), user.join("via"));
    fs::create_dir_all(real.join("projects/p")).unwrap();
    fs::create_dir(&away).unwrap();
    link_dir(&real, &via);
    link_dir(&away, &real.join("projects/p/memory"));
    follow(&h, &via.join("projects"));
    refused(&write(&h, via.join("projects/p/memory/x.md")), MEMORY);
    refused(&write(&h, real.join("projects/other/memory/x.md")), MEMORY);
    passed(&write(&h, away.join("x.md")));
}

/// `..` after a link is one folder by the words and another by where the link leads. A new file in
/// a kept folder by either is refused.
#[cfg(unix)]
#[test]
fn two_dots_after_a_link_are_judged_both_ways() {
    let h = Home::new();
    h.init();
    let (vault, user) = (h.vault.path(), h.user.path());
    fs::create_dir_all(vault.join("x/y")).unwrap();
    fs::create_dir(vault.join("_ops")).unwrap();
    fs::create_dir_all(user.join("shop/bench")).unwrap();
    link_dir(&vault.join("x/y"), &vault.join("_ops/in"));
    link_dir(&user.join("shop/bench"), &vault.join("out"));
    refused(&write(&h, vault.join("_ops/in/../a.md")), VAULT);
    refused(&write(&h, vault.join("out/../a.md")), VAULT);
    // Neither way leads to a new file in a kept folder.
    fs::write(vault.join("x/b.md"), "words").unwrap();
    passed(&write(&h, vault.join("_ops/in/../b.md")));
    passed(&write(&h, vault.join("_ops/../_ops/a.md")));
}

/// A write through a link to a file that is not there yet makes that file.
#[cfg(unix)]
#[test]
fn a_link_to_a_file_that_is_not_there_is_that_file() {
    let h = Home::new();
    h.init();
    let (vault, folder) = (h.vault.path(), memory(&h));
    fs::create_dir_all(&folder).unwrap();
    fs::create_dir(vault.join("_ops")).unwrap();
    fs::create_dir(vault.join("x")).unwrap();
    let link = |target: &Path, name: &str| {
        std::os::unix::fs::symlink(target, vault.join("_ops").join(name)).unwrap();
    };
    link(Path::new("../x/new.md"), "note.md");
    link(Path::new("note.md"), "twice.md");
    link(&folder.join("MEMORY.md"), "index.md");
    link(Path::new("other.md"), "open.md");
    refused(&write(&h, vault.join("_ops/note.md")), VAULT);
    refused(&write(&h, vault.join("_ops/twice.md")), VAULT);
    refused(&write(&h, vault.join("_ops/index.md")), MEMORY);
    passed(&write(&h, vault.join("_ops/open.md")));
    // It is there now, and a link to an index is still that index.
    fs::write(folder.join("MEMORY.md"), "words").unwrap();
    refused(&call(&h, "Edit", vault.join("_ops/index.md")), MEMORY);
}

/// Without a limit on links this one runs over any budget, and says so.
#[cfg(unix)]
#[test]
fn a_link_to_itself_ends() {
    let h = Home::new();
    h.init();
    let folder = h.vault.path().join("_ops");
    fs::create_dir(&folder).unwrap();
    std::os::unix::fs::symlink("loop.md", folder.join("loop.md")).unwrap();
    passed(&write(&h, folder.join("loop.md")));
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
    std::os::unix::fs::symlink("a/".repeat(2000), deep.join("a.md")).unwrap();
    passed(&write(&h, deep.join("a.md")));
}
