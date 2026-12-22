use brain_platform::dialog::{Ask, ask, can_ask, osascript_args, osascript_command, supported};

#[test]
fn the_script_does_not_depend_on_the_text() {
    let a = osascript_args(&Ask::Confirm {
        title: "one",
        text: "first text",
        yes: "Share",
    })
    .unwrap();
    let b = osascript_args(&Ask::Confirm {
        title: "two\" & do shell script \"x",
        text: "second",
        yes: "Go",
    })
    .unwrap();
    assert_eq!(a[0], "-e");
    assert_eq!(a[1], b[1], "nothing a caller passes reaches the script");
    assert_eq!(a[a.len() - 3..], ["one", "first text", "Share"]);
    assert_eq!(
        b[b.len() - 3..],
        ["two\" & do shell script \"x", "second", "Go"]
    );
}

/// What another account's `ps` shows of a window is the script and a path: no word of the window.
#[test]
fn no_word_of_a_window_is_an_argument_of_osascript() {
    let (args, words) = osascript_command(&Ask::Confirm {
        title: "Which folder",
        text: "Share Dana Fox's notes",
        yes: "Share them\u{1f}now",
    })
    .unwrap();
    for word in ["Which folder", "Dana", "Share them"] {
        assert!(!args.iter().any(|a| a.contains(word)), "{word}");
    }
    assert_eq!(args[2], words.path().to_string_lossy());
    assert_eq!(
        std::fs::read_to_string(words.path()).unwrap(),
        "Which folder\u{1f}Share Dana Fox's notes\u{1f}Share them now"
    );
}

/// The wrapped script hands the words back as they were written, a text of two lines included.
#[cfg(target_os = "macos")]
#[test]
fn the_words_read_from_the_file_arrive_as_they_were_written() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("words");
    std::fs::write(
        &file,
        "title\u{1f}two\nlines \"quoted\" \u{e9}\u{1f}\u{1f}last",
    )
    .unwrap();
    let script = "on run argv\n    return (count of argv as text) & \"|\" & (item 2 of argv) & \"|\" & (item 4 of argv)\nend run";
    let out = std::process::Command::new("/usr/bin/osascript")
        .args(brain_platform::dialog::osascript_file_args(script, &file))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim_end_matches('\n'),
        "4|two\nlines \"quoted\" \u{e9}|last"
    );
}

/// The recovery kit and a code are never written to a file or put in an argument, and the file
/// builder is all `ask` has, so `ask` takes neither of them: they go to a window that reads them on
/// standard input (`osascript_window`).
#[test]
fn a_window_of_words_is_refused_not_given_a_file() {
    let show = Ask::Show {
        title: "Your kit",
        text: "WORDS TO COPY DOWN",
        done: "Done",
    };
    let take = Ask::Type {
        title: "Your code",
        text: "type it",
        ok: "Continue",
    };
    let carry = Ask::Copy {
        title: "Your invite",
        text: "send it",
        value: "brain1-secret",
        done: "Done",
    };
    for window in [&show, &take, &carry] {
        let err = ask(window).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::Unsupported);
        let err = osascript_command(window).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::Unsupported);
    }
}

/// The file builder has no script for a window of words, and says so rather than panicking, so no
/// caller can reach a panic through it.
#[test]
fn the_file_builder_has_no_args_for_a_window_of_words() {
    let show = Ask::Show {
        title: "Your kit",
        text: "WORDS TO COPY DOWN",
        done: "Done",
    };
    let take = Ask::Type {
        title: "Your code",
        text: "type it",
        ok: "Continue",
    };
    assert_eq!(osascript_args(&show), None);
    assert_eq!(osascript_args(&take), None);
}

/// A stand-in program is given the window's words as arguments, so a window of words is refused
/// before it can reach one. The variable is set for this test's process alone: nextest runs each
/// test in its own.
#[cfg(debug_assertions)]
#[test]
fn a_window_of_words_is_refused_before_a_stand_in_gets_its_arguments() {
    // SAFETY: nothing else in this process reads or writes the environment.
    unsafe { std::env::set_var("BRAIN_TEST_DIALOG", "/usr/bin/true") };
    let err = ask(&Ask::Show {
        title: "Your kit",
        text: "WORDS TO COPY DOWN",
        done: "Done",
    })
    .unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::Unsupported);
}

#[test]
fn a_window_is_supported_on_macos_only() {
    assert_eq!(supported(), cfg!(target_os = "macos"));
}

