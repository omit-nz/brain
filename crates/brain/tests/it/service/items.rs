//! The login item on macOS and Linux: what is written, what is called, and whose item it is.

use std::fs;
use std::path::{Path, PathBuf};

use brain_platform::service::{self, Item, Service};

#[cfg(target_os = "macos")]
use super::uid;
use super::{Setup, TOOL, newer_release, update_from};

/// The call that lets the daemon start at login.
pub(super) fn loaded_call() -> String {
    if cfg!(target_os = "macos") {
        "enable gui/".into()
    } else {
        "--user enable brain.service".into()
    }
}

/// The call that restarts `item`.
pub(super) fn restart_call(item: Item) -> String {
    #[cfg(target_os = "macos")]
    let call = {
        let tray = if item == Item::Tray { ".tray" } else { "" };
        format!("kickstart -k gui/{}/nz.omit.brain{tray}", uid())
    };
    #[cfg(not(target_os = "macos"))]
    let call = match item {
        Item::Daemon => "--user restart brain.service".to_string(),
        Item::Tray => "--user restart brain-tray.service".to_string(),
    };
    call
}

/// Where this system keeps `item` under the home folder `user`.
pub(super) fn item_file(user: &Path, item: Item) -> PathBuf {
    let tray = item == Item::Tray;
    user.join(if cfg!(target_os = "macos") {
        let tray = if tray { ".tray" } else { "" };
        format!("Library/LaunchAgents/nz.omit.brain{tray}.plist")
    } else {
        let tray = if tray { "-tray" } else { "" };
        format!(".config/systemd/user/brain{tray}.service")
    })
}

fn item_text(user: &Path, item: Item) -> String {
    fs::read_to_string(item_file(user, item)).unwrap()
}

/// The login items of the brain run under `brain_home`, or of the person's own with none.
pub(super) fn items(s: &Setup, brain_home: Option<&Path>) -> Service {
    Service {
        program: s.stub.path(),
        home: s.user.path().to_path_buf(),
        brain_home: brain_home.map(Path::to_path_buf),
        xdg: Vec::new(),
    }
}

pub(super) fn register(s: &Setup, brain_home: Option<&Path>, item: Item) {
    let exe = s.h.home.path().join("data/bin/brain-current/item");
    items(s, brain_home)
        .start(item, &exe, &s.user.path().join("daemon.log"))
        .unwrap();
}

fn ok(out: &std::process::Output) {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[cfg(target_os = "linux")]
#[test]
fn start_on_linux_writes_the_user_unit() {
    let s = Setup::new(true);
    s.h.init();
    let out = s.brain(&["start"]);
    ok(&out);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("journalctl --user -u brain"), "{said}");
    assert_eq!(
        s.stub.calls(),
        [
            "--user show-environment",
            "--user daemon-reload",
            "--user enable brain.service",
            "--user restart brain.service",
        ]
    );
    let unit = item_text(s.user.path(), Item::Daemon);
    let exe =
        s.h.home
            .path()
            .join("data/bin/brain-current")
            .join(brain::update::exe_name());
    assert!(
        unit.contains(&format!("ExecStart=\"{}\" daemon\n", exe.display())),
        "{unit}"
    );
    assert!(
        unit.contains(&format!(
            "Environment=\"BRAIN_HOME={}\"\n",
            s.h.home.path().display()
        )),
        "{unit}"
    );
}

/// `Dirs::resolve` reads these, and the user manager has none of what only a shell profile sets.
/// They are carried with `BRAIN_HOME` set too, as this run has it.
#[cfg(target_os = "linux")]
#[test]
fn the_unit_carries_the_xdg_folders_brain_start_was_given() {
    let s = Setup::new(true);
    s.h.init();
    let start = |folders: &[(&str, &str)]| {
        let mut brain = s.h.brain();
        brain
            .env("HOME", s.user.path())
            .env(TOOL, s.stub.path())
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .envs(folders.iter().copied());
        ok(&brain.arg("start").output().unwrap());
        item_text(s.user.path(), Item::Daemon)
    };
    let unit = start(&[
        ("XDG_CONFIG_HOME", "/my config"),
        ("XDG_DATA_HOME", "/data%"),
    ]);
    for line in [
        "\nEnvironment=\"XDG_CONFIG_HOME=/my config\"\n",
        "\nEnvironment=\"XDG_DATA_HOME=/data%%\"\n",
    ] {
        assert!(unit.contains(line), "{unit}");
    }
    let unit = start(&[]);
    assert!(!unit.contains("XDG_"), "{unit}");
}

