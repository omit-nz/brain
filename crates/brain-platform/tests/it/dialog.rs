use brain_platform::dialog::{
    Ask, Window, ask, can_ask, osascript_window, powershell_window, supported, terminal_prompt,
    typed, zenity_window,
};

const CONFIRM: Ask<'static> = Ask::Confirm {
    title: "Which folder",
    text: "Share Dana Fox's notes",
    yes: "Share them",
};
const SHOW: Ask<'static> = Ask::Show {
    title: "Your kit",
    text: "WORDS TO COPY DOWN",
    done: "Done",
};
const TYPE: Ask<'static> = Ask::Type {
    title: "Your code",
    text: "from the other computer",
    ok: "Continue",
};

fn words(ask: &Ask<'_>) -> [&'static str; 2] {
    match ask {
        Ask::Confirm { .. } => ["Which folder", "Dana"],
        Ask::Show { .. } => ["Your kit", "COPY DOWN"],
        Ask::Type { .. } => ["Your code", "other computer"],
    }
}

/// What another account's `ps` shows of a window is its script or its options: no word of it.
#[test]
fn the_words_of_a_window_are_in_no_file_and_no_argument() {
    let builders: [fn(&Ask<'_>) -> Window; 3] =
        [osascript_window, powershell_window, zenity_window];
    for build in builders {
        for asked in [&CONFIRM, &SHOW, &TYPE] {
            let window = build(asked);
            let stdin = String::from_utf8(window.stdin).unwrap();
            for word in words(asked) {
                assert!(stdin.contains(word), "{word} is not on standard input");
                assert!(!window.args.iter().any(|a| a.contains(word)), "{word}");
            }
        }
    }
}

/// `zenity` takes a button label only as an argument, so a label is fixed at build time: this
/// compiles only while the three labels are `&'static str`.
#[test]
fn the_one_word_of_a_window_on_argv_is_a_fixed_label() {
    fn label<'a>(ask: Ask<'a>) -> &'static str {
        match ask {
            Ask::Confirm { yes, .. } => yes,
            Ask::Show { done, .. } => done,
            Ask::Type { ok, .. } => ok,
        }
    }
    for asked in [CONFIRM, SHOW, TYPE] {
        let window = zenity_window(&asked);
        let label = label(asked);
        assert!(window.args.iter().any(|a| a.ends_with(label)), "{label}");
    }
}

#[test]
fn a_question_writes_no_file() {
    let window = osascript_window(&CONFIRM);
    assert_eq!(
        window.stdin,
        "Which folder\u{1f}Share Dana Fox's notes\u{1f}Share them".as_bytes()
    );
    assert_eq!(
        window.args.len(),
        2,
        "the script and nothing that names a file"
    );
    assert_eq!(window.args[0], "-e");
}

#[test]
fn a_word_cannot_split_the_words_of_a_window() {
    let window = osascript_window(&Ask::Confirm {
        title: "a\u{1f}b",
        text: "c",
        yes: "d",
    });
    assert_eq!(window.stdin, "a b\u{1f}c\u{1f}d".as_bytes());
}

/// The form turns each LF into the Windows line end, so one that is already there would double.
#[test]
fn a_windows_line_end_reaches_the_windows_form_as_one_newline() {
    let window = powershell_window(&Ask::Show {
        title: "title",
        text: "one\r\ntwo\nthree",
        done: "Done",
    });
    assert_eq!(
        window.stdin,
        "show\u{1f}title\u{1f}one\ntwo\nthree\u{1f}Done".as_bytes()
    );
}

/// Asked in a child of this test with no terminal: plain `cargo test` in a shell leaves the
/// test's own standard input and output on one, where the prompt would wait for a line.
#[test]
fn a_code_prompt_without_a_terminal_is_refused() {
    const CHILD: &str = "BRAIN_TEST_PROMPT_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let err = terminal_prompt(&TYPE).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::Unsupported);
        return;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "dialog::a_code_prompt_without_a_terminal_is_refused",
        ])
        .env(CHILD, "1")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && said.contains("1 passed"), "{said}");
}

#[test]
fn a_yes_or_no_and_a_line_are_asked_by_different_calls() {
    assert_eq!(
        ask(&TYPE).unwrap_err().kind(),
        std::io::ErrorKind::Unsupported
    );
    for other in [&CONFIRM, &SHOW] {
        assert_eq!(
            typed(other).unwrap_err().kind(),
            std::io::ErrorKind::InvalidInput
        );
    }
}