#[test]
fn with_no_stand_in_there_is_something_to_ask_only_where_windows_open() {
    assert_eq!(can_ask(), cfg!(target_os = "macos"));
}

#[cfg(not(target_os = "macos"))]
#[test]
fn outside_macos_a_window_is_unsupported() {
    let err = ask(&Ask::Confirm {
        title: "t",
        text: "x",
        yes: "y",
    })
    .unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::Unsupported);
}

#[cfg(unix)]
mod stubbed {
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use brain_platform::dialog::{Answer, run};

    fn stub(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("stub");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn answer(body: &str, stubbed: bool) -> std::io::Result<Answer> {
        let dir = tempfile::tempdir().unwrap();
        run(&stub(dir.path(), body), &[], stubbed)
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

mod frozen {
    use std::io;

    use brain_platform::dialog::{
        Ask, Window, osascript_window, powershell_window, terminal_prompt, typed, zenity_window,
    };
    use zeroize::Zeroizing;

    type Typed = io::Result<Option<Zeroizing<String>>>;

    #[test]
    fn a_window_that_shows_or_takes_words_keeps_its_signatures() {
        let _ = Ask::Show {
            title: "t",
            text: "words to copy down",
            done: "Done",
        };
        let _ = Ask::Type {
            title: "t",
            text: "type the code",
            ok: "Continue",
        };
        let _: fn(&Ask<'_>) -> Typed = typed;
        let _: fn(&Ask<'_>) -> Typed = terminal_prompt;
        let _: fn(&Ask<'_>) -> Window = osascript_window;
        let _: fn(&Ask<'_>) -> Window = powershell_window;
        let _: fn(&Ask<'_>) -> Window = zenity_window;
    }

    #[test]
    fn a_built_window_names_its_program_arguments_and_the_words_it_reads() {
        let window = Window {
            program: "p".into(),
            args: vec!["a".to_string()],
            stdin: b"words".to_vec(),
        };
        assert_eq!(window.stdin, b"words");
    }
}

/// Words that must reach a window and no argument of its process: a teammate's name, a code and
/// a line of the recovery kit.
mod words {
    use brain_platform::dialog::{
        Ask, Window, built, osascript_clear, osascript_window, powershell_clear, powershell_window,
        zenity_window,
    };

    const TITLE: &str = "Join Dana Fox's team";
    const TEXT: &str = "Type the code 4817-2290 that Dana sent you\nKIT WORD ORBIT";

    fn asks(title: &'static str, text: &'static str) -> [Ask<'static>; 4] {
        [
            Ask::Confirm {
                title,
                text,
                yes: "Join",
            },
            Ask::Show {
                title,
                text,
                done: "Done",
            },
            Ask::Type {
                title,
                text,
                ok: "Continue",
            },
            Ask::Copy {
                title,
                text,
                value: text,
                done: "Done",
            },
        ]
    }

    type Build = fn(&Ask<'_>) -> Window;

    /// Each backend's window as it is built for the same three questions.
    fn backends() -> Vec<(&'static str, Build)> {
        vec![
            ("osascript", osascript_window),
            ("powershell", powershell_window),
            ("zenity", zenity_window),
        ]
    }

    fn contains(haystack: &[u8], needle: &str) -> bool {
        haystack
            .windows(needle.len())
            .any(|w| w == needle.as_bytes())
    }

    const CARRIED: Ask<'static> = Ask::Copy {
        title: "Your invite",
        text: "Send this",
        value: "brain1-abc-def",
        done: "Done",
    };

    /// A `displayDialog` window's words cannot be selected, so a value to carry to another
    /// computer sits in a field and has a button. The script runs against a stand-in `app` and a
    /// pasteboard of this test's own, so no window opens and the clipboard is not touched. Another
    /// process reads it back: the value pastes, and clipboard managers are told to leave it.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_copy_button_puts_a_concealed_value_on_the_clipboard_and_done_does_not() {
        use std::io::Write;
        use std::process::{Command, Stdio};

        const GENERAL: &str = "$.NSPasteboard.generalPasteboard";
        for (pressed, copied) in [("Copy", true), ("Done", false)] {
            let window = osascript_window(&CARRIED);
            let name = format!("brain-test-{}-{pressed}", std::process::id());
            let board = format!("$.NSPasteboard.pasteboardWithName('{name}')");
            assert!(window.args[3].contains(GENERAL), "{}", window.args[3]);
            assert!(
                window.args[3].contains(
                    "prepareForNewContentsWithOptions($.NSPasteboardContentsCurrentHostOnly)"
                ),
                "the value stays on this computer: {}",
                window.args[3]
            );
            let script = window.args[3].replace(GENERAL, &board).replace(
                "Application.currentApplication()",
                &format!(
                    "({{displayDialog: function (t, o) {{ console.log('field:' + o.defaultAnswer); \
                     return {{buttonReturned: '{pressed}'}}; }}}})"
                ),
            );
            let mut child = Command::new(&window.program)
                .args(&window.args[..3])
                .arg(script)
                .stdin(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(&window.stdin)
                .unwrap();
            let out = child.wait_with_output().unwrap();
            let said = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "{said}");
            assert!(said.contains("field:brain1-abc-def"), "{said}");

            let read = format!(
                "ObjC.import('AppKit'); const b = {board}; \
                 const s = b.stringForType($.NSPasteboardTypeString); \
                 const t = ObjC.deepUnwrap(b.types) || []; b.releaseGlobally; \
                 (s.isNil() ? '' : s.js) + '|' + t.includes('org.nspasteboard.ConcealedType')"
            );
            let out = Command::new(&window.program)
                .args(["-l", "JavaScript", "-e", &read])
                .output()
                .unwrap();
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim_end(),
                if copied {
                    "brain1-abc-def|true"
                } else {
                    "|false"
                },
                "{pressed}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    /// The clearer runs against a pasteboard of this test's own, its wait taken out. What was
    /// copied since the invite is left alone.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_clipboard_is_emptied_after_90_seconds_if_it_still_holds_the_value() {
        use std::io::Write;
        use std::process::{Command, Stdio};

        const GENERAL: &str = "$.NSPasteboard.generalPasteboard";
        const AGAIN: &str = "board.clearContents; \
             board.setStringForType(w[3], $.NSPasteboardTypeString)";
        let cases = [
            ("brain1-abc-def", "delay(0)", ""),
            ("something else", "delay(0)", "something else"),
            ("brain1-abc-def", AGAIN, "brain1-abc-def"),
        ];
        for (case, (held, meanwhile, left)) in cases.into_iter().enumerate() {
            let clear = osascript_clear(&CARRIED).unwrap();
            let name = format!("brain-test-{}-clear-{case}", std::process::id());
            let board = format!("$.NSPasteboard.pasteboardWithName('{name}')");
            let script = &clear.args[3];
            // Without these the test waits, or empties the real clipboard.
            assert!(script.contains(GENERAL), "{script}");
            assert!(script.contains("delay(90)"), "{script}");
            let script = script
                .replace(GENERAL, &board)
                .replace("delay(90)", meanwhile);
            let run = |script: String| {
                let out = Command::new(&clear.program)
                    .args(["-l", "JavaScript", "-e", &script])
                    .output()
                    .unwrap();
                assert!(out.status.success(), "{out:?}");
                String::from_utf8_lossy(&out.stdout).trim_end().to_string()
            };
            run(format!(
                "ObjC.import('AppKit'); const b = {board}; b.clearContents; \
                 b.setStringForType('{held}', $.NSPasteboardTypeString); ''"
            ));

            let mut child = Command::new(&clear.program)
                .args(&clear.args[..3])
                .arg(script)
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(&clear.stdin).unwrap();
            assert!(child.wait().unwrap().success());

            let after = run(format!(
                "ObjC.import('AppKit'); const b = {board}; \
                 const s = b.stringForType($.NSPasteboardTypeString); b.releaseGlobally; \
                 s.isNil() ? '' : s.js"
            ));
            assert_eq!(after, left, "{held}");
        }
    }

    #[test]
    fn the_windows_clearer_empties_only_what_still_holds_the_value() {
        let clear = powershell_clear(&CARRIED).unwrap();
        let script = decoded(clear.args.last().unwrap());
        for part in [
            "Start-Sleep -Seconds 90",
            "($now -eq $copies -or $now -eq 0) -and [Windows.Forms.Clipboard]::GetText() -ceq $w[3]",
            "catch { $count = { 0 } }",
            "[Windows.Forms.Clipboard]::Clear()",
        ] {
            assert!(script.contains(part), "{part}: {script}");
        }
        assert!(!script.contains("brain1-abc-def"), "{script}");
    }

    /// Runs the clearer itself, on a CI runner only: it takes the clipboard.
    #[cfg(windows)]
    #[test]
    fn the_windows_clearer_empties_only_the_copied_value() {
        use std::io::Write;
        use std::process::{Command, Stdio};

        if std::env::var_os("CI").is_none() {
            return;
        }
        let clear = powershell_clear(&CARRIED).unwrap();
        const WAIT: &str = "Start-Sleep -Seconds 90";
        let script = decoded(clear.args.last().unwrap());
        assert!(script.contains(WAIT), "{script}");
        let run = |script: &str, stdin: &[u8]| {
            let mut child = Command::new(&clear.program)
                .args(["-NoProfile", "-NonInteractive", "-Sta", "-EncodedCommand"])
                .arg(encoded(script))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(stdin).unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success(), "{out:?}");
            String::from_utf8_lossy(&out.stdout).trim_end().to_string()
        };
        const AGAIN: &str = "[Windows.Forms.Clipboard]::SetText($w[3])";
        for (held, meanwhile, left) in [
            ("brain1-abc-def", "", ""),
            ("something else", "", "something else"),
            ("brain1-abc-def", AGAIN, "brain1-abc-def"),
        ] {
            run(&format!("Set-Clipboard -Value '{held}'"), b"");
            run(&script.replace(WAIT, meanwhile), &clear.stdin);
            assert_eq!(run("Get-Clipboard -Raw", b""), left, "{held}");
        }
    }

    #[test]
    fn only_a_window_with_a_copy_button_says_the_clipboard_is_cleared() {
        const SAID: &str = "cleared after 90 seconds";
        let mac = |ask| osascript_window(ask).args[3].clone();
        let windows = |ask| decoded(powershell_window(ask).args.last().unwrap());
        assert!(mac(&CARRIED).contains(SAID));
        assert!(windows(&CARRIED).contains(SAID));
        for ask in asks(TITLE, TEXT)
            .iter()
            .filter(|ask| !matches!(ask, Ask::Copy { .. }))
        {
            assert!(!mac(ask).contains(SAID));
            assert!(!windows(ask).contains(SAID));
        }
    }

    /// What `typed` opens on this system: the clearer is wired to a `Copy` where there is a button.
    #[test]
    fn a_screen_copy_is_followed_by_its_clearer() {
        let (_, after) = built(&CARRIED).unwrap();
        assert_eq!(after.is_some(), cfg!(any(target_os = "macos", windows)));
    }

    #[cfg(unix)]
    #[test]
    fn a_follower_that_cannot_start_leaves_the_answer_standing() {
        use brain_platform::dialog::open;

        let window = Window {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "exit 0".into()],
            stdin: Vec::new(),
        };
        let then = Window {
            program: "/no/such/program".into(),
            args: Vec::new(),
            stdin: Vec::new(),
        };
        let answer = open(window, Some(then), &CARRIED, false).unwrap();
        assert_eq!(answer.as_deref().map(String::as_str), Some("Done"));
    }

    /// The clearer is in a process group of its own, so ending brain's group leaves it.
    #[cfg(unix)]
    #[test]
    fn what_follows_a_window_is_in_its_own_process_group() {
        use brain_platform::dialog::open;

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("groups");
        let sh = |script: String| Window {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), script],
            stdin: Vec::new(),
        };
        let then = sh(format!(
            "echo $(ps -o pgid= -p $$) $(ps -o pgid= -p $PPID) > '{0}.new'; mv '{0}.new' '{0}'",
            file.display()
        ));
        open(sh("exit 0".into()), Some(then), &CARRIED, false).unwrap();

        let began = std::time::Instant::now();
        while !file.exists() {
            assert!(began.elapsed().as_secs() < 30, "never ran");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let said = std::fs::read_to_string(file).unwrap();
        let (own, caller) = said.trim().split_once(' ').unwrap();
        assert_ne!(own, caller);
    }

    /// A caller that reads brain's output to its end is not held by what follows a window. The
    /// test runs itself as that brain.
    #[test]
    fn what_follows_a_window_holds_no_pipe_of_brains() {
        use brain_platform::dialog::open;

        const AS_BRAIN: &str = "BRAIN_TEST_FOLLOWED";
        let sh = |unix: &str, windows: &str| {
            let (program, flag, script) = if cfg!(windows) {
                ("cmd", "/C", windows)
            } else {
                ("/bin/sh", "-c", unix)
            };
            Window {
                program: program.into(),
                args: vec![flag.into(), script.into()],
                stdin: Vec::new(),
            }
        };
        if std::env::var_os(AS_BRAIN).is_some() {
            let then = sh("exec sleep 30", "ping -n 30 127.0.0.1 >NUL");
            open(sh("exit 0", "exit 0"), Some(then), &CARRIED, false).unwrap();
            return;
        }
        // On Windows the pipes this test is read through would reach the sleeper past its `brain`.
        brain_platform::process::apart(&mut std::process::Command::new("unused"));
        let began = std::time::Instant::now();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "dialog::words::what_follows_a_window_holds_no_pipe_of_brains",
                "--exact",
                "--nocapture",
            ])
            .env(AS_BRAIN, "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(began.elapsed().as_secs() < 20, "held by what follows");
        // A filter that matches no test passes too.
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(said.contains("1 passed"), "{said}");
    }

    #[test]
    fn only_a_value_to_copy_is_cleared() {
        for ask in asks(TITLE, TEXT)
            .iter()
            .filter(|ask| !matches!(ask, Ask::Copy { .. }))
        {
            assert!(osascript_clear(ask).is_none());
            assert!(powershell_clear(ask).is_none());
        }
    }

    /// What follows a window runs once it says yes, with its own words, and not on a no.
    #[cfg(unix)]
    #[test]
    fn what_follows_a_window_runs_on_a_yes_only() {
        use brain_platform::dialog::open;

        let dir = tempfile::tempdir().unwrap();
        for (status, runs) in [(0, true), (3, false)] {
            let file = dir.path().join(status.to_string());
            let sh = |script: String| Window {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), script],
                stdin: b"words".to_vec(),
            };
            let then = sh(format!("cat > '{}'", file.display()));
            let window = sh(format!("exit {status}"));
            open(window, Some(then), &CARRIED, false).unwrap();

            let began = std::time::Instant::now();
            while runs && std::fs::read(&file).ok().as_deref() != Some(b"words") {
                assert!(began.elapsed().as_secs() < 30, "never ran");
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            if !runs {
                std::thread::sleep(std::time::Duration::from_millis(200));
                assert!(!file.exists());
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_copy_the_pasteboard_refuses_is_an_error() {
        use std::io::Write;
        use std::process::{Command, Stdio};

        const GENERAL: &str = "$.NSPasteboard.generalPasteboard";
        let window = osascript_window(&CARRIED);
        // Without it the replace does nothing, and the test writes the real clipboard.
        assert!(window.args[3].contains(GENERAL), "{}", window.args[3]);
        let script = window.args[3]
            .replace(
                GENERAL,
                "({prepareForNewContentsWithOptions: function () {}, \
                 setStringForType: function () { return false; }})",
            )
            .replace(
                "Application.currentApplication()",
                "({displayDialog: function () { return {buttonReturned: 'Copy'}; }})",
            );
        let mut child = Command::new(&window.program)
            .args(&window.args[..3])
            .arg(script)
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&window.stdin)
            .unwrap();
        let out = child.wait_with_output().unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{said}");
        assert!(said.contains("not copied"), "{said}");
    }

    /// Runs the form itself and presses Copy, on a CI runner only: it takes the clipboard. Another
    /// process reads it back, as whatever the person pastes into would.
    #[cfg(windows)]
    #[test]
    fn the_copy_button_keeps_the_value_out_of_history_and_the_cloud() {
        const READ: &str = r#"Add-Type -AssemblyName System.Windows.Forms
$out = [Windows.Forms.Clipboard]::GetText()
foreach ($n in 'ExcludeClipboardContentFromMonitorProcessing', 'CanIncludeInClipboardHistory', 'CanUploadToCloudClipboard') {
    $b = [Windows.Forms.Clipboard]::GetData($n).ToArray()
    $out += "|$n=$($b.Length -ge 4),$(($b | Measure-Object -Sum).Sum)"
}
[Console]::Out.Write($out)
"#;
        if std::env::var_os("CI").is_none() {
            return;
        }
        let out = press_copy(&CARRIED);
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{said}");

        let out = std::process::Command::new(&powershell_window(&CARRIED).program)
            .args(["-NoProfile", "-NonInteractive", "-Sta", "-EncodedCommand"])
            .arg(encoded(READ))
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "brain1-abc-def|ExcludeClipboardContentFromMonitorProcessing=True,0\
             |CanIncludeInClipboardHistory=True,0|CanUploadToCloudClipboard=True,0",
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// `SetText` throws on an empty value.
    #[cfg(windows)]
    #[test]
    fn a_copy_the_clipboard_refuses_is_an_error() {
        if std::env::var_os("CI").is_none() {
            return;
        }
        let out = press_copy(&Ask::Copy {
            title: "Your invite",
            text: "Send this",
            value: "",
            done: "Done",
        });
        let said = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{said}");
        assert!(said.contains("did not reach the clipboard"), "{said}");
    }

    #[cfg(windows)]
    fn press_copy(ask: &Ask<'_>) -> std::process::Output {
        use std::io::Write;
        use std::process::{Command, Stdio};

        const SHOW: &str = "if ($f.ShowDialog() -ne 'OK') { exit 3 }";
        let window = powershell_window(ask);
        let script = decoded(window.args.last().unwrap());
        assert!(script.contains(SHOW), "{script}");
        let script = script.replace(
            SHOW,
            &format!("$f.Add_Shown({{ $c.PerformClick() }})\n{SHOW}"),
        );
        let mut child = Command::new(&window.program)
            .args(["-NoProfile", "-NonInteractive", "-Sta", "-EncodedCommand"])
            .arg(encoded(&script))
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&window.stdin)
            .unwrap();
        child.wait_with_output().unwrap()
    }

    #[test]
    fn the_windows_form_offers_the_value_in_a_field_with_a_copy_button() {
        let script = decoded(powershell_window(&CARRIED).args.last().unwrap());
        for part in [
            "$e.ReadOnly = $true",
            "$e.Text = $w[3]",
            "[Windows.Forms.Clipboard]::SetDataObject($d, $true)",
            "catch { $script:failed = $true }",
            "if ($script:failed) { throw",
        ] {
            assert!(script.contains(part), "{part}: {script}");
        }
        let [_, show, ..] = asks(TITLE, TEXT);
        let kit = decoded(powershell_window(&show).args.last().unwrap());
        assert!(
            !kit.contains("Clipboard"),
            "the kit is never copied out: {kit}"
        );
    }

    /// A Return nobody aimed at a yes window must not say yes. `zenity`'s is run below.
    #[test]
    fn a_yes_window_defaults_to_not_now() {
        let [ask, ..] = asks(TITLE, TEXT);
        let mac = osascript_window(&ask);
        assert!(
            mac.args[3].contains("defaultButton: 'Not now'"),
            "{}",
            mac.args[3]
        );

        let windows = powershell_window(&ask);
        let script = decoded(windows.args.last().unwrap());
        let not_now = script
            .find("$f.AcceptButton = $no\n")
            .expect("Not now is the accept button");
        assert!(
            not_now > script.find("$f.AcceptButton = $ok\n").unwrap(),
            "{script}"
        );
        assert!(
            script.contains("$no.Select()"),
            "a focused button takes Enter: {script}"
        );
    }

    #[cfg(windows)]
    fn encoded(script: &str) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
        // A script may end in spaces, so whole groups of three need no padding.
        while !bytes.len().is_multiple_of(6) {
            bytes.extend([b' ', 0]);
        }
        let mut out = String::new();
        for c in bytes.chunks(3) {
            let n = u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]);
            out.extend([18, 12, 6, 0].map(|at| char::from(ALPHABET[(n >> at & 63) as usize])));
        }
        out
    }

    /// The script behind `-EncodedCommand`: base64 of UTF-16, little endian.
    fn decoded(coded: &str) -> String {
        const ALPHABET: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let (mut bytes, mut held, mut bits) = (Vec::new(), 0u32, 0);
        for c in coded.trim_end_matches('=').chars() {
            held = held << 6 | ALPHABET.find(c).expect("base64") as u32;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                bytes.push((held >> bits) as u8);
            }
        }
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| u16::from_le_bytes(b))
            .collect();
        String::from_utf16(&units).unwrap()
    }

