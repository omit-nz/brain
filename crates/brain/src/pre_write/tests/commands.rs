use super::*;

#[test]
fn a_stream_copied_by_number_leaves_no_word_behind() {
    none(&[
        refused(
            SHOP,
            &[
                "cp /tmp/new.md @M/x.md 2>&1",
                "install /tmp/new.md @M/x.md 2>&1",
                "rsync /tmp/new.md @M/x.md 2>&1",
                "cp /tmp/new.md @M/x.md >&2",
                "cp /tmp/new.md @M/x.md 2>&-",
                "echo x >& @M/x.md",
            ],
        ),
        passes(
            "@V",
            &["rm /tmp/a 2>&1", "rm /tmp/a >&2", "rm /tmp/a 2>&1-"],
        ),
    ]);
}

#[test]
fn a_command_inside_a_compound_one_is_judged() {
    none(&[refused(
        SHOP,
        &[
            "(rm @M/x.md)",
            "echo $(rm @M/x.md)",
            "echo \"$(rm @M/x.md)\"",
            "echo `rm @M/x.md`",
            "{ rm @M/x.md; }",
            "if true; then rm @M/x.md; fi",
            "if false; then ls; else rm @M/x.md; fi",
            "while true; do rm @M/x.md; done",
            "for f in @M/*.md; do rm \"$f\"; done",
            "! rm @M/x.md",
            "cp $(ls /tmp/*.md) @M/",
            "rm $(find @M -name x.md)",
            "cat <(rm @M/x.md)",
            "{ echo a; } > @M/x.md",
        ],
    )]);
    none(&[passes(
        SHOP,
        &[
            "(cd @M && ls); rm x.md",
            "echo $((1 + 2)) && ls @M",
            "n=$(ls @M | wc -l); touch /tmp/$n",
            "git commit -m \"$(cat <<'EOF'\nrm @M/x.md > @V/a\nEOF\n)\"",
            "E=; cat /tmp/a > $E",
        ],
    )]);
}

#[test]
fn a_shell_inside_the_command_is_read_like_the_command() {
    none(&[
        refused(
            SHOP,
            &[
                "bash -lc 'rm @M/x.md'",
                "sh -ec 'rm @M/x.md'",
                "zsh -ic 'rm @M/x.md'",
                "bash -o pipefail -c 'rm @M/x.md'",
                "bash <<'EOF'\nrm @M/x.md\nEOF",
                "sh -s <<EOF\nrm @M/x.md\nEOF",
                "bash <<< 'rm @M/x.md'",
                "eval \"rm @M/x.md\"",
                "cd @M && bash -c 'rm x.md'",
                "M=@M; bash -c \"rm $M/x.md\"",
                "bash -c 'rm \"$1\"' _ @M/x.md",
                "eval 'cd @M' && rm x.md",
            ],
        ),
        passes(
            SHOP,
            &[
                "bash script.sh <<EOF\nrm @M/x.md\nEOF",
                "bash -c 'cd @M' && rm x.md",
                "bash -lc 'cat @M/x.md'",
            ],
        ),
    ]);
}

#[test]
fn a_wrapper_a_version_and_a_cluster_of_flags_hide_nothing() {
    none(&[
        refused(
            SHOP,
            &[
                "sudo -u root rm @M/x.md",
                "nice -n 5 rm @M/x.md",
                "timeout 5 rm @M/x.md",
                "timeout -s KILL 5 rm @M/x.md",
                "stdbuf -o L rm @M/x.md",
                "stdbuf -oL rm @M/x.md",
                "env -u HOME A=1 rm @M/x.md",
                "python3.12 -c \"open('@M/x','w')\"",
                "sed -Ei s/a/b/ @M/x.md",
                "sed -ni p @M/x.md",
                "perl -0pi -e s/a/b/ @M/x.md",
            ],
        ),
        passes(
            SHOP,
            &[
                "command -v rm @M/x.md",
                "timeout 5 cat @M/x.md",
                "sed -n p @M/x.md",
                "sed -E s/i/o/ @M/x.md",
            ],
        ),
    ]);
}

