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
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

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

    /// Run by `a_window_reads_nothing_and_prints_nowhere`: answers a window that copies what it
    /// reads to `BRAIN_TEST_GOT` and prints.
    #[test]
    #[ignore]
    fn window_child() {
        let got = std::env::var("BRAIN_TEST_GOT").unwrap();
        let stub = ["-c", r#"cat > "$0"; echo printed-by-the-window"#, &got].map(String::from);
        run(Path::new("/bin/sh"), &stub, true).unwrap();
    }

    #[test]
    fn a_window_reads_nothing_and_prints_nowhere() {
        let dir = tempfile::tempdir().unwrap();
        let got = dir.path().join("got");
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "dialog::stubbed::window_child",
                "--exact",
                "--ignored",
                "--nocapture",
            ])
            .env("BRAIN_TEST_GOT", &got)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"typed\n").unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(std::fs::read_to_string(&got).unwrap(), "");
        let printed = String::from_utf8(out.stdout).unwrap();
        assert!(!printed.contains("printed-by-the-window"), "{printed}");
    }
}