    /// What another account's `ps` shows of a window is its program and fixed arguments: every
    /// word of the title and text goes to the process on standard input, and nothing names a file.
    #[test]
    fn the_words_of_a_window_are_in_no_file_and_no_argument() {
        for (name, build) in backends() {
            let other = asks("another title", "another text");
            for (ask, other) in asks(TITLE, TEXT).iter().zip(other.iter()) {
                let window = build(ask);
                for word in ["Dana", "4817-2290", "ORBIT", "Join Dana"] {
                    assert!(
                        !window.args.iter().any(|a| a.contains(word)),
                        "{name}: {word} is an argument"
                    );
                    assert!(
                        !window.program.to_string_lossy().contains(word),
                        "{name}: {word} names the program"
                    );
                    assert!(contains(&window.stdin, word), "{name}: {word} is not read");
                }
                // PowerShell's script is an encoded argument, where `contains` sees no word: that it
                // is the same for other words is what shows none of them is in it.
                assert_eq!(
                    window.args,
                    build(other).args,
                    "{name}: the arguments do not depend on the words"
                );
                for arg in &window.args {
                    assert!(
                        !std::path::Path::new(arg).is_file(),
                        "{name}: {arg} names a file"
                    );
                }
            }
        }
    }
}

/// The terminal prompt refuses when standard input or output is not a terminal, such as a tool
/// call's pipes, before it prints a word or reads a byte. The test runs itself again as a child
/// whose standard input and output are pipes, with a code waiting on standard input.
mod terminal {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};

    use brain_platform::dialog::{Ask, terminal_prompt};

    const CHILD: &str = "BRAIN_TEST_PROMPT_CHILD";
    const WAITING: &str = "4817-2290\n";

    #[test]
    fn a_code_prompt_without_a_terminal_is_refused() {
        if std::env::var_os(CHILD).is_some() {
            return refused_here();
        }
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "dialog::terminal::a_code_prompt_without_a_terminal_is_refused",
                "--exact",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(WAITING.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "{said}{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(said.contains("1 passed"), "the child ran no test: {said}");
        assert!(!said.contains("Join Dana"), "a word was printed: {said}");
    }

    fn refused_here() {
        for ask in [
            Ask::Type {
                title: "Join Dana's team",
                text: "Type the code",
                ok: "Continue",
            },
            Ask::Show {
                title: "Join Dana's team",
                text: "KIT WORD ORBIT",
                done: "Done",
            },
            Ask::Confirm {
                title: "Join Dana's team",
                text: "Join?",
                yes: "Join",
            },
        ] {
            let err = terminal_prompt(&ask).unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::Unsupported, "{err}");
        }
        let mut left = String::new();
        std::io::stdin().read_to_string(&mut left).unwrap();
        assert_eq!(left, WAITING, "the prompt read what was waiting");
    }
}