/// Without `BRAIN_HOME` those folders hold brain's config and its install, so the unit is the
/// only way the daemon finds either.
#[cfg(target_os = "linux")]
#[test]
fn a_brain_kept_under_the_xdg_folders_names_them_in_its_unit() {
    let s = Setup::new(false);
    let folders = tempfile::tempdir().unwrap();
    let config = folders.path().join("my config");
    let data = folders.path().join("data");
    let exe = data
        .join("brain/bin/brain-current")
        .join(brain::update::exe_name());
    fs::create_dir_all(exe.parent().unwrap()).unwrap();
    fs::write(&exe, "binary").unwrap();
    let brain = |args: &[&str]| {
        let mut brain = s.h.brain();
        brain
            .env_remove("BRAIN_HOME")
            .env("HOME", s.user.path())
            .env("XDG_CONFIG_HOME", &config)
            .env("XDG_DATA_HOME", &data)
            .env(TOOL, s.stub.path());
        ok(&brain.args(args).output().unwrap());
    };
    let vault = s.h.vault.path().to_str().unwrap();
    brain(&["init", "--me", "riley", "--vault", vault]);
    brain(&["start"]);
    let unit = item_text(s.user.path(), Item::Daemon);
    for line in [
        format!("\nExecStart=\"{}\" daemon\n", exe.display()),
        format!("\nEnvironment=\"XDG_CONFIG_HOME={}\"\n", config.display()),
        format!("\nEnvironment=\"XDG_DATA_HOME={}\"\n", data.display()),
    ] {
        assert!(unit.contains(&line), "{unit}");
    }
    assert!(!unit.contains("BRAIN_HOME"), "{unit}");
}

#[test]
fn stop_keeps_the_item_on_each_os() {
    let s = Setup::new(true);
    s.h.init();
    ok(&s.brain(&["start"]));
    let before = s.stub.calls().len();
    ok(&s.brain(&["stop"]));
    let calls = s.stub.calls().split_off(before);
    #[cfg(target_os = "macos")]
    assert!(calls[0].starts_with("bootout ") && calls[1].starts_with("disable "));
    #[cfg(target_os = "linux")]
    assert_eq!(
        calls,
        [
            "--user disable --now brain.service",
            "--user reset-failed brain.service",
            "--user daemon-reload",
        ]
    );
    assert!(item_file(s.user.path(), Item::Daemon).exists(), "{calls:?}");
}

/// The item says whose it is, so it outlives a stop: another brain is still refused it.
#[test]
fn a_stopped_item_is_still_refused_to_another_brain() {
    let s = Setup::new(true);
    s.h.init();
    register(&s, None, Item::Daemon);
    let own = item_text(s.user.path(), Item::Daemon);
    items(&s, None).stop(Item::Daemon).unwrap();
    let before = s.stub.calls().len();
    let out = s.brain(&["start"]);
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(said.contains("belongs to another brain"), "{said}");
    assert_eq!(item_text(s.user.path(), Item::Daemon), own);
    assert_eq!(s.stub.calls().len(), before, "{:?}", s.stub.calls());
}

#[test]
fn an_update_restarts_the_daemon_on_each_os() {
    let s = Setup::new(true);
    register(&s, Some(s.h.home.path()), Item::Daemon);
    let before = s.stub.calls().len();
    let releases = tempfile::tempdir().unwrap();
    let hex = newer_release(releases.path());
    let out = update_from(&s, releases.path(), &hex);
    ok(&out);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("restarted the daemon"), "{stdout}");
    assert!(!stdout.contains("restarted the tray"), "{stdout}");
    let calls = s.stub.calls().split_off(before);
    assert!(calls.contains(&restart_call(Item::Daemon)), "{calls:?}");
}

