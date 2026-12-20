use super::*;

#[test]
fn a_script_that_opens_a_name_it_holds_is_judged_by_its_text() {
    none(&[
        passes(
            "@V",
            &[
                "python3 -c \"p='/tmp/o'; open(p,'w').write('x')\"",
                "python3 - /tmp/out <<'EOF'\nimport sys\nopen(sys.argv[1],'w').write('x')\nEOF",
                "python3 -c \"n=1; open(f'/tmp/{n}.txt','w').write('x')\"",
                "python3 -c \"open('o' + '.txt','w')\"",
            ],
        ),
        refused(
            "@V",
            &[
                "python3 -c \"open('a.md','w')\"",
                "python3 -c \"open(\\\"a.md\\\", 'w')\"",
                "perl -e 'open(my $fh, \">\", \"a.md\"); print $fh \"x\"'",
                "perl -e 'open(my $fh, \">>\", \"a.md\"); print $fh \"x\"'",
                "python3 -c \"open(r'a.md','w')\"",
                "python3 -c \"open(rb'a.md','wb')\"",
                "python3 -c \"open(file='a.md', mode='w')\"",
                "python3 -c \"open(mode='w', file='a.md')\"",
            ],
        ),
    ]);
}

#[test]
fn a_target_led_by_a_command_output_is_not_known() {
    none(&[
        passes(
            SHOP,
            &[
                "cat ~/notes/a.md > \"$(basename ~/notes/a.md .md).txt\"",
                "for f in ~/notes/*.md; do pandoc \"$f\" > \"$(basename \"$f\" .md).html\"; done",
                "cat @V/a.md | tee `basename @V/a.md`",
                "cp @V/a.md \"$(basename @V/a.md)\"",
            ],
        ),
        refused(
            SHOP,
            &[
                "rm $(find @M -name x.md)",
                "rm `ls @M/*.md`",
                "sed -i s/a/b/ $(grep -l a @V/*.md)",
                "find $(echo @M) -delete",
                "for f in $(ls @M); do rm \"$f\"; done",
            ],
        ),
    ]);
}

#[test]
fn a_path_opened_by_its_method_to_write_is_a_write() {
    none(&[
        refused(
            SHOP,
            &[
                "python3 -c \"from pathlib import Path; f = Path('@V/a.md').open('w'); print('x', file=f)\"",
                "python3 - <<'EOF'\nimport json\np = '@V/a.json'\nwith Path(p).open('w') as f: json.dump(d, f)\nEOF",
                "python3 -c \"from pathlib import Path; Path('@V/a.md').open(mode='a')\"",
            ],
        ),
        passes(
            SHOP,
            &[
                "python3 -c \"from pathlib import Path; print(Path('@V/a.md').open().read())\"",
                "python3 -c \"from pathlib import Path; print(Path('@V/a.md').open('r').read())\"",
                "python3 -c \"import io; print(io.open('a').read()); print(open('@V/a.md').read())\"",
            ],
        ),
    ]);
}

/// The memory folder of project `p` is a link to `/home/pat/dotfiles/mem`.
fn linked(path: &str) -> String {
    let link = "/home/pat/.claude/projects/p/memory";
    match path.strip_prefix(link) {
        Some(rest) => format!("/home/pat/dotfiles/mem{rest}"),
        None => path.to_string(),
    }
}

#[test]
fn a_write_and_a_shell_judge_a_linked_path_alike() {
    let file = "/home/pat/.claude/projects/p/memory/new.md";
    let run = |tool: &str, input: Value| decide(&guard(), &call(tool, input), |_| false, linked);
    assert_eq!(
        run("Write", json!({ "file_path": file })),
        Decision::Deny(Kind::Memory)
    );
    assert_eq!(
        run("Bash", json!({ "command": format!("rm {file}") })),
        Decision::Deny(Kind::Memory)
    );
    let through = |path: &str| {
        if path.starts_with("/home/pat/link") {
            path.replace("/home/pat/link", VAULT)
        } else {
            path.to_string()
        }
    };
    let payload = call("Write", json!({ "file_path": "/home/pat/link/a.md" }));
    assert_eq!(
        decide(&guard(), &payload, |_| false, through),
        Decision::Deny(Kind::Vault)
    );
}

#[test]
fn a_relative_folder_in_the_config_is_under_home() {
    let guard = Guard::new(
        Path::new("/home/pat"),
        None,
        &[Path::new("extra"), Path::new("")],
        &[Path::new("extra/open")],
    );
    let run = |tool: &str, input: Value| {
        let payload = json!({"tool_name": tool, "tool_input": input, "cwd": SHOP}).to_string();
        decide(&guard, &payload, |_| false, str::to_owned)
    };
    let write = |path: &str| run("Write", json!({ "file_path": path }));
    assert_eq!(write("/home/pat/extra/a.md"), Decision::Deny(Kind::Vault));
    assert_eq!(write("/home/pat/extra/open/a.md"), Decision::Pass);
    assert_eq!(write("/home/pat/shop/extra/a.md"), Decision::Pass);
    let script = "python3 -c \"open('/tmp/extra/x','w').write('x')\"";
    assert_eq!(run("Bash", json!({ "command": script })), Decision::Pass);
}

#[test]
fn an_ansi_c_quote_ends_only_at_an_unescaped_quote() {
    none(&[
        refused(
            SHOP,
            &[
                "echo $'it\\'s'; rm @V/a.md",
                "printf $'a\\n' > @M/x.md",
                "rm $'@V/a.md'",
                "bash -c $'cd /tmp\\nrm @M/x.md'",
            ],
        ),
        passes(
            SHOP,
            &[
                "echo $'a\\tb' > /tmp/x",
                "echo \"$'\" > /tmp/x; cat @V/a.md",
            ],
        ),
    ]);
}

