//! Clicks while another command runs.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use brain_platform::gui::{App, Step};
use brain_tray::{Controller, FLASH, LIMIT, Tray};

use super::{Stub, lines, next_shown, stub, words};

/// Clicks "screen off", then again with "tray off" once `again` is true, and gives what ran.
/// `holds` does not return until both are clicked.
fn clicked_twice(holds: &'static str, again: fn(&Stub) -> bool) -> Vec<String> {
    let mut brain = stub("on\n");
    brain.holds = holds;
    let brain: &'static Stub = Box::leak(Box::new(brain));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    next_shown(&mut tray);
    let held = brain.held.lock().unwrap();
    tray.clicked(&words("screen off"));
    let end = Instant::now() + Duration::from_secs(10);
    while !again(brain) {
        assert!(Instant::now() < end, "the second click never came due");
        std::thread::sleep(Duration::from_millis(5));
    }
    // Quitting is the different line: it still runs, after what queued before it.
    tray.clicked(&words("screen off"));
    tray.clicked(&words("tray off"));
    drop(held);
    while !matches!(tray.tick(), Step::Quit) {
        assert!(Instant::now() < end, "the tray never quit");
        std::thread::sleep(Duration::from_millis(5));
    }
    brain.ran.lock().unwrap().clone()
}

#[test]
fn a_line_clicked_again_while_it_runs_runs_once() {
    let ran = clicked_twice("screen off", |brain| !brain.ran.lock().unwrap().is_empty());
    assert_eq!(ran, ["screen off", "tray off"]);
}

/// The old menu still shows while the new one is read, which starts once the command returned.
#[test]
fn a_line_clicked_again_while_the_menu_is_read_runs_once() {
    let ran = clicked_twice("screen state", |brain| {
        brain.reads.load(Ordering::Relaxed) == 2
    });
    assert_eq!(ran, ["screen off", "tray off"]);
}

/// A question may stay unanswered for minutes. A pause or a delete clicked meanwhile runs at once,
/// so a delete covers the time the person asked for.
#[test]
fn no_click_waits_behind_an_open_question() {
    let mut brain = stub("on\n");
    brain.holds = "screen off";
    let brain: &'static Stub = Box::leak(Box::new(brain));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    next_shown(&mut tray);
    let _open = brain.held.lock().unwrap();
    let ran = |line: &str| brain.ran.lock().unwrap().contains(&line.to_string());
    for line in [
        "screen off",
        "screen forget --last 15m",
        "screen pause --for 1h",
        "tray off",
    ] {
        tray.clicked(&words(line));
        let end = Instant::now() + Duration::from_secs(10);
        while !ran(line) {
            assert!(Instant::now() < end, "{line} waits for the answer");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    while !matches!(tray.tick(), Step::Quit) {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The menu is read again while a question is open, and shows what the other click did.
#[test]
fn the_menu_is_read_again_while_a_question_is_open() {
    let mut brain = stub("on\n");
    brain.holds = "screen off";
    let brain: &'static Stub = Box::leak(Box::new(brain));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    next_shown(&mut tray);
    let _open = brain.held.lock().unwrap();
    tray.clicked(&words("screen off"));
    tray.clicked(&words("screen pause --for 1h"));
    next_shown(&mut tray);
}

/// The second click asks for the seconds since the first as well.
#[test]
fn a_delete_clicked_again_runs_again() {
    let mut brain = stub("on\n");
    brain.holds = "screen forget --last 15m";
    let brain: &'static Stub = Box::leak(Box::new(brain));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    next_shown(&mut tray);
    let _slow = brain.held.lock().unwrap();
    for times in 1..=2 {
        tray.clicked(&words("screen forget --last 15m"));
        let end = Instant::now() + Duration::from_secs(10);
        while brain.ran.lock().unwrap().len() < times {
            assert!(Instant::now() < end, "the delete did not run");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Turning off stops the recording before it asks what to delete. Turned on again meanwhile, the
/// line is a new wish, though its first question is still open.
#[test]
fn a_line_offered_anew_runs_while_its_old_question_is_open() {
    let mut brain = stub("on\n");
    brain.holds = "screen off";
    let brain: &'static Stub = Box::leak(Box::new(brain));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    next_shown(&mut tray);
    let _open = brain.held.lock().unwrap();
    let offs = || {
        let ran = brain.ran.lock().unwrap();
        ran.iter().filter(|line| *line == "screen off").count()
    };
    let end = Instant::now() + Duration::from_secs(10);
    tray.clicked(&words("screen off"));
    // Each other click has the menu read again.
    for (state, click, offered) in [
        ("off\n", "stop", "screen on"),
        ("on\n", "screen on", "screen off"),
    ] {
        *brain.turned.lock().unwrap() = Some(state);
        tray.clicked(&words(click));
        let menu = next_shown(&mut tray);
        assert!(lines(&menu, "").iter().any(|(_, a)| *a == words(offered)));
    }
    tray.clicked(&words("screen off"));
    while offs() < 2 {
        assert!(Instant::now() < end, "the click was dropped");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Another command's menu still offers the line, so it is the old wish.
#[test]
fn a_line_still_offered_while_it_runs_runs_once() {
    for line in ["screen off", "screen mark --tag=alpha", "start"] {
        let mut brain = stub("on\n");
        brain.holds = line;
        let brain: &'static Stub = Box::leak(Box::new(brain));
        let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
        next_shown(&mut tray);
        let _slow = brain.held.lock().unwrap();
        // The login box offers "start" once "stop" has run.
        if line == "start" {
            tray.clicked(&words("stop"));
            next_shown(&mut tray);
        }
        tray.clicked(&words(line));
        tray.clicked(&words("screen pause --for 1h"));
        next_shown(&mut tray);
        tray.clicked(&words(line));
        tray.clicked(&words("tray off"));
        while !matches!(tray.tick(), Step::Quit) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let ran = brain.ran.lock().unwrap();
        assert_eq!(ran.iter().filter(|r| *r == line).count(), 1, "{ran:?}");
    }
}

#[test]
fn a_line_runs_again_once_its_menu_is_read() {
    let brain: &'static Stub = Box::leak(Box::new(stub("on\n")));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    next_shown(&mut tray);
    for times in 1..=2 {
        tray.clicked(&words("screen mark"));
        next_shown(&mut tray);
        assert_eq!(brain.ran.lock().unwrap().len(), times);
    }
}
