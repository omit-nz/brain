//! The login item on each system: what is written, what is called, and whose item it is.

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
    } else if cfg!(windows) {
        "/create /tn brain /xml".into()
    } else {
        "--user enable --now brain.service".into()
    }
}

/// The call that restarts `item`.
pub(super) fn restart_call(item: Item) -> String {
    #[cfg(target_os = "macos")]
    let call = {
        let tray = if item == Item::Tray { ".tray" } else { "" };
        format!("kickstart -k gui/{}/nz.omit.brain{tray}", uid())
    };
    #[cfg(windows)]
    let call = match item {
        Item::Daemon => "/run /tn brain".to_string(),
        Item::Tray => "/run /tn \"brain tray\"".to_string(),
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let call = match item {
        Item::Daemon => "--user restart brain.service".to_string(),
        Item::Tray => "--user restart brain-tray.service".to_string(),
    };
    call
}

/// Where this system keeps `item` under the home folder `user`.
fn item_file(user: &Path, item: Item) -> PathBuf {
    let tray = item == Item::Tray;
    let rel = if cfg!(target_os = "macos") {
        let tray = if tray { ".tray" } else { "" };
        format!("Library/LaunchAgents/nz.omit.brain{tray}.plist")
    } else if cfg!(windows) {
        let tray = if tray { " tray" } else { "" };
        format!(".brain/tasks/brain{tray}.xml")
    } else {
        let tray = if tray { "-tray" } else { "" };
        format!(".config/systemd/user/brain{tray}.service")
    };
    // A part at a time, so the separators are this system's, as brain's are.
    rel.split('/')
        .fold(user.to_path_buf(), |path, part| path.join(part))
}

/// An item's text, which Windows keeps as UTF-16.
fn item_text(user: &Path, item: Item) -> String {
    let bytes = fs::read(item_file(user, item)).unwrap();
    match bytes.strip_prefix(&[0xff, 0xfe]) {
        Some(wide) => String::from_utf16_lossy(
            &wide
                .chunks(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect::<Vec<_>>(),
        ),
        None => String::from_utf8(bytes).unwrap(),
    }
}

/// The login items of the brain run under `brain_home`, or of the person's own with none.
fn items(s: &Setup, brain_home: Option<&Path>) -> Service {
    Service {
        program: s.stub.path(),
        home: s.user.path().to_path_buf(),
        brain_home: brain_home.map(Path::to_path_buf),
    }
}

fn register(s: &Setup, brain_home: Option<&Path>, item: Item) {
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

#[cfg(windows)]
#[test]
fn start_on_windows_registers_a_logon_task() {
    let s = Setup::new(true);
    s.h.init();
    ok(&s.brain(&["start"]));
    let calls = s.stub.calls();
    assert!(calls[0].starts_with("/create /tn brain /xml"), "{calls:?}");
    assert_eq!(calls.last().unwrap(), "/run /tn brain", "{calls:?}");
    let task = item_text(s.user.path(), Item::Daemon);
    let exe =
        s.h.home
            .path()
            .join("data")
            .join("bin")
            .join("brain-current")
            .join(brain::update::exe_name());
    assert!(task.contains("<LogonTrigger>"), "{task}");
    assert!(
        task.contains("<RunLevel>LeastPrivilege</RunLevel>"),
        "{task}"
    );
    assert!(task.contains("conhost.exe</Command>"), "{task}");
    assert!(
        task.contains(&format!(
            "--headless \"{}\" daemon --brain-home \"{}\"",
            exe.display(),
            s.h.home.path().display()
        )),
        "{task}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn start_on_linux_writes_the_user_unit() {
    let s = Setup::new(true);
    s.h.init();
    ok(&s.brain(&["start"]));
    assert_eq!(
        s.stub.calls(),
        [
            "--user show-environment",
            "--user daemon-reload",
            "--user enable --now brain.service",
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

#[test]
fn stop_removes_the_item_on_each_os() {
    let s = Setup::new(true);
    s.h.init();
    ok(&s.brain(&["start"]));
    let before = s.stub.calls().len();
    ok(&s.brain(&["stop"]));
    let calls = s.stub.calls().split_off(before);
    #[cfg(target_os = "macos")]
    assert!(calls[0].starts_with("bootout ") && calls[1].starts_with("disable "));
    #[cfg(windows)]
    assert_eq!(calls, ["/end /tn brain", "/delete /tn brain /f"]);
    #[cfg(target_os = "linux")]
    assert_eq!(
        calls,
        ["--user disable --now brain.service", "--user daemon-reload"]
    );
    // launchd keeps a disabled agent's file; elsewhere the file is the item.
    assert_eq!(
        item_file(s.user.path(), Item::Daemon).exists(),
        cfg!(target_os = "macos"),
        "{calls:?}"
    );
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
    // Both are ended before the swap, which a running program would block.
    #[cfg(windows)]
    {
        let first_run = calls.iter().position(|c| c.starts_with("/run")).unwrap();
        for ended in ["/end /tn \"brain tray\"", "/end /tn brain"] {
            let at = calls.iter().position(|c| c == ended).unwrap();
            assert!(at < first_run, "{calls:?}");
        }
    }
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
        let task = service::task_xml(item, exe, "sam", None);
        assert!(task.contains("<RestartOnFailure>"), "{task}");
        // A quit tray stays quit until the next logon; a dead daemon is started again.
        assert_eq!(
            task.contains("<Repetition>"),
            item == Item::Daemon,
            "{task}"
        );
        let unit = service::unit(item, exe, None).unwrap();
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
    #[cfg(windows)]
    assert!(
        s.stub
            .calls()
            .contains(&"/run /tn \"brain tray\"".to_string()),
        "{:?}",
        s.stub.calls()
    );
    let exe = Path::new("/opt/brain-tray");
    let unit = service::unit(Item::Tray, exe, None).unwrap();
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
fn a_daemon_takes_its_home_as_an_argument() {
    let s = Setup::new(true);
    s.h.init();
    let empty = tempfile::tempdir().unwrap();
    // Under the home it is given there is no config; under the one it inherited it would run.
    let out =
        s.h.brain()
            .args(["daemon", "--brain-home", empty.path().to_str().unwrap()])
            .timeout(std::time::Duration::from_secs(60))
            .output()
            .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(said.contains("brain is not set up yet"), "{said}");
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
            .env("USERPROFILE", s.user.path())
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

/// Windows cannot move a folder a program runs from, so both are ended before the swap; one that
/// then fails must not leave them ended.
#[test]
fn a_failed_swap_starts_again_what_it_ended() {
    let s = Setup::new(true);
    register(&s, Some(s.h.home.path()), Item::Daemon);
    register(&s, Some(s.h.home.path()), Item::Tray);
    let before = s.stub.calls().len();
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
    let calls = s.stub.calls().split_off(before);
    for item in [Item::Daemon, Item::Tray] {
        assert_eq!(
            calls.contains(&restart_call(item)),
            cfg!(windows),
            "{calls:?}"
        );
    }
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

#[cfg(windows)]
#[test]
fn stop_after_the_item_is_gone_clears_the_file() {
    let s = Setup::new(true);
    register(&s, None, Item::Daemon);
    // As a task deleted by hand answers.
    fs::write(
        s.stub.path(),
        "@if \"%1\"==\"/delete\" exit /b 1\r\n@if \"%1\"==\"/query\" exit /b -2147024894\r\n@exit /b 0\r\n",
    )
    .unwrap();
    items(&s, None).stop(Item::Daemon).unwrap();
    assert!(!item_file(s.user.path(), Item::Daemon).exists());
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
            "--user daemon-reload",
        ]
    );
}