#[test]
fn a_relative_path_is_judged_in_the_folder_it_is_in() {
    none(&[
        refused("/home/pat", &["rm notes/x.md", "echo x > ./notes/x.md"]),
        refused(
            SHOP,
            &[
                "cd ~/.claude/projects/p && rm memory/x.md",
                "pushd @M && rm x.md",
                "rm ../notes/x.md",
                "cd .. && rm notes/x.md",
            ],
        ),
        refused(
            "@V",
            &[
                "rm a.md",
                "echo x > a.md",
                "find -delete",
                "pushd /tmp; popd; rm a.md",
            ],
        ),
    ]);
}

#[test]
fn a_cd_leaves_a_kept_folder() {
    none(&[passes(
        "@V",
        &[
            "cd /tmp && touch out.txt",
            "cd .. && touch out.txt",
            "cd && touch out.txt",
            "pushd /tmp && rm x.md",
            "cd \"$JOB\" && touch out.txt",
            "(cd /tmp && rm x.md)",
            "sed -i 's/a/b/' /tmp/x.md",
            "truncate -s 0 /tmp/x",
            "find /tmp -name x.md -delete",
        ],
    )]);
}

#[test]
fn a_find_that_only_reads_passes() {
    none(&[
        passes(
            SHOP,
            &[
                "find @M -exec grep -l word {} +",
                "find @M -exec cat {} \\;",
                "find @M -exec cp {} /tmp \\;",
            ],
        ),
        refused(
            SHOP,
            &[
                "find @M -exec rm {} +",
                "find @M -exec sed -i s/a/b/ {} \\;",
                "find /tmp -exec cp {} @M/ \\;",
                "find @M -execdir rm {} \\;",
                "find @M -exec sh -c 'rm \"$1\"' _ {} \\;",
                "find @M -exec cat {} \\; -delete",
            ],
        ),
    ]);
}

#[test]
fn a_script_that_only_reads_passes() {
    none(&[
        passes(
            SHOP,
            &[
                "python3 -c \"import json; print(json.load(open('@M/x.json'))['a'])\"",
                "python3 -c 'print(open(\"@M/x.md\").read().count(\"w\"))'",
                "python3 -c \"import sys; sys.stdout.write(open('@M/x.md').read())\"",
                "python3 -c \"import sys; sys.stderr.write(open('@M/x.md').read())\"",
                "cat @M/x.md; python3 -c \"open('/tmp/o','w').write('1')\"",
            ],
        ),
        refused(
            SHOP,
            &[
                "python3 -c \"open('@M/x.md', mode='w')\"",
                "python3 -c \"open('@M/x.md', encoding='utf8', mode='a')\"",
                "node -e \"require('fs').openSync('@M/x.md','w')\"",
                "cd @M && python3 -c \"open('x.md','w')\"",
                "F=@M/x.md python3 -c \"import os; open(os.environ['F'],'w')\"",
                "F=@M/x.md; python3 - <<EOF\nopen('$F','w')\nEOF",
            ],
        ),
    ]);
}

#[test]
fn a_file_read_in_is_no_argument() {
    none(&[
        passes(
            SHOP,
            &["tee /tmp/copy.md < @M/MEMORY.md", "cp a /tmp/b < @M/x.md"],
        ),
        passes(
            "@M",
            &["tee /tmp/x <<EOF\nhello\nEOF", "tee /tmp/x <<< words"],
        ),
    ]);
}

#[test]
fn a_here_document_mark_in_words_swallows_no_line() {
    none(&[
        refused(
            SHOP,
            &[
                "echo \"starts with <<EOF\"\nrm @M/x.md",
                "echo '<<EOF'\nrm @M/x.md",
                "echo $((1<<4))\nrm @M/x.md",
                "((n = 1<<4))\nrm @M/x.md",
                "ls # <<EOF\nrm @M/x.md",
                "cat <<EOF; echo\nwords\nEOF\nrm @M/x.md",
            ],
        ),
        passes(
            SHOP,
            &["cat <<-'A' <<B\n\trm @M/x.md\n\tA\nrm @M/x.md\nB\nls"],
        ),
    ]);
}