#[test]
fn an_update_restarts_the_tray() {
    let s = Setup::new(true);
    register(&s, Some(s.h.home.path()), Item::Daemon);
    register(&s, Some(s.h.home.path()), Item::Tray);
    let before = s.stub.calls().len();
    let releases = tempfile::tempdir().unwrap();
    let hex = newer_release(releases.path());
    let out = update_from(&s, releases.path(), &hex);
    ok(&out);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("restarted the tray"), "{stdout}");
    let calls = s.stub.calls().split_off(before);
    assert!(calls.contains(&restart_call(Item::Tray)), "{calls:?}");
}

#[test]
fn each_item_restarts_after_a_crash() {
    for item in [Item::Daemon, Item::Tray] {
        let exe = Path::new("/opt/brain");
        let plist = service::plist(item, exe, Path::new("/l"), None);
        let flat = plist.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            flat.contains("<key>KeepAlive</key> <dict> <key>SuccessfulExit</key> <false/>"),
            "{plist}"
        );
        let unit = service::unit(item, exe, None, &[]).unwrap();
        assert!(unit.contains("\nRestart=on-failure\n"), "{unit}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn no_user_bus_keeps_it_off() {
    let s = Setup::new(true);
    s.h.init();
    fs::write(
        s.stub.path(),
        "#!/bin/sh\necho 'Failed to connect to bus: No medium found' >&2\nexit 1\n",
    )
    .unwrap();
    let out = s.brain(&["start"]);
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(said.contains("no systemd user session"), "{said}");
    assert!(said.contains("run `brain daemon` in a terminal"), "{said}");
    assert!(said.contains("No medium found"), "{said}");
    assert!(!item_file(s.user.path(), Item::Daemon).exists());
}

#[test]
fn a_scratch_home_never_replaces_the_real_item() {
    let s = Setup::new(true);
    s.h.init();
    register(&s, None, Item::Daemon);
    register(&s, None, Item::Tray);
    let before = s.stub.calls().len();
    let own = fs::read(item_file(s.user.path(), Item::Daemon)).unwrap();
    for command in ["start", "stop"] {
        let out = s.brain(&[command]);
        let said = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{command}: {said}");
        assert!(said.contains("belongs to another brain"), "{said}");
    }
    let scratch = items(&s, Some(s.h.home.path()));
    for item in [Item::Daemon, Item::Tray] {
        assert!(scratch.restart_if_loaded(item).is_err());
        assert!(scratch.stop(item).is_err());
    }
    assert_eq!(
        fs::read(item_file(s.user.path(), Item::Daemon)).unwrap(),
        own
    );
    assert_eq!(s.stub.calls().len(), before, "{:?}", s.stub.calls());
}

#[test]
fn the_tray_item_is_a_second_item() {
    let s = Setup::new(true);
    register(&s, None, Item::Daemon);
    let daemon = fs::read(item_file(s.user.path(), Item::Daemon)).unwrap();
    register(&s, None, Item::Tray);
    assert_eq!(
        fs::read(item_file(s.user.path(), Item::Daemon)).unwrap(),
        daemon
    );
    let tray = item_text(s.user.path(), Item::Tray);
    assert!(!tray.contains("daemon</string>"), "{tray}");
    #[cfg(target_os = "macos")]
    assert!(
        tray.contains("<string>nz.omit.brain.tray</string>"),
        "{tray}"
    );
    let exe = Path::new("/opt/brain-tray");
    let unit = service::unit(Item::Tray, exe, None, &[]).unwrap();
    assert!(unit.contains("PartOf=graphical-session.target\n"), "{unit}");
    assert!(unit.contains("After=graphical-session.target\n"), "{unit}");
    assert!(unit.contains("\nRestartSec=10\n"), "{unit}");
    assert!(
        unit.contains("WantedBy=graphical-session.target\n"),
        "{unit}"
    );
    assert!(unit.contains("ExecStart=\"/opt/brain-tray\"\n"), "{unit}");
}

#[test]
fn a_brain_home_spelled_another_way_is_still_its_own() {
    let s = Setup::new(true);
    s.h.init();
    assert!(s.brain(&["start"]).status.success());
    let out =
        s.h.brain()
            .env("BRAIN_HOME", format!("{}/./", s.h.home.path().display()))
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
}

#[test]
fn a_second_start_rewrites_the_item_for_a_moved_binary() {
    let s = Setup::new(true);
    for exe in ["first-brain", "moved-brain"] {
        items(&s, None)
            .start(Item::Daemon, &s.h.home.path().join(exe), Path::new("log"))
            .unwrap();
    }
    let item = item_text(s.user.path(), Item::Daemon);
    assert!(item.contains("moved-brain"), "{item}");
    assert!(!item.contains("first-brain"), "{item}");
}

#[test]
fn a_scratch_brains_update_restarts_no_one_elses_daemon() {
    let s = Setup::new(true);
    register(&s, None, Item::Daemon);
    let before = s.stub.calls().len();
    let releases = tempfile::tempdir().unwrap();
    let hex = newer_release(releases.path());
    let out = update_from(&s, releases.path(), &hex);
    ok(&out);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("belongs to another brain"), "{said}");
    assert_eq!(s.stub.calls().len(), before, "{:?}", s.stub.calls());
}

