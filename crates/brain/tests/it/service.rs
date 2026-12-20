//! `brain start`, `brain stop` and the update's restart, against a `launchctl` stub that records
//! its arguments, so no test reaches the real launchd.

use std::fs;
use std::path::{Path, PathBuf};

use super::Home;
#[cfg(unix)]
use super::extension::install;
#[cfg(unix)]
use super::update::archive_of;
use super::update::{archive, key, public};

/// A `launchctl` stub in its own folder: appends each call's arguments as one line to `calls`.
/// `print` answers the daemon as loaded until a `bootout` with no `bootstrap` after it, and the
/// meeting watch as loaded only once `watch_loaded` says so.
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
                 print) case \"$2\" in *meet-watch) [ -e '{watch}' ] || exit 1 ;; \
                 *) [ ! -e '{out}' ] || exit 1 ;; esac ;;\n\
                 esac\nexit 0\n",
                calls = dir.path().join("calls").display(),
                out = dir.path().join("booted-out").display(),
                watch = dir.path().join("watch-loaded").display()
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

    #[cfg(target_os = "macos")]
    fn watch_loaded(&self) {
        fs::write(self.dir.path().join("watch-loaded"), "").unwrap();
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
            format!("print gui/{uid}/nz.omit.brain.meet-watch"),
            format!("bootout gui/{uid}/nz.omit.brain"),
            format!("disable gui/{uid}/nz.omit.brain"),
        ]
    );
}

#[cfg(target_os = "macos")]
#[test]
fn stop_boots_out_a_loaded_meeting_watch_too() {
    let s = Setup::new(true);
    s.h.init();
    s.stub.watch_loaded();
    let out = s.brain(&["stop"]);
    assert!(out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("meet watch"),
        "{out:?}"
    );
    let uid = uid();
    assert_eq!(
        s.stub.calls(),
        vec![
            format!("print gui/{uid}/nz.omit.brain.meet-watch"),
            format!("bootout gui/{uid}/nz.omit.brain.meet-watch"),
            format!("disable gui/{uid}/nz.omit.brain.meet-watch"),
            format!("bootout gui/{uid}/nz.omit.brain"),
            format!("disable gui/{uid}/nz.omit.brain"),
        ]
    );
}

/// A brain-meet that says where it was told to settle, and ends as `code`.
#[cfg(target_os = "macos")]
fn settling(h: &Home, code: u8) {
    install(
        h,
        "meet",
        &format!(
            "#!/bin/sh\nprintf '%s %s' \"$*\" \"$BRAIN_WORK\" > \"$BRAIN_HOME/settled\"\necho 'usage: old'\necho 'usage: old' >&2\nexit {code}\n"
        ),
    );
}

