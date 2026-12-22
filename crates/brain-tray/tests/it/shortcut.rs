use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use brain_platform::gui::{App, Entry, Face, Key, Shortcut, Step, follow};
use brain_tray::{Brain, Controller, FLASH, LIMIT, Tray};

use super::{Stub, lines, stub, words};

#[test]
fn a_taken_shortcut_is_said_once_and_the_menu_item_still_marks() {
    let brain: &'static Stub = Box::leak(Box::new(stub("on\n")));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    let said = |tray: &Tray| {
        tray.menu()
            .iter()
            .filter(|e| matches!(e, Entry::Text(t) if t.starts_with("Another app holds")))
            .count()
    };
    tray.shortcut(Shortcut::Taken);
    tray.shortcut(Shortcut::Taken);
    assert_eq!(said(&tray), 1, "before the first answer");
    until(&mut tray, |step| matches!(step, Step::Show(_)));
    assert_eq!(said(&tray), 1, "after the menu was read");
    let (_, mark) = lines(tray.menu(), "")
        .into_iter()
        .find(|(w, _)| w == "Mark this moment")
        .unwrap();
    tray.clicked(&mark);
    until(&mut tray, |_| !brain.ran.lock().unwrap().is_empty());
    until(&mut tray, |step| matches!(step, Step::Show(_)));
    assert_eq!(*brain.ran.lock().unwrap(), ["screen mark"]);
    assert_eq!(said(&tray), 1, "after the next read");
}

/// Asks `next` again and again, a short sleep apart, until it has an answer.
#[track_caller]
pub(super) fn wait<T>(tray: &mut Tray, mut next: impl FnMut(&mut Tray) -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        if let Some(got) = next(tray) {
            return got;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("it never came");
}

/// The next face the icon is told to show.
#[track_caller]
fn face(tray: &mut Tray) -> Face {
    wait(tray, |tray| match tray.tick() {
        Step::Face(face) => Some(face),
        _ => None,
    })
}

#[test]
fn a_mark_flashes_a_tick_and_a_gated_mark_a_cross() {
    let flash = Duration::from_millis(100);
    for (gated, want) in [(false, Face::Tick), (true, Face::Cross)] {
        let mut brain = stub("on\n");
        brain.gated = gated;
        let brain: &'static Stub = Box::leak(Box::new(brain));
        let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, flash);
        until(&mut tray, |step| matches!(step, Step::Show(_)));
        tray.pressed();
        let flashed = Instant::now();
        assert_eq!(face(&mut tray), want);
        assert_eq!(face(&mut tray), Face::Ring);
        assert!(flashed.elapsed() >= flash);
    }
}

#[test]
fn a_session_with_no_shortcut_says_so_once() {
    let brain: &'static Stub = Box::leak(Box::new(stub("on\n")));
    for (got, note) in [
        (Shortcut::Skipped, "does not work in this session"),
        (Shortcut::Failed, "could not be set up"),
    ] {
        let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
        tray.shortcut(got);
        until(&mut tray, |step| matches!(step, Step::Show(_)));
        let said = tray.menu().iter();
        assert_eq!(
            said.filter(|e| matches!(e, Entry::Text(t) if t.contains(note)))
                .count(),
            1
        );
    }
}

/// Ticks until `done`, and returns the last step.
#[track_caller]
pub(super) fn until(tray: &mut Tray, done: impl Fn(&Step) -> bool) -> Step {
    wait(tray, |tray| Some(tray.tick()).filter(&done))
}

/// A double tap is one mark.
#[test]
fn a_mark_pressed_again_while_the_menu_is_read_runs_once() {
    let mut brain = stub("on\n");
    brain.holds = "screen state";
    let brain: &'static Stub = Box::leak(Box::new(brain));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    until(&mut tray, |step| matches!(step, Step::Show(_)));
    let held = brain.held.lock().unwrap();
    tray.pressed();
    until(&mut tray, |_| brain.reads.load(Ordering::Relaxed) == 2);
    tray.pressed();
    tray.clicked(&words("tray off"));
    drop(held);
    until(&mut tray, |step| matches!(step, Step::Quit));
    assert_eq!(*brain.ran.lock().unwrap(), ["screen mark", "tray off"]);
}