/// A stand-in in a window's place is told which question it is and given the words on standard
/// input, and answers on standard output.
#[cfg(all(unix, debug_assertions))]
mod stand_in {
    use std::os::unix::fs::PermissionsExt;

    use brain_platform::dialog::{Ask, typed};

    #[test]
    fn a_stand_in_reads_the_words_and_answers_on_standard_output() {
        let dir = tempfile::tempdir().unwrap();
        let got = dir.path().join("got");
        let program = dir.path().join("stub");
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\nprintf '%s|' \"$@\" > '{0}'\ncat >> '{0}'\nprintf '4817-2290\\n'\n",
                got.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: nothing else in this process reads or writes the environment.
        unsafe { std::env::set_var("BRAIN_TEST_DIALOG", &program) };
        let answer = typed(&Ask::Type {
            title: "Join Dana's team",
            text: "Type the code",
            ok: "Continue",
        })
        .unwrap()
        .unwrap();
        assert_eq!(answer.as_str(), "4817-2290");
        assert_eq!(
            std::fs::read_to_string(&got).unwrap(),
            "type|Join Dana's team\u{1f}Type the code\u{1f}Continue"
        );
    }

    #[test]
    fn a_stand_in_that_says_no_is_no_answer() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("stub");
        std::fs::write(&program, "#!/bin/sh\ncat > /dev/null\nexit 1\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: nothing else in this process reads or writes the environment.
        unsafe { std::env::set_var("BRAIN_TEST_DIALOG", &program) };
        let answer = typed(&Ask::Show {
            title: "Your kit",
            text: "KIT WORD ORBIT",
            done: "Done",
        })
        .unwrap();
        assert!(answer.is_none());
    }
}