#[test]
fn an_update_that_fails_its_check_touches_neither_item() {
    let s = Setup::new(true);
    for item in [Item::Daemon, Item::Tray] {
        register(&s, Some(s.h.home.path()), item);
    }
    let releases = tempfile::tempdir().unwrap();
    let hex = newer_release(releases.path());
    let name = format!(
        "brain-9.9.9-{}.tar.gz",
        brain::update::host_target().unwrap()
    );
    let unsigned = releases.path().join(format!("unsigned-{name}"));
    fs::rename(&unsigned, releases.path().join(&name)).unwrap();
    let before = s.stub.calls().len();
    let out = update_from(&s, releases.path(), &hex);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(s.stub.calls().len(), before, "{:?}", s.stub.calls());
}

#[test]
fn an_update_says_when_it_cannot_read_the_login_item() {
    let s = Setup::new(true);
    let item = item_file(s.user.path(), Item::Daemon);
    fs::create_dir_all(&item).unwrap();
    let releases = tempfile::tempdir().unwrap();
    let hex = newer_release(releases.path());
    let out = update_from(&s, releases.path(), &hex);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("did not restart"), "{said}");
    assert!(said.contains(&item.display().to_string()), "{said}");
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn stop_after_the_unit_is_gone_stops_what_still_runs() {
    let s = Setup::new(true);
    register(&s, None, Item::Daemon);
    // A `disable` that fails, as one of a unit systemctl cannot find does.
    fs::write(
        s.stub.path(),
        format!(
            "#!/bin/sh\necho \"$*\" >> '{}'\n[ \"$2\" != disable ]\n",
            s.stub.path().with_file_name("calls").display()
        ),
    )
    .unwrap();
    let file = item_file(s.user.path(), Item::Daemon);
    assert!(items(&s, None).stop(Item::Daemon).is_err());
    assert!(file.exists());

    fs::remove_file(&file).unwrap();
    let before = s.stub.calls().len();
    items(&s, None).stop(Item::Daemon).unwrap();
    assert_eq!(
        s.stub.calls().split_off(before),
        [
            "--user disable --now brain.service",
            "--user stop brain.service",
            "--user reset-failed brain.service",
            "--user daemon-reload",
        ]
    );
}

/// As for a daemon only ever run by hand: there is no unit, so nothing was stopped.
#[cfg(target_os = "linux")]
#[test]
fn stop_with_nothing_registered_says_so() {
    let s = Setup::new(true);
    s.stub.refuse("disable");
    s.stub.refuse("stop");
    let out = s.brain(&["stop"]);
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(
        said.contains("--user stop brain.service: refused"),
        "{said}"
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!stdout.contains("daemon is stopped"), "{stdout}");
}