/// Sets `vars` for this test's process alone: nextest runs each test in its own.
fn set(vars: &[(&str, Option<&std::ffi::OsStr>)]) {
    for (var, value) in vars {
        // SAFETY: nothing else in this process reads or writes the environment.
        unsafe {
            match value {
                Some(value) => std::env::set_var(var, value),
                None => std::env::remove_var(var),
            }
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn can_ask_where_a_window_can_open() {
    assert!(supported() && can_ask());
}

#[cfg(target_os = "linux")]
#[test]
fn can_ask_where_a_window_can_open() {
    let tool = tempfile::NamedTempFile::new().unwrap();
    let display = std::ffi::OsStr::new(":99");
    set(&[
        ("BRAIN_TEST_DIALOG", None),
        ("BRAIN_ZENITY", Some(tool.path().as_os_str())),
        ("DISPLAY", None),
        ("WAYLAND_DISPLAY", None),
    ]);
    assert!(!supported() && !can_ask(), "no desktop session");
    for var in ["DISPLAY", "WAYLAND_DISPLAY"] {
        set(&[(var, Some(display))]);
        assert!(supported() && can_ask(), "{var}");
        set(&[(var, None)]);
    }
    set(&[
        ("DISPLAY", Some(display)),
        ("BRAIN_ZENITY", Some("/nonexistent/zenity".as_ref())),
    ]);
    assert!(!supported(), "no zenity");
}

#[cfg(windows)]
#[test]
fn can_ask_where_a_window_can_open() {
    let tool = tempfile::NamedTempFile::new().unwrap();
    set(&[
        ("BRAIN_TEST_DIALOG", None),
        ("BRAIN_POWERSHELL", Some(tool.path().as_os_str())),
    ]);
    assert!(supported() && can_ask());
    set(&[("BRAIN_POWERSHELL", Some(r"C:\nonexistent.exe".as_ref()))]);
    assert!(!supported() && !can_ask(), "no PowerShell");
}

/// The real script reads back what was written to it, two lines and quotes included.
#[cfg(target_os = "macos")]
#[test]
fn the_words_read_from_standard_input_arrive_as_they_were_written() {
    let window = osascript_window(&Ask::Confirm {
        title: "title",
        text: "two\nlines \"quoted\" \u{e9}",
        yes: "last",
    });
    let (reads, _) = window.args[1].split_once("set shown to").unwrap();
    let script = format!("{reads}return (item 2 of parts) & \"|\" & (item 3 of parts)");
    assert_eq!(
        piped(&window.program, &["-e".into(), script], &window.stdin),
        "two\nlines \"quoted\" \u{e9}|last\n"
    );
}

/// The real script with the form built and filled but never shown, so a mistake in it fails here
/// and no window opens.
#[cfg(windows)]
#[test]
fn the_form_builds_and_reads_its_words() {
    let window = powershell_window(&Ask::Type {
        title: "title",
        text: "caf\u{e9} \"quoted\"",
        ok: "Continue",
    });
    let shown = "if($f.ShowDialog() -ne 'OK'){exit 10};";
    let script = window.args[4].replace(shown, "$line.Text=$w[2];");
    assert_ne!(script, window.args[4]);
    let mut args = window.args.clone();
    args[4] = script;
    assert_eq!(
        piped(&window.program, &args, &window.stdin),
        "caf\u{e9} \"quoted\""
    );
}

#[cfg(any(target_os = "macos", windows))]
fn piped(program: &std::path::Path, args: &[String], stdin: &[u8]) -> String {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[cfg(unix)]
mod stubbed {
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use brain_platform::dialog::{Answer, ask, run, typed};

    use super::{SHOW, TYPE, set};

    fn stub(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("stub");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// A stand-in in the window's place that notes its arguments and standard input.
    #[cfg(debug_assertions)]
    fn stand_in(dir: &Path, then: &str) {
        let path = stub(
            dir,
            &format!(
                "printf '%s' \"$*\" > '{0}/args'\ncat > '{0}/stdin'\n{then}",
                dir.display()
            ),
        );
        set(&[("BRAIN_TEST_DIALOG", Some(path.as_os_str()))]);
    }

    #[cfg(debug_assertions)]
    #[test]
    fn words_to_copy_reach_a_stand_in_on_standard_input_alone() {
        let dir = tempfile::tempdir().unwrap();
        stand_in(dir.path(), "exit 0");
        assert_eq!(ask(&SHOW).unwrap(), Answer::Yes);
        let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
        assert_eq!(read("args"), "");
        assert_eq!(read("stdin"), "Your kit\u{1f}WORDS TO COPY DOWN\u{1f}Done");
    }

    #[cfg(debug_assertions)]
    #[test]
    fn a_typed_line_is_what_the_stand_in_prints() {
        let dir = tempfile::tempdir().unwrap();
        stand_in(dir.path(), "echo 'abc def'");
        assert_eq!(typed(&TYPE).unwrap().unwrap().as_str(), "abc def");
        stand_in(dir.path(), "exit 1");
        assert!(typed(&TYPE).unwrap().is_none());
        stand_in(dir.path(), "exit 0");
        assert!(typed(&TYPE).unwrap().is_none(), "nothing typed");
        stand_in(dir.path(), "exit 3");
        assert!(typed(&TYPE).is_err());
    }

    /// The real window's answers, with a stub as `zenity` on a desktop.
    #[cfg(all(target_os = "linux", debug_assertions))]
    #[test]
    fn zenity_says_yes_only_by_printing_the_yes_button() {
        use super::CONFIRM;
        let dir = tempfile::tempdir().unwrap();
        let zenity = |body: &str| {
            let path = stub(dir.path(), &format!("cat >/dev/null\n{body}"));
            set(&[
                ("BRAIN_TEST_DIALOG", None),
                ("BRAIN_ZENITY", Some(path.as_os_str())),
                ("DISPLAY", Some(":99".as_ref())),
            ]);
        };
        zenity("echo 'Share them'; exit $ZENITY_EXTRA");
        assert_eq!(ask(&CONFIRM).unwrap(), Answer::Yes);
        // Enter, a close and the give-up.
        for body in ["exit 0", "exit $ZENITY_ESC", "exit $ZENITY_TIMEOUT"] {
            zenity(body);
            assert_eq!(ask(&CONFIRM).unwrap(), Answer::No, "{body}");
        }
        // What a failure exits with, whatever it says, or nothing.
        for body in ["exit 1", "echo 'kein Bildschirm' >&2; exit 1"] {
            zenity(body);
            assert!(ask(&CONFIRM).is_err(), "{body}");
            assert!(typed(&TYPE).is_err(), "{body}");
        }
        zenity("printf 'Your code\\n\\nType your answer under this line:\\nabc123\\n'");
        assert_eq!(typed(&TYPE).unwrap().unwrap().as_str(), "abc123");
    }

    fn answer(body: &str, stubbed: bool) -> std::io::Result<Answer> {
        let dir = tempfile::tempdir().unwrap();
        run(&stub(dir.path(), body), &[], stubbed)
    }

    #[test]
    fn a_program_run_for_its_status_is_told_the_zenity_statuses_too() {
        let told = r#"[ "$ZENITY_OK $ZENITY_CANCEL $ZENITY_ESC $ZENITY_EXTRA $ZENITY_TIMEOUT" = "0 10 10 11 5" ]"#;
        assert_eq!(answer(told, false).unwrap(), Answer::Yes);
    }

    #[test]
    fn a_yes_exit_is_yes() {
        assert_eq!(answer("exit 0", false).unwrap(), Answer::Yes);
    }

    #[test]
    fn a_no_exit_is_no() {
        assert_eq!(
            answer("echo '(-128)' >&2; exit 1", false).unwrap(),
            Answer::No
        );
        assert_eq!(answer("exit 1", true).unwrap(), Answer::No);
    }

    #[test]
    fn a_bare_exit_one_is_an_error_for_a_real_program() {
        assert!(answer("exit 1", false).is_err());
    }

    #[test]
    fn any_other_failure_is_an_error() {
        let err = answer("echo boom >&2; exit 2", true).unwrap_err();
        assert!(err.to_string().contains("boom"), "{err}");
    }

    #[test]
    fn a_missing_program_is_an_error() {
        assert!(run(Path::new("/nonexistent/program"), &[], true).is_err());
    }

    #[test]
    fn the_text_is_passed_as_arguments_never_spliced() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("got");
        let program = stub(
            dir.path(),
            &format!("printf '%s' \"$2\" > '{}'", out.display()),
        );
        let text = "x\" & do shell script \"touch pwned\" & \"";
        run(&program, &["t".into(), text.into(), "y".into()], true).unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap(), text);
        assert!(!dir.path().join("pwned").exists());
        assert!(!std::path::Path::new("pwned").exists());
    }
}

/// The interfaces the sync tasks call.
mod frozen {
    use std::io;

    use brain_platform::dialog::{
        Ask, Window, osascript_window, powershell_window, terminal_prompt, typed, zenity_window,
    };
    use zeroize::Zeroizing;

    type Typed = io::Result<Option<Zeroizing<String>>>;

    #[test]
    fn a_window_that_shows_or_takes_words_keeps_its_signatures() {
        let _: fn(&Ask<'_>) -> Typed = typed;
        let _: fn(&Ask<'_>) -> Typed = terminal_prompt;
        let _: fn(&Ask<'_>) -> Window = osascript_window;
        let _: fn(&Ask<'_>) -> Window = powershell_window;
        let _: fn(&Ask<'_>) -> Window = zenity_window;
    }
}
