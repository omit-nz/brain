//! Paths with a space or a link on the way, and what cannot be looked at.

use super::*;

fn mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// A `claude` whose marketplace list names `folder` until the marketplace is removed.
/// Claude Code puts curly quotes round a folder with a space in it.
fn lists(s: &Installed, folder: &Path) {
    let folder = folder.display().to_string();
    let folder = match folder.contains(' ') {
        true => format!("\u{201c}{folder}\u{201d}"),
        false => folder,
    };
    let gone = s.tools.path().join("claude.unlisted");
    let arm = format!(
        "'plugin marketplace') [ \"$3\" != remove ] || : > '{0}'; \
         [ -e '{0}' ] || echo '    Source: Folder ({1})' ;;",
        gone.display(),
        folder
    );
    s.tool("claude", &s.exe(), &arm);
}

fn removed_whole(s: &Installed, out: &Output) {
    assert!(out.status.success(), "{}", said(out));
    assert!(!s.plist().exists(), "{}", said(out));
    let claude = s.calls("claude");
    for call in [
        "plugin uninstall brain@brain\n",
        "plugin marketplace remove brain\n",
    ] {
        assert!(claude.contains(call), "{claude}");
    }
    assert!(s.link().symlink_metadata().is_err(), "{}", said(out));
    assert_eq!(fs::read_to_string(s.profile()).unwrap(), "a=1\nb=2");
    assert!(!s.data("bin").exists() && !s.data("claude-plugin").exists());
}

#[test]
fn a_brain_home_with_a_space_and_brackets_is_removed_whole() {
    let home = tempfile::Builder::new()
        .prefix("brain (home) ")
        .tempdir()
        .unwrap();
    let s = Installed::in_home(Home {
        home,
        ..Home::new()
    });
    let out = s.uninstall("y\n");
    removed_whole(&s, &out);
}

/// Claude Code and the link name the folder as it resolves; brain is given the link to it.
#[test]
fn a_brain_home_behind_a_link_is_removed_whole() {
    let s = Installed::new();
    let linked = s.h.user.path().join("linked home");
    symlink(s.h.home.path(), &linked).unwrap();
    s.login_item(&linked);
    lists(&s, &s.data("claude-plugin").canonicalize().unwrap());
    fs::remove_file(s.link()).unwrap();
    symlink(s.exe().canonicalize().unwrap(), s.link()).unwrap();
    let out = s
        .command("empty")
        .env("BRAIN_HOME", &linked)
        .write_stdin("y\n")
        .output()
        .unwrap();
    removed_whole(&s, &out);
}

#[test]
fn a_relative_link_into_the_install_is_removed() {
    let s = Installed::new();
    let home = Path::new(s.h.home.path().file_name().unwrap());
    let to = Path::new("../../..")
        .join(home)
        .join("data/bin/brain-current/brain");
    fs::remove_file(s.link()).unwrap();
    symlink(to, s.link()).unwrap();
    assert!(s.link().exists(), "the link leads to the program");
    let out = s.uninstall("y\n");
    removed_whole(&s, &out);
}

/// Resolved, this link leads out of `bin`; as written it is this install's.
#[test]
fn a_link_through_a_linked_release_is_removed() {
    let s = Installed::new();
    let release = s.h.user.path().join("release");
    fs::rename(s.data("bin/brain-current"), &release).unwrap();
    symlink(&release, s.data("bin/brain-current")).unwrap();
    let out = s.uninstall("y\n");
    assert!(out.status.success(), "{}", said(&out));
    assert!(s.link().symlink_metadata().is_err(), "{}", said(&out));
}

#[test]
fn a_program_that_is_no_link_is_left() {
    let s = Installed::new();
    fs::remove_file(s.link()).unwrap();
    put(&s.link(), "theirs");
    let out = s.uninstall("y\n");
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(fs::read_to_string(s.link()).unwrap(), "theirs");
}

#[test]
fn a_link_that_cannot_be_read_is_not_done() {
    let s = Installed::new();
    let folder = s.h.user.path().join(".local/bin");
    mode(&folder, 0o000);
    let out = s.uninstall("y\n");
    mode(&folder, 0o755);
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    let way = format!("Not done: look at {}", s.link().display());
    assert!(said(&out).contains(&way), "{}", said(&out));
    assert!(s.exe().exists());
}

#[test]
fn a_marketplace_from_a_longer_folder_name_is_left() {
    let s = Installed::new();
    let mut folder = s.data("claude-plugin").into_os_string();
    folder.push("-2");
    lists(&s, Path::new(&folder));
    let out = s.uninstall("y\n");
    assert!(out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("shows none from"), "{}", said(&out));
    assert!(!s.calls("claude").contains("marketplace remove"));
}

#[test]
fn a_recorder_that_cannot_be_looked_at_is_not_done() {
    let s = Installed::new();
    let folder = s.data("plugins/meet");
    mode(&folder, 0o000);
    let out = s.uninstall("y\n");
    mode(&folder, 0o755);
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    let way = format!("delete {} yourself", folder.join("brain-meet").display());
    assert!(said(&out).contains(&way), "{}", said(&out));
    assert!(s.exe().exists());
}

/// As from a session with no desktop, where launchd cannot be asked.
#[test]
fn a_launchd_that_cannot_be_asked_keeps_the_login_item() {
    let s = Installed::new();
    fs::write(
        s.launchctl.path(),
        "#!/bin/sh\n[ \"$1\" != print ] || { echo 'no domain' >&2; exit 125; }\n",
    )
    .unwrap();
    let out = s.uninstall("y\n");
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(said(&out).contains("no domain"), "{}", said(&out));
    assert!(s.plist().exists() && s.exe().exists());
}

#[test]
fn another_brains_login_item_laid_out_again_is_left() {
    let s = Installed::new();
    let plist = fs::read_to_string(s.plist()).unwrap();
    put(&s.plist(), &plist.replace("    <", "\t<"));
    let launchctl = brain_platform::service::Launchctl {
        program: s.launchctl.path(),
        home: s.h.user.path().to_path_buf(),
        brain_home: None,
    };
    let found = launchctl.uninstall().unwrap();
    assert!(matches!(
        found,
        brain_platform::service::LoginItem::Anothers
    ));
    assert!(s.plist().exists());
}

#[test]
fn a_key_in_the_keychain_is_said_to_be_removed_and_none_is_not() {
    for (keychain, removed) in [("held", true), ("empty", false)] {
        let s = Installed::new();
        let out = s.uninstall_with_keychain("y\n", keychain);
        assert!(out.status.success(), "{}", said(&out));
        let line = "Removed the Zernio key from your keychain.";
        assert_eq!(said(&out).contains(line), removed, "{}", said(&out));
    }
}

/// A path is printed with no sequence a terminal would act on.
#[test]
fn an_agents_file_with_a_control_sequence_in_its_path_prints_none() {
    let s = Installed::new();
    let real = s.h.user.path().join("\u{1b}[31mdotfiles/AGENTS.md");
    put(
        &real,
        "mine\n\n<!-- brain:begin -->\nx\n<!-- brain:end -->\n",
    );
    fs::remove_file(s.agents()).unwrap();
    symlink(&real, s.agents()).unwrap();
    let out = s.uninstall("y\n");
    assert!(out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("Took brain's instructions out of"));
    assert!(!said(&out).contains('\u{1b}'), "{:?}", said(&out));
}
