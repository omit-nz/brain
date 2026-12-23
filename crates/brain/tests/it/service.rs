//! `brain start`, `brain stop` and the update's restart, against a stub of this system's service
//! tool that records its arguments, so no test reaches the real one.

use std::fs;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use brain_platform::service::Item;

use super::Home;
#[cfg(unix)]
use super::update::archive_of;
use super::update::{archive, key, public};

#[cfg(unix)]
mod items;
#[cfg(unix)]
mod refused;
#[cfg(unix)]
use items::{loaded_call, restart_call};

/// The variable that names this system's stub.
pub(crate) const TOOL: &str = if cfg!(target_os = "macos") {
    "BRAIN_LAUNCHCTL"
} else {
    "BRAIN_SYSTEMCTL"
};

/// A stub in its own folder: appends each call's arguments as one line to `calls`. It answers
/// launchd's `print` as loaded until a `bootout` with no `bootstrap` after it, and systemd's
/// `is-active` as active until a `disable` with no `restart` after it.
pub(crate) struct Stub {
    dir: tempfile::TempDir,
}

impl Stub {
    pub(crate) fn new() -> Stub {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("stub");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$*\" >> '{calls}'\ncase \"$1\" in\n\
                 bootout) : > '{out}' ;;\n\
                 bootstrap) rm -f '{out}' ;;\n\
                 print) [ ! -e '{out}' ] || exit 1; printf '\\tstate = running\\n' ;;\n\
                 --user) case \"$2\" in\n\
                 disable) : > '{out}' ;;\n\
                 restart) rm -f '{out}' ;;\n\
                 is-active) [ ! -e '{out}' ] || {{ echo inactive; exit 3; }} ;;\n\
                 esac ;;\n\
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

    /// Has every call that holds `verb` refused from now on.
    #[cfg(unix)]
    fn refuse(&self, verb: &str) {
        let script = fs::read_to_string(self.path()).unwrap();
        let refused = format!("case \"$*\" in *{verb}*) echo refused >&2; exit 5 ;; esac");
        fs::write(
            self.path(),
            script.replacen('\n', &format!("\n{refused}\n"), 1),
        )
        .unwrap();
    }

    pub(crate) fn path(&self) -> PathBuf {
        self.dir.path().join("stub")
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
            .env(TOOL, self.stub.path())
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
        brain_platform::service::Item::Daemon,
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
        brain_platform::service::Item::Daemon,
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

#[cfg(unix)]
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
#[cfg(unix)]
#[test]
fn a_scratch_init_names_only_what_it_can_do() {
    let s = Setup::new(true);
    items::register(&s, None, Item::Daemon);
    let before = s.stub.calls().len();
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
            .env(TOOL, s.stub.path())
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
        assert_eq!(s.stub.calls().len(), before, "{run}: {:?}", s.stub.calls());
    }
}

#[cfg(unix)]
#[test]
fn the_persons_own_brain_may_change_a_scratch_brains_item() {
    let s = Setup::new(true);
    s.h.init();
    assert!(s.brain(&["start"]).status.success());
    let before = s.stub.calls().len();
    let out =
        s.h.brain()
            .env_remove("BRAIN_HOME")
            // Their folders are then the ones under `HOME`, never the test runner's.
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .env("HOME", s.user.path())
            .env(TOOL, s.stub.path())
            .arg("stop")
            .output()
            .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let calls = s.stub.calls().split_off(before);
    let stopped = if cfg!(target_os = "macos") {
        "bootout "
    } else {
        "--user disable --now brain.service"
    };
    assert!(calls.iter().any(|c| c.starts_with(stopped)), "{calls:?}");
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

/// Each names what is run on its own system.
#[test]
fn how_to_install_names_this_systems_installer() {
    let installer = if cfg!(target_os = "macos") {
        "brain.pkg"
    } else if cfg!(windows) {
        "scripts/install.ps1"
    } else {
        "scripts/install.sh"
    };
    let said = brain_platform::service::HOW_TO_INSTALL;
    assert!(said.ends_with(installer), "{said}");
}

/// Windows has no login item yet: each command that would use one says so.
#[cfg(windows)]
#[test]
fn start_and_stop_on_windows_say_so() {
    let s = Setup::new(true);
    s.h.init();
    for command in ["start", "stop"] {
        let out = s.brain(&[command]);
        let said = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{command}: {said}");
        assert!(said.contains("macOS and Linux only"), "{said}");
        // `start` also says what to run in its place.
        assert_eq!(
            said.contains("`brain daemon`"),
            command == "start",
            "{said}"
        );
    }
    assert!(s.stub.calls().is_empty());
}

/// `init` starts no daemon there, on a new brain or over one: it says how to run one.
#[cfg(windows)]
#[test]
fn init_on_windows_says_to_run_the_daemon_by_hand() {
    let s = Setup::new(true);
    let vault = s.h.vault.path().to_str().unwrap().to_string();
    for run in ["first", "second"] {
        let out = installed(&s, &["init", "--me", "riley", "--vault", &vault]);
        assert!(
            out.contains("run `brain daemon` in a terminal"),
            "{run}: {out}"
        );
        assert!(!out.contains("`brain start`"), "{run}: {out}");
    }
    assert!(s.stub.calls().is_empty(), "{:?}", s.stub.calls());
}

#[cfg(windows)]
#[test]
fn an_update_on_windows_restarts_nothing_and_succeeds() {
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

/// A newer release, signed with a test key the debug build is told to trust.
fn newer_release(dir: &Path) -> String {
    let k = key(7);
    archive(dir, "9.9.9", std::slice::from_ref(&k));
    public(&k).iter().map(|b| format!("{b:02x}")).collect()
}

/// A newer release whose brain is a script: it adds its arguments to the stub's calls, so their
/// order against the service tool's shows, and exits `code`.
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
        .env(TOOL, s.stub.path())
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
fn the_help_of_start_names_both_systems_with_a_login_item() {
    let out = Setup::new(false).brain(&["start", "--help"]);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("(macOS and Linux)"), "{said}");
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

#[cfg(unix)]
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
        .env(TOOL, s.stub.path())
        .env_remove("ORT_DYLIB_PATH")
        .env_remove("LL_MODELS_DIR")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let loaded = loaded_call();
    assert!(
        s.stub.calls().iter().any(|c| c.starts_with(&loaded)),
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
        .env(TOOL, s.stub.path())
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

#[cfg(unix)]
#[test]
fn setup_starts_the_daemon_on_a_new_brain_and_restarts_a_running_one() {
    let s = Setup::new(true);
    let out = installed(&s, &["setup", "--me", "riley"]);
    assert!(out.contains("brain's daemon is running"), "{out}");
    let before = s.stub.calls().len();
    let out = installed(&s, &["setup"]);
    let calls = s.stub.calls().split_off(before);
    let restarted = restart_call(Item::Daemon);
    assert!(calls.contains(&restarted), "{calls:?}");
    assert!(out.contains("brain's daemon restarted"), "{out}");
}

/// A stopped daemon is asked after and nothing more.
#[cfg(unix)]
fn only_asked(calls: &[String]) {
    let asked = if cfg!(target_os = "macos") {
        "print "
    } else {
        "--user is-active "
    };
    assert!(
        !calls.is_empty() && calls.iter().all(|c| c.starts_with(asked)),
        "{calls:?}"
    );
}

#[cfg(unix)]
#[test]
fn init_over_a_stopped_brain_starts_nothing() {
    let s = Setup::new(true);
    let vault = s.h.vault.path().to_str().unwrap().to_string();
    let init = ["init", "--me", "riley", "--vault", &vault];
    installed(&s, &init);
    installed(&s, &["stop"]);
    let before = s.stub.calls().len();
    let out = installed(&s, &init);
    only_asked(&s.stub.calls().split_off(before));
    assert!(out.contains("brain's daemon is not running"), "{out}");
}

#[cfg(unix)]
#[test]
fn setup_leaves_a_stopped_daemon_stopped() {
    let s = Setup::new(true);
    s.h.init_without_setup();
    installed(&s, &["start"]);
    installed(&s, &["stop"]);
    let before = s.stub.calls().len();
    let out = installed(&s, &["setup", "--auto"]);
    only_asked(&s.stub.calls().split_off(before));
    assert!(out.contains("`brain start`"), "{out}");
}
