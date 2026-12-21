use super::*;

const HOME: &str = "/home/pat";
const MEM: &str = "/home/pat/.claude/projects/-home-pat-shop/memory";
const VAULT: &str = "/home/pat/notes";
const SHOP: &str = "/home/pat/shop";

fn guard() -> Guard {
    Guard::new(
        Path::new(HOME),
        Some(Path::new(VAULT)),
        Some(Path::new("/srv/cc/projects")),
        &[Path::new("extra")],
        &[Path::new("/home/pat/notes/scratch")],
    )
}

fn run(guard: &Guard, tool: &str, input: Value, cwd: &str, exists: bool) -> Decision {
    let payload = json!({"tool_name": tool, "tool_input": input, "cwd": cwd}).to_string();
    decide(guard, &payload, |_| exists, str::to_owned)
}

fn file(tool: &str, path: &str, exists: bool) -> Decision {
    run(&guard(), tool, json!({ "file_path": path }), SHOP, exists)
}

/// The commands that did not get `deny` in `cwd`, with `@M` the memory folder and `@V` the vault.
fn wrong(cwd: &str, commands: &[&str], deny: bool) -> Vec<String> {
    let full = |t: &str| t.replace("@M", MEM).replace("@V", VAULT);
    let said = |c: &str| {
        run(
            &guard(),
            "Bash",
            json!({ "command": full(c) }),
            &full(cwd),
            false,
        )
    };
    let wrong = commands
        .iter()
        .filter(|c| matches!(said(c), Decision::Deny(_)) != deny);
    wrong.map(|c| c.to_string()).collect()
}

fn shell(cwd: &str, refused: &[&str], passed: &[&str]) {
    let all = [wrong(cwd, refused, true), wrong(cwd, passed, false)].concat();
    assert!(all.is_empty(), "wrong: {all:#?}");
}

#[test]
fn a_new_file_is_refused_and_an_edit_of_one_that_is_not_an_index_is_counted() {
    assert_eq!(
        file("Write", &format!("{MEM}/x.md"), false),
        Decision::Deny(Kind::Memory)
    );
    assert_eq!(
        file("Write", "/home/pat/notes/a/x.md", false),
        Decision::Deny(Kind::Vault)
    );
    assert_eq!(
        file("Write", &format!("{MEM}/x.md"), true),
        Decision::Counted(Kind::Memory)
    );
    for tool in ["Edit", "MultiEdit"] {
        assert_eq!(
            file(tool, "/home/pat/notes/x.md", true),
            Decision::Counted(Kind::Vault)
        );
    }
    assert_eq!(file("Write", "/home/pat/shop/x.md", false), Decision::Pass);
    assert_eq!(
        file("Write", "/home/pat/notes/scratch/x.md", false),
        Decision::Pass
    );
}

#[test]
fn a_hand_edit_of_a_memory_index_is_refused_and_not_counted() {
    for name in ["MEMORY.md", "_index_user.md", "_brain_project.md"] {
        let path = format!("{MEM}/{name}");
        for tool in ["Edit", "MultiEdit"] {
            assert_eq!(
                file(tool, &path, true),
                Decision::Deny(Kind::Memory),
                "{tool} {name}"
            );
        }
        assert_eq!(
            file("Write", &path, true),
            Decision::Deny(Kind::Memory),
            "{name}"
        );
    }
    // In the vault the name is no index.
    assert_eq!(
        file("Edit", "/home/pat/notes/MEMORY.md", true),
        Decision::Counted(Kind::Vault)
    );
}

#[test]
fn a_memory_folder_is_only_one_of_brains_own_places() {
    let refused = [
        "/home/pat/.claude/projects/p/memory/x.md",
        "/home/pat/.claude-alt/projects/p/memory/x.md",
        "/srv/cc/projects/p/memory/x.md",
    ];
    for path in refused {
        assert_eq!(
            file("Write", path, false),
            Decision::Deny(Kind::Memory),
            "{path}"
        );
    }
    let passed = [
        "/home/pat/dev/projects/foo/memory/cache.rs",
        "/home/pat/subprojects/app/memory/pool.rs",
        "/home/pat/.claude/projects/p/other/x.md",
        "/home/pat/.claude/projects/a/b/memory/x.md",
        "/home/pat/.claudette/projects/p/memory/x.md",
        "/home/pat/dev/.claude/projects/p/memory/x.md",
    ];
    for path in passed {
        assert_eq!(file("Write", path, false), Decision::Pass, "{path}");
    }
}

#[test]
fn the_config_adds_folders_from_home_and_an_empty_entry_names_nothing() {
    assert_eq!(
        file("Write", "/home/pat/extra/a.md", false),
        Decision::Deny(Kind::Vault)
    );
    assert_eq!(
        file("Write", "/home/pat/shop/extra/a.md", false),
        Decision::Pass
    );
    let empty = Guard::new(
        Path::new(HOME),
        Some(Path::new("")),
        Some(Path::new("")),
        &[Path::new("")],
        &[] as &[&Path],
    );
    let input = json!({ "file_path": "/home/pat/shop/a.md" });
    assert_eq!(run(&empty, "Write", input, SHOP, false), Decision::Pass);
}

#[test]
fn a_path_open_by_its_link_target_is_open() {
    let guard = Guard::new(
        Path::new(HOME),
        Some(Path::new(VAULT)),
        None,
        &[] as &[&Path],
        &[Path::new("/Volumes/d/notes/scratch")],
    );
    let through = |p: &str| p.replace(VAULT, "/Volumes/d/notes");
    let write = |path: &str| {
        let payload = json!({"tool_name": "Write", "tool_input": {"file_path": path}});
        decide(&guard, &payload.to_string(), |_| false, through)
    };
    assert_eq!(write("/home/pat/notes/scratch/a.md"), Decision::Pass);
    assert_eq!(write("/home/pat/notes/a.md"), Decision::Deny(Kind::Vault));
}

