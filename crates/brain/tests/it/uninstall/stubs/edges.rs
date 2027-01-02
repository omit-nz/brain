//! Paths with a space or a link on the way, and what cannot be looked at.

use super::*;

fn mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// A `claude` whose marketplace list is `said` until the marketplace is removed.
fn list_says(s: &Installed, said: &str) {
    let gone = s.tools.path().join("claude.unlisted");
    let list = s.tools.path().join("claude.list");
    put(&list, said);
    let arm = format!(
        "'plugin marketplace') [ \"$3\" != remove ] || : > '{0}'; \
         [ -e '{0}' ] || /bin/cat '{1}' ;;",
        gone.display(),
        list.display()
    );
    s.tool("claude", &s.exe(), &arm);
}

fn lists(s: &Installed, folder: &Path) {
    list_says(s, &source(folder));
}

fn nothing_of_claudes_was_removed(s: &Installed, out: &Output) {
    assert_eq!(out.status.code(), Some(1), "{}", said(out));
    let claude = s.calls("claude");
    assert!(!claude.contains("marketplace remove"), "{claude}");
    assert!(!claude.contains("plugin uninstall"), "{claude}");
    let kept = s.data("claude-plugin/.claude-plugin/marketplace.json");
    assert!(kept.exists() && s.exe().exists(), "{}", said(out));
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
    let left = "Left ~/.local/bin/brain: it is not a link";
    assert!(said(&out).contains(left), "{}", said(&out));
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
    for more in ["-2", "2", "_old"] {
        let s = Installed::new();
        let mut folder = s.data("claude-plugin").into_os_string();
        folder.push(more);
        lists(&s, Path::new(&folder));
        let out = s.uninstall("y\n");
        assert!(out.status.success(), "{more}: {}", said(&out));
        assert!(said(&out).contains("shows none from"), "{}", said(&out));
        assert!(!s.calls("claude").contains("marketplace remove"));
    }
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
    let way = "run this again from a Terminal window on the desktop";
    assert!(said(&out).contains(way), "{}", said(&out));
    assert!(!said(&out).contains("delete it"), "{}", said(&out));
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
        account_home: Some(s.h.user.path().to_path_buf()),
        brain_home: None,
    };
    let found = launchctl.uninstall().unwrap();
    assert!(matches!(
        found,
        brain_platform::service::LoginItem::Anothers
    ));
    assert!(s.plist().exists());
}

