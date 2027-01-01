//! Claude Code and Codex connected in a folder their variable names, and an uninstall run from a
//! shell where it names another or none.

use std::collections::BTreeMap;

use super::whole::{Person, script, tree};
use super::*;

/// A `claude` and a `codex` that keep what they are told where the real ones do, by folder.
fn by_folder(p: &Person) {
    let program = "while [ $# -gt 0 ] && [ \"$1\" != -- ]; do shift; done; echo \"$2\"";
    let server = format!(
        "case \"$1 $2 $3\" in\n\
         'mcp add '*) ({program}) > \"$kept\" ;;\n\
         'mcp remove '*) /bin/rm \"$kept\" ;;\n\
         'mcp get '*) [ -e \"$kept\" ] || {{ echo 'No MCP server named brain' >&2; exit 1; }}\n\
         echo \"  Command: $(/bin/cat \"$kept\")\" ;;"
    );
    script(
        &p.tools.path().join("claude"),
        &format!(
            "folder=\"${{CLAUDE_CONFIG_DIR:-$HOME/.claude}}\"\n\
             kept=\"${{CLAUDE_CONFIG_DIR:-$HOME}}/.claude.json\"\n\
             market=\"$folder/plugins/known_marketplaces.json\"\n{server}\n\
             'plugin marketplace add') /bin/mkdir -p \"$folder/plugins\"; echo \"$4\" > \"$market\" ;;\n\
             'plugin marketplace remove') /bin/rm -r \"$folder/plugins\" ;;\n\
             'plugin marketplace list') [ ! -e \"$market\" ] || \
             printf '  \u{276f} brain\\n    Source: Directory (%s)\\n' \"$(/bin/cat \"$market\")\" ;;\nesac"
        ),
    );
    script(
        &p.tools.path().join("codex"),
        &format!("kept=\"${{CODEX_HOME:-$HOME/.codex}}/config.toml\"\n{server}\nesac"),
    );
}

/// A person with a file of their own in each of Claude Code's and Codex's folders, and what was
/// there before brain.
fn person(floors: bool) -> (Person, BTreeMap<PathBuf, Vec<u8>>) {
    let p = if floors {
        Person::in_home(Home::with_floors())
    } else {
        Person::new()
    };
    by_folder(&p);
    for folder in [".claude", ".claude-work", "seat/claude", "seat/codex"] {
        put(&p.user().join(folder).join("mine"), "mine");
    }
    for folder in [".codex", ".codex-work"] {
        put(&p.user().join(folder).join("mine"), "mine");
    }
    let before = tree(p.user(), &[]);
    p.install();
    (p, before)
}

/// `args` in a shell where the variables name `claude` and `codex`, folders in the person's home.
fn told(p: &Person, folders: Option<[&str; 2]>, args: &[&str]) -> assert_cmd::Command {
    let mut c = p.brain(args);
    if let Some([claude, codex]) = folders {
        c.env("CLAUDE_CONFIG_DIR", p.user().join(claude))
            .env("CODEX_HOME", p.user().join(codex));
    }
    c
}

fn connected(p: &Person, folders: Option<[&str; 2]>) {
    for tool in ["claude-code", "codex"] {
        let out = told(p, folders, &["connect", tool]).output().unwrap();
        assert!(out.status.success(), "{}", said(&out));
    }
    let [claude, codex] = folders.unwrap_or([".claude", ".codex"]);
    for kept in [
        format!("{claude}/plugins/known_marketplaces.json"),
        format!("{codex}/config.toml"),
        format!("{codex}/hooks.json"),
        format!("{codex}/AGENTS.md"),
    ] {
        assert!(p.user().join(&kept).exists(), "{kept} was never there");
    }
}

fn uninstalled(p: &Person, folders: Option<[&str; 2]>) -> Output {
    told(p, folders, &["uninstall"])
        .write_stdin("y\n")
        .output()
        .unwrap()
}

fn nothing_of_brains_is_left(p: &Person, before: &BTreeMap<PathBuf, Vec<u8>>, out: &Output) {
    assert!(out.status.success(), "{}", said(out));
    let (data, config) = p.folders();
    let after = tree(p.user(), &[data.clone(), config]);
    assert_eq!(&after, before, "{}", said(out));
    for ours in ["bin", "claude-plugin"] {
        assert!(!data.join(ours).exists(), "{ours}: {}", said(out));
    }
}

const WORK: Option<[&str; 2]> = Some([".claude-work", ".codex-work"]);

#[test]
fn a_tool_connected_in_another_folder_is_cleaned_there() {
    // `~/.claude` named by the variable is not the same to Claude Code as no variable.
    let default = Some([".claude", ".codex"]);
    let each: [(&[_], _); 6] = [
        (&[WORK], None),
        (&[None], WORK),
        (&[None, WORK], None),
        (&[None, WORK], WORK),
        (&[default], None),
        (&[None, default], WORK),
    ];
    for (connects, shell) in each {
        let (p, before) = person(false);
        for folders in connects {
            connected(&p, *folders);
        }
        let out = uninstalled(&p, shell);
        nothing_of_brains_is_left(&p, &before, &out);
    }
}

/// A folder no name in the home leads to is known by the caller that was pinned on it.
#[test]
fn a_folder_brain_has_on_record_is_cleaned() {
    let (p, before) = person(true);
    let vault = p.h.vault.path().to_str().unwrap();
    p.runs(&["init", "--me", "riley", "--vault", vault]);
    connected(&p, Some(["seat/claude", "seat/codex"]));
    let out = uninstalled(&p, None);
    nothing_of_brains_is_left(&p, &before, &out);
}

/// Where brain looks is said before the yes, with what to do about a folder it does not name.
#[test]
fn the_folders_looked_in_are_named_before_the_yes() {
    let (p, _) = person(false);
    connected(&p, WORK);
    let out = told(&p, None, &["uninstall"])
        .write_stdin("n\n")
        .output()
        .unwrap();
    let home = p.user().display();
    for line in [
        format!(
            "It looks for Claude Code in {home}/.claude, {home}/.claude-work \
             and for Codex in {home}/.codex, {home}/.codex-work."
        ),
        "while CLAUDE_CONFIG_DIR or CODEX_HOME named another folder, answer no".to_string(),
    ] {
        assert!(said(&out).contains(&line), "{line}: {}", said(&out));
    }
}

/// One folder that will not go: the others still do, the plugin's files stay for it, and the
/// advice is a command that sees that folder.
#[test]
fn a_folder_that_will_not_go_is_named_and_stops_no_other() {
    let (p, before) = person(false);
    connected(&p, None);
    connected(&p, WORK);
    let claude = p.tools.path().join("claude");
    let works = fs::read_to_string(&claude).unwrap();
    let work = p.user().join(".claude-work").display().to_string();
    let refuses =
        format!("#!/bin/sh\n[ \"$2 $CLAUDE_CONFIG_DIR\" != 'remove {work}' ] || exit 3\n");
    fs::write(&claude, works.replacen("#!/bin/sh\n", &refuses, 1)).unwrap();

    let out = uninstalled(&p, None);
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    let way = format!("run `CLAUDE_CONFIG_DIR='{work}' claude mcp remove --scope user brain`");
    assert!(said(&out).contains(&way), "{}", said(&out));
    assert!(!p.user().join(".claude.json").exists());
    let data = p.folders().0;
    assert!(data.join("claude-plugin").exists() && data.join("bin").exists());

    fs::write(&claude, works).unwrap();
    let out = uninstalled(&p, None);
    nothing_of_brains_is_left(&p, &before, &out);
}
