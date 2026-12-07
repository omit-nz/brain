#[cfg(not(target_os = "macos"))]
use brain_platform::dialog::ask;
use brain_platform::dialog::{Ask, can_ask, osascript_args, supported};

#[test]
fn the_script_does_not_depend_on_the_text() {
    let a = osascript_args(&Ask::Confirm {
        title: "one",
        text: "first text",
        yes: "Share",
    });
    let b = osascript_args(&Ask::Confirm {
        title: "two\" & do shell script \"x",
        text: "second",
        yes: "Go",
    });
    assert_eq!(a[0], "-e");
    assert_eq!(a[1], b[1], "nothing a caller passes reaches the script");
    assert_eq!(a[a.len() - 3..], ["one", "first text", "Share"]);
    assert_eq!(
        b[b.len() - 3..],
        ["two\" & do shell script \"x", "second", "Go"]
    );
}

/// The words a guest typed reach the script as data on stdin: quotes, backslashes and a newline
/// come out of its parse as they went in, and the script itself holds none of them.
#[cfg(target_os = "macos")]
#[test]
fn a_windows_script_is_fixed() {
    use std::io::Write;
    use std::process::{Command, Stdio};

    use brain_platform::dialog::private_args;

    let args = private_args();
    assert_eq!(args[..3], ["-l", "JavaScript", "-e"]);
    let read = args[3].split("const app").next().unwrap();
    let name = "Ana \"Q\" \\ Example\nline two";
    let words = serde_json::json!({"title": "t", "text": name, "yes": "y"}).to_string();
    let mut child = Command::new("/usr/bin/osascript")
        .args([
            "-l",
            "JavaScript",
            "-e",
            &format!("{read}\nconsole.log(words.text);"),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(words.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(said.trim_end_matches('\n'), name, "{said}");
    assert!(!args.iter().any(|a| a.contains("Example")));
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

    use brain_platform::dialog::{Answer, run, run_with};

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

    #[test]
    fn a_windows_text_is_on_stdin_not_in_argv() {
        let dir = tempfile::tempdir().unwrap();
        let (args, input) = (dir.path().join("args"), dir.path().join("input"));
        let program = stub(
            dir.path(),
            &format!(
                "echo \"$@\" > '{}'; cat > '{}'",
                args.display(),
                input.display()
            ),
        );
        let name = "Ana Example";
        let words = format!(r#"{{"text":"{name}"}}"#);
        run_with(&program, &[], true, Some(words.as_bytes())).unwrap();
        assert_eq!(std::fs::read_to_string(&input).unwrap(), words);
        assert!(!std::fs::read_to_string(&args).unwrap().contains(name));
    }

    #[test]
    fn a_private_window_answers_by_exit_status() {
        let words = Some(&b"{}"[..]);
        let dir = tempfile::tempdir().unwrap();
        let program = |code: &str| stub(dir.path(), &format!("cat > /dev/null; {code}"));
        assert_eq!(
            run_with(&program("exit 0"), &[], true, words).unwrap(),
            Answer::Yes
        );
        assert_eq!(
            run_with(&program("exit 1"), &[], true, words).unwrap(),
            Answer::No
        );
        // A real program ends with 1 only when the person gave up, and says so.
        assert!(run_with(&program("exit 1"), &[], false, words).is_err());
        let err = run_with(&program("echo boom >&2; exit 2"), &[], true, words).unwrap_err();
        assert!(err.to_string().contains("boom"), "{err}");
    }

    #[test]
    fn a_stand_in_that_never_reads_stdin_is_not_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let program = stub(dir.path(), "exit 0");
        let big = vec![b'x'; 1 << 20];
        assert_eq!(
            run_with(&program, &[], true, Some(&big)).unwrap(),
            Answer::Yes
        );
    }
}
