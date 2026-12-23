//! `brain import guided`: the steps for each provider, a file not there yet said in one line, and
//! the import run for real on the exports in `tests/fixtures/exports`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use super::import::snapshot;
use super::{Home, built};

fn exports() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/exports")
}

/// `brain import guided` with `stdin` typed into it, then no more input.
fn guided(h: &Home, stdin: &str) -> Output {
    guided_bytes(h, stdin.as_bytes())
}

/// `guided` with bytes that need not be UTF-8.
fn guided_bytes(h: &Home, stdin: &[u8]) -> Output {
    let mut child = h
        .command()
        .args(["import", "guided"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A run that stops before it asks may be gone before it is written to.
    let _ = child.stdin.take().unwrap().write_all(stdin);
    child.wait_with_output().unwrap()
}

fn said(out: &Output) -> String {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout.clone()).unwrap()
}

/// The brain under test running `args`, as the person's shell takes it.
pub(super) fn this_brain(args: &str) -> String {
    as_typed(&built().display().to_string(), cfg!(windows), args)
}

/// `exe` running `args` as brain should print it, worked out apart from brain's own code: a
/// checkout may sit in a folder whose name a shell needs quoted.
fn as_typed(exe: &str, windows: bool, args: &str) -> String {
    if windows {
        let mut quoted = exe.to_string();
        for quote in ["'", "\u{2018}", "\u{2019}", "\u{201A}", "\u{201B}"] {
            quoted = quoted.replace(quote, &quote.repeat(2));
        }
        return format!("& '{quoted}' {args}");
    }
    let bare = |c: char| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '+');
    if exe.chars().all(bare) {
        format!("{exe} {args}")
    } else {
        format!("'{}' {args}", exe.replace('\'', "'\\''"))
    }
}

#[test]
fn a_checkout_in_any_folder_is_named_as_brain_names_it() {
    for (exe, windows, line) in [
        ("/src/brain", false, "/src/brain x"),
        ("/my src/brain", false, "'/my src/brain' x"),
        ("/Ann's/brain", false, r"'/Ann'\''s/brain' x"),
        (r"C:\my src\brain.exe", true, r"& 'C:\my src\brain.exe' x"),
        (r"C:\Ann's\brain.exe", true, r"& 'C:\Ann''s\brain.exe' x"),
    ] {
        assert_eq!(as_typed(exe, windows, "x"), line);
    }
}

fn run_again() -> String {
    this_brain("import guided")
}

#[test]
fn with_no_file_each_provider_is_not_yet_and_the_command_to_run_again_is_whole() {
    let h = Home::new();
    h.init();
    let said = said(&guided(&h, ""));
    for provider in ["ChatGPT", "Claude", "Gemini"] {
        assert!(said.contains(&format!("{provider}: not yet.")), "{said}");
    }
    assert_eq!(said.matches(": not yet.").count(), 3, "{said}");
    assert!(said.contains(&run_again()), "{said}");
    assert!(said.contains("docs/other-tools.md"), "{said}");
    assert!(!h.vault.path().join("ai-history").exists());
}

#[test]
fn chatgpt_memories_are_asked_for_on_their_own_screen_before_the_export() {
    let h = Home::new();
    h.init();
    let said = said(&guided(&h, ""));
    let memories = said
        .find("Settings, Personalization, Memory, Manage")
        .unwrap();
    let export = said.find("Settings, Data controls, Export data").unwrap();
    let claude = said.find("Settings, Privacy, Export data").unwrap();
    let gemini = said.find("Gemini Apps").unwrap();
    assert!(
        memories < export && export < claude && claude < gemini,
        "{said}"
    );
}

#[test]
fn each_providers_export_is_imported_and_a_second_run_writes_nothing() {
    let h = Home::new();
    h.init();
    let x = exports();
    let typed = [
        x.join("chatgpt-memories.txt"),
        x.join("chatgpt"),
        x.join("claude"),
        x.join("gemini-saved-info.txt"),
        x.join("gemini"),
    ]
    .iter()
    .map(|p| format!("{}\n", p.display()))
    .collect::<String>();

    let first = said(&guided(&h, &typed));
    for line in [
        "ChatGPT: 1 conversation read; 2 new",
        "Claude: 1 conversation read; 2 new",
        "Gemini: 1 conversation read; 2 new",
    ] {
        assert!(first.contains(line), "{line}: {first}");
    }
    assert!(!first.contains(": not yet"), "{first}");
    assert!(!first.contains(&run_again()), "{first}");
    let notes = snapshot(&h.vault.path().join("ai-history"));
    assert_eq!(notes.len(), 6, "{:?}", notes.keys());
    let memory = String::from_utf8(notes["chatgpt/chatgpt-memory.md"].clone()).unwrap();
    assert!(
        memory.contains("Grows ferns in a shady garden."),
        "{memory}"
    );

    let again = said(&guided(&h, &typed));
    assert_eq!(
        again.matches("0 new, 0 updated, 2 unchanged").count(),
        3,
        "{again}"
    );
    assert_eq!(snapshot(&h.vault.path().join("ai-history")), notes);
}

