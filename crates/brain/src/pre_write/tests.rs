use super::*;

const HOME: &str = "/home/pat";
const MEM: &str = "/home/pat/.claude/projects/-home-pat-shop/memory";
const VAULT: &str = "/home/pat/notes";
const SHOP: &str = "/home/pat/shop";

fn guard() -> Guard {
    Guard::new(
        Path::new(HOME),
        Some(Path::new(VAULT)),
        &[Path::new("/srv/cc/projects")],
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
fn a_new_file_is_refused_and_an_edit_of_one_that_is_not_an_index_passes() {
    assert_eq!(
        file("Write", &format!("{MEM}/x.md"), false),
        Decision::Deny(Kind::Memory)
    );
    assert_eq!(
        file("Write", "/home/pat/notes/a/x.md", false),
        Decision::Deny(Kind::Vault)
    );
    assert_eq!(file("Write", &format!("{MEM}/x.md"), true), Decision::Pass);
    for tool in ["Edit", "MultiEdit"] {
        assert_eq!(file(tool, "/home/pat/notes/x.md", true), Decision::Pass);
    }
    assert_eq!(file("Write", "/home/pat/shop/x.md", false), Decision::Pass);
    assert_eq!(
        file("Write", "/home/pat/notes/scratch/x.md", false),
        Decision::Pass
    );
}

#[test]
fn a_hand_edit_of_a_memory_index_is_refused() {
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
        Decision::Pass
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
        Decision::Deny(Kind::Folder)
    );
    assert_eq!(
        file("Write", "/home/pat/shop/extra/a.md", false),
        Decision::Pass
    );
    let empty = Guard::new(
        Path::new(HOME),
        Some(Path::new("")),
        &[Path::new("")],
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
        Some(Path::new("/Volumes/d/notes")),
        &[] as &[&Path],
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
    let vault = deny_json(Kind::Vault);
    for named in ["`brain add`", "capture tool", "correct tool"] {
        assert!(vault.contains(named), "{vault}");
    }
    for command in vault.split("`brain ").skip(1) {
        let name = command.split([' ', '`']).next().unwrap();
        assert!(crate::cli::is_command(name), "no command `{name}`");
    }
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
            "if false; then ls; elif rm @M/x.md; then ls; fi",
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
    let mixed = |parts: &[&str]| -> String {
        let at = |i: usize| parts[(i * 7 + i / 3) % parts.len()];
        (0..50_000).map(at).collect()
    };
    // No quote and no `$(`, which would swallow the rest: this one reaches the judge all along.
    let plain = mixed(&[
        "rm ", "cp ", "a.md", " ", "-t", "~", ">", "&>", ";", "|", ")", "\n", "\\", "#", "2>",
    ]);
    let judged = std::cell::Cell::new(0);
    let payload = json!({"tool_name": "Bash", "tool_input": {"command": &plain}, "cwd": SHOP});
    let resolve = |p: &str| {
        judged.set(judged.get() + 1);
        p.to_string()
    };
    decide(&guard(), &payload.to_string(), |_| false, resolve);
    assert!(judged.get() > 1_000, "{} paths judged", judged.get());

    let quoted = mixed(&[
        "$(", ")", "`", "'", "\"", "\\", ">", "<<", "&>", ";", "|", "#", "\n", "~", "-t", "((",
        "[[ ", " ]]",
    ]);
    let unclosed = format!("rm /tmp/a; {}", "$(".repeat(100_000));
    let quoted_unclosed = format!("rm /tmp/a \"{}", "$(".repeat(100_000));
    let open = format!("rm '{VAULT}/{}", "a ".repeat(100_000));
    for line in [&plain, &quoted, &unclosed, &open] {
        for cwd in [SHOP, VAULT, ""] {
            let _ = run(&guard(), "Bash", json!({ "command": line }), cwd, false);
        }
    }
    // Each of these is slow when the rest of the line is read once for each group in it.
    let nested = "((".repeat(100_000);
    let escaped = "$(\\)".repeat(50_000);
    let escaped_here = format!("{escaped}<<");
    for line in [&nested, &escaped, &escaped_here, &quoted_unclosed] {
        let start = std::time::Instant::now();
        let _ = run(&guard(), "Bash", json!({ "command": line }), SHOP, false);
        let took = start.elapsed();
        assert!(took.as_secs() < 5, "{took:?} for {}", &line[..20]);
    }
    // A line short enough for its groups to be looked for.
    let _ = run(
        &guard(),
        "Bash",
        json!({ "command": &quoted[..32_000] }),
        SHOP,
        false,
    );
    assert_eq!(
        run(&guard(), "Bash", json!({ "command": open }), SHOP, false),
        Decision::Pass
    );
}

#[test]
fn a_path_too_long_to_open_is_taken_as_it_is() {
    let long = "/a".repeat(100_000);
    assert_eq!(resolved(&long), long);
}

#[test]
fn an_empty_suffix_of_sed_in_place_is_no_operand() {
    shell(
        "@V",
        &["sed -i '' s/a/b/ a.md"],
        &["sed -i '' s/a/b/ /tmp/a"],
    );
}

#[test]
fn a_relative_word_names_nothing_after_the_line_changes_folder() {
    shell(
        "@V",
        &[
            "cd /tmp && rm @V/a.md",
            "cd /tmp && rm ~/notes/a.md",
            "cd /tmp && rm $HOME/notes/a.md",
            "rm a.md && cd /tmp",
        ],
        &[
            "cd /tmp && rm a.md",
            "cd /tmp/build && rm -rf dist",
            "pushd /tmp; echo x > a.md",
            "popd; rm a.md",
        ],
    );
}

#[test]
fn a_word_after_two_dashes_is_an_operand() {
    shell("@V", &["rm -- -a.md"], &[]);
}

#[test]
fn a_sed_script_given_by_option_is_no_operand() {
    shell(
        "@V",
        &[],
        &[
            "sed -i -e s/a/b/ -e s/c/d/ /tmp/a",
            "sed -i -f one.sed -f two.sed /tmp/a",
        ],
    );
}

#[test]
fn a_sed_script_joined_to_its_option_leaves_every_operand_a_file() {
    shell("@V", &["sed -i --expression=s/a/b/ a.md"], &[]);
}

#[test]
fn a_redirect_of_both_streams_does_not_end_the_command() {
    shell(SHOP, &["rm &>/dev/null @V/a.md"], &[]);
}

#[test]
fn a_substitution_in_double_quotes_is_not_followed() {
    shell(
        SHOP,
        &[
            "echo \"$(ls)\" > @V/a.md",
            "echo \"$(ls)\"; rm @V/a.md",
            "rm @V/a.md && git commit -m \"$(cat <<'EOF'\nwords\nEOF\n)\"",
        ],
        &[
            "git commit -m \"$(cat <<'EOF'\nNo \"echo x > @V/a.md\" here\nEOF\n)\"",
            "git commit -m \"$(cat <<'EOF'\n1) No \"echo x > @V/a.md\" here\nEOF\n)\"",
            "echo \"$(echo \"a > @V/a.md\")\"",
        ],
    );
}

#[test]
fn the_value_of_an_option_is_no_operand() {
    shell(
        "@V",
        &["touch -r /tmp/ref f", "mkdir -m 755 d", "cp -rt @V /tmp/a"],
        &[
            "touch -r ref /tmp/f",
            "touch -t 202601010000 /tmp/x",
            "touch -cd yesterday /tmp/x",
            "mkdir -m 755 /tmp/d",
            "mkdir -pm 755 /tmp/d",
            "cp -rt /tmp @V/dir",
        ],
    );
}

#[test]
fn a_comparison_is_no_redirect() {
    shell(
        "@V",
        &[
            "(( a > b )) && rm a.md",
            "[[ $x > y ]] && rm a.md",
            "[[ $x > y ]]; echo x > a.md",
            "echo [[ > a.md",
        ],
        &[
            "(( a > b ))",
            "if (( a > b )); then ls; fi",
            "[[ $x > y ]]",
            "if [[ $x > y && a > b ]]; then ls; fi",
        ],
    );
}

#[test]
fn a_folder_the_config_names_is_not_told_to_use_brain_add() {
    let Decision::Deny(kind) = file("Write", "/home/pat/extra/a.md", false) else {
        panic!("not refused");
    };
    let said = deny_json(kind);
    assert!(said.contains("brain keeps this folder"), "{said}");
    assert!(!said.contains("brain add"), "{said}");
    // A memory folder inside one is still a memory folder, with its index.
    let guard = Guard::new(
        Path::new(HOME),
        None,
        &[] as &[&Path],
        &[Path::new(".claude")],
        &[] as &[&Path],
    );
    let index = json!({ "file_path": format!("{MEM}/MEMORY.md") });
    assert_eq!(
        run(&guard, "Edit", index, SHOP, true),
        Decision::Deny(Kind::Memory)
    );
}

#[test]
fn a_parenthesis_quoted_inside_a_substitution_hides_nothing() {
    shell(
        SHOP,
        &[
            "echo \"$(grep -c '(' f)\"; rm @V/a.md",
            "rm @V/a.md && echo \"$(grep -c '(' f)\"",
            "echo \"$(grep -c '(' f)\"; rm @V/a.md; echo \")\"",
            "echo \"$(grep -c \"(\" f)\"; rm @V/a.md",
            "echo \"$(echo \\( f)\"; rm @V/a.md",
            "echo \"$(echo \"$(echo \")\")\")\"; rm @V/a.md",
            "x=$(echo \\'); rm @V/a.md; echo \\')",
            // It never closes for this reader, so it is read as plain text.
            "echo \"$(echo $'it\\'s')\"; rm @V/a.md",
        ],
        &[
            "echo \"$(echo \"(\" \"a > @V/a.md\")\"",
            "echo \"$(echo \"$(echo \")\")\" \"a > @V/a.md\")\"",
        ],
    );
}

#[test]
fn no_group_is_looked_for_after_one_that_never_closes() {
    // Each ends in a quoted write that passes when its own group is looked for.
    let last = "echo \"$(echo \"a > @V/a.md\")\"";
    let refused = [
        format!("echo \"$(echo ')\"; {last}"),
        format!("echo $(echo '); {last}"),
        format!("((ls; {last}"),
    ];
    shell(SHOP, &refused.each_ref().map(String::as_str), &[last]);
}

#[test]
fn a_comment_in_a_substitution_hides_nothing() {
    shell(
        SHOP,
        &[
            "x=$(ls # don't\n)\nrm @V/a.md\ny=$(ls # isn't\n)",
            "echo \"$(ls # don't\n)\"; rm @V/a.md; echo \"$(ls # isn't\n)\"",
            "x=$(echo a#'(' ); rm @V/a.md",
        ],
        &[],
    );
}

#[test]
fn a_long_option_takes_no_next_word() {
    shell(SHOP, &["cp --preserve=context /tmp/a.md @V/a.md"], &[]);
}

#[test]
fn only_a_here_document_in_a_quoted_substitution_ends_the_reading() {
    shell(
        SHOP,
        &[
            "echo \"$((1<<4))\"; rm @V/a.md",
            "echo \"$(echo $(( (1<<4) + 1 )))\"; rm @V/a.md",
            "n=\"$(wc -l <<<\"$x\")\"; rm @V/a.md",
            "n=\"$(grep '<<' f)\"; rm @V/a.md",
        ],
        &[
            "cp @V/a.md \"$(cat <<<x)\"",
            "cp @V/a.md \"$(cat <<EOF\nx\nEOF\n)\"",
        ],
    );
}

#[test]
fn nested_subshells_are_read_and_arithmetic_is_not() {
    shell(
        "@V",
        &[
            "((rm @V/a.md) 2>/dev/null)",
            "((ls); (rm a.md))",
            "(( a << 2 > b )) && rm a.md",
        ],
        &["(( (a + 1) > b ))", "(( a << 2 > b ))"],
    );
}

#[test]
fn a_long_sed_script_option_leaves_every_operand_a_file() {
    shell(
        "@V",
        &["sed -i --file=x.sed a.md"],
        &["sed -i --expression s/a/b/ --expression s/c/d/ /tmp/a"],
    );
}

#[test]
fn a_folder_the_walk_of_the_vault_skips_is_open() {
    for path in ["_ops/a.md", "x/_drafts/a.md", ".cache/a.md", "x/.a.md"] {
        let path = format!("{VAULT}/{path}");
        assert_eq!(file("Write", &path, false), Decision::Pass, "{path}");
    }
    for path in ["x/a.md", "_a.md", "x/_a.md"] {
        let path = format!("{VAULT}/{path}");
        assert_eq!(
            file("Write", &path, false),
            Decision::Deny(Kind::Vault),
            "{path}"
        );
    }
    assert_eq!(
        file("Edit", &format!("{MEM}/_index_feedback.md"), true),
        Decision::Deny(Kind::Memory)
    );
}

#[test]
fn a_shell_write_under_a_folder_the_walk_skips_passes() {
    shell(
        SHOP,
        &["echo x > @V/x/a.md", "echo x > @M/_index_feedback.md"],
        &[
            "echo x > @V/_ops/a.md",
            "echo x > @V/x/_drafts/a.md",
            "mkdir @V/_ops",
            "cp /tmp/a.md @V/_ops/",
            "rm -r @V/x/_drafts",
        ],
    );
}

#[test]
fn a_skipped_folder_of_the_vault_is_judged_where_it_leads() {
    let guard = Guard::new(
        Path::new(HOME),
        Some(Path::new(VAULT)),
        &[] as &[&Path],
        &[Path::new("notes/_kept")],
        &[] as &[&Path],
    );
    let through = |p: &str| {
        p.replace("/_ops/link", "/x")
            .replace("/y/link", "/_ops")
            .replace("/z/link", "/_kept")
    };
    let write = |path: &str| {
        let payload = json!({"tool_name": "Write", "tool_input": {"file_path": path}});
        decide(&guard, &payload.to_string(), |_| false, through)
    };
    let deny = Decision::Deny;
    assert_eq!(write("/home/pat/notes/_ops/link/a.md"), deny(Kind::Vault));
    assert_eq!(write("/home/pat/notes/y/link/a.md"), Decision::Pass);
    // A folder the config names is kept whatever its name.
    assert_eq!(write("/home/pat/notes/_kept/a.md"), deny(Kind::Folder));
    assert_eq!(write("/home/pat/notes/z/link/a.md"), deny(Kind::Folder));
    // So is a memory folder, in a vault that is the home folder.
    let guard = Guard::new(
        Path::new(HOME),
        Some(Path::new(HOME)),
        &[] as &[&Path],
        &[] as &[&Path],
        &[] as &[&Path],
    );
    let index = json!({ "file_path": format!("{MEM}/_index_feedback.md") });
    assert_eq!(run(&guard, "Edit", index, SHOP, true), deny(Kind::Memory));
}

#[test]
fn a_dot_file_brain_keeps_in_the_vault_is_refused() {
    for path in [".brain", ".brain-floor.toml", "x/.brain-floor.toml"] {
        let path = format!("{VAULT}/{path}");
        assert_eq!(
            file("Write", &path, false),
            Decision::Deny(Kind::Vault),
            "{path}"
        );
    }
    // brain reads neither here.
    shell(
        SHOP,
        &["rm @V/.brain", "rm @V/.brain-floor.toml"],
        &["rm @V/x/.brain", "rm @V/_ops/.brain-floor.toml"],
    );
}

/// What `decide` says of one call, with each link in `links` followed as the file system does.
fn led(guard: &Guard, links: &[(&str, &str)], tool: &str, path: &str) -> Decision {
    let through = |p: &str| {
        links
            .iter()
            .fold(p.to_string(), |p, (l, to)| p.replace(l, to))
    };
    let payload = json!({"tool_name": tool, "tool_input": {"file_path": path}, "cwd": VAULT});
    decide(guard, &payload.to_string(), |_| true, through)
}

#[test]
fn a_link_to_a_memory_index_is_that_index() {
    let index = format!("{MEM}/MEMORY.md");
    let links = [
        ("/home/pat/shop/i.md", index.as_str()),
        ("/home/pat/notes/i.md", index.as_str()),
        ("/home/pat/notes/mem", MEM),
    ];
    for path in [
        "/home/pat/shop/i.md",
        "/home/pat/notes/i.md",
        "/home/pat/notes/mem/_index_user.md",
    ] {
        for tool in ["Edit", "Write"] {
            let said = led(&guard(), &links, tool, path);
            assert_eq!(said, Decision::Deny(Kind::Memory), "{tool} {path}");
        }
    }
    // A memory folder that is a link out of Claude Code's own place is still one.
    let out = [(MEM, "/srv/elsewhere")];
    assert_eq!(
        led(&guard(), &out, "Edit", &index),
        Decision::Deny(Kind::Memory)
    );
}

#[test]
fn an_open_path_is_open_for_what_lands_in_it() {
    let links = [
        ("notes/scratch/l/..", "notes/x"),
        ("notes/scratch/l", "notes/x/y"),
        ("notes/x/out", "tmp/out"),
    ];
    let write = |path: &str| {
        let through = |p: &str| {
            links
                .iter()
                .fold(p.to_string(), |p, (l, to)| p.replace(l, to))
        };
        let payload = json!({"tool_name": "Write", "tool_input": {"file_path": path}});
        decide(&guard(), &payload.to_string(), |_| false, through)
    };
    assert_eq!(write("/home/pat/notes/scratch/a.md"), Decision::Pass);
    for path in [
        "/home/pat/notes/scratch/l/a.md",
        "/home/pat/notes/scratch/l/../a.md",
    ] {
        assert_eq!(write(path), Decision::Deny(Kind::Vault), "{path}");
    }
    // A link that leaves the vault leads to a file brain does not keep.
    assert_eq!(write("/home/pat/notes/x/out/a.md"), Decision::Pass);
}

#[test]
fn another_spelling_of_a_name_brain_keeps_is_that_name() {
    for path in [".BRAIN", "x/.Brain-Floor.toml"] {
        let path = format!("{VAULT}/{path}");
        assert_eq!(
            file("Write", &path, false),
            Decision::Deny(Kind::Vault),
            "{path}"
        );
    }
    let path = "/home/pat/.claude/projects/p/Memory/a.md";
    assert_eq!(file("Write", path, false), Decision::Deny(Kind::Memory));
}

#[test]
fn two_dots_stop_at_a_drive_and_a_folder_can_be_the_root() {
    assert_eq!(normalise("C:/../a/./b/../c"), "C:/a/c");
    // `C:` alone is the folder last used there.
    assert_eq!(normalise("C:/a/.."), "C:/");
    assert_eq!(below("C:/a", "C:/"), Some("a"));
    assert_eq!(normalise("../a/../../b"), "../../b");
    assert_eq!(below("/a/b", "/"), Some("a/b"));
    assert_eq!(below("/ab", "/a"), None);
}

#[test]
fn a_relative_file_path_is_from_the_folder_of_the_call() {
    let write = |cwd: &str| {
        run(
            &guard(),
            "Write",
            json!({ "file_path": "x/a.md" }),
            cwd,
            false,
        )
    };
    assert_eq!(write(VAULT), Decision::Deny(Kind::Vault));
    assert_eq!(write(SHOP), Decision::Pass);
    assert_eq!(write(""), Decision::Pass);
}

#[test]
fn a_move_out_of_a_kept_folder_is_refused() {
    shell(
        SHOP,
        &["mv @V/a.md /tmp/a.md", "mv -t /tmp /tmp/b.md @M/x.md"],
        &["mv /tmp/a.md /tmp/b.md", "cp -t /tmp @V/a.md"],
    );
}

#[test]
fn the_target_folder_is_read_however_it_is_given() {
    shell(
        SHOP,
        &[
            "cp --target-directory @V /tmp/a.md",
            "cp -t@V /tmp/a.md",
            "cp /tmp/a.md @V/ -S .bak",
        ],
        &[
            "cp --target-directory /tmp @V/a.md",
            "cp -t/tmp/out @V/a.md",
        ],
    );
}

#[test]
fn a_sed_word_is_read_up_to_the_option_that_takes_a_value() {
    shell(
        "@V",
        &[
            "sed -i -es/a/b/ a.md",
            "sed -i -fx.sed a.md",
            "sed -Ei.bak s/a/b/ a.md",
            "sed -i .bak s/a/b/ a.md",
            "sed -i -e s/a/b/ ./a.md",
            "sed -e s/a/b/ -i ./a.md",
            "sed -e s/a/b/ -i.bak .brain",
            "sed -e s/a/b/ --in-place .brain",
            "sed -e s/a/b/ -i .brain",
        ],
        &[
            "sed -es/hi/ho/ a.md b.md",
            "sed -flist.sed a.md b.md",
            "sed -ne s/hi/ho/p a.md",
            "sed -i .bak s/a/b/ /tmp/a",
            "sed -Ei '' s/a/b/ /tmp/a",
            "sed -i -es/a/e/ /tmp/a",
        ],
    );
}

#[test]
fn an_ansi_quote_is_one_word() {
    shell(
        SHOP,
        &[
            "rm $'@V/a b.md'",
            "echo $'it\\'s' > @V/a.md",
            "echo $'a\\\\'; rm @V/a.md",
        ],
        &["echo $'it\\'s > @V/a.md'"],
    );
}

#[test]
fn only_the_home_variable_is_home() {
    shell(
        SHOP,
        &[
            "rm $HOME/notes/a.md",
            "rm \"$HOME\"/notes/a.md",
            "rm ${HOME}/notes/a.md",
        ],
        &["rm $HOME_DIR/notes/a.md", "rm $HOMEBREW_PREFIX/notes/a.md"],
    );
    // A home whose name goes on where the variable's does.
    let home = Guard::new(
        Path::new("/home/pat"),
        Some(Path::new("/home/pat_DIR")),
        &[] as &[&Path],
        &[] as &[&Path],
        &[] as &[&Path],
    );
    let input = json!({ "command": "rm $HOME_DIR/a.md" });
    assert_eq!(run(&home, "Bash", input, SHOP, false), Decision::Pass);
}

#[test]
fn a_redirect_to_a_file_named_by_digits_is_a_write() {
    shell(
        "@V",
        &[
            "echo x > 2026",
            "echo x >> 7",
            "echo x >&2026-12-19.md",
            "echo x >&2026-12-19",
            "echo x >& a.md",
            "echo x >&\ta.md",
        ],
        &[
            "ls >&2",
            "ls 2>&1",
            "ls 2>& 1",
            "ls 2>&\t1",
            "ls 2>&-",
            "ls 2>&1-",
            "ls /tmp 2>&1 >/dev/null",
        ],
    );
}

#[test]
fn an_open_path_in_a_memory_folder_is_open() {
    let scratch = format!("{MEM}/scratch");
    let none = &[] as &[&Path];
    let guard = Guard::new(Path::new(HOME), None, none, none, &[Path::new(&scratch)]);
    let (to, from) = (format!("{MEM}/to"), format!("{scratch}/from"));
    let links = [(to.as_str(), scratch.as_str()), (from.as_str(), "/tmp/out")];
    let edit = |path: &str| led(&guard, &links, "Edit", &format!("{path}/_index_user.md"));
    assert_eq!(edit(MEM), Decision::Deny(Kind::Memory));
    for path in [&scratch, &to, &from] {
        assert_eq!(edit(path), Decision::Pass, "{path}");
    }
}

/// The commands on `path` that are refused, with `/home/pat/<folder>/out` a link to `/tmp/out`.
fn refused_on(path: &str, commands: &[&str]) -> Vec<String> {
    let through = |p: &str| match p.split_once("/out") {
        Some((_, rest)) => format!("/tmp/out{rest}"),
        None => p.to_string(),
    };
    let said = |c: &str| {
        let input = json!({ "command": c.replace("@P", path) });
        let payload = json!({"tool_name": "Bash", "tool_input": input, "cwd": path});
        decide(&guard(), &payload.to_string(), |_| false, through)
    };
    let refused = commands.iter().filter(|c| said(c) != Decision::Pass);
    refused.map(|c| c.to_string()).collect()
}

#[test]
fn a_command_that_replaces_a_link_is_judged_by_its_name() {
    let replaces = ["mv /tmp/a.md @P", "sed -i s/a/b/ @P"];
    assert_eq!(refused_on("/home/pat/notes/x/out", &replaces), replaces);
    let through = [
        "echo x > @P",
        "cp /tmp/a.md @P",
        "mv /tmp/a.md @P/",
        "mv /tmp/a /tmp/b @P",
        "mv -t @P /tmp/a",
        "mv -t /tmp /tmp/b @P",
        "mv /tmp/a.md @P/.",
        "mv /tmp/a.md .",
        "mv /tmp/a.md '@P\\'",
        "mv /tmp/a.md '@P\\.'",
        "rm @P",
        "mv @P /tmp/b",
        "sed -i --follow-symlinks s/a/b/ @P",
    ];
    let refused = refused_on("/home/pat/notes/x/out", &through);
    assert!(refused.is_empty(), "{refused:?}");
    let followed = ["sed -i --follow-symlinks s/a/b/ @P"];
    assert_eq!(refused_on("/home/pat/notes/in", &followed), followed);
}

#[test]
fn a_link_out_of_a_folder_the_config_names_leads_out_of_it() {
    let commands = ["echo x > @P/a.md", "rm @P/a.md", "rm @P"];
    assert!(refused_on("/home/pat/extra/out", &commands).is_empty());
    assert_eq!(refused_on("/home/pat/extra/in", &commands), commands);
}

#[test]
fn a_link_to_a_note_can_be_removed_and_moved() {
    let links = [("/home/pat/shop/todo.md", "/home/pat/notes/a.md")];
    let said = |command: &str| {
        let through = |p: &str| p.replace(links[0].0, links[0].1);
        let input = json!({ "command": command });
        let payload = json!({"tool_name": "Bash", "tool_input": input, "cwd": SHOP});
        decide(&guard(), &payload.to_string(), |_| false, through)
    };
    for command in ["rm todo.md", "mv todo.md /tmp/old.md"] {
        assert_eq!(said(command), Decision::Pass, "{command}");
    }
    for command in ["echo x > todo.md", "touch todo.md"] {
        assert_eq!(said(command), Decision::Deny(Kind::Vault), "{command}");
    }
}

#[test]
fn an_option_takes_the_rest_of_its_word_or_the_next_one() {
    shell(
        "@V",
        &[
            "touch -r/tmp/ref.md a.md",
            "touch -r/tmp/ref.txt a.md",
            "cp -rt@V /tmp/a.md",
            "cp -S.ext /tmp/a.md b.md",
        ],
        &[
            "cp -rt/tmp a.md",
            "touch --date yesterday /tmp/x",
            "touch --reference ref /tmp/x",
            "mkdir --mode 755 /tmp/d",
            "cp a.md /tmp/b --suffix bak",
        ],
    );
}

#[test]
fn a_colon_makes_a_drive_only_before_a_slash() {
    shell("@V", &["rm 1:1.md", "echo x > a:b.md"], &["rm C:/tmp/a.md"]);
    let input = json!({ "file_path": "1:1.md" });
    assert_eq!(
        run(&guard(), "Write", input, VAULT, false),
        Decision::Deny(Kind::Vault)
    );
}

#[test]
fn a_memory_index_is_one_in_any_case() {
    // Where the folder is a link, only the path as written says it is a memory folder.
    let out = [(MEM, "/srv/elsewhere")];
    let path = format!("{MEM}/memory.md");
    assert_eq!(
        led(&guard(), &out, "Edit", &path),
        Decision::Deny(Kind::Memory)
    );
}

#[test]
fn a_write_with_no_path_passes_where_the_root_is_kept() {
    let none = &[] as &[&Path];
    let guard = Guard::new(Path::new(HOME), None, none, &[Path::new("/")], none);
    let write = |input: Value| run(&guard, "Write", input, SHOP, false);
    assert_eq!(write(json!({})), Decision::Pass);
    assert_eq!(
        write(json!({ "file_path": "/a.md" })),
        Decision::Deny(Kind::Folder)
    );
}

#[test]
fn the_body_of_a_here_document_in_a_substitution_is_not_read() {
    shell(
        SHOP,
        &["rm @V/a.md; x=$(cat <<EOF\n1) a\nEOF\n)"],
        &[
            "x=$(cat <<'EOF'\n1) rm\nrm @V/a.md\nEOF\n)",
            "cp @V/a.md $(cat <<EOF\nx\nEOF\n)",
        ],
    );
}

#[test]
fn a_link_with_a_slash_after_it_is_the_folder_it_leads_to() {
    let said = |command: &str| {
        let through = |p: &str| p.replace("/home/pat/shop/all", "/home/pat/notes/x");
        let input = json!({ "command": command });
        let payload = json!({"tool_name": "Bash", "tool_input": input, "cwd": SHOP});
        decide(&guard(), &payload.to_string(), |_| false, through)
    };
    for command in ["rm -rf all/", "rm -rf 'all\\'", "mv all/ /tmp/old"] {
        assert_eq!(said(command), Decision::Deny(Kind::Vault), "{command}");
    }
    assert_eq!(said("rm all"), Decision::Pass);
}

#[test]
fn a_kept_folder_at_the_root_of_a_drive_or_a_disk_is_kept() {
    let none = &[] as &[&Path];
    let folders = [Path::new("//?/D:/notes"), Path::new("/kiln")];
    let guard = Guard::new(Path::new(HOME), None, none, &folders, none);
    // A drive with no slash is the folder the shell last had there.
    let through = |p: &str| match p {
        "D:" => "D:/work".to_string(),
        "D:/" => "//?/D:/".to_string(),
        "D:/notes" => "//?/D:/notes".to_string(),
        p => p.to_string(),
    };
    for command in ["rm -rf D:/notes", "rm -rf /kiln", "sed -i s/a/b/ /kiln"] {
        let input = json!({ "command": command });
        let payload = json!({"tool_name": "Bash", "tool_input": input, "cwd": SHOP});
        let said = decide(&guard, &payload.to_string(), |_| false, through);
        assert_eq!(said, Decision::Deny(Kind::Folder), "{command}");
    }
}

#[test]
fn a_kept_folder_removed_by_another_spelling_is_refused() {
    let said = |command: &str| {
        // A disk that ignores case: a folder comes back as it is spelled there, as Windows says it.
        let through = |p: &str| p.replace("/home/pat/NOTES", VAULT).replace('/', "\\");
        let input = json!({ "command": command });
        let payload = json!({"tool_name": "Bash", "tool_input": input, "cwd": SHOP});
        decide(&guard(), &payload.to_string(), |_| false, through)
    };
    for command in ["rm -rf /home/pat/NOTES", "mv /home/pat/NOTES /tmp/gone"] {
        assert_eq!(said(command), Decision::Deny(Kind::Vault), "{command}");
    }
}

#[test]
fn a_comment_after_a_separator_in_a_substitution_is_one() {
    let after = |start: &str| format!("echo \"$({start}# \"note\nls)\"; rm @V/a.md");
    let refused = ["ls;", "ls|", "ls&", "", "ls; (ls);"].map(after);
    shell(SHOP, &refused.each_ref().map(String::as_str), &[]);
    // In a word it is none.
    shell(SHOP, &[], &["echo \"$(echo $(ls)#a \"b > @V/a.md\")\""]);
}

#[test]
fn an_escaped_backtick_does_not_end_a_substitution() {
    shell(SHOP, &["echo `echo \\`date\\``; rm @V/a.md"], &[]);
}

#[test]
fn an_empty_word_before_a_redirect_is_a_word() {
    shell(
        SHOP,
        &["touch -d ''>/tmp/log @V/a.md"],
        &["cp @V/a.md \"\">/tmp/log", "rm /tmp/a 2>/tmp/log"],
    );
}
