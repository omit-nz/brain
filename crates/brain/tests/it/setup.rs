//! `brain setup`: what it decides, in what order it writes, and what it leaves alone.

use brain_index::sessions::project_name;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use super::Home;
use super::guided_import::this_brain;
use super::sessions::work;

/// `brain setup` as the tests run it: git knows the person as Test Person and nothing of the
/// machine's own settings.
fn command(h: &Home, args: &[&str]) -> std::process::Command {
    let gitconfig = h.user.path().join(".gitconfig");
    fs::write(&gitconfig, "[user]\nname = Test Person\n").unwrap();
    let mut c = h.command();
    c.env("GIT_CONFIG_GLOBAL", gitconfig)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .arg("setup")
        .args(args);
    c
}

pub(crate) fn setup(h: &Home, args: &[&str], stdin: &str) -> Output {
    setup_with(h, args, stdin, &[])
}

fn setup_with(h: &Home, args: &[&str], stdin: &str, env: &[(&str, &Path)]) -> Output {
    let mut child = command(h, args)
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A run that asks nothing may be gone before it is written to.
    let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
    child.wait_with_output().unwrap()
}

fn ran(h: &Home, args: &[&str], stdin: &str) -> String {
    let out = setup(h, args, stdin);
    assert!(
        out.status.success(),
        "setup {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn refused(h: &Home, args: &[&str], says: &str) {
    let out = setup(h, args, "");
    assert_eq!(out.status.code(), Some(1), "setup {args:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains(says), "setup {args:?}: {err}");
}

fn config(h: &Home) -> toml::Table {
    fs::read_to_string(h.home.path().join("config/config.toml"))
        .unwrap()
        .parse()
        .unwrap()
}

fn vault_of(h: &Home) -> PathBuf {
    PathBuf::from(config(h)["vault"].as_str().unwrap())
}

fn follows(h: &Home) -> Option<PathBuf> {
    let follow = config(h)
        .get("memory")?
        .get("projects")?
        .as_str()?
        .to_string();
    Some(PathBuf::from(follow))
}

fn set_up(h: &Home) -> bool {
    h.home.path().join("config/config.toml").exists()
}

/// `~/.claude/projects` in the test's home folder, holding one memory.
fn projects(h: &Home) -> PathBuf {
    let projects = h.user.path().join(".claude/projects");
    fs::create_dir_all(projects.join("p/memory")).unwrap();
    fs::write(projects.join("p/memory/a.md"), "a memory\n").unwrap();
    projects.canonicalize().unwrap()
}

fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap()
}

#[test]
fn auto_setup_makes_the_folder_the_index_and_the_config() {
    let h = Home::new();
    projects(&h);
    let out = h
        .command()
        .env("GIT_CONFIG_GLOBAL", {
            let path = h.user.path().join(".gitconfig");
            fs::write(&path, "[user]\nname = Test Person\n").unwrap();
            path
        })
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["--now", "2026-11-29T12:00:00Z", "setup", "--auto"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let said = String::from_utf8_lossy(&out.stdout);
    let vault = h.user.path().join("brain");
    for folder in ["0-inbox", "private", "working-memory", "_archive"] {
        assert!(vault.join(folder).is_dir(), "{folder}");
    }
    assert!(h.index_db().is_file());
    let config = config(&h);
    assert_eq!(config["me"].as_str(), Some("Test Person"));
    assert_eq!(vault_of(&h), real(&vault));
    assert_eq!(config["setup"]["ran"].to_string(), "\"2026-11-29\"");
    assert!(config["memory"].get("projects").is_some() && !config.contains_key("usage"));
    for line in ["followed from", "Usage counts to omit: on", "brain daemon"] {
        assert!(said.contains(line), "{line}: {said}");
    }
}

#[test]
fn auto_setup_follows_auto_memory() {
    for args in [&["--auto"][..], &[]] {
        let h = Home::new();
        let projects = projects(&h);
        let said = ran(&h, args, "");
        assert_eq!(follows(&h), Some(projects), "{args:?}");
        for line in [
            "followed from",
            "is not copied: a note in its place says so (`brain status` names them)",
            "plain prose is not caught",
            "`brain memory unfollow`",
        ] {
            assert!(said.contains(line), "{line}: {said}");
        }
    }
}

/// A daemon from an earlier release, left running over an update, follows `[memory] follow` with
/// nothing withheld. What this brain follows is under a name it does not read.
#[test]
fn the_followed_folder_is_kept_where_a_released_brain_cannot_see_it() {
    let h = Home::new();
    projects(&h);
    ran(&h, &["--auto"], "");
    let memory = &config(&h)["memory"];
    assert!(memory.get("projects").is_some() && memory.get("follow").is_none());
}

/// What an earlier release followed is still followed, and moves to the new name with any write.
#[test]
fn a_folder_an_earlier_release_followed_is_still_followed() {
    let h = Home::new();
    h.init_without_setup();
    let projects = projects(&h);
    let path = h.home.path().join("config/config.toml");
    let mut config_text = fs::read_to_string(&path).unwrap();
    let folder = toml::Value::String(projects.display().to_string());
    config_text.push_str(&format!("\n[memory]\nfollow = {folder}\n"));
    fs::write(&path, config_text).unwrap();
    assert!(h.run(&["memory", "run"]).contains("1 copied"));
    h.run(&["usage", "off"]);
    assert_eq!(follows(&h), Some(projects));
    assert!(config(&h)["memory"].get("follow").is_none());
}

#[test]
fn a_setup_after_unfollow_stays_off() {
    let h = Home::new();
    h.init_without_setup();
    let projects = projects(&h);
    h.run(&["memory", "follow", projects.to_str().unwrap()]);
    h.run(&["memory", "unfollow"]);
    let said = ran(&h, &["--auto"], "");
    assert_eq!(follows(&h), None);
    assert!(said.contains("Auto-memory: not followed;"), "{said}");
}

#[test]
fn memory_is_followed_when_asked() {
    for (args, stdin) in [(&["--memory", "on"][..], ""), (&["--guided"], "\n\non\n\n")] {
        let h = Home::new();
        let projects = projects(&h);
        let said = ran(&h, args, stdin);
        assert_eq!(follows(&h), Some(projects), "{args:?}");
        assert!(said.contains("followed from"), "{said}");
    }
}

#[test]
fn memory_on_keeps_the_folder_already_followed() {
    let h = Home::new();
    h.init_without_setup();
    projects(&h);
    let other = tempfile::tempdir().unwrap();
    h.run(&["memory", "follow", other.path().to_str().unwrap()]);
    ran(&h, &["--memory", "on"], "");
    assert_eq!(follows(&h), Some(real(other.path())));
}

#[test]
fn memory_on_with_no_projects_folder_says_so() {
    let h = Home::new();
    for args in [&["--memory", "on"][..], &["--auto"]] {
        let said = ran(&h, args, "");
        assert!(said.contains("Auto-memory: no folder at"), "{said}");
        assert_eq!(follows(&h), None);
    }
}

#[test]
fn memory_off_stops_following() {
    let h = Home::new();
    h.init_without_setup();
    let projects = projects(&h);
    h.run(&["memory", "follow", projects.to_str().unwrap()]);
    ran(&h, &["--memory", "off"], "");
    assert_eq!(follows(&h), None);
}

#[test]
fn a_second_setup_keeps_what_the_person_switched_off() {
    let h = Home::new();
    ran(&h, &["--me", "Ann Example"], "");
    let vault = vault_of(&h);
    h.run(&["usage", "off"]);
    ran(&h, &["--auto"], "");
    let config = config(&h);
    assert_eq!(config["usage"]["send"].as_bool(), Some(false));
    assert_eq!(config["me"].as_str(), Some("Ann Example"));
    assert_eq!(vault_of(&h), vault);
    // A folder followed by hand stays the one followed, whatever setup would have picked.
    let mine = h.user.path().join("other-projects");
    fs::create_dir_all(&mine).unwrap();
    projects(&h);
    h.run(&["memory", "follow", mine.to_str().unwrap()]);
    ran(&h, &["--auto"], "");
    assert_eq!(follows(&h), Some(real(&mine)));
}

#[test]
fn a_flag_answers_its_question() {
    let h = Home::new();
    projects(&h);
    let vault = h.user.path().join("mine");
    let said = ran(
        &h,
        &[
            "--guided",
            "--me",
            "Ann Example",
            "--vault",
            vault.to_str().unwrap(),
            "--memory",
            "off",
            "--usage",
            "off",
            "--sessions",
            "off",
        ],
        "",
    );
    for question in ["Your name", "Folder for your notes", "(on/off)"] {
        assert!(!said.contains(question), "{question}: {said}");
    }
    assert_eq!(vault_of(&h), real(&vault));
    assert_eq!(config(&h)["usage"]["send"].as_bool(), Some(false));
}

#[test]
fn guided_setup_asks_and_an_empty_answer_keeps_the_default() {
    let h = Home::new();
    projects(&h);
    let said = ran(&h, &["--guided"], "Ann Example\n\nmaybe\non\n\n");
    for question in [
        "Your name",
        "Folder for your notes",
        "Keep copies of Claude Code's auto-memory? (on/off)",
        "Send the day's usage counts to omit? (on/off)",
    ] {
        assert!(said.contains(question), "{question}: {said}");
    }
    assert_eq!(config(&h)["me"].as_str(), Some("Ann Example"));
    assert_eq!(vault_of(&h), real(&h.user.path().join("brain")));
    assert!(follows(&h).is_some());
    assert!(!config(&h).contains_key("usage"));
}

#[test]
fn a_typed_home_path_lands_under_the_home() {
    let h = Home::new();
    ran(&h, &["--guided"], "\n~/notes\n\n\n");
    assert_eq!(vault_of(&h), real(&h.user.path().join("notes")));
    assert!(!h.vault.path().join("~").exists());
}

#[test]
fn a_relative_vault_is_refused_and_makes_nothing() {
    let h = Home::new();
    refused(&h, &["--vault", "notes"], "full path");
    assert!(!h.vault.path().join("notes").exists());
    assert!(!set_up(&h));
}

#[test]
fn setup_over_a_moved_folder_is_not_refused_for_the_ledger() {
    let h = Home::new();
    let root = h.vault.path().canonicalize().unwrap();
    let (old, new) = (root.join("old"), root.join("new"));
    h.init_at(&old);
    let projects = projects(&h);
    h.run(&["memory", "follow", projects.to_str().unwrap()]);
    h.run(&["memory", "run"]);
    fs::rename(&old, &new).unwrap();
    ran(&h, &["--auto", "--vault", new.to_str().unwrap()], "");
    assert_eq!(vault_of(&h), new);
    let said = h.run(&["memory", "run"]);
    assert!(said.contains("0 copied, 0 updated, 0 archived"), "{said}");
}

#[test]
fn setup_refuses_a_home_folder_as_the_vault() {
    let h = Home::new();
    refused(
        &h,
        &["--vault", h.user.path().to_str().unwrap()],
        "is your home folder; brain would read and search every note in it, so name your notes \
         folder with --vault",
    );
    assert!(!set_up(&h));
}

#[test]
fn review_days_are_taken_only_from_7_to_365() {
    let h = Home::new();
    // Name, folder, memory, usage, sessions, then the review days.
    let said = ran(&h, &["--guided"], "Ann Example\n\n\n\noff\n6\n366\n7\n");
    assert!(
        said.contains("Days until a note is checked again (7 to 365) [90]"),
        "{said}"
    );
    assert_eq!(said.matches("type a number from 7 to 365").count(), 2);
    assert_eq!(config(&h)["review"]["days"].as_integer(), Some(7));
    ran(&h, &["--guided"], "\n\n\n\n\n365\n");
    assert_eq!(config(&h)["review"]["days"].as_integer(), Some(365));
    for days in ["6", "366"] {
        let out = setup(&h, &["--review-days", days], "");
        assert_eq!(out.status.code(), Some(2), "{days}");
    }
    ran(&h, &["--review-days", "7"], "");
    assert_eq!(config(&h)["review"]["days"].as_integer(), Some(7));
    let help = ran(&h, &["--help"], "");
    assert!(
        help.contains("How many days until a note is checked again (7 to 365)"),
        "{help}"
    );
}

#[test]
fn a_missing_configured_vault_is_not_made_again() {
    let h = Home::new();
    h.init_without_setup();
    let gone = vault_of(&h).join("gone");
    let path = h.home.path().join("config/config.toml");
    let mut config = config(&h);
    config.insert("vault".into(), gone.to_str().unwrap().into());
    fs::write(&path, config.to_string()).unwrap();
    refused(&h, &["--auto"], "is not there");
    assert!(!gone.exists());
}

#[test]
fn setup_takes_brain_notes_when_brain_holds_something_else() {
    let h = Home::new();
    fs::create_dir_all(h.user.path().join("brain")).unwrap();
    fs::write(h.user.path().join("brain/main.rs"), "fn main() {}\n").unwrap();
    ran(&h, &["--auto"], "");
    assert_eq!(vault_of(&h), real(&h.user.path().join("brain-notes")));
    assert_eq!(
        fs::read_dir(h.user.path().join("brain")).unwrap().count(),
        1
    );
}

#[test]
fn setup_with_both_default_folders_taken_writes_nothing() {
    let h = Home::new();
    for name in ["brain", "brain-notes"] {
        fs::create_dir_all(h.user.path().join(name).join("src")).unwrap();
    }
    refused(&h, &["--auto"], "--vault");
    assert!(!set_up(&h));
}

#[test]
fn setup_leaves_an_unreadable_config_as_it_is() {
    let h = Home::new();
    fs::create_dir_all(h.home.path().join("config")).unwrap();
    let path = h.home.path().join("config/config.toml");
    fs::write(&path, "[[[").unwrap();
    refused(&h, &["--auto"], "config.toml");
    assert_eq!(fs::read_to_string(&path).unwrap(), "[[[");
    assert!(!h.user.path().join("brain").exists());
}

#[cfg(unix)]
#[test]
fn setup_makes_its_data_folder_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new();
    ran(&h, &["--auto"], "");
    let mode = fs::metadata(h.home.path().join("data"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
}

#[test]
fn the_config_is_written_last() {
    let h = Home::new();
    fs::create_dir_all(h.index_db()).unwrap();
    assert_eq!(setup(&h, &["--auto"], "").status.code(), Some(1));
    assert!(!set_up(&h));
}

#[test]
fn setup_waits_for_the_setup_lock() {
    let h = Home::new();
    let data = h.home.path().join("data");
    brain_platform::fs::create_dir_private(&data).unwrap();
    let held = brain_platform::fs::Lock::acquire(&data.join("setup.lock")).unwrap();
    let mut child = command(&h, &["--auto"])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert!(child.try_wait().unwrap().is_none(), "it did not wait");
    assert!(!set_up(&h));
    drop(held);
    assert!(child.wait().unwrap().success());
}

#[test]
fn setup_switching_usage_off_holds_today_back() {
    use brain_index::activity::Activity;
    use brain_platform::clock::{Clock, SystemClock};
    let h = Home::new();
    ran(&h, &["--auto"], "");
    h.run(&["add", "a note"]);
    ran(&h, &["--usage", "off"], "");
    let activity = Activity::open(&h.home.path().join("data")).unwrap();
    let today = SystemClock.today();
    assert!(activity.send_from().unwrap().unwrap() > today);
}

#[test]
fn setup_moves_an_unreadable_prompt_state_aside() {
    let h = Home::new();
    let data = h.home.path().join("data");
    brain_platform::fs::create_dir_private(&data).unwrap();
    fs::write(data.join("setup.json"), "{not json").unwrap();
    ran(&h, &["--auto"], "");
    assert!(!data.join("setup.json").exists());
    let aside = fs::read_dir(&data)
        .unwrap()
        .filter(|e| {
            let name = e.as_ref().unwrap().file_name();
            name.to_string_lossy().starts_with("setup-unreadable-")
        })
        .count();
    assert_eq!(aside, 1);
}

#[test]
fn a_missing_configured_vault_named_again_is_not_made() {
    let h = Home::new();
    h.init_without_setup();
    let gone = vault_of(&h).join("gone");
    let path = h.home.path().join("config/config.toml");
    let mut config = config(&h);
    config.insert("vault".into(), gone.to_str().unwrap().into());
    fs::write(&path, config.to_string()).unwrap();
    // As a person types it: Windows keeps the path in a form nobody writes.
    let named = gone.to_str().unwrap().trim_start_matches(r"\\?\");
    refused(&h, &["--vault", named], "is not there");
    refused(&h, &["--vault", &format!("{named}/")], "is not there");
    #[cfg(unix)]
    {
        let link = h.user.path().join("by-another-name");
        std::os::unix::fs::symlink(gone.parent().unwrap(), &link).unwrap();
        let other = link.join("gone");
        refused(&h, &["--vault", other.to_str().unwrap()], "is not there");
    }
    let typed = setup(&h, &["--guided"], &format!("\n{named}\n\n\n"));
    assert_eq!(typed.status.code(), Some(1));
    assert!(!gone.exists());
}

#[test]
fn what_setup_was_not_given_is_kept_as_the_config_holds_it_when_it_writes() {
    let h = Home::new();
    h.init_without_setup();
    let mut child = command(&h, &["--guided"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // The first question shows setup has read the config.
    let mut asked = Vec::new();
    let stdout = child.stdout.as_mut().unwrap();
    while !asked.ends_with(b"]: ") {
        let mut byte = [0];
        std::io::Read::read_exact(stdout, &mut byte).unwrap();
        asked.push(byte[0]);
    }
    let second = h.user.path().join("second");
    fs::create_dir(&second).unwrap();
    h.run(&[
        "init",
        "--me",
        "second",
        "--vault",
        second.to_str().unwrap(),
    ]);
    child.stdin.take().unwrap().write_all(b"\n\n\n\n").unwrap();
    assert!(child.wait_with_output().unwrap().status.success());
    assert_eq!(config(&h)["me"].as_str(), Some("second"));
    assert_eq!(vault_of(&h), real(&second));
}

#[test]
fn a_blank_name_is_not_a_name() {
    let h = Home::new();
    refused(&h, &["--me", "two\nlines"], "1 to 60 characters");
    assert!(!set_up(&h));
    ran(&h, &["--me", "   "], "");
    assert_eq!(config(&h)["me"].as_str(), Some("Test Person"));
    let blank = h
        .brain()
        .args(["init", "--me", "  ", "--vault"])
        .arg(h.vault.path())
        .output()
        .unwrap();
    assert_eq!(blank.status.code(), Some(1));
    assert_eq!(config(&h)["me"].as_str(), Some("Test Person"));
}

/// A setup that stopped after making the folders is run again over them.
#[test]
fn a_brain_folder_setup_already_made_is_taken_again() {
    let h = Home::new();
    for folder in ["0-inbox", "working-memory"] {
        fs::create_dir_all(h.user.path().join("brain").join(folder)).unwrap();
    }
    ran(&h, &["--auto"], "");
    assert_eq!(vault_of(&h), real(&h.user.path().join("brain")));
}

#[test]
fn a_brain_folder_holding_only_finder_litter_is_taken() {
    let h = Home::new();
    fs::create_dir_all(h.user.path().join("brain")).unwrap();
    fs::write(h.user.path().join("brain/.DS_Store"), "litter").unwrap();
    ran(&h, &["--auto"], "");
    assert_eq!(vault_of(&h), real(&h.user.path().join("brain")));
}

#[cfg(unix)]
#[test]
fn a_linked_brain_folder_is_left_alone() {
    let h = Home::new();
    let elsewhere = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), h.user.path().join("brain")).unwrap();
    ran(&h, &["--auto"], "");
    assert_eq!(vault_of(&h), real(&h.user.path().join("brain-notes")));
    assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
}

#[test]
fn setup_says_to_connect_only_before_claude_code_is_connected() {
    let h = Home::new();
    let line = "brain connect claude-code";
    assert!(ran(&h, &["--auto"], "").contains(line));
    fs::create_dir_all(h.home.path().join("data/claude-plugin")).unwrap();
    assert!(!ran(&h, &["--auto"], "").contains(line));
}

/// Whether the config records that the person said no to auto-memory.
fn said_no(h: &Home) -> bool {
    config(h)
        .get("memory")
        .and_then(|memory| memory.get("off"))
        .and_then(toml::Value::as_bool)
        == Some(true)
}

/// A later release follows auto-memory unless the person said no, so every no is kept, with
/// nothing ever copied.
#[test]
fn every_no_to_auto_memory_is_recorded() {
    for (args, stdin) in [
        (&["--memory", "off"][..], ""),
        (&["--guided"], "\n\noff\n\n"),
    ] {
        let h = Home::new();
        projects(&h);
        ran(&h, args, stdin);
        assert!(said_no(&h), "{args:?}");
        // Nothing said, so what was said before stands.
        ran(&h, &["--auto"], "");
        h.run(&[
            "init",
            "--me",
            "riley",
            "--vault",
            vault_of(&h).to_str().unwrap(),
        ]);
        assert!(said_no(&h), "{args:?}");
    }
    let h = Home::new();
    h.init_without_setup();
    h.run(&["memory", "unfollow"]);
    assert!(said_no(&h));
}

#[test]
fn asking_for_auto_memory_takes_the_no_back() {
    let h = Home::new();
    h.init_without_setup();
    let projects = projects(&h);
    h.run(&["memory", "unfollow"]);
    h.run(&["memory", "follow", projects.to_str().unwrap()]);
    assert!(!said_no(&h));
    h.run(&["memory", "unfollow"]);
    ran(&h, &["--memory", "on"], "");
    assert!(!said_no(&h));
    assert_eq!(follows(&h), Some(projects));
}

/// Asked for where there is no folder yet: still a yes.
#[test]
fn a_yes_with_nothing_to_follow_takes_the_no_back() {
    let h = Home::new();
    ran(&h, &["--memory", "off"], "");
    ran(&h, &["--memory", "on"], "");
    assert!(!said_no(&h));
}

/// Enter on a shown `off` is the person taking it. No more input is nobody answering.
#[test]
fn enter_on_a_shown_off_is_a_no() {
    // No folder to follow, so `off` is what is shown.
    let h = Home::new();
    ran(&h, &["--guided"], "\n\n\n\n");
    assert!(said_no(&h));

    let h = Home::new();
    ran(&h, &["--guided"], "");
    assert!(!said_no(&h));

    // Where there is one to follow, `on` is shown and Enter takes that.
    let h = Home::new();
    let projects = projects(&h);
    ran(&h, &["--guided"], "\n\n\n\n");
    assert!(!said_no(&h));
    assert_eq!(follows(&h), Some(projects));
}

/// A refusal typed as a person types it, not only as the question spells it.
#[test]
fn a_no_in_any_common_spelling_is_a_no() {
    for answer in ["no", "n", "Off", "OFF", "N", "No"] {
        let h = Home::new();
        ran(&h, &["--guided"], &format!("\n\n{answer}\n\n"));
        assert!(said_no(&h), "{answer}");
    }
    for answer in ["yes", "y", "On"] {
        let h = Home::new();
        let projects = projects(&h);
        ran(&h, &["--guided"], &format!("\n\n{answer}\n\n"));
        assert_eq!(follows(&h), Some(projects), "{answer}");
    }
    let h = Home::new();
    let said = ran(&h, &["--guided"], "\n\nnever\noff\n\n");
    assert!(said.contains("type on or off"), "{said}");
    assert!(said_no(&h));
}

/// Every other command that writes the config.
#[test]
fn other_config_writes_keep_the_no() {
    let h = Home::new();
    h.init_without_setup();
    h.run(&["memory", "unfollow"]);
    h.run(&["usage", "off"]);
    h.run(&["usage", "on"]);
    let missing = h.user.path().join("missing");
    let out = h
        .brain()
        .args(["memory", "follow", missing.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(said_no(&h));
}

#[test]
fn unfollow_with_nothing_copied_stays_off() {
    let h = Home::new();
    h.init_without_setup();
    let empty = tempfile::tempdir().unwrap();
    h.run(&["memory", "follow", empty.path().to_str().unwrap()]);
    h.run(&["memory", "unfollow"]);
    projects(&h);
    ran(&h, &["--auto"], "");
    assert_eq!(follows(&h), None);
    assert!(said_no(&h));
}

#[test]
fn a_setup_after_memory_off_stays_off_with_nothing_copied() {
    let h = Home::new();
    projects(&h);
    ran(&h, &["--memory", "off"], "");
    ran(&h, &["--auto"], "");
    assert_eq!(follows(&h), None);
    assert!(said_no(&h));
}

/// Takes `[memory] off` back out, as a brain from before it was kept would have left things.
fn forget_the_no(h: &Home) {
    let path = h.home.path().join("config/config.toml");
    let mut config = config(h);
    config.remove("memory");
    fs::write(&path, config.to_string()).unwrap();
}

/// A copied memory with nothing followed cannot be told from an unfollow, so it is left alone.
#[test]
fn memory_copied_before_off_was_recorded_keeps_setup_from_following() {
    // Followed, then unfollowed.
    let h = Home::new();
    h.init_without_setup();
    let p = projects(&h);
    h.run(&["memory", "follow", p.to_str().unwrap()]);
    h.run(&["memory", "unfollow"]);
    forget_the_no(&h);
    ran(&h, &["--auto"], "");
    assert_eq!(follows(&h), None);

    // Imported once.
    let h = Home::new();
    h.init_without_setup();
    let p = projects(&h);
    let from = tempfile::tempdir().unwrap();
    h.run(&[
        "import",
        "learning-loop",
        "--from",
        from.path().to_str().unwrap(),
        "--memory",
        p.to_str().unwrap(),
    ]);
    ran(&h, &["--auto"], "");
    assert_eq!(follows(&h), None);

    // Every record gone to the archive's.
    let h = Home::new();
    h.init_without_setup();
    let p = projects(&h);
    fs::write(p.join("p/memory/b.md"), "another memory\n").unwrap();
    h.run(&["memory", "follow", p.to_str().unwrap()]);
    fs::remove_file(p.join("p/memory/b.md")).unwrap();
    h.run(&["memory", "run"]);
    h.run(&["memory", "run"]);
    h.run(&["memory", "unfollow"]);
    forget_the_no(&h);
    fs::remove_file(h.home.path().join("data/import-ledger.json")).unwrap();
    ran(&h, &["--auto"], "");
    assert_eq!(follows(&h), None);
}

#[test]
fn an_unreadable_ledger_stops_setup_before_the_config() {
    let h = Home::new();
    projects(&h);
    let data = h.home.path().join("data");
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("import-ledger.json"), "{nope").unwrap();
    refused(&h, &["--auto"], "import-ledger.json");
    assert!(!set_up(&h));
    // Saying no needs nothing from it.
    ran(&h, &["--memory", "off"], "");
    assert!(said_no(&h));
}

/// The question still reaches the person, who can say no over a record brain cannot read.
#[test]
fn guided_over_an_unreadable_ledger_still_takes_a_no() {
    for answer in ["off\n", "\n"] {
        let h = Home::new();
        projects(&h);
        let data = h.home.path().join("data");
        fs::create_dir_all(&data).unwrap();
        fs::write(data.join("import-ledger.json"), "{nope").unwrap();
        let said = ran(&h, &["--guided"], &format!("\n\n{answer}\n"));
        assert!(said.contains("(on/off) [off]"), "{said}");
        assert!(said_no(&h), "{answer:?}");
    }
}

#[test]
fn guided_shows_what_enter_does() {
    let asked = "auto-memory? (on/off)";
    let h = Home::new();
    assert!(ran(&h, &["--guided"], "").contains(&format!("{asked} [off]")));
    let h = Home::new();
    projects(&h);
    assert!(ran(&h, &["--guided"], "").contains(&format!("{asked} [on]")));
    let h = Home::new();
    projects(&h);
    ran(&h, &["--memory", "off"], "");
    assert!(ran(&h, &["--guided"], "").contains(&format!("{asked} [off]")));
}

/// What past sessions hold, as `brain status` says.
fn reading(h: &Home) -> String {
    let v: serde_json::Value = serde_json::from_str(&h.run(&["status", "--json"])).unwrap();
    v["sessions"]["reading"].as_str().unwrap_or("?").to_string()
}

/// An invented session of `cwd`, last changed long enough ago to be read.
fn said_in(h: &Home, name: &str, cwd: &str) {
    use super::sessions::{ago, session, turn};
    let said = turn(name, name, cwd, ago(3_600), "the celadon glaze", "noted");
    session(h, "-work", name, &said);
}

fn held(h: &Home) -> serde_json::Value {
    let v: serde_json::Value = serde_json::from_str(&h.run(&["status", "--json"])).unwrap();
    v["sessions"]["exchanges"].clone()
}

#[test]
fn auto_setup_reads_sessions_unless_said_no() {
    let h = Home::new();
    let said = ran(&h, &["--me", "Ann Example"], "");
    assert!(
        said.contains("Past sessions: the last 90 days are read"),
        "{said}"
    );
    assert!(said.contains("`brain transcripts off` stops"), "{said}");
    assert_eq!(reading(&h), "on");

    let h = Home::new();
    let said = ran(&h, &["--me", "Ann Example", "--sessions", "off"], "");
    assert!(said.contains("Past sessions: not read"), "{said}");
    ran(&h, &["--auto"], "");
    assert_eq!(reading(&h), "off");
    // Asked for again, they are read again.
    ran(&h, &["--sessions", "on"], "");
    assert_eq!(reading(&h), "on");
}

#[test]
fn setup_and_status_say_the_key_check_is_best_effort() {
    let h = Home::new();
    let said = ran(&h, &["--me", "Ann Example"], "");
    assert!(said.contains("best effort"), "{said}");
    assert!(h.run(&["status"]).contains("best-effort"));
}

#[test]
fn guided_asks_about_sessions_before_any_is_read() {
    let h = Home::new();
    said_in(&h, "s1", &work("kiln"));
    // Name, folder, memory, usage, then: sessions, days, folders to leave out, agents.
    let left = format!("{}, {}", work("loom"), work("shed"));
    let input = format!("Ann Example\n\n\n\non\n30\n{left}\non\n");
    let said = ran(&h, &["--guided"], &input);
    let at = |question: &str| said.find(question).unwrap_or_else(|| panic!("{said}"));
    let order = [
        at("Send the day's usage counts to omit?"),
        at("Read past Claude Code, Codex and Antigravity sessions? (on/off) [on]"),
        at("Days of sessions to keep (7 to 365) [90]"),
        at("Folders to leave out of sessions and auto-memory, separated by commas []"),
        at("Also read what agents said? 0 agent files (on/off) [off]"),
    ];
    assert!(order.is_sorted(), "{said}");
    let status = h.run(&["transcripts", "status"]);
    assert!(status.contains("kept: 30 days"), "{status}");
    for name in ["loom", "shed"] {
        let line = format!("left out: {}", work(name));
        assert!(status.contains(&line), "{status}");
    }
    assert!(status.contains("agents: read"), "{status}");

    // A no asks nothing more, and Enter on a shown off keeps it.
    let h = Home::new();
    let said = ran(&h, &["--guided"], "Ann Example\n\n\n\noff\n");
    assert!(!said.contains("Days of sessions"), "{said}");
    assert_eq!(reading(&h), "off");
    let said = ran(&h, &["--guided"], "\n\n\n\n\n");
    assert!(
        said.contains("Read past Claude Code, Codex and Antigravity sessions? (on/off) [off]"),
        "{said}"
    );
    assert_eq!(reading(&h), "off");
}

#[test]
fn a_left_out_folder_named_to_setup_is_never_read() {
    let h = Home::new();
    said_in(&h, "s1", &work("kiln"));
    said_in(&h, "s2", &work("loom"));
    ran(
        &h,
        &[
            "--me",
            "Ann Example",
            "--leave-out",
            &work("kiln"),
            "--session-days",
            "14",
        ],
        "",
    );
    h.run(&["transcripts", "run"]);
    assert_eq!(held(&h), 1);
    let status = h.run(&["transcripts", "status"]);
    assert!(status.contains("kept: 14 days"), "{status}");
}

#[test]
fn setup_counts_agent_files_and_leaves_them_unticked() {
    let h = Home::new();
    let nested = h
        .user
        .path()
        .join(".claude/projects/-work/s1/subagents/agent-1.jsonl");
    fs::create_dir_all(nested.parent().unwrap()).unwrap();
    fs::write(&nested, "not a record\n").unwrap();
    let said = ran(&h, &["--me", "Ann Example"], "");
    assert!(said.contains("1 agent file"), "{said}");
    assert!(said.contains("`brain transcripts agents on`"), "{said}");
    let status = h.run(&["transcripts", "status"]);
    assert!(status.contains("agents: not read"), "{status}");
    ran(&h, &["--agent-sessions", "on"], "");
    let status = h.run(&["transcripts", "status"]);
    assert!(status.contains("agents: read"), "{status}");
    // A later run that does not say leaves the tick as it was.
    ran(&h, &["--auto"], "");
    let status = h.run(&["transcripts", "status"]);
    assert!(status.contains("agents: read"), "{status}");
}

#[test]
fn setup_ticking_agents_reads_the_files_again_once_and_unticking_drops_theirs() {
    use super::sessions::{ago, reader, session, turn};
    let h = Home::new();
    let aside = turn(
        "s1",
        "u1",
        &work("kiln"),
        ago(3_600),
        "the celadon glaze",
        "noted",
    )
    .replace("\"isSidechain\":false", "\"isSidechain\":true");
    session(&h, "-work", "s1", &aside);
    ran(&h, &["--me", "Ann Example"], "");
    let run = || h.run(&["transcripts", "run"]);
    assert!(run().contains("read 1 session file:"));
    assert_eq!(held(&h), 0);
    ran(&h, &["--agent-sessions", "on"], "");
    run();
    assert_eq!(held(&h), 1);
    ran(&h, &["--agent-sessions", "on"], "");
    let said = run();
    assert!(said.contains("read 0 session files"), "{said}");
    let open = reader(&h);
    let said = ran(&h, &["--agent-sessions", "off"], "");
    assert!(said.contains("may stay in its log"), "{said}");
    drop(open);
    assert_eq!(held(&h), 0);
}

#[test]
fn a_setup_after_off_stays_off() {
    for no in [&["transcripts", "off"][..], &["transcripts", "reset"]] {
        let h = Home::new();
        ran(&h, &["--me", "Ann Example"], "");
        h.run(no);
        // An older release writing the config drops what it does not know.
        let path = h.home.path().join("config/config.toml");
        let mut kept = config(&h);
        kept.retain(|key, _| key == "vault" || key == "me");
        fs::write(&path, kept.to_string()).unwrap();
        ran(&h, &["--auto"], "");
        assert_eq!(reading(&h), "off", "{no:?}");
    }
}

/// Nothing but a setup or `brain transcripts on` starts reading.
#[test]
fn an_update_alone_reads_no_session() {
    let h = Home::new();
    h.init_without_setup();
    said_in(&h, "s1", "/work/kiln");
    h.run(&["index"]);
    h.run(&["transcripts", "run"]);
    let mut m = super::mcp::Mcp::start(&h);
    m.text("search_my_brain", serde_json::json!({"query": "celadon"}));
    drop(m);
    let d = super::daemon::Daemon::start_with(&h, &[("BRAIN_TEST_SESSIONS_EVERY_MS", "100")]);
    super::daemon::until("pass 1", || d.stderr().contains("pass 1:"), || d.stderr());
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert_eq!(held(&h), 0, "{}", d.stderr());
    assert_eq!(reading(&h), "off");
}

#[test]
fn the_setup_command_asks_about_sessions() {
    let command =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugin/setup.md"))
            .unwrap();
    for said in [
        "--sessions on|off",
        "--agent-sessions on|off",
        "--leave-out",
        "--session-days",
        "transcripts status",
        "best effort",
    ] {
        assert!(command.contains(said), "{said}");
    }
}

#[test]
fn setup_says_when_what_it_left_out_may_stay_in_the_log() {
    let h = Home::new();
    said_in(&h, "s1", &work("kiln"));
    ran(&h, &["--me", "Ann Example"], "");
    h.run(&["transcripts", "run"]);
    let held = rusqlite::Connection::open(h.home.path().join("data/cache.db")).unwrap();
    held.execute_batch("BEGIN").unwrap();
    held.query_row("SELECT count(*) FROM session_exchanges", [], |r| {
        r.get::<_, i64>(0)
    })
    .unwrap();
    let said = ran(&h, &["--leave-out", &work("kiln")], "");
    assert!(said.contains("may stay in its log"), "{said}");
}

/// Auto stops and asks before it runs anything: told and run in one turn, models ran first.
#[test]
fn auto_asks_before_it_runs_anything() {
    let command =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugin/setup.md"))
            .unwrap();
    let step = |holds: &str| {
        command
            .lines()
            .find(|l| l.contains(holds))
            .unwrap_or_else(|| panic!("no step holds {holds:?}"))
    };
    let ask = step("In auto, ask before you run anything");
    for said in [
        "end your turn",
        "reads their past Claude Code, Codex and Antigravity sessions",
        "as soon as setup finishes",
        "brain transcripts off",
        "go, or go without reading past sessions?",
        "Run nothing until they answer",
        "--sessions off",
    ] {
        assert!(ask.contains(said), "{said}: {ask}");
    }
    let run = step("setup --auto`");
    assert!(command.find(ask) < command.find(run), "{command}");
    // Asked only which mode, they hear the same before they choose.
    assert!(
        step("Pick the mode").contains("say what auto does"),
        "{command}"
    );
}

const FOUND: &str = "pointing brain at notes you already keep comes in a later release; for now \
                     brain starts you a fresh notes folder";

const THEIRS: &str = "---\nid: 0197b1c2-0000-7000-8000-000000000001\n---\nalready numbered\n";

/// Every folder and file under `root`, with each file's bytes.
fn tree(root: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    let mut found = Vec::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.push((path.clone(), None));
            found.extend(tree(&path));
        } else {
            found.push((path.clone(), Some(fs::read(&path).unwrap())));
        }
    }
    found.sort();
    found
}

/// `brain init` over `vault`, run from `cwd`; `None` leaves `--vault` off.
fn init(h: &Home, cwd: &Path, vault: Option<&Path>) -> Output {
    let mut c = h.command();
    c.current_dir(cwd).args(["init", "--me", "riley"]);
    if let Some(vault) = vault {
        c.arg("--vault").arg(vault);
    }
    c.output().unwrap()
}

#[test]
fn init_refuses_notes_brain_did_not_make() {
    for (rel, text) in [
        ("a.md", "no frontmatter\n"),
        ("deep/er/b.md", "---\ntitle: b\n---\nx\n"),
        ("private/c.md", "private\n"),
        ("working-memory/d.md", "a memory nobody numbered\n"),
        ("e.md", "---\nid: 12\n---\nanother tool's id\n"),
        ("f.md", "---\ntitle: [\n---\nbroken\n"),
    ] {
        let h = Home::new();
        h.put("numbered.md", THEIRS);
        h.put(rel, text);
        let vault = h.vault.path();
        let before = tree(vault);
        let elsewhere = h.user.path();
        let outs = [
            ("init --vault", init(&h, elsewhere, Some(vault))),
            ("init", init(&h, vault, None)),
            (
                "setup",
                setup(&h, &["--vault", vault.to_str().unwrap()], ""),
            ),
        ];
        for (how, out) in outs {
            assert_eq!(out.status.code(), Some(1), "{how} {rel}");
            assert_eq!(
                String::from_utf8_lossy(&out.stderr),
                format!("brain: {FOUND}\n"),
                "{how} {rel}"
            );
        }
        assert_eq!(tree(vault), before, "{rel}");
        assert!(!set_up(&h), "{rel}");
        assert!(!h.index_db().exists(), "{rel}");
    }
}

/// Guided setup refuses as soon as it has the folder, with nothing more to ask.
#[test]
fn guided_setup_refuses_found_notes_before_asking_the_rest() {
    let h = Home::new();
    h.put("a.md", "a note\n");
    let answers = format!("\n{}\n", h.vault.path().display());
    let out = setup(&h, &["--guided"], &answers);
    assert_eq!(out.status.code(), Some(1));
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(!said.contains("usage counts"), "{said}");
    assert!(String::from_utf8_lossy(&out.stderr).contains(FOUND));
}

#[test]
fn a_folder_with_no_notes_but_brains_is_taken() {
    // Empty, holding only what brain never reads, and holding notes that carry ids.
    for files in [
        &[][..],
        &[
            (".trash/x.md", "hidden\n"),
            ("_templates/y.md", "a template\n"),
            ("_archive/z.md", "archived\n"),
            ("photo.txt", "not a note\n"),
        ],
        &[
            ("a.md", THEIRS),
            (".obsidian/app.json", "{}"),
            (
                "private/b.md",
                "---\nid: 0197b1c2-0000-7000-8000-000000000002\n---\n",
            ),
        ],
    ] {
        for by_setup in [false, true] {
            let h = Home::new();
            for (rel, text) in files {
                h.put(rel, text);
            }
            let vault = h.vault.path();
            if by_setup {
                ran(&h, &["--vault", vault.to_str().unwrap()], "");
            } else {
                let out = init(&h, vault, None);
                assert!(
                    out.status.success(),
                    "{files:?}: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
            }
            assert_eq!(vault_of(&h), real(vault), "{files:?}");
            for (rel, text) in files {
                assert_eq!(fs::read_to_string(vault.join(rel)).unwrap(), *text);
            }
        }
    }
}

/// The folder already set up is taken as it is, whatever it holds.
#[test]
fn the_folder_already_set_up_is_not_refused() {
    let h = Home::new();
    h.init_without_setup();
    h.put("new.md", "written since, with no id yet\n");
    let vault = h.vault.path();
    ran(&h, &["--auto"], "");
    ran(&h, &["--vault", vault.to_str().unwrap()], "");
    let out = init(&h, vault, None);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A folder brain made and wrote in is brain's still, set up afresh.
#[test]
fn a_folder_brain_wrote_in_is_taken_afresh() {
    let h = Home::new();
    h.init();
    h.run(&["add", "the shop opens at nine"]);
    fs::remove_dir_all(h.home.path().join("config")).unwrap();
    ran(&h, &["--vault", h.vault.path().to_str().unwrap()], "");
}

/// `typo/../notes` opens as `notes` once making the folder has made `typo`.
#[test]
fn a_way_through_a_missing_folder_reaches_no_found_notes() {
    let h = Home::new();
    h.put("notes/a.md", "a note\n");
    let before = tree(h.vault.path());
    let through = h.vault.path().join("typo").join("..").join("notes");
    let outs = [
        init(&h, h.user.path(), Some(&through)),
        setup(&h, &["--vault", through.to_str().unwrap()], ""),
    ];
    for out in outs {
        assert_eq!(out.status.code(), Some(1));
    }
    assert_eq!(tree(h.vault.path()), before);
    assert!(!set_up(&h));
}

/// An Obsidian vault is theirs before its first note. One whose notes all hold ids is brain's, and
/// so is the folder already set up.
#[test]
fn an_obsidian_vault_with_no_notes_is_refused() {
    let h = Home::new();
    h.put(".obsidian/app.json", "{}");
    let vault = h.vault.path();
    let before = tree(vault);
    for out in [
        init(&h, vault, None),
        setup(&h, &["--vault", vault.to_str().unwrap()], ""),
    ] {
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            format!("brain: {FOUND}\n")
        );
    }
    assert_eq!(tree(vault), before);
    assert!(!set_up(&h));

    let set = Home::new();
    set.init_without_setup();
    set.put(".obsidian/app.json", "{}");
    ran(&set, &["--auto"], "");
}

#[test]
fn setup_names_what_leaving_a_folder_out_takes_in() {
    let h = Home::new();
    let followed = projects(&h);
    let kiln = work("kiln");
    let shed = format!("{}-shed", project_name(Path::new(&kiln)));
    fs::create_dir_all(followed.join(&shed).join("memory")).unwrap();
    let said = ran(&h, &["--auto", "--leave-out", &kiln], "");
    let line = format!("also left out: the memory of {shed}.");
    assert!(said.lines().any(|l| l == line), "{said}");
}

#[test]
fn guided_asks_what_to_leave_out_when_only_memory_is_read() {
    let h = Home::new();
    fs::create_dir_all(h.user.path().join(".claude/projects")).unwrap();
    // Name, folder, memory, usage, sessions, then the folders to leave out.
    let input = format!("Ann Example\n\non\n\noff\n{}\n", work("loom"));
    let said = ran(&h, &["--guided"], &input);
    assert!(
        said.contains("Folders to leave out of sessions and auto-memory"),
        "{said}"
    );
    assert!(!said.contains("Days of sessions"), "{said}");
    let status = h.run(&["transcripts", "status"]);
    assert!(
        status.contains(&format!("left out: {}", work("loom"))),
        "{status}"
    );
}

/// Antigravity's `agy` as these tests have it: it logs each call to `calls` beside it.
#[cfg(unix)]
fn fake_agy(h: &Home) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let agy = h.user.path().join("agy-bin/agy");
    fs::create_dir_all(agy.parent().unwrap()).unwrap();
    let calls = agy.with_file_name("calls");
    fs::write(
        &agy,
        format!("#!/bin/sh\necho \"$@\" >> '{}'\n", calls.display()),
    )
    .unwrap();
    fs::set_permissions(&agy, fs::Permissions::from_mode(0o755)).unwrap();
    agy
}

#[cfg(unix)]
fn agy_calls(agy: &Path) -> String {
    fs::read_to_string(agy.with_file_name("calls")).unwrap_or_default()
}

/// A brain installed where setup connects from, answering Antigravity's hook probe.
#[cfg(unix)]
fn installed_for_agy(h: &Home) {
    use std::os::unix::fs::PermissionsExt;
    let exe = h.home.path().join("data/bin/brain-current/brain");
    fs::create_dir_all(exe.parent().unwrap()).unwrap();
    fs::write(&exe, "#!/bin/sh\necho '{}'\n").unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
const AGY_HINT: &str =
    "To connect Antigravity, run `brain connect antigravity`, then start a new session.";

/// Every answer but the Antigravity one, so a guided run asks only that.
#[cfg(unix)]
fn answered(h: &Home) -> Vec<String> {
    let vault = h.user.path().join("mine");
    [
        "--guided",
        "--me",
        "Ann Example",
        "--vault",
        vault.to_str().unwrap(),
        "--memory",
        "off",
        "--usage",
        "off",
        "--sessions",
        "off",
        "--review-days",
        "90",
    ]
    .map(str::to_string)
    .to_vec()
}

#[cfg(unix)]
#[test]
fn setup_ignores_a_gemini_only_home_and_never_connects_antigravity_unasked() {
    let h = Home::new();
    fs::create_dir_all(h.user.path().join(".gemini")).unwrap();
    fs::write(h.user.path().join(".gemini/settings.json"), "{}").unwrap();
    let said = ran(&h, &["--auto"], "");
    assert!(!said.contains("Antigravity"), "{said}");
    let args = answered(&h);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let said = ran(&h, &args, "");
    assert!(!said.contains("Antigravity"), "{said}");

    // Where it is, a bare auto only says how, and leaves a brain entry made by hand alone.
    let h = Home::new();
    let agy = fake_agy(&h);
    let entry = h.user.path().join(".gemini/config/mcp_config.json");
    fs::create_dir_all(entry.parent().unwrap()).unwrap();
    fs::write(&entry, r#"{"mcpServers":{"brain":{"command":"mine"}}}"#).unwrap();
    let out = setup_with(&h, &["--auto"], "", &[("BRAIN_AGY", &agy)]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains(AGY_HINT));
    assert_eq!(agy_calls(&agy), "");
    assert_eq!(
        fs::read_to_string(&entry).unwrap(),
        r#"{"mcpServers":{"brain":{"command":"mine"}}}"#
    );
}

#[cfg(unix)]
#[test]
fn setup_connects_antigravity_once_told_to_and_only_warns_where_it_cannot() {
    let h = Home::new();
    installed_for_agy(&h);
    let agy = fake_agy(&h);
    let out = setup_with(
        &h,
        &["--auto", "--connect-antigravity", "on"],
        "",
        &[("BRAIN_AGY", &agy)],
    );
    assert!(out.status.success());
    let calls = agy_calls(&agy);
    assert!(
        calls.contains("mcp add") && calls.contains("plugin install"),
        "{calls}"
    );

    // An IDE with no `agy` command: setup is done, and says so.
    let h = Home::new();
    fs::create_dir_all(h.user.path().join(".gemini/antigravity")).unwrap();
    let out = setup(&h, &["--auto", "--connect-antigravity", "on"], "");
    assert!(out.status.success());
    assert!(set_up(&h));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("Antigravity was not connected"), "{err}");
    assert!(String::from_utf8_lossy(&out.stdout).contains(AGY_HINT));
}

#[cfg(unix)]
#[test]
fn guided_setup_takes_enter_as_no_over_a_brain_entry_and_as_yes_otherwise() {
    let h = Home::new();
    installed_for_agy(&h);
    let agy = fake_agy(&h);
    let entry = h.user.path().join(".gemini/config/mcp_config.json");
    fs::create_dir_all(entry.parent().unwrap()).unwrap();
    fs::write(&entry, r#"{"mcpServers":{"brain":{"command":"mine"}}}"#).unwrap();
    let args = answered(&h);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = setup_with(&h, &args, "\n", &[("BRAIN_AGY", &agy)]);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains("replaces your existing brain entry"),
        "{said}"
    );
    assert_eq!(agy_calls(&agy), "");

    let h = Home::new();
    installed_for_agy(&h);
    let agy = fake_agy(&h);
    let args = answered(&h);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = setup_with(&h, &args, "\n", &[("BRAIN_AGY", &agy)]);
    assert!(out.status.success());
    assert!(agy_calls(&agy).contains("plugin install"));
}

const IMPORT_LATER: &str = "To bring in your ChatGPT, Claude and Gemini history, run ";

/// `brain setup` with `path` as its PATH and `stdin` typed into it.
fn setup_on_path(h: &Home, args: &[&str], stdin: &str, path: &Path) -> Output {
    let mut child = command(h, args)
        .env("PATH", path)
        .env_remove("BRAIN_CODEX")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
    child.wait_with_output().unwrap()
}

/// `--auto` asks nothing, even with input still open, and says how to import later.
#[test]
fn auto_setup_never_asks_for_exports_and_says_how_to_import_later() {
    let h = Home::new();
    let out = setup_held_open(&h, &["--auto"], None);
    let said = String::from_utf8(out.stdout).unwrap();
    let later = format!("{IMPORT_LATER}{}", this_brain("import guided"));
    assert!(said.contains(&later), "{said}");
    assert!(!said.contains("step 1 of 2"), "{said}");
}

#[test]
fn guided_setup_ends_in_the_guided_import() {
    let h = Home::new();
    let said = ran(&h, &["--guided"], "");
    let set_up = said.find("brain is set up for").unwrap();
    let import = said.find("ChatGPT, step 1 of 2").unwrap();
    assert!(set_up < import, "{said}");
    assert!(said.contains("ChatGPT: not yet."), "{said}");
    assert!(said.contains(&this_brain("import guided")), "{said}");
    assert!(!said.contains(IMPORT_LATER), "{said}");
}

#[test]
fn setup_with_no_codex_says_so_and_how_to_connect_it() {
    let h = Home::new();
    let empty = tempfile::tempdir().unwrap();
    let out = setup_on_path(&h, &["--auto", "--me", "Ann Example"], "", empty.path());
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let said = String::from_utf8(out.stdout).unwrap();
    let line = format!(
        "Codex is not on this computer's PATH; once it is, run {} to connect it.",
        this_brain("connect codex")
    );
    assert!(said.contains(&line), "{said}");
}

/// The stand-in `codex` is a shell script.
#[cfg(unix)]
#[test]
fn guided_setup_connects_codex_on_a_yes_and_adds_it_once() {
    let h = Home::new();
    super::connect::install(&h);
    let codex = super::connect::stub("codex");
    let vault = h.user.path().join("notes");
    let args = [
        "--guided",
        "--me",
        "Ann Example",
        "--vault",
        vault.to_str().unwrap(),
        "--memory",
        "off",
        "--usage",
        "off",
        "--sessions",
        "off",
        "--review-days",
        "30",
    ];
    let out = setup_on_path(&h, &args, "on\n", codex.path());
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let said = String::from_utf8(out.stdout).unwrap();
    let asked = format!(
        "Connect Codex to brain? It runs {}",
        this_brain("connect codex")
    );
    assert!(said.contains(&asked), "{said}");
    let calls = fs::read_to_string(codex.path().join("calls")).unwrap();
    let adds = calls.lines().filter(|l| l.starts_with("mcp add")).count();
    assert_eq!(adds, 1, "{calls}");
}

/// `brain setup` with `args`, its input piped and left open, and `path` as PATH when given: it
/// has to end of itself, within a deadline, or it was waiting for input.
fn setup_held_open(h: &Home, args: &[&str], path: Option<&Path>) -> Output {
    let mut c = command(h, args);
    if let Some(path) = path {
        c.env("PATH", path).env_remove("BRAIN_CODEX");
    }
    let mut child = c
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let open = child.stdin.take();
    let started = std::time::Instant::now();
    while child.try_wait().unwrap().is_none() {
        if started.elapsed().as_secs() >= 120 {
            let _ = child.kill();
            let _ = child.wait();
            panic!("setup {args:?} waited for input");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    drop(open);
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

/// What keeps a script from blocking: a bare setup whose input is no terminal asks nothing.
#[test]
fn bare_setup_without_a_terminal_asks_nothing_and_says_how_to_import_later() {
    let h = Home::new();
    let out = setup_held_open(&h, &[], None);
    let said = String::from_utf8(out.stdout).unwrap();
    let later = format!("{IMPORT_LATER}{}", this_brain("import guided"));
    assert!(said.contains(&later), "{said}");
    assert!(!said.contains("step 1 of 2"), "{said}");
}

/// Under `--auto`, a Codex on PATH is only named: the command is printed and nothing is run.
#[cfg(unix)]
#[test]
fn auto_setup_with_codex_on_path_prints_the_command_and_runs_nothing() {
    let h = Home::new();
    let codex = super::connect::stub("codex");
    let args = ["--auto", "--me", "Ann Example"];
    let out = setup_held_open(&h, &args, Some(codex.path()));
    let said = String::from_utf8(out.stdout).unwrap();
    let line = format!(
        "To connect Codex, run {}, then start a new session.",
        this_brain("connect codex")
    );
    assert!(said.contains(&line), "{said}");
    assert!(!said.contains("Connect Codex to brain?"), "{said}");
    let calls = fs::read_to_string(codex.path().join("calls")).unwrap_or_default();
    assert!(!calls.lines().any(|l| l.starts_with("mcp add")), "{calls}");
}

/// A bare `brain setup` at a terminal of its own, a stand-in `codex` first on its PATH, with
/// `typed` typed into it: what the terminal showed, and the calls `codex` got.
#[cfg(unix)]
fn bare_setup_at_a_terminal(h: &Home, typed: &str) -> (String, Vec<String>) {
    super::connect::install(h);
    bare_setup_with_codex(h, &super::connect::stub("codex"), typed)
}

/// `bare_setup_at_a_terminal`, with a `codex` and an install made before.
#[cfg(unix)]
fn bare_setup_with_codex(
    h: &Home,
    codex: &tempfile::TempDir,
    typed: &str,
) -> (String, Vec<String>) {
    setup_at_a_terminal(h, &[], codex, typed)
}

/// `bare_setup_with_codex`, with `args`.
#[cfg(unix)]
fn setup_at_a_terminal(
    h: &Home,
    args: &[&str],
    codex: &tempfile::TempDir,
    typed: &str,
) -> (String, Vec<String>) {
    use rustix::fs::{Mode, OFlags};
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};

    let old = std::env::var_os("PATH").unwrap();
    let path = std::iter::once(codex.path().to_path_buf()).chain(std::env::split_paths(&old));

    let ours = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
    grantpt(&ours).unwrap();
    unlockpt(&ours).unwrap();
    let name = ptsname(&ours, Vec::new()).unwrap();
    let theirs = rustix::fs::open(name, OFlags::RDWR | OFlags::NOCTTY, Mode::empty()).unwrap();
    let mut child = command(h, args)
        .env("PATH", std::env::join_paths(path).unwrap())
        .env_remove("BRAIN_CODEX")
        .stdin(theirs.try_clone().unwrap())
        .stdout(theirs.try_clone().unwrap())
        .stderr(theirs.try_clone().unwrap())
        .spawn()
        .unwrap();
    let mut ours = fs::File::from(ours);
    let mut shown = ours.try_clone().unwrap();
    // Read as it comes, so a full terminal never holds setup up. Once nothing has the other end
    // open, Linux says so with an error and macOS with an end of file.
    let reader = std::thread::spawn(move || {
        let mut said = Vec::new();
        let _ = std::io::Read::read_to_end(&mut shown, &mut said);
        String::from_utf8_lossy(&said).into_owned()
    });
    ours.write_all(typed.as_bytes()).unwrap();
    let started = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if started.elapsed().as_secs() >= 120 {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    drop(theirs);
    let said = reader.join().unwrap();
    let status = status.unwrap_or_else(|| panic!("setup waited for more input: {said}"));
    assert!(status.success(), "{said}");
    (said, super::connect::calls(codex.path()))
}

/// Enter at each question of the guided import; what is left over is never read.
#[cfg(unix)]
const ENTERS: &str = "\n\n\n\n\n\n\n\n";

/// With no flag at all, a terminal is enough to be asked, and a no connects nothing.
#[cfg(unix)]
#[test]
fn bare_setup_at_a_terminal_offers_codex_and_the_guided_import() {
    let h = Home::new();
    let (said, calls) = bare_setup_at_a_terminal(&h, &format!("off\n{ENTERS}"));
    let asked = format!(
        "Connect Codex to brain? It runs {}",
        this_brain("connect codex")
    );
    assert!(said.contains(&asked), "{said}");
    assert!(said.contains("step 1 of 2"), "{said}");
    assert!(!said.contains(IMPORT_LATER), "{said}");
    assert!(!calls.iter().any(|c| c.starts_with("mcp add")), "{calls:?}");
}

/// Enter takes the default the question shows, which is on.
#[cfg(unix)]
#[test]
fn enter_at_the_codex_question_takes_the_default_and_connects_it() {
    let h = Home::new();
    let (said, calls) = bare_setup_at_a_terminal(&h, &format!("\n{ENTERS}"));
    let asked = format!("{} (on/off) [on]: ", this_brain("connect codex"));
    assert!(said.contains(&asked), "{said}");
    let adds = calls.iter().filter(|c| c.starts_with("mcp add")).count();
    assert_eq!(adds, 1, "{calls:?}\n{said}");
}

/// Codex's `config.toml` with `entry` as its brain server, and the file.
#[cfg(unix)]
fn codex_holds(h: &Home, entry: toml::Table) -> PathBuf {
    let file = h.user.path().join(".codex/config.toml");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let servers = toml::Table::from_iter([("brain".to_string(), entry.into())]);
    let config = toml::Table::from_iter([("mcp_servers".to_string(), servers.into())]);
    fs::write(&file, config.to_string()).unwrap();
    file
}

/// `brain connect codex` with `more`, and Codex's config as the `mcp add` it ran leaves it.
#[cfg(unix)]
fn codex_connected(h: &Home, more: &[&str]) -> tempfile::TempDir {
    super::connect::install(h);
    let codex = super::connect::stub("codex");
    let out = h
        .command()
        .env("PATH", codex.path())
        .env_remove("BRAIN_CODEX")
        .args(["connect", "codex"])
        .args(more)
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    let calls = super::connect::calls(codex.path());
    let add = calls.iter().find(|c| c.starts_with("mcp add")).unwrap();
    let (flags, run) = add.split_once(" -- ").unwrap();
    let env = flags.split(" --env ").skip(1).map(|e| {
        let (name, value) = e.split_once('=').unwrap();
        (name.to_string(), value.into())
    });
    let mut run = run.split(' ').map(toml::Value::from);
    let entry = toml::Table::from_iter([
        ("command".to_string(), run.next().unwrap()),
        ("args".to_string(), run.collect::<Vec<_>>().into()),
        ("env".to_string(), env.collect::<toml::Table>().into()),
    ]);
    codex_holds(h, entry);
    fs::remove_file(codex.path().join("calls")).unwrap();
    codex
}

/// How a Codex came to hold a `brain` entry, and what sets a home up so.
#[cfg(unix)]
type Case<'a> = (&'a str, &'a dyn Fn(&Home) -> tempfile::TempDir);

/// Over a `brain` entry connecting would change, the question says so and Enter leaves it: one
/// made by hand, one connected under a name, one turned off, and one whose hooks are gone, short
/// of one, or run at other times than brain's.
#[cfg(unix)]
#[test]
fn enter_leaves_a_codex_entry_connecting_would_replace() {
    let by_hand = |h: &Home| {
        super::connect::install(h);
        codex_holds(h, toml::toml! { command = "mine" });
        super::connect::stub("codex")
    };
    let named = |h: &Home| codex_connected(h, &["--as", "work"]);
    let off = |h: &Home| {
        let codex = codex_connected(h, &[]);
        let file = h.user.path().join(".codex/config.toml");
        let mut held: toml::Table = fs::read_to_string(&file).unwrap().parse().unwrap();
        let entry = held["mcp_servers"]["brain"].as_table_mut().unwrap();
        entry.insert("enabled".into(), false.into());
        fs::write(&file, held.to_string()).unwrap();
        codex
    };
    let no_hooks = |h: &Home| {
        let codex = codex_connected(h, &[]);
        fs::remove_file(h.user.path().join(".codex/hooks.json")).unwrap();
        codex
    };
    let hooks_changed = |h: &Home, change: &dyn Fn(&mut serde_json::Value)| {
        let codex = codex_connected(h, &[]);
        let file = h.user.path().join(".codex/hooks.json");
        let mut held = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        change(&mut held);
        fs::write(&file, held.to_string()).unwrap();
        codex
    };
    let no_prompt_hook = |h: &Home| {
        hooks_changed(h, &|held| {
            let events = held["hooks"].as_object_mut().unwrap();
            events.remove("UserPromptSubmit").unwrap();
        })
    };
    let other_matcher = |h: &Home| {
        hooks_changed(h, &|held| {
            let matcher = &mut held["hooks"]["SessionStart"][0]["matcher"];
            assert!(matcher.is_string(), "{matcher}");
            *matcher = "clear".into();
        })
    };
    let cases: [Case; 6] = [
        ("by hand", &by_hand),
        ("named", &named),
        ("off", &off),
        ("no hooks", &no_hooks),
        ("no prompt hook", &no_prompt_hook),
        ("other matcher", &other_matcher),
    ];
    let asked = format!(
        "Connect Codex to brain (replaces your existing brain entry)? It runs {} (on/off) [off]: ",
        this_brain("connect codex")
    );
    for (case, held) in cases {
        let h = Home::new();
        let codex = held(&h);
        let (said, calls) = bare_setup_with_codex(&h, &codex, &format!("\n{ENTERS}"));
        assert!(said.contains(&asked), "{case}: {said}");
        assert!(said.contains("To replace it, run "), "{case}: {said}");
        assert_eq!(calls, Vec::<String>::new(), "{case}: {said}");
        // Asked for in so many words, it is replaced.
        let (said, calls) = bare_setup_with_codex(&h, &codex, &format!("on\n{ENTERS}"));
        let adds = calls.iter().filter(|c| c.starts_with("mcp add")).count();
        assert_eq!(adds, 1, "{case}: {said}");
    }
}

/// A Codex connected as `connect codex` leaves it is not asked about again, pinned to a caller
/// or not, and is left as it is.
#[cfg(unix)]
#[test]
fn a_codex_already_connected_is_not_asked_about() {
    for h in [Home::new(), Home::with_floors()] {
        h.init();
        let codex = codex_connected(&h, &[]);
        let (said, calls) = bare_setup_with_codex(&h, &codex, ENTERS);
        assert!(!said.contains("Connect Codex to brain"), "{said}");
        assert!(
            said.contains("Codex is already connected to brain."),
            "{said}"
        );
        assert!(!said.contains("To connect Codex"), "{said}");
        assert_eq!(calls, Vec::<String>::new(), "{said}");
    }
}

/// Hooks of the person's own, before brain's, after them or beside one in its entry, do not make
/// a connected Codex any less connected.
#[cfg(unix)]
#[test]
fn a_persons_own_codex_hooks_leave_it_connected() {
    use serde_json::{Value, json};
    let mine = || json!({"type": "command", "command": "echo mine"});
    type Place<'a> = (&'a str, &'a dyn Fn(&mut Vec<Value>));
    let places: [Place; 3] = [
        ("after", &|list| list.push(json!({"hooks": [mine()]}))),
        ("before", &|list| list.insert(0, json!({"hooks": [mine()]}))),
        ("beside", &|list| {
            list[0]["hooks"].as_array_mut().unwrap().push(mine());
        }),
    ];
    for (place, add) in places {
        let h = Home::new();
        let codex = codex_connected(&h, &[]);
        let file = h.user.path().join(".codex/hooks.json");
        let mut hooks: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        for event in ["SessionStart", "UserPromptSubmit"] {
            add(hooks["hooks"][event].as_array_mut().unwrap());
        }
        hooks["hooks"]["Stop"] = json!([{"hooks": [mine()]}]);
        fs::write(&file, hooks.to_string()).unwrap();
        let (said, calls) = bare_setup_with_codex(&h, &codex, ENTERS);
        assert!(
            said.contains("Codex is already connected to brain."),
            "{place}: {said}"
        );
        assert!(!said.contains("Connect Codex to brain"), "{place}: {said}");
        assert_eq!(calls, Vec::<String>::new(), "{place}: {said}");
    }
}

/// A Codex config brain cannot read may hold a `brain` entry, so the question says so and Enter
/// connects nothing: one that is no TOML, one that is no text, and one that is a folder.
#[cfg(unix)]
#[test]
fn enter_leaves_a_codex_whose_config_cannot_be_read() {
    let asked = format!(
        "Connect Codex to brain (its config.toml cannot be read, so a brain entry in it may be \
         replaced)? It runs {} (on/off) [off]: ",
        this_brain("connect codex")
    );
    let broken = b"[mcp_servers.brain\ncommand = \"mine\"\n";
    for held in [Some(&broken[..]), Some(&b"\xff\xfe"[..]), None] {
        let h = Home::new();
        super::connect::install(&h);
        let codex = super::connect::stub("codex");
        let file = h.user.path().join(".codex/config.toml");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        match held {
            Some(bytes) => fs::write(&file, bytes).unwrap(),
            None => fs::create_dir(&file).unwrap(),
        }
        let (said, calls) = bare_setup_with_codex(&h, &codex, &format!("\n{ENTERS}"));
        assert!(said.contains(&asked), "{held:?}: {said}");
        assert!(
            said.contains("Codex's config.toml cannot be read, so brain cannot tell"),
            "{held:?}: {said}"
        );
        assert_eq!(calls, Vec::<String>::new(), "{held:?}: {said}");
    }
}

/// Setup with any flag does what the flag says, at a terminal too: it asks nothing and starts no
/// import, and says how to do both.
#[cfg(unix)]
#[test]
fn setup_with_a_flag_at_a_terminal_asks_nothing() {
    let vault = tempfile::tempdir().unwrap();
    for args in [
        ["--memory", "on"],
        ["--usage", "off"],
        ["--sessions", "off"],
        ["--review-days", "30"],
        ["--me", "Ann Example"],
        ["--vault", vault.path().to_str().unwrap()],
    ] {
        let h = Home::new();
        super::connect::install(&h);
        fs::create_dir_all(h.user.path().join(".claude/projects")).unwrap();
        let codex = super::connect::stub("codex");
        let (said, calls) = setup_at_a_terminal(&h, &args, &codex, "");
        assert!(
            !said.contains("Connect Codex to brain?"),
            "{args:?}: {said}"
        );
        assert!(!said.contains("step 1 of 2"), "{args:?}: {said}");
        assert!(said.contains("To connect Codex, run "), "{args:?}: {said}");
        assert!(said.contains(IMPORT_LATER), "{args:?}: {said}");
        assert_eq!(calls, Vec::<String>::new(), "{args:?}: {said}");
    }
}

/// The `codex` of whoever runs the tests, first on the PATH, is neither seen nor run.
#[cfg(unix)]
#[test]
fn no_test_reaches_a_codex_on_path() {
    let h = Home::new();
    super::connect::install(&h);
    let codex = super::connect::stub("codex");
    let old = std::env::var_os("PATH").unwrap();
    let path = std::iter::once(codex.path().to_path_buf()).chain(std::env::split_paths(&old));
    let path = std::env::join_paths(path).unwrap();
    let out = setup_with(&h, &["--guided"], "", &[("PATH", Path::new(&path))]);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{said}");
    assert!(
        said.contains("Codex is not on this computer's PATH"),
        "{said}"
    );
    for more in [&[][..], &["--remove"]] {
        let mut c = h.command();
        let c = c.env("PATH", &path).args(["connect", "codex"]).args(more);
        assert!(!c.output().unwrap().status.success(), "{more:?}");
    }
    assert_eq!(super::connect::calls(codex.path()), Vec::<String>::new());
}

/// A seat another tool sits in on the same folder is not Codex's.
#[cfg(unix)]
#[test]
fn a_codex_entry_with_another_tools_id_is_not_connected() {
    let h = Home::with_floors();
    h.init();
    let codex = codex_connected(&h, &[]);
    let home = h.user.path().join(".codex");
    let store = brain_index::store::Store::open(&h.home.path().join("data")).unwrap();
    let old = store.callers().unwrap().remove(0).id;
    let id = "cd".repeat(16);
    let new = brain_index::callers::NewCaller {
        provider: "anthropic",
        tool: "claude-code",
        tier: brain_note::floor::Tier::Consumer,
        person: None,
        config_dir: home.to_str(),
        sessions_root: None,
    };
    store
        .mint_caller(&id, &new, "2026-12-17T00:00:00Z")
        .unwrap();
    drop(store);
    // All that a connect writes carries the other tool's id, so only whose it is differs.
    for name in ["config.toml", "hooks.json"] {
        let held = fs::read_to_string(home.join(name)).unwrap();
        assert!(held.contains(&old), "{name}: {held}");
        fs::write(home.join(name), held.replace(&old, &id)).unwrap();
    }
    let (said, calls) = bare_setup_with_codex(&h, &codex, ENTERS);
    assert!(
        said.contains("(replaces your existing brain entry)"),
        "{said}"
    );
    assert_eq!(calls, Vec::<String>::new(), "{said}");
}

/// What the person set on brain's entry is theirs and leaves it connected; a `url` beside the
/// command is an entry Codex does not start.
#[cfg(unix)]
#[test]
fn a_persons_own_settings_on_the_codex_entry_leave_it_connected() {
    for (key, value, connected) in [
        (
            "disabled_tools",
            toml::Value::Array(vec!["due".into()]),
            true,
        ),
        ("startup_timeout_sec", 30.into(), true),
        ("url", "https://example.invalid/mcp".into(), false),
    ] {
        let h = Home::new();
        let codex = codex_connected(&h, &[]);
        let file = h.user.path().join(".codex/config.toml");
        let mut held: toml::Table = fs::read_to_string(&file).unwrap().parse().unwrap();
        let entry = held["mcp_servers"]["brain"].as_table_mut().unwrap();
        entry.insert(key.into(), value);
        fs::write(&file, held.to_string()).unwrap();
        let (said, _) = bare_setup_with_codex(&h, &codex, ENTERS);
        assert_eq!(
            said.contains("Codex is already connected to brain."),
            connected,
            "{key}: {said}"
        );
    }
}

/// A hooks file brain leaves alone is said, as a connect says it, not passed off as connected.
#[cfg(unix)]
#[test]
fn a_connected_codex_whose_hooks_file_brain_leaves_alone_is_told_so() {
    for (held, why) in [
        (&b"[1, 2"[..], "is not a hooks file brain can read"),
        (&b"\xff\xfe"[..], "cannot be read as text"),
    ] {
        let h = Home::new();
        let codex = codex_connected(&h, &[]);
        let file = h.user.path().join(".codex/hooks.json");
        fs::write(&file, held).unwrap();
        let (said, calls) = bare_setup_with_codex(&h, &codex, ENTERS);
        assert!(
            said.contains("Codex is already connected to brain."),
            "{said}"
        );
        let line = format!("{} {why}, so brain left it alone", file.display());
        assert!(said.contains(&line), "{said}");
        assert_eq!(calls, Vec::<String>::new(), "{said}");
        assert_eq!(fs::read(&file).unwrap(), held);
    }
}

/// A `codex` earlier on PATH that only someone else may run does not hide the one that runs.
#[cfg(unix)]
#[test]
fn a_codex_someone_else_may_run_does_not_hide_one_that_runs() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new();
    super::connect::install(&h);
    let (first, later) = (super::connect::stub("codex"), super::connect::stub("codex"));
    let mode = fs::Permissions::from_mode(0o611);
    fs::set_permissions(first.path().join("codex"), mode).unwrap();
    let path = std::env::join_paths([first.path(), later.path()]).unwrap();
    let out = h
        .command()
        .env("PATH", path)
        .env_remove("BRAIN_CODEX")
        .args(["connect", "codex"])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    let calls = super::connect::calls(later.path());
    assert!(calls.iter().any(|c| c.starts_with("mcp add")), "{calls:?}");
}

/// Hooks kept in a dotfiles folder and linked back are hooks Codex reads, so nothing is said of
/// them while they are as brain writes them, for a pinned Codex too. Short of one, or as another
/// computer, another release or an earlier connect wrote them, the person is told.
#[cfg(unix)]
#[test]
fn a_connected_codex_with_its_hooks_behind_a_link_is_told_when_they_are_not_brains_own() {
    use std::os::unix::fs::symlink;
    let no_prompt = |held: &str| {
        let mut held: serde_json::Value = serde_json::from_str(held).unwrap();
        let events = held["hooks"].as_object_mut().unwrap();
        events.remove("UserPromptSubmit").unwrap();
        held.to_string()
    };
    let elsewhere = |held: &str| {
        let at = held.find("/data/bin/brain-current/brain'").unwrap();
        let from = held[..at].rfind('\'').unwrap() + 1;
        held.replace(&held[from..at], "/Users/other/brain")
    };
    let other_matcher = |held: &str| held.replace("startup|resume", "startup");
    let other_id = |held: &str| {
        let at = held.find("--caller ").unwrap() + "--caller ".len();
        let id = held[at..].split(' ').next().unwrap();
        held.replace(id, &"cd".repeat(16))
    };
    type Change<'a> = (&'a str, &'a dyn Fn(&str) -> String);
    let every: [Change; 3] = [
        ("no prompt hook", &no_prompt),
        ("another computer", &elsewhere),
        ("other matcher", &other_matcher),
    ];
    let pinned: [Change; 1] = [("other id", &other_id)];
    for (linked, floors) in [("hooks.json", false), ("", false), ("hooks.json", true)] {
        let h = if floors {
            Home::with_floors()
        } else {
            Home::new()
        };
        h.init();
        let codex = codex_connected(&h, &[]);
        let link = match linked {
            "" => h.user.path().join(".codex"),
            name => h.user.path().join(".codex").join(name),
        };
        let kept = h.user.path().join("dotfiles");
        fs::rename(&link, &kept).unwrap();
        symlink(&kept, &link).unwrap();
        let (said, calls) = bare_setup_with_codex(&h, &codex, ENTERS);
        assert!(
            said.contains("Codex is already connected to brain."),
            "{linked}: {said}"
        );
        for told in ["is a link", "through a link"] {
            assert!(!said.contains(told), "{linked}: {said}");
        }
        assert_eq!(calls, Vec::<String>::new(), "{linked}: {said}");

        let file = h.user.path().join(".codex/hooks.json");
        let written = fs::read_to_string(&file).unwrap();
        for (case, change) in every.iter().chain(pinned.iter().filter(|_| floors)) {
            let changed = change(&written);
            assert_ne!(changed, written, "{case}");
            fs::write(&file, &changed).unwrap();
            let (said, _) = bare_setup_with_codex(&h, &codex, ENTERS);
            let line = format!(
                "{} does not hold both of brain's hooks as this brain writes them",
                file.display()
            );
            assert!(said.contains(&line), "{case} {linked}: {said}");
            assert_eq!(fs::read_to_string(&file).unwrap(), changed, "{case}");
        }
    }
}

/// A blank entry of PATH, which the system reads as the folder brain is run in, runs no tool that
/// happens to be there.
#[cfg(unix)]
#[test]
fn a_tool_in_the_folder_brain_is_run_in_is_not_run() {
    let h = Home::new();
    super::connect::install(&h);
    let empty = tempfile::tempdir().unwrap();
    let path = std::env::join_paths([Path::new(""), empty.path()]).unwrap();
    for (program, args) in [
        ("codex", &["connect", "codex"][..]),
        ("codex", &["connect", "codex", "--remove"]),
        ("gemini", &["connect", "gemini"]),
        ("claude", &["connect", "claude-code"]),
    ] {
        let here = super::connect::stub(program);
        let out = h
            .command()
            .env("PATH", &path)
            .env_remove("BRAIN_CODEX")
            .current_dir(here.path())
            .args(args)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{args:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains(&format!("no {program} to run")),
            "{args:?}: {err}"
        );
        let calls = super::connect::calls(here.path());
        assert_eq!(calls, Vec::<String>::new(), "{args:?}");
    }
}

/// Linked hooks that run brain's two are passed in silence whatever is beside them: another
/// computer's pair, before or after, or a timeout the person raised.
#[cfg(unix)]
#[test]
fn linked_codex_hooks_that_hold_brains_two_among_others_are_not_told() {
    use serde_json::Value;
    let h = Home::new();
    let codex = codex_connected(&h, &[]);
    let file = h.user.path().join(".codex/hooks.json");
    let kept = h.user.path().join("dotfiles.json");
    fs::rename(&file, &kept).unwrap();
    std::os::unix::fs::symlink(&kept, &file).unwrap();
    let written: Value = serde_json::from_slice(&fs::read(&kept).unwrap()).unwrap();
    let theirs = |entry: &Value| {
        let mut entry = entry.clone();
        let command = entry["hooks"][0]["command"].as_str().unwrap();
        let (_, point) = command.split_once(" hook ").unwrap();
        entry["hooks"][0]["command"] = format!("'/Users/other/brain' hook {point}").into();
        entry
    };
    type Change<'a> = (&'a str, &'a dyn Fn(&mut Vec<Value>));
    let changes: [Change; 3] = [
        ("after", &|list| list.push(theirs(&list[0]))),
        ("before", &|list| list.insert(0, theirs(&list[0]))),
        ("timeout", &|list| {
            list[0]["hooks"][0]["timeout"] = 30.into()
        }),
    ];
    for (case, change) in changes {
        let mut held = written.clone();
        for event in ["SessionStart", "UserPromptSubmit"] {
            change(held["hooks"][event].as_array_mut().unwrap());
        }
        assert_ne!(held, written, "{case}");
        fs::write(&kept, held.to_string()).unwrap();
        let (said, calls) = bare_setup_with_codex(&h, &codex, ENTERS);
        assert!(
            said.contains("Codex is already connected to brain."),
            "{case}: {said}"
        );
        assert!(!said.contains("through a link"), "{case}: {said}");
        assert_eq!(calls, Vec::<String>::new(), "{case}: {said}");
    }
}