#[test]
fn skip_leaves_a_provider_out_of_what_is_still_to_come() {
    let h = Home::new();
    h.init();
    let said = said(&guided(&h, "skip\nskip\nskip\n"));
    for provider in ["ChatGPT", "Claude", "Gemini"] {
        assert!(said.contains(&format!("{provider}: left out.")), "{said}");
    }
    assert!(!said.contains(": not yet"), "{said}");
    assert!(!said.contains(&run_again()), "{said}");
}

#[test]
fn a_quoted_path_is_found_and_a_missing_one_is_not_yet() {
    let h = Home::new();
    h.init();
    let memories = exports().join("chatgpt-memories.txt");
    let gone = h.user.path().join("Downloads").join("export.zip");
    let typed = format!("\"{}\"\n'{}'\n", memories.display(), gone.display());
    let said = said(&guided(&h, &typed));
    assert!(
        said.contains("ChatGPT: 0 conversations read; 1 new"),
        "{said}"
    );
    assert!(
        said.contains(&format!(
            "ChatGPT: the export not yet; nothing is at {}.",
            gone.display()
        )),
        "{said}"
    );
    assert!(said.contains(&run_again()), "{said}");
}

/// A file dropped into a Unix terminal comes with its spaces behind backslashes.
#[cfg(unix)]
#[test]
fn a_path_dropped_into_a_terminal_is_found() {
    let h = Home::new();
    h.init();
    let dir = h.user.path().join("My Files");
    std::fs::create_dir_all(&dir).unwrap();
    let memories = dir.join("saved memories.txt");
    std::fs::copy(exports().join("chatgpt-memories.txt"), &memories).unwrap();
    let typed = format!("{}\n", memories.display().to_string().replace(' ', "\\ "));
    let said = said(&guided(&h, &typed));
    assert!(
        said.contains("ChatGPT: 0 conversations read; 1 new"),
        "{said}"
    );
}

/// Windows' Copy as path gives a quoted path with backslashes.
#[cfg(windows)]
#[test]
fn a_path_copied_in_windows_explorer_is_found() {
    let h = Home::new();
    h.init();
    let memories = exports().join("chatgpt-memories.txt");
    let typed = format!(
        "\"{}\"\n",
        memories.display().to_string().replace('/', "\\")
    );
    let said = said(&guided(&h, &typed));
    assert!(
        said.contains("ChatGPT: 0 conversations read; 1 new"),
        "{said}"
    );
}

#[test]
fn before_setup_it_says_to_set_up_and_asks_nothing() {
    let h = Home::new();
    let out = guided(&h, "");
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("brain is not set up yet"), "{err}");
    assert!(!String::from_utf8_lossy(&out.stdout).contains("step 1 of 2"));
}

/// A Windows console on an older code page sends bytes that are not UTF-8: read as near as they
/// can be, they name no file, which is not yet, never an error.
#[test]
fn a_line_that_is_not_utf8_is_not_yet() {
    let h = Home::new();
    h.init();
    let said = said(&guided_bytes(
        &h,
        b"C:\\Users\\Jos\xe9\\memories.txt\r\n\xff\xfe\n",
    ));
    assert!(said.contains("ChatGPT: not yet"), "{said}");
    assert!(said.contains(&run_again()), "{said}");
}

/// `~` is the home folder of whoever runs it.
#[test]
fn a_path_under_the_home_folder_is_found_by_tilde() {
    let h = Home::new();
    h.init();
    let downloads = h.user.path().join("Downloads");
    std::fs::create_dir_all(&downloads).unwrap();
    std::fs::copy(
        exports().join("chatgpt-memories.txt"),
        downloads.join("x.zip"),
    )
    .unwrap();
    let said = said(&guided(&h, "~/Downloads/x.zip\n"));
    assert!(
        said.contains("ChatGPT: 0 conversations read; 1 new"),
        "{said}"
    );
}

/// A memory file, then skip at the export: the memories come in and ChatGPT is left out, said as
/// every other skip says it.
#[test]
fn skip_at_the_export_after_a_memory_file_says_left_out() {
    let h = Home::new();
    h.init();
    let memories = exports().join("chatgpt-memories.txt");
    let said = said(&guided(&h, &format!("{}\nskip\n", memories.display())));
    assert!(
        said.contains("ChatGPT: 0 conversations read; 1 new"),
        "{said}"
    );
    assert!(said.contains("ChatGPT: left out."), "{said}");
    assert!(!said.contains("ChatGPT: the export not yet"), "{said}");
}

