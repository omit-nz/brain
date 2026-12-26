//! `brain <name>`: a program in brain's data folder, run as one of brain's own commands.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use super::Home;

/// An extension that says what it was given and exits 7.
const ECHO: &str = r#"#!/bin/sh
echo "args: $*"
echo "notes: $BRAIN_NOTES"
echo "work: $BRAIN_WORK"
echo "me: $BRAIN_ME"
exit 7
"#;

/// Installs `script` where brain looks for the extension `name`.
pub(crate) fn install(h: &Home, name: &str, script: &str) -> PathBuf {
    let folder = h.home.path().join("data/plugins").join(name);
    let program = folder.join(format!("brain-{name}"));
    fs::create_dir_all(program.parent().unwrap()).unwrap();
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    program
}

/// An extension that is a script finds what it runs on the PATH brain gives it.
#[test]
fn what_an_extension_runs_is_not_looked_for_in_the_current_folder() {
    let h = Home::new();
    h.init();
    install(
        &h,
        "echo",
        "#!/bin/sh\necho \"windows: $NoDefaultCurrentDirectoryInExePath\"\nhelper\n",
    );
    let cloned = tempfile::tempdir().unwrap();
    let ran = cloned.path().join("ran");
    super::connect::script(
        &cloned.path().join("helper"),
        &format!(": > '{}'", ran.display()),
    );
    let out = h
        .brain()
        .current_dir(cloned.path())
        .env("PATH", ".")
        .args(["echo"])
        .output()
        .unwrap();
    assert!(!ran.exists());
    // What keeps `cmd.exe` out of the current folder on Windows.
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("windows: 1\n"), "{said}");
}

#[test]
fn an_installed_extension_gets_its_arguments_folders_and_name() {
    let h = Home::new();
    h.init();
    install(&h, "echo", ECHO);
    let out = h.brain().args(["echo", "a", "--b"]).output().unwrap();
    assert_eq!(out.status.code(), Some(7), "{out:?}");
    let said = String::from_utf8(out.stdout).unwrap();
    assert!(said.contains("args: a --b\n"), "{said}");
    assert!(said.contains("me: riley\n"), "{said}");
    for (line, folder) in [("notes", "notes"), ("work", "work")] {
        let path = h.home.path().join("data/plugins/echo").join(folder);
        let given = said
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{line}: ")))
            .unwrap();
        assert!(
            given.ends_with(&format!("data/plugins/echo/{folder}")),
            "{given}"
        );
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700, "{}", path.display());
    }
}

#[test]
fn a_built_in_name_is_never_taken_over() {
    let h = Home::new();
    h.init();
    install(&h, "status", ECHO);
    let said = h.run(&["status"]);
    assert!(said.contains("brain "), "{said}");
    assert!(!said.contains("args:"), "{said}");
}

#[test]
fn with_no_extension_an_unknown_command_is_refused_as_before() {
    let h = Home::new();
    h.init();
    let out = h.brain().arg("nosuchthing").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("unrecognized subcommand"), "{err}");
}

#[test]
fn before_setup_an_extension_does_not_run() {
    let h = Home::new();
    install(&h, "echo", ECHO);
    let out = h.brain().arg("echo").output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("brain is not set up yet"), "{err}");
}

#[test]
fn a_name_that_is_not_a_plugin_name_is_not_looked_up() {
    let h = Home::new();
    h.init();
    // A runnable program where each name would resolve to if it were looked up.
    for name in ["Echo", "a_b"] {
        install(&h, name, ECHO);
    }
    // `data/plugins/../escaped/brain-../escaped` is where the name `../escaped` would resolve.
    let program = h.home.path().join("data/escaped/brain-../escaped");
    fs::create_dir_all(program.parent().unwrap()).unwrap();
    fs::create_dir_all(h.home.path().join("data/plugins")).unwrap();
    fs::write(&program, ECHO).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    for name in ["Echo", "a_b", "../escaped"] {
        let out = h.brain().arg(name).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{name}: {out:?}");
        assert!(out.stdout.is_empty(), "{name}: {out:?}");
    }
}
