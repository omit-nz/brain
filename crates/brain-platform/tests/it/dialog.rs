#[cfg(not(target_os = "macos"))]
use brain_platform::dialog::ask;
use brain_platform::dialog::{Ask, can_ask, osascript_args, osascript_file_args, supported};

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

/// Every word of every window arrives as `argv`, and a list's things are numbered, one to a
/// line however they were spelled, so what comes back names them.
#[test]
fn every_windows_words_arrive_as_arguments_and_a_lists_things_are_numbered() {
    let items = [
        "Dana".to_string(),
        "two\nlines\u{7}".to_string(),
        "Dana".to_string(),
    ];
    let pick = osascript_args(&Ask::Pick {
        title: "t",
        text: "x",
        yes: "y",
        items: &items,
    });
    assert_eq!(
        pick[2..],
        ["t", "x", "y", "1. Dana", "2. two lines ", "3. Dana"]
    );
    let offer = osascript_args(&Ask::Offer {
        title: "t",
        text: "x",
        yes: "y",
        copy: "a notice",
    });
    assert_eq!(offer[2..], ["t", "x", "y", "a notice"]);
    let image = osascript_args(&Ask::Image {
        title: "t",
        text: "x",
        image: std::path::Path::new("/tmp/code.svg"),
    });
    assert_eq!(image[2..], ["t", "x", "/tmp/code.svg"]);
    for args in [pick, offer, image] {
        assert_eq!(args[0], "-e");
        assert!(args[1].starts_with("use ") || args[1].starts_with("on run argv"));
        assert!(!args[1].contains("a notice") && !args[1].contains("Dana"));
    }
}

/// What another account's `ps` shows of a window is the script and a path: no word of the window.
#[test]
fn no_word_of_a_window_is_an_argument_of_osascript() {
    let items = ["Dana Fox".to_string(), "Chat \u{202e}Eve".to_string()];
    let asked = osascript_args(&Ask::Pick {
        title: "Which chats",
        text: "Keep these out",
        yes: "Keep out",
        items: &items,
    });
    let args = osascript_file_args(&asked[1], std::path::Path::new("/tmp/words"));
    assert_eq!(args[0], "-e");
    assert_eq!(args[2], "/tmp/words");
    assert_eq!(args.len(), 3);
    for word in ["Dana", "Eve", "Which chats", "Keep these out"] {
        assert!(!args.iter().any(|a| a.contains(word)), "{word}");
    }
}

/// The arguments osascript is run with, and the file the words wait in until the window is gone.
#[cfg(unix)]
#[test]
fn the_words_wait_in_a_file_only_their_owner_reads() {
    use brain_platform::dialog::words_to_file;
    use std::os::unix::fs::PermissionsExt;
    let items = ["Dana Fox".to_string()];
    let asked = osascript_args(&Ask::Pick {
        title: "Which chats",
        text: "Keep these out",
        yes: "Keep out",
        items: &items,
    });
    let (args, file) = words_to_file(asked).unwrap();
    assert_eq!(args.len(), 3);
    assert!(!args.iter().any(|a| a.contains("Dana")));
    assert_eq!(args[2], file.path().to_string_lossy());
    let on_disk = std::fs::read_to_string(file.path()).unwrap();
    assert_eq!(
        on_disk,
        "Which chats\u{1f}Keep these out\u{1f}Keep out\u{1f}1. Dana Fox"
    );
    let mode = std::fs::metadata(file.path()).unwrap().permissions().mode();
    assert_eq!(mode & 0o077, 0);
    let path = file.path().to_path_buf();
    drop(file);
    assert!(!path.exists());
}

/// The wrapped script hands the words back as they were written, a text of two lines included.
#[cfg(target_os = "macos")]
#[test]
fn the_words_read_from_the_file_arrive_as_they_were_written() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("words");
    std::fs::write(&file, "title\u{1f}two\nlines \"quoted\"\u{1f}\u{1f}last").unwrap();
    let script = "on run argv\n    return (count of argv as text) & \"|\" & (item 2 of argv) & \"|\" & (item 4 of argv)\nend run";
    let out = std::process::Command::new("/usr/bin/osascript")
        .args(osascript_file_args(script, &file))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim_end_matches('\n'),
        "4|two\nlines \"quoted\"|last"
    );
}

/// The picture window's script loads AppKit, under which `read` of a `POSIX file` fails, so the
/// words are read the way that works in both.
#[cfg(target_os = "macos")]
#[test]
fn the_words_are_read_from_the_file_in_a_script_that_loads_appkit() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("words");
    std::fs::write(&file, "title\u{1f}two\nlines\u{1f}last").unwrap();
    let script = "use framework \"AppKit\"\nuse scripting additions\n\non run argv\n    return (item 2 of argv) & \"|\" & (item 3 of argv)\nend run";
    let out = std::process::Command::new("/usr/bin/osascript")
        .args(osascript_file_args(script, &file))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim_end_matches('\n'),
        "two\nlines|last"
    );
}

