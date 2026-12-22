mod binary;
mod shortcut;

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use brain_platform::fs::Lock;
use brain_platform::gui::{App, Entry, Step};
use brain_tray::{Brain, Controller, Ended, FLASH, Installed, LIMIT, Tray, start};

/// A `brain` that answers from made-up lines and records what it was asked to run.
#[derive(Default)]
struct Stub {
    state: &'static str,
    tags: &'static str,
    never: &'static str,
    /// `brain screen mark` fails, as it does on a gated window.
    gated: bool,
    /// The one command that fails.
    fails: &'static str,
    /// How long each answer takes.
    slow: Duration,
    ran: Mutex<Vec<String>>,
    /// How many times the menu has begun to be read.
    reads: AtomicUsize,
}

impl Brain for &Stub {
    fn run(&self, args: &[String]) -> Option<String> {
        let line = args.join(" ");
        if self.gated && line.starts_with("screen mark") {
            return None;
        }
        let out = match line.as_str() {
            "screen state" => {
                self.reads.fetch_add(1, Ordering::Relaxed);
                self.state
            }
            "screen tags" => self.tags,
            "screen never --list" => self.never,
            _ => {
                self.ran.lock().unwrap().push(line.clone());
                ""
            }
        };
        std::thread::sleep(self.slow);
        (line != self.fails).then(|| out.to_string())
    }
}

fn stub(state: &'static str) -> Stub {
    Stub {
        state,
        tags: "alpha\nbeta\n",
        never: "app org.example.Editor\nsite example.test\n",
        ..Stub::default()
    }
}

/// Every line a person can click, as `words => command`, submenu lines under their parent.
fn lines(menu: &[Entry], under: &str) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for entry in menu {
        match entry {
            Entry::Item { label, args } | Entry::Check { label, args, .. } => {
                out.push((format!("{under}{label}"), args.clone()));
            }
            Entry::Sub { label, entries } => {
                out.extend(lines(entries, &format!("{under}{label} > ")));
            }
            Entry::Text(_) | Entry::Separator => {}
        }
    }
    out
}

fn said(menu: &[(String, Vec<String>)]) -> Vec<String> {
    menu.iter()
        .map(|(words, args)| format!("{words} => {}", args.join(" ")))
        .collect()
}

fn click(controller: &mut Controller<&Stub>, words: &str) {
    let menu = lines(&controller.menu(), "");
    let (_, args) = menu
        .iter()
        .find(|(w, _)| w == words)
        .unwrap_or_else(|| panic!("no line {words}"));
    controller.click(args);
}

#[test]
fn each_menu_item_runs_its_command() {
    let brain = stub("on\n");
    let mut controller = Controller::new(&brain);
    let menu = controller.menu();
    assert_eq!(menu[0], Entry::Text("Screen context is recording".into()));
    assert_eq!(
        said(&lines(&menu, "")),
        [
            "Mark this moment => screen mark",
            "Mark with tag > alpha => screen mark --tag=alpha",
            "Mark with tag > beta => screen mark --tag=beta",
            "Pause for an hour => screen pause --for 1h",
            "Pause until tomorrow => screen pause --until tomorrow",
            "Delete last 15 minutes => screen forget --last 15m",
            "Delete last hour => screen forget --last 1h",
            "Delete today => screen forget --today",
            "Don't record this app => screen never --front-app",
            "Don't record this site => screen never --front-site",
            "Not recorded > org.example.Editor => screen again --app=org.example.Editor",
            "Not recorded > example.test => screen again --site=example.test",
            "Turn off screen context... => screen off",
            "Start brain at login => stop",
            "Hide this icon => tray off",
            "Uninstall brain... => uninstall",
        ]
    );
    for (_, args) in lines(&menu, "") {
        controller.click(&args);
    }
    let want: Vec<String> = lines(&menu, "").iter().map(|(_, a)| a.join(" ")).collect();
    assert_eq!(*brain.ran.lock().unwrap(), want);
}

#[test]
fn a_paused_menu_says_until_when_and_resumes() {
    let brain = stub("paused until 15:40\n");
    let menu = Controller::new(&brain).menu();
    assert_eq!(
        menu[0],
        Entry::Text("Screen context is paused until 15:40".into())
    );
    assert_eq!(said(&lines(&menu, ""))[0], "Resume => screen resume");
}