#[test]
fn a_backslash_in_double_quotes_is_kept() {
    none(&[
        refused(
            SHOP,
            &[
                r#"rm "C:\Users\pat\.claude\projects\p\memory\x.md""#,
                "rm \"@M\\\n/x.md\"",
                "rm @M/\\\nx.md",
            ],
        ),
        passes(SHOP, &[r#"echo "a \" > @M/x.md""#]),
    ]);
}

#[test]
fn a_redirect_is_refused_even_for_brain() {
    none(&[refused(
        SHOP,
        &[
            "brain status > @M/MEMORY.md",
            "> @M/MEMORY.md",
            "sudo brain status >> @V/a.md",
        ],
    )]);
}

#[test]
fn every_other_way_to_write_is_refused() {
    none(&[
        refused(
            SHOP,
            &[
                "sudo rm @M/x.md",
                "echo x > ~/notes/a.md",
                "echo x >| @M/a",
                "echo x &> @M/a",
                "sed --in-place s/a/b/ @M/x.md",
                "rsync /tmp/a @M/a",
                "ln /tmp/a @M/a",
                "mkdir @M/sub",
                "touch @M/a",
                "truncate -s 0 @M/a",
                "cp -t @M /tmp/a",
            ],
        ),
        refused("@V", &["rm a.md"]),
        passes(
            SHOP,
            &[
                "rm /mnt/home/pat/notes/a",
                "rm /home/pat/notes/scratch/a",
                "ls @M # ; rm @M/x",
            ],
        ),
    ]);
    assert_eq!(
        write("/home/pat/shop/home/pat/notes/a", false),
        Decision::Pass
    );
}

#[test]
fn a_shell_write_into_the_folders_is_refused_in_every_form() {
    for command in [
        format!("echo x > {MEM}/MEMORY.md"),
        format!("echo x >> {MEM}/_index_a.md"),
        format!("cat > {MEM}/x.md <<'EOF'\nhello\nEOF"),
        "echo x > ~/.claude/projects/p/memory/x.md".to_string(),
        "echo x > $HOME/notes/x.md".to_string(),
        format!("printf x | tee {MEM}/x.md"),
        format!("sed -i 's/a/b/' {MEM}/x.md"),
        format!("rm {MEM}/x.md"),
        format!("mv {MEM}/x.md /tmp/x.md"),
        format!("cp /tmp/x.md {MEM}/x.md"),
        format!("cd {MEM} && rm x.md"),
        format!("M={MEM}; echo x > $M/x.md"),
        format!("bash -c 'echo x > {MEM}/x.md'"),
        format!("python3 - <<'EOF'\nopen('{MEM}/x.md','w').write('x')\nEOF"),
        format!("find {MEM} -name '*.md' -delete"),
        format!("dd if=/tmp/x of={MEM}/x.md"),
    ] {
        assert!(matches!(bash(&command), Decision::Deny(_)), "{command}");
    }
}

#[test]
fn a_variable_the_command_never_pointed_at_the_folders_is_no_write_there() {
    for command in [
        format!("cat {VAULT}/x.md; echo x > $JOB/out.txt"),
        format!("ls {MEM} && tee $OTHER/x.md"),
    ] {
        assert_eq!(bash(&command), Decision::Pass, "{command}");
    }
    assert!(matches!(
        bash(&format!("D={VAULT}/a; echo x > ${{D}}/x.md")),
        Decision::Deny(Kind::Vault)
    ));
}

#[test]
fn a_script_run_on_a_path_named_before_it_is_a_write_when_it_writes() {
    let write = format!(
        "F={VAULT}/a.md; python3 - \"$F\" <<'EOF'\nopen(__import__('sys').argv[1],'w').write('x')\nEOF"
    );
    assert!(matches!(bash(&write), Decision::Deny(Kind::Vault)));
    let read = format!("F={VAULT}/a.md; python3 -c \"print(open('$F').read())\"");
    assert_eq!(bash(&read), Decision::Pass);
}

#[test]
fn a_read_and_a_brain_command_pass() {
    for command in [
        format!("cat {MEM}/x.md"),
        format!("grep -rn word {MEM} 2>/dev/null"),
        format!("ls {MEM} | head -5"),
        format!("cat {MEM}/x.md > /tmp/copy.md"),
        format!("cp {MEM}/x.md /tmp/x.md"),
        format!("echo \"a > b\" && cat {VAULT}/x.md"),
        format!(
            "printf 'words' | brain memory add --type user --name pat --title T --description D --folder {MEM}"
        ),
        format!("brain add --text x && cat {VAULT}/x.md"),
        format!("cat <<'EOF' | brain memory add --folder {MEM}\nrm {MEM}/x.md\nEOF"),
        format!("python3 -c \"print(open('{MEM}/x.md').read())\""),
    ] {
        assert_eq!(bash(&command), Decision::Pass, "{command}");
    }
}