/// A mark kept until the person has answered would be recorded with the wrong time.
#[test]
fn a_mark_pressed_while_a_question_is_open_is_refused_at_once() {
    for asks in ["screen off", "uninstall"] {
        let mut brain = stub("on\n");
        brain.holds = asks;
        // The person says "Not now".
        brain.fails = asks;
        let brain: &'static Stub = Box::leak(Box::new(brain));
        let flash = Duration::from_millis(1);
        let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, flash);
        until(&mut tray, |step| matches!(step, Step::Show(_)));
        let held = brain.held.lock().unwrap();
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
        drop(held);
        until(&mut tray, |step| matches!(step, Step::Show(_)));
        // Another mark than those refused, so one of them recorded late would show.
        tray.clicked(&words("screen mark --tag=beta"));
        until(&mut tray, |step| matches!(step, Step::Face(Face::Tick)));
        assert_eq!(*brain.ran.lock().unwrap(), [asks, "screen mark --tag=beta"]);
    }
}

/// The question asked twice is one question, over once it is answered.
#[test]
fn a_mark_pressed_after_the_question_is_answered_is_kept() {
    let mut brain = stub("on\n");
    brain.fails = "screen off";
    brain.holds = "screen state";
    let brain: &'static Stub = Box::leak(Box::new(brain));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    until(&mut tray, |step| matches!(step, Step::Show(_)));
    let held = brain.held.lock().unwrap();
    tray.clicked(&words("screen off"));
    tray.clicked(&words("screen off"));
    // The menu read after the answer has begun, so no dialog is open.
    until(&mut tray, |_| brain.reads.load(Ordering::Relaxed) == 2);
    tray.pressed();
    drop(held);
    assert_eq!(face(&mut tray), Face::Tick);
}

/// A press flips nothing in the menu, so there is nothing to show again.
#[test]
fn a_press_leaves_the_menu_as_it_is() {
    let brain: &'static Stub = Box::leak(Box::new(stub("on\n")));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    until(&mut tray, |step| matches!(step, Step::Show(_)));
    tray.pressed();
    assert!(!tray.menu().is_empty());
}

/// A press leaves the menu as it was, and the line is still free to run again.
#[test]
fn a_mark_pressed_after_its_menu_is_taken_runs_again() {
    let brain: &'static Stub = Box::leak(Box::new(stub("on\n")));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    until(&mut tray, |step| matches!(step, Step::Show(_)));
    wait(&mut tray, |tray| {
        tray.tick();
        tray.pressed();
        (brain.ran.lock().unwrap().len() >= 2).then_some(())
    });
}

/// A person can only press, or free, a shortcut they are told.
#[test]
fn the_tray_names_the_shortcut() {
    let brain: &'static Stub = Box::leak(Box::new(stub("on\n")));
    let mut taken = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    taken.shortcut(Shortcut::Taken);
    let said = |e: &Entry| matches!(e, Entry::Text(t) if t.contains("+K"));
    assert!(taken.menu().iter().any(said));

    let mut held = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    held.shortcut(Shortcut::Held);
    until(&mut held, |step| matches!(step, Step::Show(_)));
    let (mark, _) = lines(held.menu(), "")
        .into_iter()
        .find(|(_, args)| *args == words("screen mark"))
        .unwrap();
    assert!(mark.contains("+K"), "{mark}");
}

