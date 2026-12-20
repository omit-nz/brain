use super::*;

mod commands;
mod edges;

const MEM: &str = "/home/pat/.claude/projects/-home-pat-shop/memory";
const VAULT: &str = "/home/pat/notes";

fn guard() -> Guard {
    Guard::new(
        Path::new("/home/pat"),
        Some(Path::new(VAULT)),
        &[Path::new("/home/pat/extra")],
        &[Path::new("/home/pat/notes/scratch")],
    )
}

fn call(tool: &str, input: Value) -> String {
    json!({"tool_name": tool, "tool_input": input, "cwd": "/home/pat/shop"}).to_string()
}

fn bash(command: &str) -> Decision {
    decide(
        &guard(),
        &call("Bash", json!({ "command": command })),
        |_| false,
        str::to_owned,
    )
}

fn write(path: &str, exists: bool) -> Decision {
    decide(
        &guard(),
        &call("Write", json!({ "file_path": path })),
        |_| exists,
        str::to_owned,
    )
}

#[test]
fn a_new_file_in_a_memory_folder_or_the_vault_is_refused() {
    assert_eq!(
        write(&format!("{MEM}/x.md"), false),
        Decision::Deny(Kind::Memory)
    );
    assert_eq!(
        write(&format!("{VAULT}/a/x.md"), false),
        Decision::Deny(Kind::Vault)
    );
    assert_eq!(
        write("/home/pat/extra/x.md", false),
        Decision::Deny(Kind::Vault)
    );
}

#[test]
fn a_write_over_a_file_and_an_edit_pass_and_are_counted() {
    assert_eq!(
        write(&format!("{MEM}/x.md"), true),
        Decision::Counted(Kind::Memory)
    );
    let edit = call("Edit", json!({ "file_path": format!("{VAULT}/x.md") }));
    assert_eq!(
        decide(&guard(), &edit, |_| true, str::to_owned),
        Decision::Counted(Kind::Vault)
    );
}

#[test]
fn a_write_elsewhere_or_in_an_open_path_passes() {
    assert_eq!(write("/home/pat/shop/x.md", false), Decision::Pass);
    assert_eq!(write("/home/pat/notes-old/x.md", false), Decision::Pass);
    assert_eq!(write("/home/pat/notes/scratch/x.md", false), Decision::Pass);
    assert_eq!(
        write("/home/pat/.claude/projects/p/other/x.md", false),
        Decision::Pass
    );
}

#[test]
fn a_payload_it_cannot_read_passes() {
    let g = guard();
    assert_eq!(
        decide(&g, "not json", |_| false, str::to_owned),
        Decision::Pass
    );
    assert_eq!(
        decide(
            &g,
            &call("Glob", json!({ "pattern": MEM })),
            |_| false,
            str::to_owned
        ),
        Decision::Pass
    );
    assert_eq!(
        decide(&g, &call("Write", json!({})), |_| false, str::to_owned),
        Decision::Pass
    );
}

#[test]
fn the_refusal_names_the_command_to_use() {
    let memory: Value = serde_json::from_str(&deny_json(Kind::Memory)).unwrap();
    let out = &memory["hookSpecificOutput"];
    assert_eq!(out["permissionDecision"], "deny");
    assert!(
        out["permissionDecisionReason"]
            .as_str()
            .unwrap()
            .contains("brain memory add")
    );
}

fn at(cwd: &str, command: &str) -> Decision {
    let payload =
        json!({"tool_name": "Bash", "tool_input": {"command": command}, "cwd": cwd}).to_string();
    decide(&guard(), &payload, |_| false, str::to_owned)
}

/// The commands `cwd` did not get `deny` for, with `@M` as the memory folder and `@V` the vault.
fn wrong(cwd: &str, commands: &[&str], deny: bool) -> Vec<String> {
    let full = |t: &str| t.replace("@M", MEM).replace("@V", VAULT);
    let cwd = full(cwd);
    commands
        .iter()
        .filter(|c| matches!(at(&cwd, &full(c)), Decision::Deny(_)) != deny)
        .map(|c| c.to_string())
        .collect()
}

fn refused(cwd: &str, commands: &[&str]) -> Vec<String> {
    wrong(cwd, commands, true)
}

fn passes(cwd: &str, commands: &[&str]) -> Vec<String> {
    wrong(cwd, commands, false)
}

fn none(groups: &[Vec<String>]) {
    let all: Vec<&String> = groups.iter().flatten().collect();
    assert!(all.is_empty(), "wrong: {all:#?}");
}

const SHOP: &str = "/home/pat/shop";

#[test]
fn an_open_path_is_a_whole_folder() {
    none(&[
        refused(
            SHOP,
            &[
                "echo x > /home/pat/notes/scratchpad/x.md",
                "rm -rf /home/pat/notes/scratch/..",
                "echo x > /home/pat/notes/scratch/../a.md",
            ],
        ),
        passes(
            SHOP,
            &[
                "rm /home/pat/notes/scratch",
                "rm /home/pat/notes/./scratch/a",
            ],
        ),
    ]);
    assert_eq!(
        write("/home/pat/notes/scratchpad/x.md", false),
        Decision::Deny(Kind::Vault)
    );
}

#[test]
fn a_folder_that_only_ends_in_projects_is_no_memory_folder() {
    assert_eq!(
        write("/home/pat/subprojects/app/memory/pool.rs", false),
        Decision::Pass
    );
    none(&[passes(
        SHOP,
        &["rm /home/pat/subprojects/app/memory/pool.rs"],
    )]);
}

#[test]
fn a_space_ends_no_folder_name() {
    assert_eq!(write("/home/pat/notes backup/a.md", false), Decision::Pass);
    assert_eq!(
        write("/home/pat/.claude/projects/p/memory backup/a.md", false),
        Decision::Pass
    );
    none(&[passes(SHOP, &["rm \"/home/pat/notes backup/a.md\""])]);
}

#[test]
fn a_folder_named_from_home_is_kept() {
    let guard = Guard::new(
        Path::new("/home/pat"),
        None,
        &[Path::new("~/extra")],
        &[Path::new("~/extra/open")],
    );
    let write = |path: &str| {
        let payload = call("Write", json!({ "file_path": path }));
        decide(&guard, &payload, |_| false, str::to_owned)
    };
    assert_eq!(write("/home/pat/extra/a.md"), Decision::Deny(Kind::Vault));
    assert_eq!(write("/home/pat/extra/open/a.md"), Decision::Pass);
}

#[test]
fn the_refusal_says_there_is_no_command_to_remove_or_move() {
    for kind in [Kind::Memory, Kind::Vault] {
        let said = deny_json(kind);
        assert!(said.contains("no command yet to remove or move"), "{said}");
    }
}
