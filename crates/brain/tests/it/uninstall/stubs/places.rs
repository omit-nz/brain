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

/// Claude Code keeps two sets of servers for its default folder, by how it is told of it, and one of
/// plugins. Both sets go, and the folder is named once.
#[test]
fn the_default_folder_told_both_ways_is_one_folder() {
    let named = Some([".claude", ".codex"]);
    for shell in [None, named] {
        let (p, before) = person(false);
        connected(&p, None);
        connected(&p, named);
        let out = uninstalled(&p, shell);
        let home = p.user().display();
        let looks = format!("for Claude Code in {home}/.claude and for Codex in {home}/.codex.");
        assert!(said(&out).contains(&looks), "{}", said(&out));
        assert!(!said(&out).contains("Left "), "{}", said(&out));
        nothing_of_brains_is_left(&p, &before, &out);
    }
}

/// A store brain cannot read holds up neither tool's folders twice.
#[test]
fn a_store_that_cannot_be_read_is_said_once() {
    let (p, _) = person(true);
    let vault = p.h.vault.path().to_str().unwrap();
    p.runs(&["init", "--me", "riley", "--vault", vault]);
    let data = p.folders().0;
    put(
        &data.join("brain.db"),
        "not a database, and long enough to be read as one",
    );
    let out = uninstalled(&p, None);
    let line = "brain could not read which folders it was connected in";
    assert_eq!(said(&out).matches(line).count(), 1, "{}", said(&out));
}