/// The second run, once the email came: what the first brought in is said to be in, never "not
/// yet", and nothing is left to run again for.
#[test]
fn a_second_run_says_what_is_already_in() {
    let h = Home::new();
    h.init();
    let x = exports();
    let first = format!(
        "{}\n\n{}\nskip\n",
        x.join("chatgpt-memories.txt").display(),
        x.join("claude").display()
    );
    let first = said(&guided(&h, &first));
    assert!(first.contains("ChatGPT: the export not yet."), "{first}");

    let waiting = said(&guided(&h, "\n\n\nskip\n"));
    assert!(
        waiting.contains("ChatGPT: the export not yet; the memories already in."),
        "{waiting}"
    );
    assert!(waiting.contains(&run_again()), "{waiting}");

    let typed = format!("\n{}\n\nskip\n", x.join("chatgpt").display());
    let second = said(&guided(&h, &typed));
    assert!(
        second.contains("ChatGPT: the memories already in."),
        "{second}"
    );
    assert!(second.contains("Claude: already in."), "{second}");
    assert!(
        second.contains("Already in brain: Enter keeps it"),
        "{second}"
    );
    assert!(!second.contains("not yet."), "{second}");
    assert!(!second.contains(&run_again()), "{second}");
}

/// Someone the provider remembers nothing about has an answer that is not "later", and still
/// brings in their conversations.
#[test]
fn none_at_the_memories_leaves_only_the_export_to_come() {
    let h = Home::new();
    h.init();
    let typed = format!(
        "none\n{}\nskip\nskip\n",
        exports().join("chatgpt").display()
    );
    let done = said(&guided(&h, &typed));
    assert!(
        done.contains("ChatGPT: 1 conversation read; 1 new"),
        "{done}"
    );
    assert!(!done.contains("not yet."), "{done}");
    assert!(!done.contains(&run_again()), "{done}");

    let h = Home::new();
    h.init();
    let waiting = said(&guided(&h, "none\n\nskip\nskip\n"));
    assert!(
        waiting.contains("ChatGPT: the export not yet."),
        "{waiting}"
    );
}

/// Notes that are written and only not indexed are in: the summary is not taken back.
#[test]
fn an_index_that_fails_after_the_notes_are_written_is_not_said_to_be_no_import() {
    let h = Home::new();
    h.init();
    // A folder where the index goes, so it cannot be opened.
    let index = h.home.path().join("data").join(brain_index::files::BRAIN);
    for end in ["", "-wal", "-shm"] {
        let mut name = index.as_os_str().to_owned();
        name.push(end);
        let _ = std::fs::remove_file(name);
    }
    std::fs::create_dir(&index).unwrap();
    let x = exports();
    let typed = format!(
        "{}\n{}\nskip\nskip\n",
        x.join("chatgpt-memories.txt").display(),
        x.join("chatgpt").display()
    );
    let said = said(&guided(&h, &typed));
    assert!(
        said.contains("ChatGPT: 1 conversation read; 2 new"),
        "{said}"
    );
    assert!(
        said.contains("ChatGPT: the notes are written, but not searchable until `brain index`"),
        "{said}"
    );
    assert!(!said.contains("not brought in"), "{said}");
    assert!(!said.contains(&run_again()), "{said}");
}

/// A terminal that quotes a dropped path as its shell does, an apostrophe in it.
#[cfg(unix)]
#[test]
fn a_dropped_path_with_an_apostrophe_is_found() {
    let h = Home::new();
    h.init();
    let dir = h.user.path().join("Ann's files");
    std::fs::create_dir_all(&dir).unwrap();
    let memories = dir.join("memories.txt");
    std::fs::copy(exports().join("chatgpt-memories.txt"), &memories).unwrap();
    let quoted = memories.display().to_string().replace('\'', r"'\''");
    let said = said(&guided(&h, &format!("'{quoted}'\n")));
    assert!(
        said.contains("ChatGPT: 0 conversations read; 1 new"),
        "{said}"
    );
}

