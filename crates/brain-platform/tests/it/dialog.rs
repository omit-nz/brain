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

/// A code and an invite are never written to a file or put in an argument, and the file
/// builder is all `ask` has, so `ask` takes neither of them: they go to a window that reads them on
/// standard input (`osascript_window`).
#[test]
fn a_window_of_words_is_refused_not_given_a_file() {
    let show = Ask::Show {
        title: "Your code",
        text: "4817 2290",
        done: "Done",
    };
    let take = Ask::Type {
        title: "Their code",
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
        title: "Your code",
        text: "4817 2290",
        done: "Done",
    };
    let take = Ask::Type {
        title: "Their code",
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
        title: "Your code",
        text: "4817 2290",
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
            text: "a code to read out",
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

    /// A label is the one word of a window that is an argument, since `zenity` takes it no other
    /// way. Its type keeps it a fixed word of brain's, never one built from a name.
    #[test]
    fn a_button_label_is_a_fixed_word() {
        fn label(ask: Ask<'_>) -> &'static str {
            match ask {
                Ask::Confirm { yes, .. } => yes,
                Ask::ConfirmYesDefault { no, .. } => no,
                Ask::Show { done, .. } | Ask::Copy { done, .. } => done,
                Ask::Type { ok, .. } => ok,
            }
        }
        let title = String::from("t");
        let ask = Ask::Confirm {
            title: &title,
            text: &title,
            yes: "Join",
        };
        assert_eq!(label(ask), "Join");
    }
}

/// What runs a form on a runner.
mod runner {
    use std::ffi::OsString;
    use std::io::{Read, Write};
    use std::process::{Command, Output, Stdio};
    use std::time::{Duration, Instant};

    /// Whether this is a CI runner, whose screen and clipboard nobody is using.
    #[cfg(windows)]
    pub fn on_a_runner() -> bool {
        is_runner(|name| std::env::var_os(name))
    }

    /// The same, from what `var` says each variable holds. Developer tools set `CI` on a desktop
    /// too.
    fn is_runner(var: impl Fn(&str) -> Option<OsString>) -> bool {
        var("GITHUB_ACTIONS").is_some()
    }

    /// Runs `command` with `input` on its standard input, and fails the test if it has not ended
    /// within `limit`.
    pub fn within(command: &mut Command, input: &[u8], limit: Duration) -> Output {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        fn read(mut pipe: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
            std::thread::spawn(move || {
                let mut said = Vec::new();
                pipe.read_to_end(&mut said).unwrap();
                said
            })
        }
        let stdout = read(child.stdout.take().unwrap());
        let stderr = read(child.stderr.take().unwrap());
        let end = Instant::now() + limit;
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= end {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("the window did not end within {limit:?}");
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        Output {
            status,
            stdout: stdout.join().unwrap(),
            stderr: stderr.join().unwrap(),
        }
    }

    #[test]
    fn a_developer_tool_that_sets_ci_is_no_runner() {
        let only = |set: &'static str| move |name: &str| (name == set).then(|| "true".into());
        assert!(!is_runner(only("CI")));
        assert!(is_runner(only("GITHUB_ACTIONS")));
    }

    #[cfg(unix)]
    #[test]
    #[should_panic(expected = "did not end within")]
    fn a_form_that_never_closes_fails_its_test() {
        within(
            Command::new("/bin/sleep").arg("20"),
            b"",
            Duration::from_secs(1),
        );
    }
}

/// Words that must reach a window and no argument of its process: a teammate's name, a code and
/// a word to say with it.
mod words {
    use brain_platform::dialog::{Ask, Window, osascript_window, powershell_window, zenity_window};

    #[cfg(windows)]
    use super::runner::{on_a_runner, within};

    const TITLE: &str = "Join Dana Fox's team";
    const TEXT: &str = "Type the code 4817-2290 that Dana sent you\nTHEN SAY ORBIT";

    fn asks(title: &'static str, text: &'static str) -> [Ask<'static>; 5] {
        [
            Ask::Confirm {
                title,
                text,
                yes: "Join",
            },
            Ask::ConfirmYesDefault {
                title,
                text,
                yes: "Keep on",
                no: "Keep off",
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

    /// Each backend's window as it is built for the same questions.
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
        if !on_a_runner() {
            return;
        }
        let out = run_form(&CARRIED, "$c.PerformClick()");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{said}");

        let out = powershell(&powershell_window(&CARRIED), READ, b"");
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
        if !on_a_runner() {
            return;
        }
        let out = run_form(
            &Ask::Copy {
                title: "Your invite",
                text: "Send this",
                value: "",
                done: "Done",
            },
            "$c.PerformClick()",
        );
        let said = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{said}");
        assert!(said.contains("did not reach the clipboard"), "{said}");
    }

    /// Runs the form itself once for each of `acts`, done as it comes up, and checks the exit
    /// status and what it printed.
    #[cfg(windows)]
    fn ends(ask: &Ask<'_>, acts: &[(&str, i32, &str)]) {
        if !on_a_runner() {
            return;
        }
        for &(act, code, printed) in acts {
            let out = run_form(ask, act);
            let said = String::from_utf8_lossy(&out.stderr);
            assert_eq!(out.status.code(), Some(code), "{act}: {said}");
            assert_eq!(String::from_utf8_lossy(&out.stdout), printed, "{act}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_confirm_form_is_a_yes_from_its_button_and_a_no_when_closed() {
        let [ask, ..] = asks(TITLE, TEXT);
        ends(
            &ask,
            &[
                ("$ok.PerformClick()", 0, ""),
                ("$no.PerformClick()", 3, ""),
                ("$f.Close()", 3, ""),
            ],
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_yes_default_form_is_a_yes_from_its_button_and_a_no_when_closed() {
        let [_, ask, ..] = asks(TITLE, TEXT);
        ends(
            &ask,
            &[
                ("$ok.PerformClick()", 0, ""),
                ("$no.PerformClick()", 3, ""),
                ("$f.Close()", 3, ""),
            ],
        );
    }

    /// Once it is up, the form has no accept button and nothing focused, so Return presses
    /// nothing.
    #[cfg(windows)]
    #[test]
    fn the_code_form_is_done_from_its_button_and_has_none_focused() {
        const FOCUS: &str = "[Console]::Out.Write(\"$($ok.Focused) $($null -ne $f.ActiveControl) \
                             $($null -ne $f.AcceptButton)\"); $f.Close()";
        let [_, _, ask, ..] = asks(TITLE, TEXT);
        ends(
            &ask,
            &[
                ("$ok.PerformClick()", 0, ""),
                ("$f.Close()", 3, ""),
                (FOCUS, 3, "False False False"),
            ],
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_typing_form_prints_the_line_typed_and_nothing_when_closed() {
        let [_, _, _, ask, _] = asks(TITLE, TEXT);
        ends(
            &ask,
            &[
                ("$e.Text = '4817-2290'; $ok.PerformClick()", 0, "4817-2290"),
                ("$e.Text = '4817-2290'; $f.Close()", 3, ""),
            ],
        );
    }

    /// Its Copy button is pressed by the clipboard tests above.
    #[cfg(windows)]
    #[test]
    fn the_copy_form_closed_is_a_no() {
        ends(&CARRIED, &[("$f.Close()", 3, "")]);
    }

    /// The script of `window`'s program run as the window runs it.
    #[cfg(windows)]
    fn powershell(window: &Window, script: &str, input: &[u8]) -> std::process::Output {
        within(
            std::process::Command::new(&window.program)
                .args(["-NoProfile", "-NonInteractive", "-Sta", "-EncodedCommand"])
                .arg(encoded(script))
                .env_remove("PSModulePath"),
            input,
            std::time::Duration::from_secs(45),
        )
    }

    /// The form of `ask` with `act` done as it comes up.
    #[cfg(windows)]
    fn run_form(ask: &Ask<'_>, act: &str) -> std::process::Output {
        const SHOW: &str = "if ($f.ShowDialog() -ne 'OK') { exit 3 }";
        let window = powershell_window(ask);
        let script = decoded(window.args.last().unwrap());
        assert!(script.contains(SHOW), "{script}");
        let script = script.replace(SHOW, &format!("$f.Add_Shown({{ {act} }})\n{SHOW}"));
        powershell(&window, &script, &window.stdin)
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
        let [_, _, show, ..] = asks(TITLE, TEXT);
        let read_out = decoded(powershell_window(&show).args.last().unwrap());
        assert!(
            !read_out.contains("Clipboard"),
            "a code to read out is never copied: {read_out}"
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
        assert!(
            script.contains("$f.AcceptButton = $no\n"),
            "Not now is the accept button: {script}"
        );
        assert!(!script.contains("$f.AcceptButton = $ok"), "{script}");
        assert!(
            script.contains("$no.Select()"),
            "a focused button takes Enter: {script}"
        );
    }

    /// A macOS window's script run against a stand-in `app`, whose `displayDialog` is `display`,
    /// so no window opens.
    #[cfg(target_os = "macos")]
    fn ended(window: &Window, display: &str) -> std::process::Output {
        use std::io::Write;
        use std::process::{Command, Stdio};

        const APP: &str = "Application.currentApplication()";
        // Without it the replace does nothing, and the test opens a real window.
        assert!(window.args[3].contains(APP), "{}", window.args[3]);
        let app = format!("({{displayDialog: function (t, o) {{ {display} }}}})");
        let mut child = Command::new(&window.program)
            .args(&window.args[..3])
            .arg(window.args[3].replace(APP, &app))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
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

    /// Exit 0 is a button pressed and 3 is no answer: not now, a close or a give-up. A window
    /// that could not open is neither.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_window_that_gives_up_is_a_no_and_one_that_cannot_open_is_an_error() {
        for ask in asks(TITLE, TEXT) {
            let window = osascript_window(&ask);
            for (display, want) in [
                (
                    "return {buttonReturned: 'x', textReturned: 'x', gaveUp: false};",
                    0,
                ),
                (
                    "return {buttonReturned: '', textReturned: '', gaveUp: true};",
                    3,
                ),
                (
                    "throw Object.assign(new Error('closed'), {errorNumber: -128});",
                    3,
                ),
                (
                    "throw Object.assign(new Error('no screen'), {errorNumber: -1713});",
                    1,
                ),
            ] {
                let out = ended(&window, display);
                assert_eq!(
                    out.status.code(),
                    Some(want),
                    "{display}: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
            }
        }
    }

    /// What Return and a close do in each macOS window, and how long it stays.
    #[cfg(target_os = "macos")]
    #[test]
    fn each_macos_window_has_its_default_button_and_its_give_up() {
        const SAY: &str = "console.log(JSON.stringify([o.buttons, o.defaultButton, \
                           o.cancelButton || null, o.givingUpAfter])); return {gaveUp: true};";
        let want = [
            r#"[["Not now","Join"],"Not now","Not now",300]"#,
            r#"[["Keep off","Keep on"],"Keep on","Keep off",300]"#,
            r#"[["Done"],null,null,900]"#,
            r#"[["Not now","Continue"],"Continue","Not now",300]"#,
            r#"[["Done","Copy"],"Copy",null,900]"#,
        ];
        for (ask, want) in asks(TITLE, TEXT).iter().zip(want) {
            let out = ended(&osascript_window(ask), SAY);
            assert_eq!(String::from_utf8_lossy(&out.stderr).trim_end(), want);
        }
    }

    /// The form's own timer and its close leave with 3, and a question or a line waits 300
    /// seconds where a code to read out and a value to copy stay 900. The form itself runs on Windows alone.
    #[test]
    fn each_windows_form_gives_up_as_a_no() {
        for (ask, seconds) in asks(TITLE, TEXT).iter().zip([300, 300, 900, 300, 900]) {
            let script = decoded(powershell_window(ask).args.last().unwrap());
            for part in [
                &format!("$giveUp = {seconds}\n"),
                "$t.Interval = [int]$giveUp * 1000",
                "$t.Add_Tick({ $t.Stop(); $f.DialogResult = 'Cancel'; $f.Close() })",
                "if ($f.ShowDialog() -ne 'OK') { exit 3 }",
                "$ErrorActionPreference = 'Stop'",
            ] {
                assert!(script.contains(part), "{part}: {script}");
            }
        }
    }

    /// A code to read out has no accept button, and its button is out of the tab order until the
    /// form is up, so it is not the one focused: a focused button takes Return.
    #[test]
    fn a_windows_code_to_read_out_takes_no_return() {
        let [_, _, ask, ..] = asks(TITLE, TEXT);
        let script = decoded(powershell_window(&ask).args.last().unwrap());
        assert!(!script.contains("$f.AcceptButton"), "{script}");
        assert!(!script.contains("Select()"), "{script}");
        let out = script.find("$ok.TabStop = $false\n").expect("no tab stop");
        let back = script
            .find("$f.Add_Shown({ $ok.TabStop = $true })\n")
            .expect("a tab stop once it is up");
        assert!(out < back, "{script}");
    }

    #[test]
    fn a_line_typed_in_a_windows_form_is_sent_with_return() {
        let [_, _, _, ask, _] = asks(TITLE, TEXT);
        let script = decoded(powershell_window(&ask).args.last().unwrap());
        assert!(script.contains("$f.AcceptButton = $ok\n"), "{script}");
    }

    /// The one question whose default is its yes: Return says it, and the other button is named
    /// by the words.
    #[test]
    fn a_windows_yes_default_form_takes_return_as_yes() {
        let [_, ask, ..] = asks(TITLE, TEXT);
        let script = decoded(powershell_window(&ask).args.last().unwrap());
        assert!(script.contains("$no.Text = $w[3]\n"), "{script}");
        assert!(script.contains("$f.AcceptButton = $ok\n"), "{script}");
        assert!(!script.contains("$f.AcceptButton = $no"), "{script}");
        assert!(script.contains("$ok.Select()"), "{script}");
    }

    /// A cmdlet is named `Verb-Noun` and is looked for in a module, so a form's script names none.
    #[test]
    fn a_windows_form_s_script_calls_no_cmdlet() {
        for ask in asks(TITLE, TEXT) {
            let script = decoded(powershell_window(&ask).args.last().unwrap());
            let cmdlet = script
                .split(|c: char| !c.is_ascii_alphabetic() && c != '-')
                .find(|word| !word.starts_with('-') && word.contains('-'));
            assert_eq!(cmdlet, None, "{script}");
        }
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

    /// The folder `PATH` or `SystemRoot` names is not where a window's program is taken from. The
    /// variables are set for this test's process alone: nextest runs each test in its own.
    #[test]
    fn a_window_s_program_is_not_named_by_the_environment() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("zenity"), "").unwrap();
        let [ask, ..] = asks(TITLE, TEXT);
        let windows = powershell_window(&ask).program;
        // SAFETY: nothing else in this process reads or writes the environment.
        unsafe {
            std::env::set_var("PATH", dir.path());
            std::env::set_var("SystemRoot", dir.path());
        }
        assert_eq!(powershell_window(&ask).program, windows);
        assert!(!windows.starts_with(dir.path()));
        #[cfg(windows)]
        assert!(windows.is_file(), "{}", windows.display());

        let zenity = std::path::PathBuf::from(&zenity_window(&ask).args[3]);
        assert_eq!(
            zenity.file_name().unwrap(),
            "zenity",
            "{}",
            zenity.display()
        );
        assert!(zenity.has_root(), "{}", zenity.display());
        assert!(!zenity.starts_with(dir.path()), "{}", zenity.display());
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
                    let path = std::path::Path::new(arg);
                    // `zenity` itself is one, where it is installed.
                    assert!(
                        !path.is_file() || path.file_name() == Some("zenity".as_ref()),
                        "{name}: {arg} names a file"
                    );
                }
            }
        }
    }
}

/// The terminal prompt refuses when standard input or output is not a terminal, such as a pipe,
/// before it prints a word or reads a byte. The test runs itself again as a child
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

    /// One side a terminal is not enough: a redirected input or a captured output is refused.
    #[cfg(unix)]
    #[test]
    fn a_prompt_with_a_terminal_on_one_side_only_is_refused() {
        use std::fs::File;

        use rustix::fs::{Mode, OFlags, open};
        use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};

        const ONE_SIDE: &str = "BRAIN_TEST_PROMPT_ONE_SIDE";
        if std::env::var_os(ONE_SIDE).is_some() {
            let ask = Ask::Confirm {
                title: "Join Dana's team",
                text: "Join?",
                yes: "Join",
            };
            let err = terminal_prompt(&ask).unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::Unsupported, "{err}");
            eprintln!("refused");
            return;
        }
        for input_is_the_terminal in [true, false] {
            let main = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
            grantpt(&main).unwrap();
            unlockpt(&main).unwrap();
            let name = ptsname(&main, Vec::new()).unwrap();
            let side = File::from(
                open(
                    name.as_c_str(),
                    OFlags::RDWR | OFlags::NOCTTY,
                    Mode::empty(),
                )
                .unwrap(),
            );
            // A line is waiting, so a prompt that did read would return and fail the child.
            rustix::io::write(&main, b"yes\n").unwrap();
            let (stdin, stdout) = match input_is_the_terminal {
                true => (Stdio::from(side.try_clone().unwrap()), Stdio::piped()),
                false => (Stdio::piped(), Stdio::from(side.try_clone().unwrap())),
            };
            let out = Command::new(std::env::current_exe().unwrap())
                .args([
                    "dialog::terminal::a_prompt_with_a_terminal_on_one_side_only_is_refused",
                    "--exact",
                    "--nocapture",
                ])
                .env(ONE_SIDE, "1")
                .stdin(stdin)
                .stdout(stdout)
                .stderr(Stdio::piped())
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stderr);
            assert!(
                out.status.success(),
                "{input_is_the_terminal}: {said}{}",
                String::from_utf8_lossy(&out.stdout)
            );
            assert!(said.contains("refused"), "the child ran no test: {said}");
            assert!(!String::from_utf8_lossy(&out.stdout).contains("Join Dana"));
        }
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
                text: "THEN SAY ORBIT",
                done: "Done",
            },
            Ask::Confirm {
                title: "Join Dana's team",
                text: "Join?",
                yes: "Join",
            },
            Ask::ConfirmYesDefault {
                title: "Join Dana's team",
                text: "Join?",
                yes: "Join",
                no: "Not yet",
            },
            Ask::Copy {
                title: "Join Dana's team",
                text: "Send this",
                value: "brain1-abc-def",
                done: "Done",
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
    fn a_stand_in_is_told_a_yes_default_question_and_its_other_button() {
        let dir = tempfile::tempdir().unwrap();
        let got = dir.path().join("got");
        let program = dir.path().join("stub");
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\nprintf '%s|' \"$@\" > '{0}'\ncat >> '{0}'\n",
                got.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: nothing else in this process reads or writes the environment.
        unsafe { std::env::set_var("BRAIN_TEST_DIALOG", &program) };
        let answer = typed(&Ask::ConfirmYesDefault {
            title: "Counts",
            text: "Keep them on?",
            yes: "Keep on",
            no: "Keep off",
        })
        .unwrap();
        assert_eq!(answer.unwrap().as_str(), "Keep on");
        assert_eq!(
            std::fs::read_to_string(&got).unwrap(),
            "confirm-yes|Counts\u{1f}Keep them on?\u{1f}Keep on\u{1f}Keep off"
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
            title: "Your code",
            text: "THEN SAY ORBIT",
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
    /// Each exit is a shell word, so it can be the status the script told `zenity` to use.
    fn run(ask: &Ask<'_>, text_exit: &str, entry_exit: &str) -> (Option<i32>, String, String) {
        run_saying(ask, "shown", text_exit, entry_exit)
    }

    /// The text window prints `text_says`, as `zenity` prints the label of an extra button.
    fn run_saying(
        ask: &Ask<'_>,
        text_says: &str,
        text_exit: &str,
        entry_exit: &str,
    ) -> (Option<i32>, String, String) {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let zenity = dir.path().join("zenity");
        std::fs::write(
            &zenity,
            format!(
                "#!/bin/sh\nenv | grep '^ZENITY_' | sort >> '{log}'\n\
                 printf '%s|' \"$@\" >> '{log}'\ncase \"$1\" in\n\
                 --text-info) cat >> '{log}'; echo '{text_says}'; exit {text_exit} ;;\n\
                 *) echo 4817-2290; exit {entry_exit} ;;\nesac\n",
                log = log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&zenity, std::fs::Permissions::from_mode(0o755)).unwrap();
        // A `zenity` first on `PATH` that is not the one the window names.
        let decoy = dir.path().join("decoy");
        std::fs::create_dir(&decoy).unwrap();
        std::fs::write(decoy.join("zenity"), "#!/bin/sh\nexit 99\n").unwrap();
        std::fs::set_permissions(decoy.join("zenity"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        let mut window = zenity_window(ask);
        // Without this the replace could miss, and a test run a real `zenity`.
        assert!(window.args[3].ends_with("/zenity"), "{:?}", window.args);
        window.args[3] = zenity.to_str().unwrap().to_string();
        let mut child = Command::new(&window.program)
            .args(&window.args)
            .env("PATH", format!("{}:/usr/bin:/bin", decoy.display()))
            // What the window must set for itself, whatever it inherits.
            .envs(
                ["OK", "CANCEL", "ESC", "EXTRA", "ERROR", "TIMEOUT"]
                    .map(|s| (format!("ZENITY_{s}"), "77")),
            )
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

    /// `0` and `1` are `zenity`'s own for a yes and an extra button, and its own for an error
    /// ends as 255.
    #[test]
    fn every_status_zenity_ends_with_is_the_window_s_own() {
        let (_, _, log) = run(&TYPE, "0", "0");
        assert!(
            log.starts_with(
                "ZENITY_CANCEL=10\nZENITY_ERROR=255\nZENITY_ESC=10\nZENITY_EXTRA=1\nZENITY_OK=0\nZENITY_TIMEOUT=5\n"
            ),
            "{log}"
        );
    }

    #[test]
    fn the_line_typed_is_the_answer_and_the_words_came_on_standard_input() {
        let (code, said, log) = run(&TYPE, "0", "0");
        assert_eq!(code, Some(0), "{log}");
        assert_eq!(said, "4817-2290\n", "only the entry's line is printed");
        assert!(
            log.contains("--ok-label=Continue|--cancel-label=Not now|Join Dana's team\n\nType the code Dana sent\n"),
            "{log}"
        );
        assert!(
            log.contains("--entry|--title=brain|--text=Type it here:|--timeout=300|"),
            "{log}"
        );
    }

    #[test]
    fn a_cancel_or_a_give_up_is_a_no_and_a_failure_is_not() {
        // `zenity` exits with what these name, and with 1 when it cannot open a display.
        let close = "${ZENITY_CANCEL:-1}";
        let escape = "${ZENITY_ESC:-1}";
        let give_up = "${ZENITY_TIMEOUT:-5}";
        for (text_exit, entry_exit, want) in [
            (close, "0", 3),
            (escape, "0", 3),
            (give_up, "0", 3),
            ("0", close, 3),
            ("0", give_up, 3),
            ("1", "0", 2),
            ("0", "1", 2),
            ("255", "0", 2),
        ] {
            let (code, _, log) = run(&TYPE, text_exit, entry_exit);
            assert_eq!(code, Some(want), "{text_exit} {entry_exit}: {log}");
            assert!(log.contains("|--timeout=300|"), "{log}");
        }
    }

    /// Return presses OK in a text window, so here OK is the yes.
    #[test]
    fn a_yes_default_question_has_its_yes_on_ok_and_a_close_is_a_no() {
        let ask = Ask::ConfirmYesDefault {
            title: "Counts",
            text: "Keep them on?",
            yes: "Keep on",
            no: "Keep off",
        };
        for (exit, want) in [
            ("0", 0),
            ("${ZENITY_CANCEL:-1}", 3),
            ("${ZENITY_ESC:-1}", 3),
            ("${ZENITY_TIMEOUT:-5}", 3),
            ("1", 2),
        ] {
            let (code, _, log) = run(&ask, exit, "0");
            assert_eq!(code, Some(want), "{exit}: {log}");
            assert!(
                log.contains("|--timeout=300|--ok-label=Keep on|--cancel-label=Keep off|Counts\n"),
                "{log}"
            );
            assert!(!log.contains("--entry"), "{log}");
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
            ("Join", "1", 0),
            ("", "0", 3),
            ("", "${ZENITY_CANCEL:-1}", 3),
            ("", "${ZENITY_TIMEOUT:-5}", 3),
            ("", "1", 2),
            ("", "255", 2),
        ] {
            let (code, said, log) = run_saying(&ask, says, exit, "0");
            assert_eq!(code, Some(want), "{says:?} {exit}: {log}");
            assert_eq!(said, "", "the label is not the window's output");
            assert!(log.contains("|--timeout=300|"), "{log}");
            assert!(
                log.contains("|--ok-label=Not now|--cancel-label=Close|--extra-button=Join|"),
                "{log}"
            );
        }
    }

    /// `zenity` has no window without a default button, so a code to read out has Not now as OK,
    /// as a yes or no does, and Return does not close it as done.
    #[test]
    fn a_code_to_read_out_is_done_only_from_its_own_button() {
        let ask = Ask::Show {
            title: "Your code",
            text: "orbit lamp",
            done: "Done",
        };
        for (says, exit, want) in [("Done", "1", 0), ("", "0", 3), ("", "1", 2)] {
            let (code, said, log) = run_saying(&ask, says, exit, "0");
            assert_eq!(code, Some(want), "{says:?} {exit}: {log}");
            assert_eq!(said, "");
            assert!(
                log.contains(
                    "|--timeout=900|--ok-label=Not now|--cancel-label=Close|--extra-button=Done|"
                ),
                "{log}"
            );
            assert!(!log.contains("--checkbox"), "{log}");
            assert!(!log.contains("--entry"), "{log}");
        }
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
            "0",
            "0",
        );
        assert_eq!(code, Some(0), "{log}");
        assert!(log.contains("|--timeout=900|"), "{log}");
        let (args, read) = log
            .split_once("Your invite\n")
            .expect("the words were read");
        assert!(!args.contains("brain1"), "{log}");
        assert!(read.contains("brain1-abc-def"), "{log}");
    }
}