#[test]
fn a_deep_find_ends_without_running_out_of_stack() {
    let line = format!("{}rm @M/x.md", "find /tmp -exec ".repeat(20_000));
    // Too deep to read: it ends, whatever it decides.
    let _ = at(SHOP, &line);
    none(&[refused(SHOP, &["find /tmp -exec find @M -delete \\;"])]);
}

#[test]
fn a_path_of_very_many_parts_is_not_followed() {
    let long = format!("/tmp/none{}", "/a".repeat(50_000));
    assert_eq!(resolved(&long), long);
}

#[test]
fn a_space_inside_a_quoted_path_ends_no_folder_name() {
    none(&[
        passes(
            SHOP,
            &[
                "python3 -c \"open('/home/pat/notes backup/a.md','w')\"",
                "python3 -c \"open('/home/pat/.claude/projects/p/memory backup/a.md','w')\"",
            ],
        ),
        refused(
            SHOP,
            &[
                "python3 -c \"open('/home/pat/notes/a b.md','w')\"",
                "python3 -c \"open('/home/pat/notes','w')\"",
                "python3 -c \"open('/home/pat/notes' + '/a.md','w')\"",
                "python3 -c \"open(\\\"/home/pat/notes/a.md\\\",'w')\"",
                "python3 -c \"x = 1; open( /home/pat/notes/a.md,'w')\"",
            ],
        ),
    ]);
}

#[test]
fn a_remote_rsync_destination_is_no_write_here() {
    none(&[
        passes(
            "@V",
            &[
                "rsync -a . pi:backup/",
                "rsync -a . pat@pi:backup/",
                "rsync -a . pi::module/notes",
                "rsync -a --exclude .git . pi:",
            ],
        ),
        refused(
            "@V",
            &[
                "rsync -a /tmp/x ./sub/",
                "rsync -a pi:backup/ .",
                "rsync -a /tmp/x sub/a:b",
                "cp /tmp/x.md topic:notes.md",
                "install /tmp/x.md topic:notes.md",
            ],
        ),
        refused(
            SHOP,
            &["rsync -a /tmp/x C:/Users/pat/.claude/projects/p/memory/"],
        ),
    ]);
}

#[test]
fn a_colon_in_a_cp_destination_is_a_file_here() {
    assert_eq!(
        at(VAULT, "cp /tmp/x.md topic:notes.md"),
        Decision::Deny(Kind::Vault)
    );
}

#[test]
fn a_dollar_quoted_newline_ends_a_command() {
    assert_eq!(
        at(SHOP, &format!("bash -c $'cd /tmp\\nrm {MEM}/x.md'")),
        Decision::Deny(Kind::Memory)
    );
}

#[test]
fn an_empty_vault_names_nothing() {
    let guard = Guard::new(
        Path::new("/home/pat"),
        Some(Path::new("")),
        &[Path::new("")],
        &[] as &[&Path],
    );
    let payload = call("Write", json!({ "file_path": "/home/pat/shop/a.md" }));
    assert_eq!(
        decide(&guard, &payload, |_| false, str::to_owned),
        Decision::Pass
    );
}

#[test]
fn a_write_under_an_open_path_passes_by_either_name() {
    // The vault is a link to `/Volumes/d/notes`, and the open path is named where the link leads.
    let guard = Guard::new(
        Path::new("/home/pat"),
        Some(Path::new(VAULT)),
        &[] as &[&Path],
        &[Path::new("/Volumes/d/notes/scratch")],
    );
    let through = |path: &str| match path.strip_prefix(VAULT) {
        Some(rest) => format!("/Volumes/d/notes{rest}"),
        None => path.to_string(),
    };
    let run = |tool: &str, input: Value| {
        let payload = json!({"tool_name": tool, "tool_input": input, "cwd": SHOP}).to_string();
        decide(&guard, &payload, |_| false, through)
    };
    let write = |path: &str| run("Write", json!({ "file_path": path }));
    assert_eq!(write("/home/pat/notes/scratch/a.md"), Decision::Pass);
    assert_eq!(write("/home/pat/notes/a.md"), Decision::Deny(Kind::Vault));
    let shell = |command: &str| run("Bash", json!({ "command": command }));
    assert_eq!(shell("rm /home/pat/notes/scratch/a.md"), Decision::Pass);
    assert_eq!(
        shell("rm /home/pat/notes/a.md"),
        Decision::Deny(Kind::Vault)
    );
}

#[test]
fn an_mv_or_ln_destination_is_judged_as_a_destination() {
    none(&[
        passes(
            SHOP,
            &[
                "mv report.pdf \"$(basename ~/notes/a.md .md).pdf\"",
                "mv -f report.pdf \"$(basename @V/a.md .md).pdf\"",
                "ln -s /tmp/report.pdf \"$(basename ~/notes/a.md .md).pdf\"",
                "mv report.pdf `basename @V/a.md`",
            ],
        ),
        refused(
            SHOP,
            &[
                "mv /tmp/a.md @V/a.md",
                "mv /tmp/a.md @V/",
                "mv @V/a.md /tmp/a.md",
                "mv $(ls @M/*.md) /tmp/",
                "mv -t /tmp $(ls @M/*.md)",
                "mv -t @V /tmp/a.md",
                "ln -s /tmp/a.md @V/a.md",
                "ln @V/a.md /tmp/a.md",
            ],
        ),
    ]);
}