/// A script that does not compile never opens, so each is compiled here, which runs nothing.
#[cfg(target_os = "macos")]
#[test]
fn every_window_script_compiles() {
    use brain_platform::dialog::reading_words_from_file;
    let items = ["one".to_string()];
    let path = std::path::Path::new("/nonexistent.svg");
    let all = [
        Ask::Confirm {
            title: "t",
            text: "x",
            yes: "y",
        },
        Ask::Pick {
            title: "t",
            text: "x",
            yes: "y",
            items: &items,
        },
        Ask::Offer {
            title: "t",
            text: "x",
            yes: "y",
            copy: "c",
        },
        Ask::Image {
            title: "t",
            text: "x",
            image: path,
        },
    ];
    let dir = tempfile::tempdir().unwrap();
    for ask in all {
        let script = osascript_args(&ask).remove(1);
        assert!(script.contains("on run argv"), "{script}");
        // As a window runs it: behind the handler that reads the words from a file.
        for script in [script.clone(), reading_words_from_file(&script)] {
            let out = std::process::Command::new("/usr/bin/osacompile")
                .arg("-o")
                .arg(dir.path().join("window.scpt"))
                .args(["-e", &script])
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{script}\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}

#[test]
fn a_window_is_supported_on_macos_only() {
    assert_eq!(supported(), cfg!(target_os = "macos"));
}

#[cfg(unix)]
mod stubbed {
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use brain_platform::dialog::{Ask, Window, spawn};

    fn stub(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("stub");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    const CONFIRM: Ask<'static> = Ask::Confirm {
        title: "t",
        text: "x",
        yes: "y",
    };

    /// What a confirming window whose program is `body` answers: a yes or a no.
    fn answer(body: &str, stubbed: bool) -> std::io::Result<bool> {
        let dir = tempfile::tempdir().unwrap();
        let mut window = spawn(&stub(dir.path(), body), &[], stubbed, &CONFIRM)?;
        Ok(answered(&mut *window)?.is_some())
    }

    #[test]
    fn a_yes_exit_is_yes() {
        assert!(answer("exit 0", false).unwrap());
    }

    #[test]
    fn a_no_exit_is_no() {
        assert!(!answer("echo '(-128)' >&2; exit 1", false).unwrap());
        assert!(!answer("exit 1", true).unwrap());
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
        let missing = Path::new("/nonexistent/program");
        assert!(spawn(missing, &[], true, &CONFIRM).is_err());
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
        let args = ["t".into(), text.into(), "y".into()];
        answered(&mut *spawn(&program, &args, true, &CONFIRM).unwrap()).unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap(), text);
        assert!(!dir.path().join("pwned").exists());
        assert!(!std::path::Path::new("pwned").exists());
    }

    /// What a stub window over three things answers, once it has.
    fn picked(body: &str, listed: bool) -> std::io::Result<Option<Vec<usize>>> {
        let dir = tempfile::tempdir().unwrap();
        let items = ["a", "b", "c"].map(String::from);
        let ask = match listed {
            true => Ask::Pick {
                title: "t",
                text: "x",
                yes: "y",
                items: &items,
            },
            false => Ask::Confirm {
                title: "t",
                text: "x",
                yes: "y",
            },
        };
        let mut window = spawn(&stub(dir.path(), body), &[], true, &ask)?;
        answered(&mut *window)
    }

    fn answered(window: &mut dyn Window) -> std::io::Result<Option<Vec<usize>>> {
        for _ in 0..1000 {
            if let Some(answer) = window.answer() {
                return answer;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the window never answered");
    }

    #[test]
    fn an_open_window_answers_what_was_ticked_and_a_no() {
        assert_eq!(
            picked("printf '1. a\\n3. c\\n'", true).unwrap(),
            Some(vec![0, 2])
        );
        assert_eq!(picked("echo", true).unwrap(), Some(vec![]));
        assert_eq!(picked("exit 1", true).unwrap(), None);
        // A button's name is not a ticked thing.
        assert_eq!(
            picked("echo 'button returned:y'", false).unwrap(),
            Some(vec![])
        );
        let err = picked("echo boom >&2; exit 2", false).unwrap_err();
        assert!(err.to_string().contains("boom"), "{err}");
    }

    /// An answer brain cannot read is no answer: never nothing ticked.
    #[test]
    fn a_list_answer_brain_cannot_read_is_an_error() {
        for body in ["echo 'a'", "echo '0. a'", "echo '4. d'", "echo '1 a'"] {
            assert!(picked(body, true).is_err(), "{body}");
        }
    }

    #[test]
    fn a_window_does_not_wait_for_its_answer_and_dropping_it_closes_it() {
        let dir = tempfile::tempdir().unwrap();
        let answered_anyway = dir.path().join("late");
        let started = dir.path().join("started");
        let program = stub(
            dir.path(),
            &format!(
                "touch '{}'; sleep 1; touch '{}'",
                started.display(),
                answered_anyway.display()
            ),
        );
        let ask = Ask::Confirm {
            title: "t",
            text: "x",
            yes: "y",
        };
        let mut window = spawn(&program, &[], true, &ask).unwrap();
        assert!(window.answer().is_none());
        while !started.exists() {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        drop(window);
        std::thread::sleep(std::time::Duration::from_millis(1500));
        assert!(!answered_anyway.exists(), "the window stayed open");
    }

    /// `run` waits for a program that answers by exit status, as a window that is open does.
    #[test]
    fn a_program_run_to_the_end_answers_by_its_exit() {
        use brain_platform::dialog::{Answer, run};
        let dir = tempfile::tempdir().unwrap();
        let answer = |body: &str, stubbed| run(&stub(dir.path(), body), &[], stubbed);
        assert_eq!(answer("exit 0", false).unwrap(), Answer::Yes);
        assert_eq!(
            answer("echo '(-128)' >&2; exit 1", false).unwrap(),
            Answer::No
        );
        assert_eq!(answer("exit 1", true).unwrap(), Answer::No);
        assert!(answer("exit 1", false).is_err());
        let err = answer("echo boom >&2; exit 2", true).unwrap_err();
        assert!(err.to_string().contains("boom"), "{err}");
        assert!(run(Path::new("/nonexistent/program"), &[], true).is_err());
    }
}
