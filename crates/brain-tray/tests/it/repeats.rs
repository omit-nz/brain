//! A line clicked again: one wish on the old menu, a second one on the new menu.

use std::sync::atomic::Ordering;

use brain_platform::gui::{App, Step};
use brain_tray::{Controller, FLASH, LIMIT, Tray};

use super::shortcut::{until, wait};
use super::{Stub, settle, stub, words};

/// A tray whose first menu has been taken, over `brain`.
fn shown(brain: Stub) -> (&'static Stub, Tray) {
    let brain: &'static Stub = Box::leak(Box::new(brain));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    until(&mut tray, |step| matches!(step, Step::Show(_)));
    (brain, tray)
}

/// The menu a person still has open is the old one, however long ago the command returned.
#[test]
fn a_line_clicked_again_on_the_old_menu_runs_once() {
    let (brain, mut tray) = shown(stub("on\n"));
    // Once the menu after "stop" is being read, the one after "screen off" was sent. Nothing
    // ticks, so it is not taken.
    for (line, reads) in [("screen off", 2), ("stop", 3)] {
        tray.clicked(&words(line));
        let ran = || brain.ran.lock().unwrap().contains(&line.to_string());
        wait(&mut tray, "the line did not run", |_| ran().then_some(()));
        let read = || brain.reads.load(Ordering::Relaxed) == reads;
        wait(&mut tray, "the menu was not read again", |_| {
            read().then_some(())
        });
    }
    tray.clicked(&words("screen off"));
    tray.clicked(&words("tray off"));
    until(&mut tray, |step| matches!(step, Step::Quit));
    settle();
    assert_eq!(
        *brain.ran.lock().unwrap(),
        ["screen off", "stop", "tray off"]
    );
}

#[test]
fn a_line_clicked_on_the_new_menu_runs_again() {
    let (brain, mut tray) = shown(stub("on\n"));
    for times in 1..=2 {
        tray.clicked(&words("screen off"));
        until(&mut tray, |step| matches!(step, Step::Show(_)));
        let ran = || brain.ran.lock().unwrap().len();
        wait(&mut tray, "the line did not run", |_| {
            (ran() >= times).then_some(())
        });
        settle();
        assert_eq!(ran(), times);
    }
}

/// The system flips the check mark on the repeat too, and the command then fails.
#[test]
fn a_repeat_on_a_redrawn_menu_still_shows_it_again() {
    let mut brain = stub("on\n");
    brain.holds = "stop";
    brain.fails = "stop";
    let (brain, mut tray) = shown(brain);
    let held = brain.held.lock().unwrap();
    tray.clicked(&words("screen pause --for 1h"));
    tray.clicked(&words("stop"));
    // The menu read after the pause.
    until(&mut tray, |step| matches!(step, Step::Show(_)));
    tray.clicked(&words("stop"));
    drop(held);
    until(&mut tray, |step| matches!(step, Step::Show(_)));
    tray.clicked(&words("tray off"));
    until(&mut tray, |step| matches!(step, Step::Quit));
    let stops = || {
        let ran = brain.ran.lock().unwrap();
        ran.iter().filter(|line| *line == "stop").count()
    };
    wait(&mut tray, "the stop did not run", |_| {
        (stops() > 0).then_some(())
    });
    settle();
    assert_eq!(stops(), 1);
}