#[test]
fn an_off_menu_holds_the_yes_and_the_trays_own_controls() {
    let brain = stub("off\n");
    let menu = Controller::new(&brain).menu();
    assert_eq!(
        said(&lines(&menu, "")),
        [
            "Turn on screen context... => screen on",
            "Start brain at login => stop",
            "Hide this icon => tray off",
            "Uninstall brain... => uninstall",
        ]
    );
}

#[test]
fn a_state_nobody_can_read_is_never_called_recording() {
    let brain = stub("something else\n");
    let menu = Controller::new(&brain).menu();
    assert_eq!(menu[0], Entry::Text("Screen context: unknown".into()));
    assert!(
        !said(&lines(&menu, ""))
            .iter()
            .any(|l| l.starts_with("Mark"))
    );
}

/// The command asks whether to delete, so an answer of "Not now" there can still cancel.
#[test]
fn turning_off_runs_the_plain_command() {
    let brain = stub("on\n");
    click(&mut Controller::new(&brain), "Turn off screen context...");
    assert_eq!(*brain.ran.lock().unwrap(), ["screen off"]);
}

#[test]
fn the_login_box_follows_what_was_run() {
    let brain = stub("on\n");
    let mut controller = Controller::new(&brain);
    click(&mut controller, "Start brain at login");
    click(&mut controller, "Start brain at login");
    assert_eq!(*brain.ran.lock().unwrap(), ["stop", "start"]);
}

#[test]
fn mark_with_tag_lists_the_last_five_tags() {
    let mut brain = stub("on\n");
    brain.tags = "one\ntwo\nthree\nfour\nfive\nsix\n";
    let tagged = |brain: &Stub| {
        said(&lines(&Controller::new(brain).menu(), ""))
            .into_iter()
            .filter(|l| l.starts_with("Mark with tag"))
            .collect::<Vec<_>>()
    };
    assert_eq!(tagged(&brain).len(), 5);
    assert!(tagged(&brain)[4].ends_with("--tag=five"));

    brain.tags = "";
    let menu = Controller::new(&brain).menu();
    assert!(
        !menu
            .iter()
            .any(|e| matches!(e, Entry::Sub { label, .. } if label == "Mark with tag"))
    );
}

fn lock_path() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join(brain_index::files::TRAY_LOCK);
    (dir, lock)
}

#[test]
fn a_second_tray_exits() {
    let (_dir, lock) = lock_path();
    let _first = Lock::try_acquire(&lock).unwrap().unwrap();
    let ended = start(
        &lock,
        || panic!("the second tray asked for a host"),
        || panic!("the second tray opened the GUI"),
    );
    assert_eq!(ended.unwrap(), Ended::Another);
}

#[test]
fn the_lock_is_free_while_a_host_is_asked_for() {
    let (_dir, lock) = lock_path();
    for host in [true, false] {
        let ended = start(
            &lock,
            || {
                assert!(!Lock::is_held(&lock), "held before there is an icon");
                host
            },
            || {
                assert!(Lock::is_held(&lock), "free while the icon shows");
                Ok(Ended::Quit)
            },
        );
        assert_eq!(
            ended.unwrap(),
            if host { Ended::Quit } else { Ended::NoHost }
        );
    }
}

#[test]
fn a_tray_that_came_while_the_host_was_asked_for_wins() {
    let (_dir, lock) = lock_path();
    let other = Mutex::new(None);
    let ended = start(
        &lock,
        || {
            *other.lock().unwrap() = Lock::try_acquire(&lock).unwrap();
            true
        },
        || panic!("two trays opened the GUI"),
    );
    assert_eq!(ended.unwrap(), Ended::Another);
}

