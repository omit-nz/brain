//! `brain start`, `brain stop` and the update's restart, against a `launchctl` stub that records
//! its arguments, so no test reaches the real launchd.

use std::fs;
use std::path::{Path, PathBuf};

use super::Home;
#[cfg(unix)]
use super::update::archive_of;
use super::update::{archive, key, public};

/// A `launchctl` stub in its own folder: appends each call's arguments as one line to `calls`,
/// and answers `print` as loaded until a `bootout` with no `bootstrap` after it. The answer names
/// the file loaded, as launchd's does, once a `bootstrap` or `loaded_from` gave one.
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
                 bootstrap) rm -f '{out}'; printf '%s' \"$3\" > '{from}' ;;\n\
                 print) [ ! -e '{out}' ] || exit 1\n\
                 [ ! -e '{from}' ] || printf '%s = {{\\n\\tactive count = 1\\n\\tpath = %s\\n\\ttype = LaunchAgent\\n\\tstdout path = /dev/null\\n\\tstderr path = /dev/null\\n}}\\n' \"$2\" \"$(cat '{from}')\" ;;\n\
                 esac\nexit 0\n",
                calls = dir.path().join("calls").display(),
                out = dir.path().join("booted-out").display(),
                from = dir.path().join("loaded-from").display()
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

    /// Answers `print` as loaded from `path`.
    #[cfg(target_os = "macos")]
    pub(crate) fn loaded_from(&self, path: &Path) {
        fs::write(self.dir.path().join("loaded-from"), path.to_str().unwrap()).unwrap();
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
            format!("print gui/{uid}/nz.omit.brain"),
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
            format!("print gui/{uid}/nz.omit.brain"),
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
fn start_refuses_without_a_config_or_index() {
    let s = Setup::new(true);
    let out = s.brain(&["start"]);
    assert_eq!(out.status.code(), Some(1), "no config");
    s.h.init();
    let index = s.h.index_db();
    fs::remove_file(&index).unwrap();
    fs::create_dir_all(&index).unwrap();
    let out = s.brain(&["start"]);
    assert_eq!(out.status.code(), Some(1), "an index that cannot be made");
    assert!(s.stub.calls().is_empty());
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
    assert_only_looked(&s.stub.calls(), "start");
}

/// Nothing but `print` was asked of launchd.
#[cfg(target_os = "macos")]
fn assert_only_looked(calls: &[String], case: &str) {
    let uid = uid();
    assert_eq!(calls, [format!("print gui/{uid}/nz.omit.brain")], "{case}");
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
    let hex = newer_release(releases.path());
    let out = update_from(&s, releases.path(), &hex);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("`brain start` tries again"), "{said}");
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
    let out = s.brain(&["start"]);
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(said.contains("Input/output error"), "{said}");
    assert!(said.contains("new Terminal window"), "{said}");
}

/// An installed brain in a home of its own, run under `BRAIN_HOME` or by its `HOME` alone, while
/// launchd holds the daemon that another home, `theirs`, loaded.
#[cfg(target_os = "macos")]
struct Beside {
    s: Setup,
    theirs: tempfile::TempDir,
    brain_home: bool,
    exe: PathBuf,
}

#[cfg(target_os = "macos")]
impl Beside {
    fn new(brain_home: bool) -> Beside {
        let mut b = Beside {
            s: Setup::new(false),
            theirs: tempfile::tempdir().unwrap(),
            brain_home,
            exe: PathBuf::new(),
        };
        let dir = b.run(&crate::built(), &["install-dir"]);
        let dir = PathBuf::from(String::from_utf8(dir.stdout).unwrap().trim());
        assert!(dir.starts_with(if brain_home {
            b.s.h.home.path()
        } else {
            b.s.user.path()
        }));
        fs::create_dir_all(dir.join("lib")).unwrap();
        b.exe = dir.join(brain::update::exe_name());
        fs::write(&b.exe, "binary old").unwrap();
        fs::create_dir_all(b.their_item().parent().unwrap()).unwrap();
        fs::write(b.their_item(), "theirs").unwrap();
        b.s.stub.loaded_from(&b.their_item());
        b
    }

    fn init(&self, program: &Path) -> std::process::Output {
        let vault = self.s.h.vault.path().to_str().unwrap();
        let out = self.run(program, &["init", "--me", "riley", "--vault", vault]);
        assert!(out.status.success(), "{}", said(&out));
        out
    }

    /// Set up by a build outside the install, which asks launchd for nothing.
    fn set_up(&self) {
        self.init(&crate::built());
        assert!(self.s.stub.calls().is_empty());
    }

    fn their_item(&self) -> PathBuf {
        self.theirs
            .path()
            .join("Library/LaunchAgents/nz.omit.brain.plist")
    }

    fn command(&self, program: &Path) -> std::process::Command {
        let mut c = crate::confined(program, self.s.user.path());
        c.env("BRAIN_LAUNCHCTL", self.s.stub.path())
            .env_remove("ORT_DYLIB_PATH")
            .env_remove("LL_MODELS_DIR");
        if self.brain_home {
            c.env("BRAIN_HOME", self.s.h.home.path());
        } else {
            c.env_remove("BRAIN_HOME");
        }
        c
    }

