//! Clicks while another command runs.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use brain_platform::gui::{App, Step};
use brain_tray::{Controller, FLASH, LIMIT, Tray};

use super::{Stub, next_shown, stub, words};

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