#[test]
fn a_payload_it_cannot_read_or_a_tool_it_does_not_know_passes() {
    let g = guard();
    assert_eq!(
        decide(&g, "not json", |_| false, str::to_owned),
        Decision::Pass
    );
    let input = json!({ "file_path": format!("{MEM}/x.md") });
    assert_eq!(run(&g, "NotebookEdit", input, SHOP, false), Decision::Pass);
    assert_eq!(run(&g, "Write", json!({}), SHOP, false), Decision::Pass);
}

#[test]
fn the_refusal_names_only_commands_that_exist() {
    let memory: Value = serde_json::from_str(&deny_json(Kind::Memory)).unwrap();
    let out = &memory["hookSpecificOutput"];
    assert_eq!(out["permissionDecision"], "deny");
    assert_eq!(out["hookEventName"], "PreToolUse");
    let reason = out["permissionDecisionReason"].as_str().unwrap();
    assert!(!reason.contains("brain memory"), "{reason}");
    assert!(
        reason.contains("Tell the person what you wanted to save"),
        "{reason}"
    );
}

#[test]
fn a_redirect_target_is_a_write_and_a_copied_stream_is_not() {
    shell(
        SHOP,
        &[
            "echo x > @M/x.md",
            "echo x >> @V/a.md",
            "ls &> @V/a.md",
            "ls 2> @V/err",
            "echo x >| @V/a",
        ],
        &["echo x > /tmp/a", "cat @V/a.md > /tmp/a", "cat < @V/a.md"],
    );
    shell(
        "@V",
        &["echo x > a.md"],
        &["rm /tmp/a 2>&1", "rm /tmp/a >&2", "rm /tmp/a 2>/tmp/err"],
    );
}

#[test]
fn the_operands_of_the_listed_commands_are_writes() {
    shell(
        SHOP,
        &[
            "rm -f @M/x.md",
            "touch @V/a.md",
            "mkdir -p @V/new",
            "echo x | tee -a /tmp/a @V/a.md",
            "cp /tmp/a.md @V/",
            "mv /tmp/a.md @V/a.md",
            "cp -t @V /tmp/a.md",
            "mv --target-directory=@V /tmp/a.md",
            "rm -- @V/-a.md",
            "sed -i s/a/b/ @V/a.md",
            "sed -i.bak -e s/a/b/ @V/a.md",
        ],
        &[
            "cat @V/a.md",
            "cp @V/a.md /tmp/",
            "mv @V/a.md /tmp/a.md",
            "sed s/a/b/ @V/a.md",
            "ln -s @V/a.md /tmp/a.md",
            "brain add --title T",
        ],
    );
    shell("@V", &["rm a.md"], &["sed -i s/notes/x/ /tmp/a"]);
}

#[test]
fn each_simple_command_is_read_with_its_quotes_and_home() {
    shell(
        SHOP,
        &[
            "echo hi; rm @M/x.md",
            "true && rm @M/x.md",
            "false || rm @M/x.md",
            "ls | tee @M/x.md",
            "ls\nrm @M/x.md",
            "(rm @M/x.md)",
            "if true; then rm @M/x.md; fi",
            "sudo rm @M/x.md",
            "A=1 rm @M/x.md",
            "rm '/home/pat/notes/a b.md'",
            "rm \"/home/pat/notes/a b.md\"",
            "rm ~/notes/a.md",
            "rm $HOME/notes/a.md",
            "rm \"${HOME}/notes/a.md\"",
        ],
        &[
            "rm '/home/pat/notes backup/a.md'",
            "rm /home/pat/notesx/a.md",
            "rm ~pat/notes/a.md",
            "echo 'rm @M/x.md'",
            "ls # rm @M/x.md",
            "rm /tmp/a # @M/x.md",
            "git commit -m \"rm @M/x.md; echo x > @V/a\"",
        ],
    );
}

#[test]
fn what_the_shell_reader_cannot_read_names_nothing() {
    shell(
        "@V",
        &[],
        &[
            "rm \"$X\"",
            "echo x > \"$(mktemp)\"",
            "rm `ls`",
            "echo $(cd /tmp; rm a.md)",
            "rm 'a.md",
            "cat <<EOF > /tmp/out\nrm @M/x.md\nEOF",
            "python3 -c \"open('a.md','w')\"",
        ],
    );
    shell(SHOP, &[], &["rm", "cd @M && rm x.md"]);
    assert_eq!(
        run(&guard(), "Bash", json!({}), SHOP, false),
        Decision::Pass
    );
}

#[test]
fn a_long_hostile_line_ends_without_a_panic() {
    let parts = [
        "$(", ")", "`", "'", "\"", "\\", ">", "<<", "&>", ";", "|", "#", "\n", "~", "-t",
    ];
    let line: String = (0..200_000)
        .map(|i| parts[(i * 7 + i / 3) % parts.len()])
        .collect();
    for cwd in [SHOP, VAULT, ""] {
        let _ = run(&guard(), "Bash", json!({ "command": line }), cwd, false);
    }
    let unclosed = format!("rm {VAULT}/a.md; {}", "$(".repeat(100_000));
    let open = format!("rm '{VAULT}/{}", "a ".repeat(100_000));
    assert_eq!(
        run(&guard(), "Bash", json!({ "command": open }), SHOP, false),
        Decision::Pass
    );
    let _ = run(
        &guard(),
        "Bash",
        json!({ "command": unclosed }),
        SHOP,
        false,
    );
}