    fn run(&self, program: &Path, args: &[&str]) -> std::process::Output {
        self.command(program).args(args).output().unwrap()
    }

    /// This home's own login item, as this brain writes it.
    fn write_own_item(&self) {
        if self.brain_home {
            scratch_agent(&self.s);
        } else {
            own_agent(&self.s);
        }
    }

    fn own_item(&self) -> Option<Vec<u8>> {
        fs::read(
            self.s
                .user
                .path()
                .join("Library/LaunchAgents/nz.omit.brain.plist"),
        )
        .ok()
    }
}

#[cfg(target_os = "macos")]
fn said(out: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// Runs `act` with and without `BRAIN_HOME` and with and without a login item of this home's own,
/// each beside a daemon another home loaded, and checks that it only looked, wrote no login item
/// and said whose daemon it left.
#[cfg(target_os = "macos")]
fn leaves_their_daemon(act: impl Fn(&Beside) -> std::process::Output) {
    for (brain_home, own) in [(true, false), (false, false), (true, true), (false, true)] {
        let case = format!("BRAIN_HOME {brain_home}, own login item {own}");
        let b = Beside::new(brain_home);
        if own {
            b.write_own_item();
        }
        let before = b.own_item();
        let said = said(&act(&b));
        assert_only_looked(&b.s.stub.calls(), &format!("{case}: {said}"));
        assert!(
            said.contains(&b.their_item().display().to_string()),
            "{case}: {said}"
        );
        assert!(said.contains("left as it is"), "{case}: {said}");
        assert!(
            said.contains("`brain daemon` in a terminal"),
            "{case}: {said}"
        );
        assert!(said.contains("to the Trash"), "{case}: {said}");
        assert!(said.contains("`brain start`"), "{case}: {said}");
        assert!(said.contains("`brain stop`"), "{case}: {said}");
        assert_eq!(b.own_item(), before, "{case}");
        assert!(!b.s.user.path().join("Library/Logs").exists(), "{case}");
        assert_eq!(fs::read(b.their_item()).unwrap(), b"theirs", "{case}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn start_leaves_a_daemon_another_home_loaded() {
    leaves_their_daemon(|b| {
        b.set_up();
        let out = b.run(&crate::built(), &["start"]);
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        out
    });
}

#[cfg(target_os = "macos")]
#[test]
fn stop_leaves_a_daemon_another_home_loaded() {
    leaves_their_daemon(|b| {
        b.set_up();
        let out = b.run(&crate::built(), &["stop"]);
        assert_eq!(out.status.code(), Some(1), "{}", said(&out));
        out
    });
}

#[cfg(target_os = "macos")]
#[test]
fn init_from_an_installed_brain_leaves_a_daemon_another_home_loaded() {
    leaves_their_daemon(|b| {
        fs::copy(crate::built(), &b.exe).unwrap();
        b.init(&b.exe)
    });
}

#[cfg(target_os = "macos")]
#[test]
fn an_update_leaves_a_daemon_another_home_loaded() {
    for brain_home in [true, false] {
        let b = Beside::new(brain_home);
        b.set_up();
        b.write_own_item();
        let releases = tempfile::tempdir().unwrap();
        let hex = newer_release(releases.path());
        let out = b
            .command(&crate::built())
            .env("BRAIN_TEST_RELEASE_KEY", hex)
            .args(["update", "--from-dir", releases.path().to_str().unwrap()])
            .output()
            .unwrap();
        let said = said(&out);
        assert!(out.status.success(), "{said}");
        assert!(said.contains("9.9.9 installed"), "{said}");
        assert!(!said.contains("restarted the daemon"), "{said}");
        assert!(said.contains("did not restart"), "{said}");
        assert!(
            said.contains(&b.their_item().display().to_string()),
            "{said}"
        );
        assert!(said.contains("`brain start`"), "{said}");
        assert_only_looked(&b.s.stub.calls(), &said);
        // Another update finds nothing newer and restarts nothing, so this is the way back.
        fs::remove_file(b.their_item()).unwrap();
        let out = b.run(&crate::built(), &["start"]);
        assert!(out.status.success(), "{}", self::said(&out));
    }
}

/// Each way back the refusal names works once the file is gone.
#[cfg(target_os = "macos")]
#[test]
fn a_loaded_item_whose_file_is_gone_is_replaced_or_stopped() {
    for (brain_home, command, last) in [
        (true, "start", "bootstrap "),
        (false, "start", "bootstrap "),
        (true, "stop", "disable "),
        (false, "stop", "disable "),
    ] {
        let b = Beside::new(brain_home);
        b.set_up();
        let refused = b.run(&crate::built(), &[command]);
        assert_eq!(refused.status.code(), Some(1), "{}", said(&refused));
        fs::remove_file(b.their_item()).unwrap();
        let out = b.run(&crate::built(), &[command]);
        assert!(out.status.success(), "{command}: {}", said(&out));
        assert_eq!(b.own_item().is_some(), command == "start");
        let calls = b.s.stub.calls();
        assert!(calls.last().unwrap().starts_with(last), "{calls:?}");
    }
}

/// A folder above the loaded file that is now a file leaves nothing there either.
#[cfg(target_os = "macos")]
#[test]
fn a_loaded_item_whose_folder_is_now_a_file_is_replaced() {
    let b = Beside::new(false);
    b.set_up();
    let agents = b.their_item().parent().unwrap().to_path_buf();
    fs::remove_dir_all(&agents).unwrap();
    fs::write(&agents, "").unwrap();
    let out = b.run(&crate::built(), &["start"]);
    assert!(out.status.success(), "{}", said(&out));
}

/// `command` run without `BRAIN_HOME` while `agents`, a folder of login items, cannot be looked
/// into.
#[cfg(target_os = "macos")]
fn run_unseen(b: &Beside, agents: &Path, command: &str) -> std::process::Output {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(agents, fs::Permissions::from_mode(0o000)).unwrap();
    let out = b.run(&crate::built(), &[command]);
    fs::set_permissions(agents, fs::Permissions::from_mode(0o755)).unwrap();
    out
}

#[cfg(target_os = "macos")]
#[test]
fn stop_knows_its_own_login_item_when_it_cannot_look_at_it() {
    let b = Beside::new(false);
    b.set_up();
    let (item, _) = own_agent(&b.s);
    b.s.stub.loaded_from(&item);
    let out = run_unseen(&b, item.parent().unwrap(), "stop");
    assert!(out.status.success(), "{}", said(&out));
    let calls = b.s.stub.calls();
    let verbs: Vec<_> = calls.iter().filter_map(|c| c.split(' ').next()).collect();
    assert_eq!(verbs, ["print", "bootout", "disable"]);
}

#[cfg(target_os = "macos")]
#[test]
fn a_loaded_item_that_cannot_be_looked_at_is_left_alone() {
    for command in ["start", "stop"] {
        let b = Beside::new(false);
        b.set_up();
        let out = run_unseen(&b, b.their_item().parent().unwrap(), command);
        let said = said(&out);
        assert_eq!(out.status.code(), Some(1), "{command}: {said}");
        assert!(said.contains("left as it is"), "{command}: {said}");
        assert_only_looked(&b.s.stub.calls(), command);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_login_item_spelled_another_way_is_still_its_own() {
    let s = Setup::new(true);
    s.h.init();
    assert!(s.brain(&["start"]).status.success());
    let links = tempfile::tempdir().unwrap();
    let link = links.path().join("home");
    std::os::unix::fs::symlink(s.user.path(), &link).unwrap();
    for home in [
        format!("{}/./", s.user.path().display()),
        link.display().to_string(),
    ] {
        for command in ["start", "stop", "start"] {
            s.stub.loaded_from(Path::new(&format!(
                "{home}/Library/LaunchAgents/nz.omit.brain.plist"
            )));
            let out = s.brain(&[command]);
            assert!(out.status.success(), "{home} {command}: {}", said(&out));
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn start_loads_the_agent_when_none_is_loaded() {
    let s = Setup::new(true);
    s.h.init();
    assert!(s.brain(&["stop"]).status.success());
    let before = s.stub.calls().len();
    let out = s.brain(&["start"]);
    assert!(out.status.success(), "{}", said(&out));
    let calls = s.stub.calls().split_off(before);
    let verbs: Vec<_> = calls.iter().filter_map(|c| c.split(' ').next()).collect();
    assert_eq!(verbs, ["print", "enable", "bootout", "bootstrap"]);
}

/// A newer release, signed with a test key the debug build is told to trust.
fn newer_release(dir: &Path) -> String {
    let k = key(7);
    archive(dir, "9.9.9", std::slice::from_ref(&k));
    public(&k).iter().map(|b| format!("{b:02x}")).collect()
}

/// A newer release whose brain is a script: it adds its arguments to the stub's calls, so their
/// order against launchctl's shows, and exits `code`.
#[cfg(unix)]
fn newer_script(s: &Setup, dir: &Path, code: u8) -> String {
    let k = key(7);
    let script = format!(
        "#!/bin/sh\necho \"$*\" >> '{}'\nexit {code}\n",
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
    assert!(
        calls[1..].iter().any(|c| c.starts_with("kickstart")),
        "{calls:?}"
    );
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
fn an_update_with_no_plugin_runs_nothing() {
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

#[cfg(target_os = "macos")]
#[test]
fn update_restarts_a_loaded_daemon() {
    let s = Setup::new(true);
    scratch_agent(&s);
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
    assert!(stdout.contains("restarted the daemon"), "{stdout}");
    let uid = uid();
    assert_eq!(
        s.stub.calls(),
        vec![
            format!("print gui/{uid}/nz.omit.brain"),
            format!("kickstart -k gui/{uid}/nz.omit.brain"),
        ]
    );
    assert_eq!(
        fs::read_to_string(
            s.h.home
                .path()
                .join("data/bin/brain-current")
                .join(brain::update::exe_name())
        )
        .unwrap(),
        "binary 9.9.9"
    );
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