/// An item that names its home in a way brain cannot read is no brain's that it can tell.
#[test]
fn a_login_item_whose_home_cannot_be_read_is_left() {
    for mine in [true, false] {
        let s = Installed::new();
        let plist = fs::read_to_string(s.plist()).unwrap();
        let home = format!("<string>{}</string>", s.h.home.path().display());
        assert!(plist.contains(&home));
        put(&s.plist(), &plist.replace(&home, "<integer>1</integer>"));
        let launchctl = brain_platform::service::Launchctl {
            program: s.launchctl.path(),
            home: s.h.user.path().to_path_buf(),
            account_home: Some(s.h.user.path().to_path_buf()),
            brain_home: mine.then(|| s.h.home.path().to_path_buf()),
        };
        let found = launchctl.uninstall().unwrap();
        assert!(matches!(
            found,
            brain_platform::service::LoginItem::Anothers
        ));
        assert!(s.plist().exists() && s.launchctl.calls().is_empty());
    }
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

#[test]
fn a_marketplace_folder_in_straight_quotes_is_brains() {
    for quote in ['"', '\''] {
        let s = Installed::new();
        let folder = s.data("claude-plugin");
        list_says(&s, &entry(&format!("{quote}{}{quote}", folder.display())));
        let out = s.uninstall("y\n");
        removed_whole(&s, &out);
    }
}

/// `brain` from another brain's folder, and this folder under another name.
#[test]
fn a_name_and_a_folder_from_two_marketplaces_are_not_brains() {
    let s = Installed::new();
    let ours = source(&s.data("claude-plugin")).replace("\u{276f} brain", "\u{276f} mine");
    let theirs = source(Path::new("/another/brain/claude-plugin"));
    list_says(
        &s,
        &format!("Configured marketplaces:\n\n{theirs}\n\n{ours}"),
    );
    let out = s.uninstall("y\n");
    nothing_of_claudes_was_removed(&s, &out);
}

/// A marketplace whose name only ends in `brain` is another one, above an entry that is brain's
/// by name and comes from somewhere else.
#[test]
fn a_neighbour_whose_name_ends_in_brain_is_not_brains() {
    for name in ["my-brain", "secondbrain"] {
        let s = Installed::new();
        let neighbour =
            source(&s.data("claude-plugin")).replace("\u{276f} brain", &format!("\u{276f} {name}"));
        let theirs = source(Path::new("/another/brain/claude-plugin"));
        list_says(
            &s,
            &format!("Configured marketplaces:\n\n{neighbour}\n\n{theirs}"),
        );
        let out = s.uninstall("y\n");
        nothing_of_claudes_was_removed(&s, &out);
    }
}

/// Text after the folder, as a later Claude Code may print it, with the folder as brain writes
/// it and as it resolves behind a link.
#[test]
fn a_list_that_names_the_folder_in_a_line_brain_cannot_read_is_not_done() {
    for behind_a_link in [false, true] {
        let s = Installed::new();
        let linked = s.h.user.path().join("linked home");
        symlink(s.h.home.path(), &linked).unwrap();
        let home = if behind_a_link {
            linked.as_path()
        } else {
            s.h.home.path()
        };
        s.login_item(home);
        let mut folder = s.data("claude-plugin");
        if behind_a_link {
            folder = folder.canonicalize().unwrap();
        }
        list_says(&s, &entry(&format!("{}) (local", folder.display())));
        let out = s
            .command("empty")
            .env("BRAIN_HOME", home)
            .write_stdin("y\n")
            .output()
            .unwrap();
        nothing_of_claudes_was_removed(&s, &out);
        assert!(said(&out).contains("could not read"), "{}", said(&out));
    }
}

/// What brain writes through a link is the person's arrangement: the link goes and no more.
#[test]
fn a_linked_plugin_folder_is_only_unlinked() {
    let s = Installed::new();
    let real = s.h.user.path().join("plugins");
    fs::rename(s.data("claude-plugin"), &real).unwrap();
    symlink(&real, s.data("claude-plugin")).unwrap();
    let out = s.uninstall("y\n");
    assert!(out.status.success(), "{}", said(&out));
    assert!(s.data("claude-plugin").symlink_metadata().is_err());
    assert!(real.join(".claude-plugin/marketplace.json").exists());
}

/// A link whose folder is gone is still there to take away.
#[test]
fn a_linked_plugin_folder_that_leads_nowhere_goes() {
    let s = Installed::new();
    fs::remove_dir_all(s.data("claude-plugin")).unwrap();
    symlink(s.h.user.path().join("gone"), s.data("claude-plugin")).unwrap();
    let out = s.uninstall("y\n");
    assert!(out.status.success(), "{}", said(&out));
    assert!(
        s.data("claude-plugin").symlink_metadata().is_err(),
        "{}",
        said(&out)
    );
    // Claude Code still lists the plugin from there.
    let claude = s.calls("claude");
    assert!(claude.contains("marketplace remove brain\n"), "{claude}");
}

#[test]
fn a_link_inside_the_plugin_folder_is_not_followed() {
    let s = Installed::new();
    let theirs = s.h.user.path().join("their plugin");
    put(&theirs.join("hooks/hooks.json"), "theirs");
    fs::remove_dir_all(s.data("claude-plugin/brain")).unwrap();
    symlink(&theirs, s.data("claude-plugin/brain")).unwrap();
    let out = s.uninstall("y\n");
    assert!(out.status.success(), "{}", said(&out));
    assert!(theirs.join("hooks/hooks.json").exists(), "{}", said(&out));
}