/// Hooks that will not go in one Codex folder keep the rest of that folder, and no other's.
#[test]
fn a_codex_folder_whose_hooks_stay_keeps_its_server_and_block() {
    let (p, before) = person(false);
    connected(&p, None);
    connected(&p, WORK);
    let hooks = p.user().join(".codex/hooks.json");
    let real = p.user().join("dotfiles/hooks.json");
    fs::create_dir(real.parent().unwrap()).unwrap();
    fs::rename(&hooks, &real).unwrap();
    symlink(&real, &hooks).unwrap();
    let held = tree(&p.user().join(".codex"), &[]);
    let out = uninstalled(&p, None);
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert_eq!(tree(&p.user().join(".codex"), &[]), held, "{}", said(&out));
    for gone in ["config.toml", "hooks.json", "AGENTS.md"] {
        let gone = p.user().join(".codex-work").join(gone);
        assert!(!gone.exists(), "{}: {}", gone.display(), said(&out));
    }

    fs::remove_file(&hooks).unwrap();
    fs::rename(&real, &hooks).unwrap();
    fs::remove_dir(real.parent().unwrap()).unwrap();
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

/// A relative folder is the one in the shell's own folder, for the tool and for brain alike.
#[test]
fn a_folder_named_from_the_shells_own_is_cleaned() {
    let (p, before) = person(false);
    let run = |args: &[&str]| {
        p.brain(args)
            .env("CLAUDE_CONFIG_DIR", "seat/claude")
            .env("CODEX_HOME", "seat/codex")
            .current_dir(p.user())
            .write_stdin("y\n")
            .output()
            .unwrap()
    };
    for tool in ["claude-code", "codex"] {
        let out = run(&["connect", tool]);
        assert!(out.status.success(), "{}", said(&out));
    }
    for kept in ["seat/claude/.claude.json", "seat/codex/AGENTS.md"] {
        assert!(p.user().join(kept).exists(), "{kept} was never there");
    }
    let out = run(&["uninstall"]);
    nothing_of_brains_is_left(&p, &before, &out);
}

/// The default folder's own servers are in `~/.claude.json`. Without that file its plugins can
/// still come from brain's folder.
#[test]
fn the_default_folders_plugin_goes_when_its_servers_file_is_not_there() {
    let (p, before) = person(false);
    connected(&p, None);
    fs::remove_file(p.user().join(".claude.json")).unwrap();
    let out = uninstalled(&p, WORK);
    nothing_of_brains_is_left(&p, &before, &out);
}

/// Asking Claude Code about a folder it never used would make one.
#[test]
fn a_default_folder_claude_code_never_used_is_not_asked_about() {
    let (p, before) = person(false);
    connected(&p, WORK);
    let out = uninstalled(&p, WORK);
    let looks = format!("for Claude Code in {}/.claude-work and", p.user().display());
    assert!(said(&out).contains(&looks), "{}", said(&out));
    nothing_of_brains_is_left(&p, &before, &out);
}

/// Has the stub `program` exit 3 for every `mcp get` in `folder`.
fn broken_in(p: &Person, program: &str, variable: &str, folder: &Path) {
    let path = p.tools.path().join(program);
    let works = fs::read_to_string(&path).unwrap();
    let refuses = format!(
        "#!/bin/sh\n[ \"$2 ${variable}\" != 'get {}' ] || exit 3\n",
        folder.display()
    );
    fs::write(&path, works.replacen("#!/bin/sh\n", &refuses, 1)).unwrap();
}

/// A person's copy of a folder brain was connected in, which a tool would change or stumble on.
#[test]
fn a_copy_of_a_folder_is_left_and_named() {
    let (p, _) = person(false);
    connected(&p, None);
    connected(&p, WORK);
    let copies = [".claude.bak", ".codex-backup"].map(|name| p.user().join(name));
    for (from, to) in [
        (".claude.json", ".claude.bak/.claude.json"),
        (
            ".claude/plugins/known_marketplaces.json",
            ".claude.bak/plugins/known_marketplaces.json",
        ),
        (".codex/config.toml", ".codex-backup/config.toml"),
        (".codex/hooks.json", ".codex-backup/hooks.json"),
        (".codex/AGENTS.md", ".codex-backup/AGENTS.md"),
    ] {
        put(
            &p.user().join(to),
            &fs::read_to_string(p.user().join(from)).unwrap(),
        );
    }
    broken_in(&p, "claude", "CLAUDE_CONFIG_DIR", &copies[0]);
    broken_in(&p, "codex", "CODEX_HOME", &copies[1]);
    let before = copies.each_ref().map(|copy| tree(copy, &[]));
    let out = uninstalled(&p, None);
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(copies.each_ref().map(|copy| tree(copy, &[])), before);
    let named = format!(
        "It leaves alone what looks like a copy of one: {}, {}.",
        copies[0].display(),
        copies[1].display()
    );
    assert!(said(&out).contains(&named), "{}", said(&out));
    assert!(!p.user().join(".claude-work/.claude.json").exists());

    // Named by the shell it is a folder like any other.
    let out = told(&p, Some([".claude.bak", ".codex"]), &["uninstall"])
        .write_stdin("n\n")
        .output()
        .unwrap();
    let looks = format!("for Claude Code in {} and", copies[0].display());
    assert!(said(&out).contains(&looks), "{}", said(&out));
}

/// Two Codex folders whose AGENTS.md links to one file, the second with a server of its own.
#[test]
fn a_block_another_codex_folder_reads_through_a_link_is_left_for_it() {
    let another = Some("/another/brain");
    for (server, broken, left) in [
        (
            another,
            false,
            Some("whose brain server runs another program"),
        ),
        (another, true, Some("could not tell")),
        (None, false, None),
    ] {
        let (p, _) = person(false);
        let shared = p.user().join("dotfiles/AGENTS.md");
        put(&shared, "mine\n");
        for folder in [".codex", ".codex-work"] {
            symlink(&shared, p.user().join(folder).join("AGENTS.md")).unwrap();
        }
        connected(&p, None);
        let work = p.user().join(".codex-work");
        if let Some(server) = server {
            put(&work.join("config.toml"), server);
        }
        if broken {
            broken_in(&p, "codex", "CODEX_HOME", &work);
        }
        let with = fs::read_to_string(&shared).unwrap();
        assert!(with.contains("brain:begin"));
        let out = uninstalled(&p, None);
        assert!(out.status.success(), "{}", said(&out));
        assert!(!p.user().join(".codex/config.toml").exists());
        let now = fs::read_to_string(&shared).unwrap();
        match left {
            Some(why) => {
                assert_eq!(now, with, "{}", said(&out));
                assert!(said(&out).contains(why), "{why}: {}", said(&out));
            }
            None => assert_eq!(now, "mine\n", "{}", said(&out)),
        }
    }
}

/// Two Codex folders brain is connected in whose AGENTS.md links to one file: neither keeps the
/// block for the other, whichever the shell names.
#[test]
fn a_block_two_of_brains_own_codex_folders_share_goes() {
    for shell in [None, WORK] {
        let (p, _) = person(false);
        let shared = p.user().join("dotfiles/AGENTS.md");
        put(&shared, "mine\n");
        for folder in [".codex", ".codex-work"] {
            symlink(&shared, p.user().join(folder).join("AGENTS.md")).unwrap();
        }
        connected(&p, None);
        connected(&p, WORK);
        let with = fs::read_to_string(&shared).unwrap();
        assert_eq!(with.matches("brain:begin").count(), 1, "{with}");
        let out = uninstalled(&p, shell);
        assert!(out.status.success(), "{}", said(&out));
        // The second folder's turn would take it out too, after the first had called it in use.
        assert!(!said(&out).contains("Left brain's lines"), "{}", said(&out));
        assert_eq!(
            fs::read_to_string(&shared).unwrap(),
            "mine\n",
            "{}",
            said(&out)
        );
        for folder in [".codex", ".codex-work"] {
            let folder = p.user().join(folder);
            assert!(!folder.join("config.toml").exists(), "{}", said(&out));
            assert_eq!(fs::read_link(folder.join("AGENTS.md")).unwrap(), shared);
        }
    }
}

/// A Codex folder whose name says it is a copy, and whose AGENTS.md links to the same file. It may
/// be in use by another brain, and no tool may run on it to ask.
#[test]
fn a_block_a_copy_reads_through_a_link_is_left_unless_the_copy_names_this_install() {
    for (name, server, left) in [
        (".codex-old", Some("/another/brain"), true),
        (".codex-saved", Some("/another/brain"), true),
        (".codex-old", None, true),
        (".codex-old", Some("this install"), false),
    ] {
        let (p, _) = person(false);
        let shared = p.user().join("dotfiles/AGENTS.md");
        put(&shared, "mine\n");
        let copy = p.user().join(name);
        fs::create_dir(&copy).unwrap();
        for folder in [&p.user().join(".codex"), &copy] {
            symlink(&shared, folder.join("AGENTS.md")).unwrap();
        }
        connected(&p, None);
        match server {
            Some("this install") => {
                fs::copy(
                    p.user().join(".codex/config.toml"),
                    copy.join("config.toml"),
                )
                .unwrap();
            }
            Some(server) => put(&copy.join("config.toml"), server),
            None => {}
        }
        let codex = p.tools.path().join("codex");
        let works = fs::read_to_string(&codex).unwrap();
        let ran = p.tools.path().join("ran-on-the-copy");
        let notes = format!(
            "#!/bin/sh\n[ \"$CODEX_HOME\" != '{}' ] || echo \"$@\" >> '{}'\n",
            copy.display(),
            ran.display()
        );
        fs::write(&codex, works.replacen("#!/bin/sh\n", &notes, 1)).unwrap();
        let with = fs::read_to_string(&shared).unwrap();
        assert!(with.contains("brain:begin"));
        let before = tree(&copy, &[]);

        let out = uninstalled(&p, None);
        let case = format!("{name}, {server:?}: {}", said(&out));
        assert!(out.status.success(), "{case}");
        assert!(!ran.exists(), "a tool ran on {case}");
        assert!(!p.user().join(".codex/config.toml").exists(), "{case}");
        let why = format!(
            "Codex in {} reads the same file, and its settings do not name this brain",
            copy.display()
        );
        assert_eq!(said(&out).contains(&why), left, "{case}");
        let now = fs::read_to_string(&shared).unwrap();
        assert_eq!(now, if left { &with } else { "mine\n" }, "{case}");
        if left {
            assert_eq!(tree(&copy, &[]), before, "{case}");
        }

        // Named by the shell it is a folder like any other, and is asked about.
        if server == Some("/another/brain") {
            let out = uninstalled(&p, Some([".claude", name]));
            assert!(ran.exists(), "{name}: {}", said(&out));
        }
    }
}