/// No watch may start again, so what the one just stopped was recording is cut back now.
#[cfg(target_os = "macos")]
#[test]
fn stop_has_brain_meet_cut_back_what_its_watch_left() {
    let s = Setup::new(true);
    s.h.init();
    settling(&s.h, 0);
    let settled = s.h.home.path().join("settled");
    assert!(s.brain(&["stop"]).status.success());
    assert!(!settled.exists(), "no watch was loaded");
    s.stub.watch_loaded();
    assert!(s.brain(&["stop"]).status.success());
    let work = s.h.home.path().join("data/plugins/meet/work");
    assert_eq!(
        std::fs::read_to_string(settled).unwrap(),
        format!("settle {}", work.display())
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_brain_meet_that_cannot_settle_is_said_and_the_daemon_still_stops() {
    let s = Setup::new(true);
    s.h.init();
    settling(&s.h, 2);
    s.stub.watch_loaded();
    let out = s.brain(&["stop"]);
    assert!(out.status.success(), "{out:?}");
    // One line of brain's own, and none of what an old brain meet prints for a word it lacks.
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(said.matches("could not cut back").count(), 1, "{said}");
    assert!(!said.contains("usage"), "{said}");
    let uid = uid();
    for label in ["nz.omit.brain.meet-watch", "nz.omit.brain"] {
        let bootout = format!("bootout gui/{uid}/{label}");
        assert!(s.stub.calls().contains(&bootout), "{label}");
    }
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

/// An extension that keeps what it was run with and the consent source it was given, and exits as
/// `check-exit` says.
#[cfg(unix)]
const MARK: &str = "#!/bin/sh\necho \"$*\" >> \"$BRAIN_HOME/meet-ran\"\n\
    printf '%s' \"$BRAIN_WATCH_URL\" > \"$BRAIN_HOME/meet-url\"\n\
    exit \"$(cat \"$BRAIN_HOME/check-exit\" 2>/dev/null || echo 0)\"\n";

/// `brain meet watch --install`, with a consent source in config when `watch` says so.
#[cfg(unix)]
fn install_watch(s: &Setup, watch: bool) -> std::process::Output {
    s.h.init();
    install(&s.h, "meet", MARK);
    if watch {
        super::meetings::watching(&s.h);
    }
    s.brain(&["meet", "watch", "--install"])
}

#[cfg(unix)]
fn nothing_installed(s: &Setup, out: &std::process::Output, naming: &str) {
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains(naming), "{said}");
    assert!(!s.user.path().join("Library").exists());
    assert!(s.stub.calls().is_empty());
    assert!(!s.h.home.path().join("meet-ran").exists());
}

#[cfg(unix)]
#[test]
fn watch_install_refuses_and_writes_nothing_without_meetings_watch() {
    let s = Setup::new(true);
    let out = install_watch(&s, false);
    nothing_installed(&s, &out, "[meetings.watch]");
}

#[cfg(target_os = "macos")]
#[test]
fn watch_install_refuses_without_an_install() {
    let s = Setup::new(false);
    let out = install_watch(&s, true);
    nothing_installed(&s, &out, "install brain from brain.pkg");
}

#[cfg(target_os = "macos")]
#[test]
fn watch_install_writes_its_own_agent_and_bootstraps_it() {
    let s = Setup::new(true);
    let out = install_watch(&s, true);
    assert!(out.status.success(), "{out:?}");
    let uid = uid();
    let agents = s.user.path().join("Library/LaunchAgents");
    let agent = agents.join("nz.omit.brain.meet-watch.plist");
    assert_eq!(
        s.stub.calls(),
        vec![
            format!("enable gui/{uid}/nz.omit.brain.meet-watch"),
            format!("bootout gui/{uid}/nz.omit.brain.meet-watch"),
            format!("bootstrap gui/{uid} {}", agent.display()),
        ]
    );
    assert_eq!(
        fs::read_dir(&agents).unwrap().count(),
        1,
        "only the watch's"
    );
    // brain meet is asked whether it can watch with these settings; launchd runs the watch.
    let ran = fs::read_to_string(s.h.home.path().join("meet-ran")).unwrap();
    assert_eq!(ran, "watch --check\n");
    let url = fs::read_to_string(s.h.home.path().join("meet-url")).unwrap();
    assert_eq!(url, "https://consent.example.test/meet");
    let plist = fs::read_to_string(&agent).unwrap();
    let exe = s.h.home.path().join("data/bin/brain-current/brain");
    let log = s.user.path().join("Library/Logs/brain/meet-watch.log");
    for path in [&exe, &log] {
        assert!(
            plist.contains(&format!("<string>{}</string>", path.display())),
            "{plist}"
        );
    }
    assert!(plist.contains(&format!("<string>{}</string>", s.h.home.path().display())));
}

#[cfg(target_os = "macos")]
#[test]
fn watch_install_installs_nothing_when_brain_meet_cannot_watch() {
    let s = Setup::new(true);
    fs::write(s.h.home.path().join("check-exit"), "1").unwrap();
    let out = install_watch(&s, true);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("nothing was installed"), "{said}");
    assert!(!s.user.path().join("Library").exists());
    assert!(s.stub.calls().is_empty());
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn watch_install_outside_macos_says_so() {
    let s = Setup::new(true);
    let out = install_watch(&s, true);
    nothing_installed(&s, &out, "run `brain meet watch` in a terminal");
}

#[cfg(unix)]
#[test]
fn another_extensions_watch_install_is_its_own() {
    let s = Setup::new(true);
    s.h.init();
    super::meetings::watching(&s.h);
    install(&s.h, "other", MARK);
    let out = s.brain(&["other", "watch", "--install"]);
    assert!(out.status.success(), "{out:?}");
    let ran = fs::read_to_string(s.h.home.path().join("meet-ran")).unwrap();
    assert_eq!(ran, "watch --install\n");
    assert!(!s.user.path().join("Library").exists());
    assert!(s.stub.calls().is_empty());
}

#[cfg(unix)]
#[test]
fn another_extensions_watch_runs_with_no_consent_source() {
    let s = Setup::new(false);
    s.h.init();
    install(&s.h, "other", MARK);
    let out = s.brain(&["other", "watch"]);
    assert!(out.status.success(), "{out:?}");
    let ran = fs::read_to_string(s.h.home.path().join("meet-ran")).unwrap();
    assert_eq!(ran, "watch\n");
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

/// The watch's login item of the person's own brain, the one with no `BRAIN_HOME`.
#[cfg(target_os = "macos")]
fn own_watch_agent(s: &Setup) -> (PathBuf, String) {
    let agent = s
        .user
        .path()
        .join("Library/LaunchAgents/nz.omit.brain.meet-watch.plist");
    fs::create_dir_all(agent.parent().unwrap()).unwrap();
    let plist = brain_platform::service::meet_watch_plist(
        Path::new("/Users/sam/brain"),
        Path::new("/Users/sam/watch.log"),
        None,
    );
    fs::write(&agent, &plist).unwrap();
    (agent, plist)
}

#[cfg(target_os = "macos")]
#[test]
fn a_scratch_brain_leaves_the_persons_watch_item_alone() {
    let s = Setup::new(true);
    let (agent, before) = own_watch_agent(&s);
    let out = install_watch(&s, true);
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(said.contains("belongs to another brain"), "{said}");
    assert!(said.contains("`brain meet watch` in a terminal"), "{said}");
    assert_eq!(fs::read_to_string(&agent).unwrap(), before);
    assert!(s.stub.calls().is_empty());
}

#[cfg(target_os = "macos")]
#[test]
fn a_scratch_brain_stops_no_watch_item_of_the_person() {
    let s = Setup::new(true);
    s.h.init();
    let (agent, before) = own_watch_agent(&s);
    s.stub.watch_loaded();
    let out = s.brain(&["stop"]);
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(said.contains("belongs to another brain"), "{said}");
    assert_eq!(fs::read_to_string(&agent).unwrap(), before);
    let calls = s.stub.calls();
    assert!(
        calls
            .iter()
            .all(|c| !c.starts_with("bootout") && !c.starts_with("disable")),
        "{calls:?}"
    );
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