#[test]
fn the_shortcut_does_nothing_while_screen_context_is_off() {
    let brain: &'static Stub = Box::leak(Box::new(stub("off\n")));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    until(&mut tray, |step| matches!(step, Step::Show(_)));
    assert!(!tray.wants_shortcut());
    tray.pressed();
    // A line that does run, so the press before it has had its turn.
    tray.clicked(&words("stop"));
    until(&mut tray, |_| {
        brain.ran.lock().unwrap().contains(&"stop".into())
    });
    assert_eq!(*brain.ran.lock().unwrap(), ["stop"]);
}

#[test]
fn an_off_menu_says_nothing_of_the_shortcut() {
    let brain: &'static Stub = Box::leak(Box::new(stub("off\n")));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    tray.shortcut(Shortcut::Taken);
    until(&mut tray, |step| matches!(step, Step::Show(_)));
    assert!(!names_the_key(&tray), "{:?}", tray.menu());
}

fn names_the_key(tray: &Tray) -> bool {
    format!("{:?}", tray.menu()).contains("+K")
}

/// A `brain` whose screen context the menu turns on and off.
struct Switch(Mutex<&'static str>);

impl Brain for &Switch {
    fn run(&self, args: &[String]) -> Option<String> {
        let mut state = self.0.lock().unwrap();
        match args.join(" ").as_str() {
            "screen on" => *state = "on",
            "screen off" => *state = "off",
            "screen state" => return Some(state.to_string()),
            _ => {}
        }
        Some(String::new())
    }
}

#[test]
fn the_shortcut_is_wanted_only_while_screen_context_is_on() {
    let brain: &'static Switch = Box::leak(Box::new(Switch(Mutex::new("on"))));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    assert!(!tray.wants_shortcut(), "nothing is known yet");
    until(&mut tray, |step| matches!(step, Step::Show(_)));
    assert!(tray.wants_shortcut());
    tray.shortcut(Shortcut::Taken);
    assert!(names_the_key(&tray));

    tray.clicked(&words("screen off"));
    assert!(tray.wants_shortcut(), "a click alone changes nothing");
    until(&mut tray, |step| matches!(step, Step::Show(_)));
    assert!(!tray.wants_shortcut());
    assert!(!names_the_key(&tray));

    // Asked for again, and given this time.
    tray.clicked(&words("screen on"));
    until(&mut tray, |step| matches!(step, Step::Show(_)));
    assert!(tray.wants_shortcut());
    assert!(!names_the_key(&tray), "the old answer was kept");
    tray.shortcut(Shortcut::Held);
    let marks = lines(tray.menu(), "").remove(0).0;
    assert!(marks.starts_with("Mark this moment (") && marks.contains("+K"));
}

/// Turns of the event loop with a stand-in for the system's key, until one shows a menu.
#[track_caller]
fn next_menu(tray: &mut Tray, key: &mut Key<()>, asked: &mut usize) -> String {
    wait(tray, |tray| {
        let step = tray.tick();
        let step = follow(key, tray, step, || {
            *asked += 1;
            (Shortcut::Taken, None)
        });
        match step {
            Step::Show(menu) => Some(format!("{menu:?}")),
            _ => None,
        }
    })
}

#[test]
fn the_key_follows_the_menu() {
    let brain: &'static Switch = Box::leak(Box::new(Switch(Mutex::new("off"))));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    let (mut key, mut asked) = (Key::new(), 0);
    let menu = next_menu(&mut tray, &mut key, &mut asked);
    assert!(menu.contains("Turn on screen context"), "{menu}");
    assert_eq!(asked, 0, "asked for before it was wanted");

    tray.clicked(&words("screen on"));
    let menu = next_menu(&mut tray, &mut key, &mut asked);
    assert_eq!(asked, 1);
    assert!(menu.contains("+K"), "the menu shown does not say: {menu}");

    tray.clicked(&words("screen off"));
    let menu = next_menu(&mut tray, &mut key, &mut asked);
    assert!(!menu.contains("+K"), "{menu}");
    assert_eq!(asked, 1);
}