/// The `zenity` window's script run against a stand-in `zenity` on `PATH`: the words reach it on
/// standard input, the line typed is the answer, and a cancel or a give-up is a no.
#[cfg(unix)]
mod zenity {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Command, Stdio};

    use brain_platform::dialog::{Ask, zenity_window};

    /// Runs the window with a `zenity` that keeps its arguments and input, and exits with
    /// `text_exit` from the text window and `entry_exit` from the entry, which prints a code.
    fn run(ask: &Ask<'_>, text_exit: i32, entry_exit: i32) -> (Option<i32>, String, String) {
        run_saying(ask, "shown", text_exit, entry_exit)
    }

    /// The text window prints `text_says`, as `zenity` prints the label of an extra button.
    fn run_saying(
        ask: &Ask<'_>,
        text_says: &str,
        text_exit: i32,
        entry_exit: i32,
    ) -> (Option<i32>, String, String) {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let zenity = dir.path().join("zenity");
        std::fs::write(
            &zenity,
            format!(
                "#!/bin/sh\nprintf '%s|' \"$@\" >> '{log}'\ncase \"$1\" in\n\
                 --text-info) cat >> '{log}'; echo '{text_says}'; exit {text_exit} ;;\n\
                 *) echo 4817-2290; exit {entry_exit} ;;\nesac\n",
                log = log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&zenity, std::fs::Permissions::from_mode(0o755)).unwrap();
        let window = zenity_window(ask);
        let mut child = Command::new(&window.program)
            .args(&window.args)
            .env("PATH", format!("{}:/usr/bin:/bin", dir.path().display()))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&window.stdin)
            .unwrap();
        let out = child.wait_with_output().unwrap();
        (
            out.status.code(),
            String::from_utf8(out.stdout).unwrap(),
            std::fs::read_to_string(&log).unwrap_or_default(),
        )
    }

    const TYPE: Ask<'static> = Ask::Type {
        title: "Join Dana's team",
        text: "Type the code Dana sent",
        ok: "Continue",
    };

    #[test]
    fn the_line_typed_is_the_answer_and_the_words_came_on_standard_input() {
        let (code, said, log) = run(&TYPE, 0, 0);
        assert_eq!(code, Some(0), "{log}");
        assert_eq!(said, "4817-2290\n", "only the entry's line is printed");
        assert!(
            log.contains("--ok-label=Continue|--cancel-label=Not now|Join Dana's team\n\nType the code Dana sent\n"),
            "{log}"
        );
        assert!(
            log.contains("--entry|--title=brain|--text=Type it here:|"),
            "{log}"
        );
    }

    #[test]
    fn a_cancel_or_a_give_up_is_a_no_and_a_failure_is_not() {
        for (text_exit, entry_exit, want) in
            [(1, 0, 3), (5, 0, 3), (0, 1, 3), (0, 5, 3), (255, 0, 2)]
        {
            let (code, _, log) = run(&TYPE, text_exit, entry_exit);
            assert_eq!(code, Some(want), "{text_exit} {entry_exit}: {log}");
        }
    }

    /// Enter presses OK in a text window, so OK is the no, and only the extra button, which
    /// prints its label and exits 1, is the yes.
    #[test]
    fn a_question_is_a_yes_only_from_its_own_button() {
        let ask = Ask::Confirm {
            title: "Join Dana's team",
            text: "Join?",
            yes: "Join",
        };
        for (says, exit, want) in [
            ("Join", 1, 0),
            ("", 0, 3),
            ("", 1, 3),
            ("", 5, 3),
            ("", 255, 2),
        ] {
            let (code, said, log) = run_saying(&ask, says, exit, 0);
            assert_eq!(code, Some(want), "{says:?} {exit}: {log}");
            assert_eq!(said, "", "the label is not the window's output");
            assert!(
                log.contains("|--ok-label=Not now|--cancel-label=Close|--extra-button=Join|"),
                "{log}"
            );
        }
    }

    #[test]
    fn words_to_copy_down_ask_for_a_tick_and_take_no_line() {
        let (code, said, log) = run(
            &Ask::Show {
                title: "Your kit",
                text: "orbit lamp",
                done: "Done",
            },
            0,
            0,
        );
        assert_eq!(code, Some(0));
        assert_eq!(said, "");
        assert!(
            log.contains("|--checkbox=I have copied them down|"),
            "{log}"
        );
        assert!(!log.contains("--entry"), "{log}");
    }

    /// The value is read from standard input by the window, and is no argument of `zenity`.
    #[test]
    fn a_value_to_copy_is_no_argument_of_zenity() {
        let (code, _, log) = run(
            &Ask::Copy {
                title: "Your invite",
                text: "Send this",
                value: "brain1-abc-def",
                done: "Done",
            },
            0,
            0,
        );
        assert_eq!(code, Some(0), "{log}");
        let (args, read) = log
            .split_once("Your invite\n")
            .expect("the words were read");
        assert!(!args.contains("brain1"), "{log}");
        assert!(read.contains("brain1-abc-def"), "{log}");
    }
}