/// What a display would do: tick until the tray says to quit, clicking `click` first.
fn drive(tray: &mut Tray, click: Option<&[String]>, lock: &std::path::Path) {
    assert!(Lock::is_held(lock), "the lock is held while the icon shows");
    if let Some(args) = click {
        tray.clicked(args);
    }
    for _ in 0..500 {
        if matches!(tray.tick(), Step::Quit) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the tray never quit");
}

fn words(line: &str) -> Vec<String> {
    line.split(' ').map(str::to_string).collect()
}

#[test]
fn quitting_the_tray_frees_the_lock() {
    let (_dir, lock) = lock_path();
    let ended = start(
        &lock,
        || true,
        || {
            let brain: &'static Stub = Box::leak(Box::new(stub("on\n")));
            let mut tray = Tray::new(Controller::new(brain), || true, Duration::ZERO, FLASH);
            drive(&mut tray, Some(&words("tray off")), &lock);
            Ok(tray.ended())
        },
    );
    assert_eq!(ended.unwrap(), Ended::Quit);
    assert!(!Lock::is_held(&lock));
}

#[test]
fn no_tray_host_frees_the_lock() {
    let (_dir, lock) = lock_path();
    let ended = start(&lock, || false, || panic!("no host, no icon"));
    assert_eq!(ended.unwrap(), Ended::NoHost);
    assert!(!Lock::is_held(&lock), "none at start");

    let ended = start(
        &lock,
        || true,
        || {
            let brain: &'static Stub = Box::leak(Box::new(stub("on\n")));
            let mut tray = Tray::new(Controller::new(brain), || false, Duration::ZERO, FLASH);
            drive(&mut tray, None, &lock);
            Ok(tray.ended())
        },
    );
    assert_eq!(ended.unwrap(), Ended::NoHost);
    assert!(!Lock::is_held(&lock), "the host went away");
}

#[test]
fn the_tray_opens_no_console() {
    let main = include_str!("../../src/main.rs");
    assert!(main.contains("#![windows_subsystem = \"windows\"]"));
}

fn marks(menu: &[Entry]) -> Vec<Vec<String>> {
    lines(menu, "")
        .into_iter()
        .filter(|(w, _)| w.starts_with("Mark with tag"))
        .map(|(_, args)| args)
        .collect()
}

#[test]
fn a_tag_with_a_space_is_one_argument() {
    let mut brain = stub("on\n");
    brain.tags = "two words\n";
    let menu = Controller::new(&brain).menu();
    assert_eq!(marks(&menu), [["screen", "mark", "--tag=two words"]]);
}

#[test]
fn a_value_starting_with_a_dash_is_not_a_flag() {
    let mut brain = stub("on\n");
    brain.tags = "--delete\n";
    brain.never = "app -x\n";
    let menu = Controller::new(&brain).menu();
    assert_eq!(marks(&menu), [["screen", "mark", "--tag=--delete"]]);
    assert!(said(&lines(&menu, "")).contains(&"Not recorded > -x => screen again --app=-x".into()));
}

#[test]
fn an_unknown_never_kind_is_not_listed() {
    let mut brain = stub("on\n");
    brain.never = "window x\napp a\n";
    let listed: Vec<String> = said(&lines(&Controller::new(&brain).menu(), ""))
        .into_iter()
        .filter(|l| l.starts_with("Not recorded"))
        .collect();
    assert_eq!(listed, ["Not recorded > a => screen again --app=a"]);
}

fn leaked(slow: Duration) -> Controller<&'static Stub> {
    let mut brain = stub("on\n");
    brain.slow = slow;
    Controller::new(Box::leak(Box::new(brain)))
}

#[test]
fn a_slow_brain_does_not_delay_the_icon() {
    let asked = Instant::now();
    let tray = Tray::new(leaked(Duration::from_secs(3)), || true, LIMIT, FLASH);
    assert!(asked.elapsed() < Duration::from_secs(1));
    assert_eq!(
        tray.menu()[0],
        Entry::Text("Screen context: unknown".into())
    );
    assert!(said(&lines(tray.menu(), "")).contains(&"Hide this icon => tray off".into()));
}

#[test]
fn a_slow_host_probe_does_not_stall_the_icon() {
    let slow = || {
        std::thread::sleep(Duration::from_secs(3));
        true
    };
    let mut tray = Tray::new(
        leaked(Duration::ZERO),
        slow,
        Duration::from_millis(1),
        FLASH,
    );
    std::thread::sleep(Duration::from_millis(50));
    let ticked = Instant::now();
    tray.tick();
    assert!(ticked.elapsed() < Duration::from_secs(1));
}

