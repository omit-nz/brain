//! `brain start`, `brain stop` and the update's restart, against a `launchctl` stub that records
//! its arguments, so no test reaches the real launchd.

use std::fs;
use std::path::{Path, PathBuf};

use super::Home;
#[cfg(unix)]
use super::update::archive_of;
#[cfg(unix)]
use super::update::bundle_archive;
use super::update::{archive_holding, key, public};

/// A `launchctl` stub in its own folder: appends each call's arguments as one line to `calls`,
/// and answers `print` as loaded until a `bootout` with no `bootstrap` after it.
pub(crate) struct Stub {
    dir: tempfile::TempDir,
}

impl Stub {
    pub(crate) fn new() -> Stub {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("launchctl");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$*\" >> '{calls}'\ncase \"$1\" in\n\
                 bootout) : > '{out}' ;;\n\
                 bootstrap) rm -f '{out}' ;;\n\
                 print) [ ! -e '{out}' ] || exit 1 ;;\n\
                 esac\nexit 0\n",
                calls = dir.path().join("calls").display(),
                out = dir.path().join("booted-out").display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        }
        Stub { dir }
    }

    pub(crate) fn path(&self) -> PathBuf {
        self.dir.path().join("launchctl")
    }

    pub(crate) fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.dir.path().join("calls"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

/// A brain home with a fake HOME, an install in `bin/brain-current`, a vault and an index.
struct Setup {
    h: Home,
    user: tempfile::TempDir,
    stub: Stub,
}

impl Setup {
    fn new(install: bool) -> Setup {
        let s = Setup {
            h: Home::new(),
            user: tempfile::tempdir().unwrap(),
            stub: Stub::new(),
        };
        if install {
            let current = s.h.home.path().join("data/bin/brain-current");
            fs::create_dir_all(current.join("lib")).unwrap();
            fs::write(current.join(brain::update::exe_name()), "binary old").unwrap();
        }
        s
    }

    fn brain(&self, args: &[&str]) -> std::process::Output {
        self.h
            .brain()
            .env("HOME", self.user.path())
            .env("BRAIN_TEST_ACCOUNT_HOME", self.user.path())
            .env("BRAIN_LAUNCHCTL", self.stub.path())
            .args(args)
            .output()
            .unwrap()
    }
}

#[cfg(target_os = "macos")]
fn uid() -> String {
    String::from_utf8(
        std::process::Command::new("id")
            .arg("-u")
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string()
}

#[cfg(target_os = "macos")]
#[test]
fn start_names_the_bundle_binary_in_the_login_item() {
    let s = Setup::new(true);
    s.h.init();
    let macos =
        s.h.home
            .path()
            .join("data/bin/brain-current/Brain.app/Contents/MacOS");
    super::connect::script(&macos.join("brain"), "exit 0");
    let out = s.brain(&["start"]);
    assert!(out.status.success(), "{}", said(&out));
    let agent = s
        .user
        .path()
        .join("Library/LaunchAgents/nz.omit.brain.plist");
    let plist = fs::read_to_string(agent).unwrap();
    let exe = macos.join("brain");
    assert!(
        plist.contains(&format!("<string>{}</string>", exe.display())),
        "{plist}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn start_writes_the_agent_and_bootstraps_it() {
    let s = Setup::new(true);
    s.h.init();
    let out = s.brain(&["start"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let uid = uid();
    let agent = s
        .user
        .path()
        .join("Library/LaunchAgents/nz.omit.brain.plist");
    assert_eq!(
        s.stub.calls(),
        vec![
            format!("enable gui/{uid}/nz.omit.brain"),
            format!("bootout gui/{uid}/nz.omit.brain"),
            format!("bootstrap gui/{uid} {}", agent.display()),
        ]
    );
    assert!(s.user.path().join("Library/Logs/brain").is_dir());
    let plist = fs::read_to_string(&agent).unwrap();
    let exe = s.h.home.path().join("data/bin/brain-current/brain");
    assert!(
        plist.contains(&format!("<string>{}</string>", exe.display())),
        "{plist}"
    );
    assert!(plist.contains(&format!("<string>{}</string>", s.h.home.path().display())));
}

#[cfg(target_os = "macos")]
#[test]
fn the_launch_agent_runs_program() {
    let s = Setup::new(true);
    s.h.init();
    let current = s.h.home.path().join("data/bin/brain-current");
    let inside = current.join("Brain.app/Contents/MacOS");
    super::connect::script(&inside.join("brain"), "exit 0");
    assert!(s.brain(&["start"]).status.success());
    let agent = s
        .user
        .path()
        .join("Library/LaunchAgents/nz.omit.brain.plist");
    let plist = fs::read_to_string(agent).unwrap();
    let arguments = format!(
        "<key>ProgramArguments</key>\n  <array>\n    <string>{}</string>\n    <string>daemon</string>\n  </array>",
        inside.join("brain").display()
    );
    assert!(plist.contains(&arguments), "{plist}");
    assert!(
        plist.contains("<key>AssociatedBundleIdentifiers</key>\n  <string>nz.omit.brain</string>"),
        "{plist}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn stop_boots_out_and_disables() {
    let s = Setup::new(true);
    s.h.init();
    let out = s.brain(&["stop"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let uid = uid();
    assert_eq!(
        s.stub.calls(),
        vec![
            format!("bootout gui/{uid}/nz.omit.brain"),
            format!("disable gui/{uid}/nz.omit.brain"),
        ]
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_typed_start_forgets_an_old_no_to_the_offer() {
    let s = Setup::new(true);
    s.h.init();
    let marker = s.h.home.path().join("data/updating-declined");
    fs::write(&marker, "").unwrap();
    let out = s.brain(&["start"]);
    assert!(out.status.success());
    assert!(!marker.exists());
}

#[cfg(target_os = "macos")]
#[test]
fn start_refuses_without_an_install() {
    let s = Setup::new(false);
    s.h.init();
    let out = s.brain(&["start"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("install brain from brain.pkg"));
    assert!(s.stub.calls().is_empty());
}

#[cfg(target_os = "macos")]
#[test]
fn start_refuses_without_an_index() {
    let s = Setup::new(true);
    s.h.init();
    let index = s.h.index_db();
    fs::remove_file(&index).unwrap();
    fs::create_dir_all(&index).unwrap();
    let out = s.brain(&["start"]);
    assert_eq!(out.status.code(), Some(1), "an index that cannot be made");
    assert!(s.stub.calls().is_empty());
}

/// The daemon waits for setup, so `brain open` can load it before there is a config.
#[cfg(target_os = "macos")]
#[test]
fn start_loads_the_agent_without_a_config() {
    let s = Setup::new(true);
    let out = s.brain(&["start"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let calls = s.stub.calls();
    let bootstrap = format!("bootstrap gui/{}", uid());
    assert!(calls.iter().any(|c| c.starts_with(&bootstrap)), "{calls:?}");
    assert!(
        !s.h.index_db().exists(),
        "an index made with no notes folder"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn the_plist_is_not_written_through_a_link() {
    let s = Setup::new(true);
    s.h.init();
    let elsewhere = tempfile::tempdir().unwrap();
    fs::create_dir_all(s.user.path().join("Library")).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), s.user.path().join("Library/LaunchAgents"))
        .unwrap();
    let out = s.brain(&["start"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
    assert!(s.stub.calls().is_empty());
}

/// The login item of the brain under test, the one run with its `BRAIN_HOME`.
#[cfg(unix)]
fn scratch_agent(s: &Setup) {
    let agent = s
        .user
        .path()
        .join("Library/LaunchAgents/nz.omit.brain.plist");
    fs::create_dir_all(agent.parent().unwrap()).unwrap();
    let plist = brain_platform::service::plist(
        Path::new("/Users/sam/brain"),
        Path::new("/Users/sam/daemon.log"),
        Some(s.h.home.path()),
    );
    fs::write(&agent, plist).unwrap();
}

/// The login item of the person's own brain, the one with no `BRAIN_HOME`.
#[cfg(target_os = "macos")]
fn own_agent(s: &Setup) -> (PathBuf, String) {
    let agent = s
        .user
        .path()
        .join("Library/LaunchAgents/nz.omit.brain.plist");
    fs::create_dir_all(agent.parent().unwrap()).unwrap();
    let plist = brain_platform::service::plist(
        Path::new("/Users/sam/brain"),
        Path::new("/Users/sam/daemon.log"),
        None,
    );
    fs::write(&agent, &plist).unwrap();
    (agent, plist)
}

#[cfg(target_os = "macos")]
#[test]
fn a_scratch_brain_leaves_the_persons_login_item_alone() {
    for command in ["start", "stop"] {
        let s = Setup::new(true);
        s.h.init();
        let (agent, before) = own_agent(&s);
        let out = s.brain(&[command]);
        let said = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{command}: {said}");
        assert!(said.contains("belongs to another brain"), "{said}");
        assert!(said.contains("`brain daemon` in a terminal"), "{said}");
        assert_eq!(fs::read_to_string(&agent).unwrap(), before, "{command}");
        assert!(s.stub.calls().is_empty(), "{command}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_brain_replaces_and_stops_its_own_login_item() {
    let s = Setup::new(true);
    s.h.init();
    for command in ["start", "start", "stop"] {
        let out = s.brain(&[command]);
        assert!(
            out.status.success(),
            "{command}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_scratch_brains_update_restarts_no_one_elses_daemon() {
    let s = Setup::new(true);
    own_agent(&s);
    let releases = tempfile::tempdir().unwrap();
    let hex = newer_release(releases.path());
    let out = update_from(&s, releases.path(), &hex);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert!(!stdout.contains("restarted the daemon"), "{stdout}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("belongs to another brain"), "{said}");
    assert!(s.stub.calls().is_empty(), "{:?}", s.stub.calls());
}

#[cfg(target_os = "macos")]
#[test]
fn an_update_says_when_it_cannot_read_the_login_item() {
    let s = Setup::new(true);
    let (agent, _) = own_agent(&s);
    fs::remove_file(&agent).unwrap();
    fs::create_dir(&agent).unwrap();
    let releases = tempfile::tempdir().unwrap();
    let hex = newer_release(releases.path());
    let out = update_from(&s, releases.path(), &hex);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("did not restart"), "{said}");
    assert!(said.contains(&agent.display().to_string()), "{said}");
}

/// A login item that cannot be looked at is said, not taken for none: the daemon would keep
/// running the old release with nothing said.
#[cfg(target_os = "macos")]
#[test]
fn an_update_that_cannot_look_for_its_login_item_says_so() {
    use std::os::unix::fs::PermissionsExt;
    let s = Setup::new(true);
    scratch_agent(&s);
    let agents = s.user.path().join("Library/LaunchAgents");
    fs::set_permissions(&agents, fs::Permissions::from_mode(0o000)).unwrap();
    let releases = tempfile::tempdir().unwrap();
    let hex = newer_release(releases.path());
    let out = update_from(&s, releases.path(), &hex);
    fs::set_permissions(&agents, fs::Permissions::from_mode(0o755)).unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("did not restart"), "{said}");
}

/// A release from before `take-over`, as a rollback installs: the running brain restarts the
/// daemon itself, as it did before.
#[cfg(target_os = "macos")]
#[test]
fn an_update_to_a_release_without_take_over_restarts_a_loaded_daemon() {
    let s = Setup::new(true);
    scratch_agent(&s);
    let releases = tempfile::tempdir().unwrap();
    let hex = older_script(&s, releases.path());
    let out = update_from(&s, releases.path(), &hex);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("restarted the daemon"), "{stdout}");
    let uid = uid();
    assert_eq!(
        s.stub.calls(),
        vec![
            "take-over --help".to_string(),
            format!("print gui/{uid}/nz.omit.brain"),
            format!("kickstart -k gui/{uid}/nz.omit.brain"),
        ]
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_failed_restart_says_what_tries_again() {
    let s = Setup::new(true);
    scratch_agent(&s);
    fs::write(
        s.stub.path(),
        "#!/bin/sh\n[ \"$1\" != kickstart ] || exit 5\n",
    )
    .unwrap();
    let releases = tempfile::tempdir().unwrap();
    let hex = older_script(&s, releases.path());
    let out = update_from(&s, releases.path(), &hex);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("`brain start` tries again"), "{said}");
}

#[cfg(target_os = "macos")]
#[test]
fn an_update_says_when_the_new_release_cannot_take_over() {
    let s = Setup::new(true);
    let releases = tempfile::tempdir().unwrap();
    let then = "[ \"$*\" != 'take-over --help' ] || exit 0\necho 'take-over: no' >&2\nexit 3";
    let hex = script_release(&s, releases.path(), then);
    let out = update_from(&s, releases.path(), &hex);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("brain's daemon did not restart"), "{said}");
    // What the new release said of it, and no restart from here over its failure.
    assert!(said.contains("take-over: no"), "{said}");
    assert_eq!(s.stub.calls(), ["take-over --help", "take-over"]);
}

/// A scratch brain run from its own install, beside the person's login item.
#[cfg(target_os = "macos")]
#[test]
fn a_scratch_init_names_only_what_it_can_do() {
    let s = Setup::new(true);
    own_agent(&s);
    let exe =
        s.h.home
            .path()
            .join("data/bin/brain-current")
            .join(brain::update::exe_name());
    fs::copy(crate::built(), &exe).unwrap();
    for run in ["first", "second"] {
        let out = crate::confined(&exe, s.user.path())
            .args(["init", "--me", "riley", "--vault"])
            .arg(s.h.vault.path())
            .env("BRAIN_HOME", s.h.home.path())
            .env("HOME", s.user.path())
            .env("BRAIN_LAUNCHCTL", s.stub.path())
            .env_remove("ORT_DYLIB_PATH")
            .env_remove("LL_MODELS_DIR")
            .output()
            .unwrap();
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.status.success(), "{run}: {said}");
        assert!(
            said.contains("`brain daemon` in a terminal"),
            "{run}: {said}"
        );
        assert!(!said.contains("`brain start`"), "{run}: {said}");
        assert!(s.stub.calls().is_empty(), "{run}: {:?}", s.stub.calls());
    }
}

#[cfg(target_os = "macos")]
#[test]
fn the_persons_own_brain_may_change_a_scratch_brains_item() {
    let s = Setup::new(true);
    s.h.init();
    assert!(s.brain(&["start"]).status.success());
    let out =
        s.h.brain()
            .env_remove("BRAIN_HOME")
            .env("HOME", s.user.path())
            .env("BRAIN_TEST_ACCOUNT_HOME", s.user.path())
            .env("BRAIN_LAUNCHCTL", s.stub.path())
            .arg("stop")
            .output()
            .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_brain_home_spelled_another_way_is_still_its_own() {
    let s = Setup::new(true);
    s.h.init();
    assert!(s.brain(&["start"]).status.success());
    let out =
        s.h.brain()
            .env("BRAIN_HOME", format!("{}/./", s.h.home.path().display()))
            .env("HOME", s.user.path())
            .env("BRAIN_TEST_ACCOUNT_HOME", s.user.path())
            .env("BRAIN_LAUNCHCTL", s.stub.path())
            .arg("stop")
            .output()
            .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_refused_bootstrap_says_where_to_run_it_from() {
    let s = Setup::new(true);
    s.h.init();
    fs::write(
        s.stub.path(),
        "#!/bin/sh\n[ \"$1\" != bootstrap ] || { echo 'Bootstrap failed: 5: Input/output error' >&2; exit 5; }\n",
    )
    .unwrap();
    let out =
        s.h.brain()
            .env("HOME", s.user.path())
            .env("BRAIN_TEST_ACCOUNT_HOME", s.user.path())
            .env("BRAIN_LAUNCHCTL", s.stub.path())
            // A load always refused costs the test no wait.
            .env("BRAIN_TEST_LOAD_APART_MS", "0")
            .arg("start")
            .output()
            .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(said.contains("Input/output error"), "{said}");
    assert!(said.contains("new Terminal window"), "{said}");
}

/// `program` run by `home` alone, with no `BRAIN_HOME`, as the person's own brain is, on an account
/// whose own home folder is `account`, and from inside `s.user`. It trusts the key of
/// `newer_release`.
#[cfg(target_os = "macos")]
fn by_home(
    s: &Setup,
    program: &Path,
    home: &Path,
    account: &Path,
    args: &[&str],
) -> std::process::Output {
    let trusted: String = public(&key(7)).iter().map(|b| format!("{b:02x}")).collect();
    crate::confined(program, home)
        .env_remove("BRAIN_HOME")
        .env("BRAIN_TEST_ACCOUNT_HOME", account)
        .env("BRAIN_LAUNCHCTL", s.stub.path())
        .env("BRAIN_TEST_RELEASE_KEY", trusted)
        .env_remove("ORT_DYLIB_PATH")
        .env_remove("LL_MODELS_DIR")
        .current_dir(s.user.path())
        .args(args)
        .output()
        .unwrap()
}

/// A brain installed in `s.user` and set up there by a build outside the install, which asks
/// launchd for nothing. Returns the installed one.
#[cfg(target_os = "macos")]
fn installed_by_home(s: &Setup, set_up: bool) -> PathBuf {
    let built = |args: &[&str]| by_home(s, &crate::built(), s.user.path(), s.user.path(), args);
    let dir = PathBuf::from(
        String::from_utf8(built(&["install-dir"]).stdout)
            .unwrap()
            .trim(),
    );
    assert!(dir.starts_with(s.user.path()));
    fs::create_dir_all(dir.join("lib")).unwrap();
    let exe = dir.join(brain::update::exe_name());
    fs::copy(crate::built(), &exe).unwrap();
    if set_up {
        let vault = s.h.vault.path().to_str().unwrap();
        let out = built(&["init", "--me", "riley", "--vault", vault]);
        assert!(out.status.success(), "{}", said(&out));
        assert!(s.stub.calls().is_empty());
    }
    exe
}

#[cfg(target_os = "macos")]
fn said(out: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// How a refusal names the two folders brain compared.
#[cfg(target_os = "macos")]
fn compared(home: &Path, account: &Path) -> String {
    format!(
        "HOME is {}, and this account's home folder is {};",
        home.display(),
        account.display()
    )
}

/// Runs `args` in a throwaway home, with nothing loaded and with a daemon loaded, and checks that
/// brain said why it left the daemon, asked launchd for nothing and changed no login item. `item`
/// is whether that home holds a login item, as an older release left it.
#[cfg(target_os = "macos")]
fn a_throwaway_home_refuses(set_up: bool, item: bool, args: &[&str], code: i32) {
    for loaded in [false, true] {
        let s = Setup::new(false);
        let account = tempfile::tempdir().unwrap();
        let exe = installed_by_home(&s, set_up);
        if !loaded {
            fs::write(s.stub.dir.path().join("booted-out"), "").unwrap();
        }
        let before = item.then(|| own_agent(&s).1);
        let out = by_home(&s, &exe, s.user.path(), account.path(), args);
        let said = said(&out);
        assert_eq!(out.status.code(), Some(code), "loaded {loaded}: {said}");
        assert!(
            said.contains(&compared(s.user.path(), account.path())),
            "{said}"
        );
        assert!(said.contains("left as it is"), "{said}");
        assert!(said.contains("`brain daemon` in a terminal"), "{said}");
        assert!(!said.contains("`brain start`"), "{said}");
        assert!(s.stub.calls().is_empty(), "{:?}", s.stub.calls());
        let agent = s
            .user
            .path()
            .join("Library/LaunchAgents/nz.omit.brain.plist");
        assert_eq!(fs::read_to_string(agent).ok(), before, "{said}");
        assert!(!s.user.path().join("Library/Logs").exists(), "{said}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn start_in_a_throwaway_home_starts_nothing() {
    a_throwaway_home_refuses(true, false, &["start"], 1);
}

#[cfg(target_os = "macos")]
#[test]
fn stop_in_a_throwaway_home_stops_nothing() {
    a_throwaway_home_refuses(true, false, &["stop"], 1);
}

#[cfg(target_os = "macos")]
#[test]
fn init_in_a_throwaway_home_starts_and_restarts_nothing() {
    let vault = tempfile::tempdir().unwrap();
    let vault = vault.path().to_str().unwrap();
    let init = ["init", "--me", "riley", "--vault", vault];
    a_throwaway_home_refuses(false, false, &init, 0);
    a_throwaway_home_refuses(true, false, &init, 0);
    a_throwaway_home_refuses(true, true, &init, 0);
}

#[cfg(target_os = "macos")]
#[test]
fn setup_in_a_throwaway_home_starts_and_restarts_nothing() {
    a_throwaway_home_refuses(false, false, &["setup", "--me", "riley"], 0);
    a_throwaway_home_refuses(true, false, &["setup"], 0);
    a_throwaway_home_refuses(true, true, &["setup"], 0);
}

/// Beside a daemon run by hand in that home, a first setup and a later one say why they left it,
/// that it runs, and not to run another, which would only wait for its lock.
#[cfg(target_os = "macos")]
#[test]
fn setup_in_a_throwaway_home_says_its_daemon_already_runs() {
    let vault = tempfile::tempdir().unwrap();
    let vault = vault.path().to_str().unwrap();
    let init = ["init", "--me", "riley", "--vault", vault];
    for args in [&init[..], &["setup", "--me", "riley"]] {
        for (set_up, what) in [(false, "start"), (true, "restart")] {
            let s = Setup::new(false);
            let account = tempfile::tempdir().unwrap();
            let exe = installed_by_home(&s, set_up);
            let data = exe.ancestors().nth(3).unwrap();
            let lock = data.join(brain_index::files::DAEMON_LOCK);
            let _daemon = brain_platform::fs::Lock::acquire(&lock).unwrap();
            let out = by_home(&s, &exe, s.user.path(), account.path(), args);
            let said = said(&out);
            assert!(out.status.success(), "{said}");
            let why = compared(s.user.path(), account.path());
            let why = format!("brain's daemon did not {what}: {why}");
            assert!(said.contains(&why), "{said}");
            assert!(said.contains("was left as it is.\n"), "{said}");
            assert!(said.contains("already running; it goes on as"), "{said}");
            assert!(said.contains("Do not run another"), "{said}");
            assert!(!said.contains("`brain daemon`"), "{said}");
            assert!(!said.contains("`brain start`"), "{said}");
            assert!(s.stub.calls().is_empty(), "{:?}", s.stub.calls());
            // The rest of `Library` is this brain's own: its data and its install.
            let library = s.user.path().join("Library");
            assert!(!library.join("LaunchAgents").exists(), "{said}");
            assert!(!library.join("Logs").exists(), "{said}");
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn an_update_in_a_throwaway_home_restarts_nothing() {
    let releases = tempfile::tempdir().unwrap();
    newer_release(releases.path());
    let update = ["update", "--from-dir", releases.path().to_str().unwrap()];
    a_throwaway_home_refuses(true, true, &update, 0);
}

/// With no login item there, an update has nothing to restart and nothing to explain.
#[cfg(target_os = "macos")]
#[test]
fn an_update_in_a_throwaway_home_with_no_login_item_says_nothing_of_the_daemon() {
    let releases = tempfile::tempdir().unwrap();
    newer_release(releases.path());
    let s = Setup::new(false);
    let exe = installed_by_home(&s, true);
    let account = tempfile::tempdir().unwrap();
    let update = ["update", "--from-dir", releases.path().to_str().unwrap()];
    let out = by_home(&s, &exe, s.user.path(), account.path(), &update);
    let said = said(&out);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("9.9.9 installed"), "{said}");
    assert!(!said.contains("daemon"), "{said}");
    assert!(s.stub.calls().is_empty(), "{:?}", s.stub.calls());
}

/// The ordinary case, with no `BRAIN_HOME`: launchd is asked these five things and no more.
#[cfg(target_os = "macos")]
#[test]
fn the_persons_own_brain_starts_and_stops_in_the_accounts_own_home() {
    let s = Setup::new(false);
    let exe = installed_by_home(&s, true);
    for command in ["start", "stop"] {
        let out = by_home(&s, &exe, s.user.path(), s.user.path(), &[command]);
        assert!(out.status.success(), "{command}: {}", said(&out));
    }
    let calls = s.stub.calls();
    let asked: Vec<_> = calls.iter().filter_map(|c| c.split(' ').next()).collect();
    assert_eq!(
        asked,
        ["enable", "bootout", "bootstrap", "bootout", "disable"]
    );
}

/// A login item is written from `HOME`, and at the next login a link may be gone and a relative
/// path leads nowhere. A trailing slash is the same path.
#[cfg(target_os = "macos")]
#[test]
fn a_home_spelled_another_way_is_refused() {
    let s = Setup::new(false);
    let exe = installed_by_home(&s, true);
    let links = tempfile::tempdir().unwrap();
    let link = links.path().join("home");
    std::os::unix::fs::symlink(s.user.path(), &link).unwrap();
    let own = s.user.path();
    // A writer at work, since brain's record does not open under a relative `HOME` and the start
    // would stop there.
    let lock = exe.ancestors().nth(3).unwrap();
    let lock = brain_platform::fs::Lock::acquire(&lock.join(brain_index::files::WRITER_LOCK));
    for (home, account) in [(Path::new("."), own), (&link, own), (own, &link)] {
        for command in ["start", "stop"] {
            let out = by_home(&s, &exe, home, account, &[command]);
            let said = said(&out);
            assert_eq!(out.status.code(), Some(1), "{home:?} {command}: {said}");
            assert!(said.contains(&compared(home, account)), "{said}");
            assert!(said.contains("left as it is"), "{said}");
            assert!(s.stub.calls().is_empty(), "{:?}", s.stub.calls());
            assert!(!own.join("Library/LaunchAgents").exists(), "{said}");
            assert!(!own.join("Library/Logs").exists(), "{said}");
        }
    }
    drop(lock.unwrap());
    let slashed = PathBuf::from(format!("{}/", own.display()));
    let out = by_home(&s, &exe, &slashed, own, &["start"]);
    assert!(out.status.success(), "{}", said(&out));
}

/// The account's home comes from the user database, so a made-up `HOME` is never the account's.
#[cfg(target_os = "macos")]
#[test]
fn a_made_up_home_is_refused_by_the_user_database() {
    let s = Setup::new(true);
    let out =
        s.h.brain()
            .env("HOME", s.user.path())
            .env_remove("BRAIN_TEST_ACCOUNT_HOME")
            .env("BRAIN_LAUNCHCTL", s.stub.path())
            .arg("stop")
            .output()
            .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{said}");
    let home = format!("HOME is {}, and this account's", s.user.path().display());
    assert!(said.contains(&home), "{said}");
    assert!(s.stub.calls().is_empty(), "{:?}", s.stub.calls());
}

/// The user database names no home folder.
#[cfg(target_os = "macos")]
#[test]
fn an_account_whose_home_is_not_found_changes_nothing() {
    let releases = tempfile::tempdir().unwrap();
    newer_release(releases.path());
    let update = ["update", "--from-dir", releases.path().to_str().unwrap()];
    let s = Setup::new(false);
    let exe = installed_by_home(&s, true);
    let (agent, before) = own_agent(&s);
    for (args, code) in [(&["start"][..], 1), (&["stop"], 1), (&update, 0)] {
        let out = by_home(&s, &exe, s.user.path(), Path::new(""), args);
        let said = said(&out);
        assert_eq!(out.status.code(), Some(code), "{args:?}: {said}");
        assert!(said.contains("home folder cannot be found"), "{said}");
        assert!(said.contains("left as it is"), "{said}");
        assert!(s.stub.calls().is_empty(), "{:?}", s.stub.calls());
        assert_eq!(fs::read_to_string(&agent).unwrap(), before);
    }
}

/// A newer release, signed with a test key the debug build is told to trust. Its brain is the
/// one under test, started by a script, so that what an update runs of it happens.
fn newer_release(dir: &Path) -> String {
    let k = key(7);
    let script = format!("#!/bin/sh\nexec '{}' \"$@\"\n", crate::built().display());
    archive_holding(dir, "9.9.9", std::slice::from_ref(&k), &script);
    public(&k).iter().map(|b| format!("{b:02x}")).collect()
}

/// A newer release whose brain is a script: it adds its arguments to the stub's calls, so their
/// order against launchctl's shows, and exits `code`. It has a `take-over`.
#[cfg(unix)]
fn newer_script(s: &Setup, dir: &Path, code: u8) -> String {
    script_release(
        s,
        dir,
        &format!("[ \"$*\" != 'take-over --help' ] || exit 0\nexit {code}"),
    )
}

/// As `newer_script`, but from before `take-over`: a command it does not know exits 2.
#[cfg(target_os = "macos")]
fn older_script(s: &Setup, dir: &Path) -> String {
    script_release(s, dir, "exit 2")
}

#[cfg(unix)]
fn script_release(s: &Setup, dir: &Path, then: &str) -> String {
    let k = key(7);
    let script = format!(
        "#!/bin/sh\necho \"$*\" >> '{}'\n{then}\n",
        s.stub.dir.path().join("calls").display()
    );
    archive_of(
        dir,
        "9.9.9",
        std::slice::from_ref(&k),
        script.as_bytes(),
        b"runtime 9.9.9",
    );
    public(&k).iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(unix)]
#[test]
fn update_has_the_new_release_write_the_plugin() {
    let s = Setup::new(true);
    scratch_agent(&s);
    fs::create_dir_all(s.h.home.path().join("data/claude-plugin")).unwrap();
    let releases = tempfile::tempdir().unwrap();
    let hex = newer_script(&s, releases.path(), 0);
    let out = update_from(&s, releases.path(), &hex);
    assert!(out.status.success());
    let calls = s.stub.calls();
    assert_eq!(calls.first().map(String::as_str), Some("plugin-refresh"));
    #[cfg(target_os = "macos")]
    assert!(calls[1..].iter().any(|c| c == "take-over"), "{calls:?}");
}

#[cfg(unix)]
#[test]
fn a_plugin_the_new_release_cannot_write_does_not_fail_the_update() {
    let s = Setup::new(true);
    fs::create_dir_all(s.h.home.path().join("data/claude-plugin")).unwrap();
    let releases = tempfile::tempdir().unwrap();
    let hex = newer_script(&s, releases.path(), 3);
    let out = update_from(&s, releases.path(), &hex);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert!(err.contains("an editor plugin was not updated"), "{err}");
}

#[cfg(unix)]
#[test]
fn an_antigravity_only_install_refreshes_on_update() {
    let s = Setup::new(true);
    scratch_agent(&s);
    fs::create_dir_all(s.h.home.path().join("data/agy-plugin")).unwrap();
    let releases = tempfile::tempdir().unwrap();
    let hex = newer_script(&s, releases.path(), 0);
    assert!(update_from(&s, releases.path(), &hex).status.success());
    assert_eq!(
        s.stub.calls().first().map(String::as_str),
        Some("plugin-refresh")
    );
}

#[cfg(unix)]
#[test]
fn an_update_with_no_plugin_refreshes_none() {
    let s = Setup::new(true);
    let releases = tempfile::tempdir().unwrap();
    let hex = newer_script(&s, releases.path(), 0);
    assert!(update_from(&s, releases.path(), &hex).status.success());
    assert!(!s.stub.calls().contains(&"plugin-refresh".to_string()));
}

#[test]
fn plugin_refresh_writes_only_a_plugin_that_was_there() {
    let s = Setup::new(true);
    assert!(s.brain(&["plugin-refresh"]).status.success());
    assert!(!s.h.home.path().join("data/claude-plugin").exists());
}

fn update_from(s: &Setup, releases: &Path, hex: &str) -> std::process::Output {
    s.h.brain()
        .env("HOME", s.user.path())
        .env("BRAIN_TEST_ACCOUNT_HOME", s.user.path())
        .env("BRAIN_LAUNCHCTL", s.stub.path())
        .env("BRAIN_TEST_RELEASE_KEY", hex)
        .args(["update", "--from-dir", releases.to_str().unwrap()])
        .output()
        .unwrap()
}

#[cfg(target_os = "macos")]
#[test]
fn an_update_in_a_home_with_no_login_item_restarts_no_daemon() {
    let s = Setup::new(true);
    let releases = tempfile::tempdir().unwrap();
    let hex = newer_release(releases.path());
    let out = update_from(&s, releases.path(), &hex);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert!(stdout.contains("9.9.9 installed"), "{stdout}");
    assert!(!stdout.contains("restarted the daemon"), "{stdout}");
    assert!(s.stub.calls().is_empty(), "{:?}", s.stub.calls());
}

/// The running brain is the release being replaced, so the one installed is asked to take over
/// the daemon. `tests/it/take_over.rs` covers what it then does.
#[cfg(unix)]
#[test]
fn update_has_the_new_release_take_over_the_daemon() {
    let s = Setup::new(true);
    let releases = tempfile::tempdir().unwrap();
    let ran = s.stub.dir.path().join("ran");
    let then = format!(
        "[ \"$*\" != take-over ] || {{ echo \"$0\" >'{}'; echo 'from take-over'; }}",
        ran.display()
    );
    let hex = script_release(&s, releases.path(), &then);
    let out = update_from(&s, releases.path(), &hex);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert!(stdout.contains("9.9.9 installed"), "{stdout}");
    let installed =
        s.h.home
            .path()
            .join("data/bin/brain-current")
            .join(brain::update::exe_name());
    let script = fs::read_to_string(&installed).unwrap();
    assert!(script.contains(&then), "{script}");
    if cfg!(target_os = "macos") {
        assert_eq!(s.stub.calls(), ["take-over --help", "take-over"]);
        assert_eq!(
            fs::read_to_string(ran).unwrap().trim(),
            installed.to_str().unwrap()
        );
        assert!(stdout.contains("from take-over"), "{stdout}");
    } else {
        assert!(s.stub.calls().is_empty(), "{:?}", s.stub.calls());
    }
}

/// A release that holds an app bundle: what an update runs of it is the bundle's binary.
#[cfg(unix)]
#[test]
fn update_runs_the_bundle_binary_of_a_release_that_holds_one() {
    let s = Setup::new(true);
    scratch_agent(&s);
    fs::create_dir_all(s.h.home.path().join("data/claude-plugin")).unwrap();
    let releases = tempfile::tempdir().unwrap();
    let calls = s.stub.dir.path().join("calls");
    let script = |from: &str| format!("#!/bin/sh\necho \"{from}$*\" >> '{}'\n", calls.display());
    let k = key(7);
    bundle_archive(
        releases.path(),
        "9.9.9",
        std::slice::from_ref(&k),
        script("root ").as_bytes(),
        script("").as_bytes(),
    );
    let hex: String = public(&k).iter().map(|b| format!("{b:02x}")).collect();
    let out = update_from(&s, releases.path(), &hex);
    assert!(out.status.success(), "{}", said(&out));
    let ran: Vec<String> = s
        .stub
        .calls()
        .into_iter()
        .filter(|c| c.contains("plugin-refresh") || c.contains("take-over"))
        .collect();
    let expected: &[&str] = if cfg!(target_os = "macos") {
        &["plugin-refresh", "take-over --help", "take-over"]
    } else {
        &["plugin-refresh"]
    };
    assert_eq!(ran, expected);
}

#[test]
fn an_unsigned_local_release_is_refused() {
    let s = Setup::new(true);
    let releases = tempfile::tempdir().unwrap();
    let hex = newer_release(releases.path());
    let name = format!(
        "brain-9.9.9-{}.tar.gz",
        brain::update::host_target().unwrap()
    );
    let unsigned = releases.path().join(format!("unsigned-{name}"));
    fs::rename(&unsigned, releases.path().join(&name)).unwrap();
    let out = update_from(&s, releases.path(), &hex);
    assert_eq!(out.status.code(), Some(1));
    assert!(s.stub.calls().is_empty());
}

#[cfg(not(target_os = "macos"))]
#[test]
fn start_outside_macos_says_so() {
    let s = Setup::new(true);
    s.h.init();
    let out = s.brain(&["start"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("macOS only"));
}

#[cfg(not(target_os = "macos"))]
#[test]
fn an_update_outside_macos_restarts_nothing_and_succeeds() {
    let s = Setup::new(true);
    let releases = tempfile::tempdir().unwrap();
    let hex = newer_release(releases.path());
    let out = update_from(&s, releases.path(), &hex);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("9.9.9 installed"), "{stdout}");
    assert!(!stdout.contains("restarted"), "{stdout}");
}

#[cfg(target_os = "macos")]
#[test]
fn init_starts_the_daemon_when_installed() {
    let s = Setup::new(true);
    let exe =
        s.h.home
            .path()
            .join("data/bin/brain-current")
            .join(brain::update::exe_name());
    fs::copy(crate::built(), &exe).unwrap();
    let out = crate::confined(&exe, s.user.path())
        .args(["init", "--me", "riley", "--vault"])
        .arg(s.h.vault.path())
        .env("BRAIN_HOME", s.h.home.path())
        .env("HOME", s.user.path())
        .env("BRAIN_LAUNCHCTL", s.stub.path())
        .env_remove("ORT_DYLIB_PATH")
        .env_remove("LL_MODELS_DIR")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let uid = uid();
    assert!(
        s.stub
            .calls()
            .contains(&format!("enable gui/{uid}/nz.omit.brain")),
        "{:?}",
        s.stub.calls()
    );
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("brain's daemon is running"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn init_from_a_build_outside_the_install_starts_nothing() {
    let s = Setup::new(true);
    let out = s.brain(&[
        "init",
        "--me",
        "riley",
        "--vault",
        s.h.vault.path().to_str().unwrap(),
    ]);
    assert!(out.status.success());
    assert!(s.stub.calls().is_empty(), "{:?}", s.stub.calls());
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("run `brain daemon`"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

/// The installed brain, so that `init` and `setup` run as they do for a person.
#[cfg(target_os = "macos")]
fn installed(s: &Setup, args: &[&str]) -> String {
    let exe =
        s.h.home
            .path()
            .join("data/bin/brain-current")
            .join(brain::update::exe_name());
    if fs::read(&exe).is_ok_and(|bytes| bytes == b"binary old") {
        fs::copy(crate::built(), &exe).unwrap();
    }
    let out = crate::confined(&exe, s.user.path())
        .args(args)
        .env("BRAIN_HOME", s.h.home.path())
        .env("BRAIN_LAUNCHCTL", s.stub.path())
        .env_remove("ORT_DYLIB_PATH")
        .env_remove("LL_MODELS_DIR")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[cfg(target_os = "macos")]
#[test]
fn setup_starts_the_daemon_on_a_new_brain_and_restarts_a_running_one() {
    let s = Setup::new(true);
    let out = installed(&s, &["setup", "--me", "riley"]);
    assert!(out.contains("brain's daemon is running"), "{out}");
    let before = s.stub.calls().len();
    let out = installed(&s, &["setup"]);
    let calls = s.stub.calls().split_off(before);
    let uid = uid();
    assert!(
        calls.contains(&format!("kickstart -k gui/{uid}/nz.omit.brain")),
        "{calls:?}"
    );
    assert!(out.contains("brain's daemon restarted"), "{out}");
}

#[cfg(target_os = "macos")]
#[test]
fn init_over_a_stopped_brain_starts_nothing() {
    let s = Setup::new(true);
    let vault = s.h.vault.path().to_str().unwrap().to_string();
    let init = ["init", "--me", "riley", "--vault", &vault];
    installed(&s, &init);
    installed(&s, &["stop"]);
    let before = s.stub.calls().len();
    let out = installed(&s, &init);
    let calls = s.stub.calls().split_off(before);
    assert!(calls.iter().all(|c| c.starts_with("print ")), "{calls:?}");
    assert!(out.contains("brain's daemon is not running"), "{out}");
}

#[cfg(target_os = "macos")]
#[test]
fn setup_leaves_a_stopped_daemon_stopped() {
    let s = Setup::new(true);
    s.h.init_without_setup();
    installed(&s, &["start"]);
    installed(&s, &["stop"]);
    let before = s.stub.calls().len();
    let out = installed(&s, &["setup", "--auto"]);
    let calls = s.stub.calls().split_off(before);
    assert!(calls.iter().all(|c| c.starts_with("print ")), "{calls:?}");
    assert!(out.contains("`brain start`"), "{out}");
}

#[cfg(not(target_os = "macos"))]
#[test]
fn take_over_does_nothing_outside_macos() {
    let s = Setup::new(true);
    s.h.init();
    let out = s.brain(&["take-over"]);
    assert!(out.status.success());
    assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
    assert!(s.stub.calls().is_empty());
}

#[cfg(target_os = "macos")]
#[test]
fn the_login_item_names_the_root_binary_over_a_bundle_that_does_not_run() {
    let s = Setup::new(true);
    s.h.init();
    let current = s.h.home.path().join("data/bin/brain-current");
    super::connect::script(&current.join("Brain.app/Contents/MacOS/brain"), "exit 1");
    let out = s.brain(&["start"]);
    assert!(out.status.success(), "{}", said(&out));
    let agent = s
        .user
        .path()
        .join("Library/LaunchAgents/nz.omit.brain.plist");
    let plist = fs::read_to_string(agent).unwrap();
    let root = format!("<string>{}</string>", current.join("brain").display());
    assert!(plist.contains(&root), "{plist}");
}

/// A release whose bundle does not run is run from its root binary, and a link an earlier release
/// left in the bundle goes there too.
#[cfg(unix)]
#[test]
fn an_update_runs_the_root_binary_of_a_release_whose_bundle_does_not_run() {
    let s = Setup::new(true);
    scratch_agent(&s);
    fs::create_dir_all(s.h.home.path().join("data/claude-plugin")).unwrap();
    let current = s.h.home.path().join("data/bin/brain-current");
    let link = s.user.path().join(".local/bin/brain");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(current.join("Brain.app/Contents/MacOS/brain"), &link).unwrap();
    let releases = tempfile::tempdir().unwrap();
    let calls = s.stub.dir.path().join("calls");
    let root = format!("#!/bin/sh\necho \"root $*\" >> '{}'\n", calls.display());
    let k = key(7);
    bundle_archive(
        releases.path(),
        "9.9.9",
        std::slice::from_ref(&k),
        root.as_bytes(),
        b"#!/bin/sh\nexit 1\n",
    );
    let hex: String = public(&k).iter().map(|b| format!("{b:02x}")).collect();
    let out = update_from(&s, releases.path(), &hex);
    assert!(out.status.success(), "{}", said(&out));
    let ran = s.stub.calls();
    assert!(ran.iter().any(|c| c == "root plugin-refresh"), "{ran:?}");
    assert_eq!(fs::read_link(&link).unwrap(), current.join("brain"));
}
