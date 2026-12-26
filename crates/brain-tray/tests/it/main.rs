mod binary;
mod clicks;
mod installed;

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use brain_platform::fs::Lock;
use brain_platform::gui::{App, Entry, Step};
use brain_tray::{Brain, Controller, Ended, LIMIT, Tray, start};

/// A `brain` that answers from made-up lines and records what it was asked to run.
#[derive(Default)]
struct Stub {
    state: &'static str,
    /// The state from when a test turns it.
    turned: Mutex<Option<&'static str>>,
    tags: &'static str,
    never: &'static str,
    /// The one command that fails.
    fails: &'static str,
    /// How long each answer takes.
    slow: Duration,
    /// The one command that does not return while a test holds `held`.
    holds: &'static str,
    held: Mutex<()>,
    ran: Mutex<Vec<String>>,
    /// How many times the menu has begun to be read.
    reads: AtomicUsize,
    /// Held by each thread that ran a clicked line, until that thread has ended.
    threads: Arc<()>,
}

impl Stub {
    /// Whether every thread that ran a clicked line has ended, so all it had to say was sent.
    fn idle(&self) -> bool {
        Arc::strong_count(&self.threads) == 1
    }
}

thread_local! {
    /// Dropped as the thread ends.
    static THREAD: RefCell<Option<Arc<()>>> = const { RefCell::new(None) };
}

impl Brain for &Stub {
    fn run(&self, args: &[String]) -> Option<String> {
        let line = args.join(" ");
        let out = match line.as_str() {
            "screen state" => {
                self.reads.fetch_add(1, Ordering::Relaxed);
                self.turned.lock().unwrap().unwrap_or(self.state)
            }
            "screen tags" => self.tags,
            "screen never --list" => self.never,
            _ => {
                THREAD.set(Some(self.threads.clone()));
                self.ran.lock().unwrap().push(line.clone());
                ""
            }
        };
        if line == self.holds {
            drop(self.held.lock().unwrap());
        }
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

fn click(controller: &Controller<&Stub>, words: &str) -> bool {
    let menu = lines(&controller.menu(), "");
    let (_, args) = menu
        .iter()
        .find(|(w, _)| w == words)
        .unwrap_or_else(|| panic!("no line {words}"));
    controller.click(args)
}

/// `want` without the login box where brain cannot start at login.
fn here<'a>(want: &[&'a str]) -> Vec<&'a str> {
    let box_here = cfg!(target_os = "macos");
    want.iter()
        .copied()
        .filter(|line| box_here || !line.starts_with("Start brain at login"))
        .collect()
}

#[test]
fn each_menu_item_runs_its_command() {
    let brain = stub("on\n");
    let controller = Controller::new(&brain);
    let menu = controller.menu();
    assert_eq!(menu[0], Entry::Text("Screen context is recording".into()));
    assert_eq!(
        said(&lines(&menu, "")),
        here(&[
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
        ])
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
        here(&[
            "Turn on screen context... => screen on",
            "Start brain at login => stop",
            "Hide this icon => tray off",
            "Uninstall brain... => uninstall",
        ])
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
    click(&Controller::new(&brain), "Turn off screen context...");
    assert_eq!(*brain.ran.lock().unwrap(), ["screen off"]);
}

#[test]
fn the_login_box_is_shown_only_where_brain_can_start_at_login() {
    let brain = stub("on\n");
    let shown = lines(&Controller::new(&brain).menu(), "")
        .iter()
        .any(|(words, _)| words == "Start brain at login");
    assert_eq!(shown, cfg!(target_os = "macos"));
}

#[cfg(target_os = "macos")]
#[test]
fn the_login_box_follows_what_was_run() {
    let brain = stub("on\n");
    let controller = Controller::new(&brain);
    click(&controller, "Start brain at login");
    click(&controller, "Start brain at login");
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
    let lock = dir.path().join(brain_platform::TRAY_LOCK);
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
            let mut tray = Tray::new(Controller::new(brain), || true, Duration::ZERO);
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
            let mut tray = Tray::new(Controller::new(brain), || false, Duration::ZERO);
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
    let tray = Tray::new(leaked(Duration::from_secs(3)), || true, LIMIT);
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
    let mut tray = Tray::new(leaked(Duration::ZERO), slow, Duration::from_millis(1));
    std::thread::sleep(Duration::from_millis(50));
    let ticked = Instant::now();
    tray.tick();
    assert!(ticked.elapsed() < Duration::from_secs(1));
}

/// Lets a command that should not have run show itself. Each runs on its own thread, so nothing
/// else says when one would have.
fn settle() {
    std::thread::sleep(Duration::from_millis(100));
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
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT);
    let before = next_shown(&mut tray);
    tray.clicked(&words("stop"));
    assert_eq!(next_shown(&mut tray), before);
}

#[test]
fn a_tag_is_shown_as_it_was_written() {
    let mut brain = stub("on\n");
    brain.tags = "R&D\n";
    let menu = Controller::new(&brain).menu();
    assert_eq!(marks(&menu), [["screen", "mark", "--tag=R&D"]]);
    assert!(
        said(&lines(&menu, "")).contains(&"Mark with tag > R&D => screen mark --tag=R&D".into())
    );
}