fn next_shown(tray: &mut Tray) -> Vec<Entry> {
    for _ in 0..300 {
        if let Step::Show(menu) = tray.tick() {
            return menu;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("no menu was shown");
}

/// The system flips a check mark on the click itself, so only a new menu puts it right.
#[test]
fn a_failed_stop_shows_the_menu_again() {
    let mut brain = stub("on\n");
    brain.fails = "stop";
    let brain: &'static Stub = Box::leak(Box::new(brain));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    let before = next_shown(&mut tray);
    tray.clicked(&words("stop"));
    assert_eq!(next_shown(&mut tray), before);
}

/// Clicks "screen off", then again with "tray off" once `again` holds, and gives what ran.
fn clicked_twice(again: fn(&Stub) -> bool) -> Vec<String> {
    let mut brain = stub("on\n");
    brain.slow = Duration::from_millis(200);
    let brain: &'static Stub = Box::leak(Box::new(brain));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    tray.clicked(&words("screen off"));
    let end = Instant::now() + Duration::from_secs(10);
    while !again(brain) {
        assert!(Instant::now() < end, "the second click never came due");
        std::thread::sleep(Duration::from_millis(5));
    }
    // Quitting is the different line: it still runs, after what queued before it.
    tray.clicked(&words("screen off"));
    tray.clicked(&words("tray off"));
    while !matches!(tray.tick(), Step::Quit) {
        assert!(Instant::now() < end, "the tray never quit");
        std::thread::sleep(Duration::from_millis(5));
    }
    brain.ran.lock().unwrap().clone()
}

#[test]
fn a_line_clicked_again_while_it_runs_runs_once() {
    let ran = clicked_twice(|brain| !brain.ran.lock().unwrap().is_empty());
    assert_eq!(ran, ["screen off", "tray off"]);
}

/// The old menu still shows while the new one is read, which starts once the command returned.
#[test]
fn a_line_clicked_again_while_the_menu_is_read_runs_once() {
    let ran = clicked_twice(|brain| brain.reads.load(Ordering::Relaxed) == 2);
    assert_eq!(ran, ["screen off", "tray off"]);
}

fn installed(program: &str) -> Installed {
    Installed {
        program: program.into(),
        limit: LIMIT,
    }
}

#[test]
fn installed_gives_what_was_printed_and_nothing_on_a_failure() {
    let (shell, flag) = if cfg!(windows) {
        ("cmd", "/c")
    } else {
        ("/bin/sh", "-c")
    };
    let run = |script: &str| installed(shell).run(&[flag.into(), script.into()]);
    assert_eq!(run("echo made-up").unwrap().trim(), "made-up");
    assert_eq!(run("exit 3"), None);
    assert_eq!(installed("no-such-brain").run(&words("screen state")), None);
}

#[test]
fn installed_gives_up_on_a_stuck_brain() {
    let (program, args) = if cfg!(windows) {
        ("ping", "-n 30 127.0.0.1")
    } else {
        ("sleep", "30")
    };
    let mut stuck = installed(program);
    stuck.limit = Duration::from_millis(200);
    let asked = Instant::now();
    assert_eq!(stuck.run(&words(args)), None);
    assert!(asked.elapsed() < Duration::from_secs(10));
}

/// `brain start` leaves the daemon behind, which may still hold the output it was given.
#[cfg(unix)]
#[test]
fn installed_does_not_wait_for_what_the_command_left_running() {
    let script = "echo made-up; sleep 5 2>/dev/null &";
    let asked = Instant::now();
    let out = installed("/bin/sh").run(&["-c".into(), script.into()]);
    assert_eq!(out.unwrap().trim(), "made-up");
    assert!(asked.elapsed() < Duration::from_secs(4), "it waited");
}

/// It opens a window, and a person may take longer than a command does.
#[cfg(unix)]
#[test]
fn turning_off_waits_for_the_persons_answer() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("brain");
    std::fs::write(&program, "#!/bin/sh\nsleep 1 2>/dev/null\necho made-up\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut slow = installed(program.to_str().unwrap());
    slow.limit = Duration::from_millis(100);
    assert_eq!(slow.run(&words("screen off")).unwrap().trim(), "made-up");
    assert_eq!(slow.run(&words("screen state")), None);
}

/// A console window would flash for each command of every refresh.
#[test]
fn the_trays_brain_opens_no_console() {
    let installed = include_str!("../../src/installed.rs");
    assert!(installed.contains("process::no_window(&mut Command::new(&self.program))"));
    let process = include_str!("../../../brain-platform/src/process.rs");
    assert!(process.contains("creation_flags(command, 0x0800_0000)"));
}