/// Claude's memories may be in alone, from a file of their own or an export that held nothing
/// else. They are said to be in, and the conversations not yet.
#[test]
fn claude_memories_alone_are_in_and_the_conversations_are_not_yet() {
    let from_a_file = |h: &Home| {
        let notes = h.user.path().join("notes.txt");
        std::fs::write(&notes, "Grows ferns.").unwrap();
        let mut c = h.command();
        c.args(["import", "claude", "--memory"]).arg(notes);
        c.output().unwrap()
    };
    let from_an_export = |h: &Home| {
        let export = h.user.path().join("claude-export");
        std::fs::create_dir_all(&export).unwrap();
        let memories = exports().join("claude/memories.json");
        std::fs::copy(memories, export.join("memories.json")).unwrap();
        guided(h, &format!("skip\n{}\nskip\n", export.display()))
    };
    let ways: [&dyn Fn(&Home) -> Output; 2] = [&from_a_file, &from_an_export];
    for bring_in in ways {
        let h = Home::new();
        h.init();
        let first = said(&bring_in(&h));
        assert!(
            first.contains("Claude: 0 conversations read; 1 new"),
            "{first}"
        );
        let enter = said(&guided(&h, "skip\n\nskip\n"));
        assert!(
            enter.contains("The memories are already in brain, and no conversation is yet."),
            "{enter}"
        );
        assert!(
            enter.contains("Claude: the conversations not yet; the memories already in."),
            "{enter}"
        );
        assert!(!enter.contains("Already in brain:"), "{enter}");
        assert!(enter.contains(&run_again()), "{enter}");

        // Once a conversation is in, so is the export.
        let zip = exports().join("claude");
        said(&guided(&h, &format!("skip\n{}\nskip\n", zip.display())));
        let after = said(&guided(&h, "skip\n\nskip\n"));
        assert!(after.contains("Claude: already in."), "{after}");
        assert!(!after.contains(&run_again()), "{after}");
    }
}

/// Whichever of two files is the bad one, there is something left to run again for.
#[test]
fn one_bad_file_of_two_is_left_to_run_again_for() {
    let h = Home::new();
    h.init();
    let empty = h.user.path().join("empty.txt");
    std::fs::write(&empty, "").unwrap();
    let html = h.user.path().join("Takeout");
    std::fs::create_dir_all(&html).unwrap();
    std::fs::write(html.join("MyActivity.html"), "<html></html>").unwrap();
    let x = exports();
    for typed in [
        format!(
            "{}\n{}\nskip\nskip\n",
            empty.display(),
            x.join("chatgpt").display()
        ),
        format!(
            "skip\nskip\n{}\n{}\n",
            x.join("gemini-saved-info.txt").display(),
            html.display()
        ),
    ] {
        let said = said(&guided(&h, &typed));
        assert_eq!(said.matches("not brought in").count(), 1, "{said}");
        assert!(said.contains("; 1 new"), "{said}");
        assert!(!said.contains("not yet."), "{said}");
        assert!(said.contains(&run_again()), "{said}");
    }
}

/// One file that cannot be brought in is said, and neither hides what became of the other nor
/// keeps it out.
#[test]
fn a_bad_file_does_not_hide_or_keep_out_the_other() {
    let h = Home::new();
    h.init();
    let dir = h.user.path().join("Downloads");
    std::fs::create_dir_all(dir.join("Takeout")).unwrap();
    let empty = dir.join("empty.txt");
    std::fs::write(&empty, "").unwrap();
    std::fs::write(dir.join("Takeout/MyActivity.html"), "<html></html>").unwrap();
    let gone = dir.join("gone.zip");
    let typed = [
        empty.clone(),
        gone.clone(),
        PathBuf::from("skip"),
        exports().join("gemini-saved-info.txt"),
        dir.join("Takeout"),
    ]
    .iter()
    .map(|p| format!("{}\n", p.display()))
    .collect::<String>();
    let said = said(&guided(&h, &typed));
    for line in [
        format!("ChatGPT: not brought in: {} is empty", empty.display()),
        format!(
            "ChatGPT: the export not yet; nothing is at {}.",
            gone.display()
        ),
        "Gemini: 0 conversations read; 1 new".to_string(),
        "holds Gemini activity as HTML only".to_string(),
        run_again(),
    ] {
        assert!(said.contains(&line), "{line}: {said}");
    }
    assert_eq!(said.matches("not brought in").count(), 2, "{said}");
    let memory = h.vault.path().join("ai-history/gemini/gemini-memory.md");
    assert!(memory.is_file());
}

/// A folder among the notes is no conversation, whatever its name.
#[test]
fn a_folder_named_as_a_note_is_no_conversation() {
    let h = Home::new();
    h.init();
    std::fs::create_dir_all(h.vault.path().join("ai-history/gemini/old.md")).unwrap();
    let said = said(&guided(&h, "skip\nskip\n\n\n"));
    assert!(said.contains("Gemini: not yet."), "{said}");
    assert!(!said.contains("Already in brain"), "{said}");
}
