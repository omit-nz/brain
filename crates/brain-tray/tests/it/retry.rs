//! A key another app held is asked for again, and the menu follows the new answer.

use std::time::{Duration, Instant};

use brain_platform::gui::{App, Entry, Face, Key, Shortcut, Step, follow};
use brain_tray::{Controller, FLASH, LIMIT, Tray};

use super::shortcut::{until, wait};
use super::{Stub, lines, stub, words};

/// The wait between tries.
const WAIT: Duration = Duration::from_secs(10);

fn says_taken(menu: &[Entry]) -> bool {
    menu.iter()
        .any(|e| matches!(e, Entry::Text(t) if t.starts_with("Another app holds")))
}

fn names_the_key_on_the_mark(menu: &[Entry]) -> bool {
    lines(menu, "")
        .iter()
        .any(|(w, _)| w.starts_with("Mark this moment (") && w.contains("+K"))
}

/// A tray whose menu says another app holds the key, and when the key was asked for.
fn refused() -> (Tray, Key<()>, Instant) {
    let brain: &'static Stub = Box::leak(Box::new(stub("on\n")));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    let (mut key, at) = (Key::new(), Instant::now());
    wait(&mut tray, "the key was not asked for", |tray| {
        let step = tray.tick();
        follow(&mut key, tray, step, at, || (Shortcut::Taken, None));
        says_taken(tray.menu()).then_some(())
    });
    (tray, key, at)
}

/// A turn of the loop at `now`, when the system would give the key.
fn turn(key: &mut Key<()>, tray: &mut Tray, step: Step, now: Instant) -> Step {
    follow(key, tray, step, now, || (Shortcut::Held, Some(())))
}

/// The menu shown by the try that is due.
#[track_caller]
fn retried(key: &mut Key<()>, tray: &mut Tray, at: Instant) -> Vec<Entry> {
    let Step::Show(menu) = turn(key, tray, Step::Stay, at + WAIT) else {
        panic!("the new answer was not shown");
    };
    assert_eq!(menu, tray.menu());
    menu
}

#[test]
fn a_key_given_on_a_later_try_replaces_the_note() {
    let (mut tray, mut key, at) = refused();
    let early = at + WAIT - Duration::from_millis(1);
    let step = turn(&mut key, &mut tray, Step::Stay, early);
    assert!(matches!(step, Step::Stay));
    assert!(says_taken(tray.menu()), "asked before the wait");

    let menu = retried(&mut key, &mut tray, at);
    assert!(names_the_key_on_the_mark(&menu), "{menu:?}");
    assert!(!says_taken(&menu), "{menu:?}");
}

/// A click empties what the tray holds as shown, until the next menu is read.
#[test]
fn a_retry_after_a_click_shows_the_whole_menu() {
    let (mut tray, mut key, at) = refused();
    let with_note = tray.menu().len();
    tray.clicked(&words("stop"));
    let menu = retried(&mut key, &mut tray, at);
    assert_eq!(menu.len(), with_note - 1, "{menu:?}");
    assert!(names_the_key_on_the_mark(&menu), "{menu:?}");
    assert!(!says_taken(&menu), "{menu:?}");
}

#[test]
fn a_retry_takes_the_place_of_no_face_and_no_quit() {
    let (mut tray, mut key, at) = refused();
    tray.pressed();
    let face = until(&mut tray, |step| matches!(step, Step::Face(_)));
    let step = turn(&mut key, &mut tray, face, at + WAIT);
    assert!(matches!(step, Step::Face(Face::Tick)));

    tray.clicked(&words("tray off"));
    let quit = until(&mut tray, |step| matches!(step, Step::Quit));
    let step = turn(&mut key, &mut tray, quit, at + WAIT);
    assert!(matches!(step, Step::Quit));
}
