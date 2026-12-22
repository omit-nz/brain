use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use brain_platform::gui::{App, Entry, Face, Shortcut, Step, claim, x11_session};
use brain_tray::{Controller, FLASH, LIMIT, Tray};

use super::{Stub, lines, stub, words};

#[test]
fn the_shortcut_registers() {
    let mut asked = None;
    let got = claim(true, |key| {
        asked = Some(key.into_string());
        Shortcut::Held
    });
    assert_eq!(got, Shortcut::Held);
    let want = if cfg!(target_os = "macos") {
        "control+alt+meta+KeyK"
    } else {
        "shift+control+alt+KeyK"
    };
    assert_eq!(asked.as_deref(), Some(want));
}

#[test]
fn the_shortcut_is_skipped_on_wayland() {
    let session = |vars: &'static [(&'static str, &'static str)]| {
        x11_session(move |name| {
            vars.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.to_string())
        })
    };
    assert!(session(&[("DISPLAY", ":0"), ("XDG_SESSION_TYPE", "x11")]));
    assert!(!session(&[("DISPLAY", ":0"), ("WAYLAND_DISPLAY", "w-0")]));
    assert!(!session(&[
        ("DISPLAY", ":0"),
        ("XDG_SESSION_TYPE", "wayland")
    ]));
    assert!(!session(&[]), "no display: a grab would never fire");
    let got = claim(false, |_| panic!("registered where it cannot fire"));
    assert_eq!(got, Shortcut::Skipped);
}

/// Ticks for `time` and returns what the icon and menu were told to do.
fn watch(tray: &mut Tray, time: Duration) -> Vec<Step> {
    let end = Instant::now() + time;
    let mut steps = Vec::new();
    while Instant::now() < end {
        match tray.tick() {
            Step::Stay => std::thread::sleep(Duration::from_millis(10)),
            step => steps.push(step),
        }
    }
    steps
}

#[test]
fn a_taken_shortcut_is_said_once_and_the_menu_item_still_marks() {
    let brain: &'static Stub = Box::leak(Box::new(stub("on\n")));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    let said = |tray: &Tray| {
        tray.menu()
            .iter()
            .filter(|e| matches!(e, Entry::Text(t) if t == "Another app holds the shortcut"))
            .count()
    };
    tray.shortcut(claim(true, |_| Shortcut::Taken));
    tray.shortcut(Shortcut::Taken);
    assert_eq!(said(&tray), 1, "before the first answer");
    watch(&mut tray, Duration::from_millis(300));
    assert_eq!(said(&tray), 1, "after the menu was read");
    let (_, mark) = lines(tray.menu(), "")
        .into_iter()
        .find(|(w, _)| w == "Mark this moment")
        .unwrap();
    tray.clicked(&mark);
    watch(&mut tray, Duration::from_millis(300));
    assert_eq!(*brain.ran.lock().unwrap(), ["screen mark"]);
    assert_eq!(said(&tray), 1, "after the next read");
}

/// The next face the icon is told to show.
fn face(tray: &mut Tray) -> Face {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        match tray.tick() {
            Step::Face(face) => return face,
            _ => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    panic!("the icon never changed");
}

#[test]
fn a_mark_flashes_a_tick_and_a_gated_mark_a_cross() {
    let flash = Duration::from_millis(100);
    for (gated, want) in [(false, Face::Tick), (true, Face::Cross)] {
        let mut brain = stub("on\n");
        brain.gated = gated;
        let brain: &'static Stub = Box::leak(Box::new(brain));
        let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, flash);
        tray.pressed();
        assert_eq!(face(&mut tray), want);
        let flashed = Instant::now();
        assert_eq!(face(&mut tray), Face::Ring);
        assert!(flashed.elapsed() >= flash);
    }
}

#[test]
fn a_session_with_no_shortcut_says_so_once() {
    let brain: &'static Stub = Box::leak(Box::new(stub("on\n")));
    for (got, note) in [
        (Shortcut::Skipped, "This session has no shortcut"),
        (Shortcut::Failed, "The shortcut could not be set up"),
    ] {
        let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
        tray.shortcut(got);
        watch(&mut tray, Duration::from_millis(300));
        let said = tray.menu().iter();
        assert_eq!(said.filter(|e| **e == Entry::Text(note.into())).count(), 1);
    }
}

/// Ticks until `done`, and returns the last step.
fn until(tray: &mut Tray, done: impl Fn(&Step) -> bool) -> Step {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        let step = tray.tick();
        if done(&step) {
            return step;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("it never came");
}

/// A double tap is one mark.
#[test]
fn a_mark_pressed_again_while_the_menu_is_read_runs_once() {
    let mut brain = stub("on\n");
    brain.slow = Duration::from_millis(200);
    let brain: &'static Stub = Box::leak(Box::new(brain));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    tray.pressed();
    until(&mut tray, |_| brain.reads.load(Ordering::Relaxed) == 2);
    tray.pressed();
    tray.clicked(&words("tray off"));
    until(&mut tray, |step| matches!(step, Step::Quit));
    assert_eq!(*brain.ran.lock().unwrap(), ["screen mark", "tray off"]);
}

/// A mark kept until the person has answered would be recorded with the wrong time.
#[test]
fn a_mark_pressed_while_a_question_is_open_is_refused_at_once() {
    for asks in ["screen off", "uninstall"] {
        let mut brain = stub("on\n");
        brain.slow = Duration::from_millis(300);
        // The person says "Not now".
        brain.fails = asks;
        let brain: &'static Stub = Box::leak(Box::new(brain));
        let flash = Duration::from_millis(1);
        let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, flash);
        until(&mut tray, |step| matches!(step, Step::Show(_)));
        tray.clicked(&words(asks));
        tray.clicked(&words(asks));
        until(&mut tray, |_| !brain.ran.lock().unwrap().is_empty());
        tray.pressed();
        assert_eq!(face(&mut tray), Face::Cross);
        assert_eq!(face(&mut tray), Face::Ring);
        tray.clicked(&words("screen mark --tag=alpha"));
        assert_eq!(face(&mut tray), Face::Cross);
        let reads = brain.reads.load(Ordering::Relaxed);
        assert_eq!(reads, 1, "{asks} had already returned");
        until(&mut tray, |step| matches!(step, Step::Show(_)));
        // Another mark than those refused, so one of them recorded late would show.
        tray.clicked(&words("screen mark --tag=beta"));
        until(&mut tray, |step| matches!(step, Step::Face(Face::Tick)));
        assert_eq!(*brain.ran.lock().unwrap(), [asks, "screen mark --tag=beta"]);
    }
}
