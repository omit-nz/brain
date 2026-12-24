use std::sync::atomic::Ordering;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use brain_platform::gui::{App, Entry, Face, Key, Shortcut, Step, follow};
use brain_tray::{Brain, Controller, FLASH, LIMIT, Tray};

use super::{Stub, lines, settle, stub, words};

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

/// Asks `next` again and again, a short sleep apart, until it has an answer. Fails with `late`.
#[track_caller]
pub(super) fn wait<T>(
    tray: &mut Tray,
    late: &str,
    mut next: impl FnMut(&mut Tray) -> Option<T>,
) -> T {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        if let Some(got) = next(tray) {
            return got;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("{late}");
}

/// The next face the icon is told to show.
#[track_caller]
fn face(tray: &mut Tray) -> Face {
    wait(tray, "the icon was told no face", |tray| {
        match tray.tick() {
            Step::Face(face) => Some(face),
            _ => None,
        }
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
    wait(tray, "the awaited step never came", |tray| {
        Some(tray.tick()).filter(&done)
    })
}

/// Each press is a mark of its own moment, while the first still runs or its menu is still read.
#[test]
fn a_mark_pressed_again_at_once_is_recorded_too() {
    for holds in ["screen mark", "screen state"] {
        let mut brain = stub("on\n");
        brain.holds = holds;
        let brain: &'static Stub = Box::leak(Box::new(brain));
        let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
        until(&mut tray, |step| matches!(step, Step::Show(_)));
        let held = brain.held.lock().unwrap();
        for times in 1..=2 {
            tray.pressed();
            wait(&mut tray, "the press did not run", |_| {
                (brain.ran.lock().unwrap().len() == times).then_some(())
            });
            if holds == "screen state" {
                wait(&mut tray, "the menu was not read again", |_| {
                    (brain.reads.load(Ordering::Relaxed) == 2).then_some(())
                });
            }
        }
        drop(held);
        assert_eq!(face(&mut tray), Face::Tick);
        assert_eq!(*brain.ran.lock().unwrap(), ["screen mark", "screen mark"]);
    }
}

/// A mark is of the moment it was pressed, so it does not wait for the answer.
#[test]
fn a_mark_pressed_while_a_question_is_open_is_recorded_at_once() {
    for asks in ["screen off", "uninstall"] {
        let mut brain = stub("on\n");
        brain.holds = asks;
        let brain: &'static Stub = Box::leak(Box::new(brain));
        let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
        until(&mut tray, |step| matches!(step, Step::Show(_)));
        let _open = brain.held.lock().unwrap();
        tray.clicked(&words(asks));
        until(&mut tray, |_| !brain.ran.lock().unwrap().is_empty());
        tray.pressed();
        assert_eq!(face(&mut tray), Face::Tick);
        assert_eq!(*brain.ran.lock().unwrap(), [asks, "screen mark"]);
    }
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
fn the_shortcut_does_nothing_while_screen_context_is_off_or_unread() {
    for state in ["off\n", "made-up\n"] {
        let brain: &'static Stub = Box::leak(Box::new(stub(state)));
        let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
        // The unread menu is shown from the start, so a click has it shown again.
        tray.clicked(&words("start"));
        until(&mut tray, |step| matches!(step, Step::Show(_)));
        assert!(!tray.wants_shortcut(), "{state}");
        tray.pressed();
        wait(&mut tray, "start did not run", |_| {
            brain
                .ran
                .lock()
                .unwrap()
                .contains(&"start".into())
                .then_some(())
        });
        settle();
        assert_eq!(*brain.ran.lock().unwrap(), ["start"]);
    }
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
    wait(tray, "no menu was shown", |tray| {
        let step = tray.tick();
        let step = follow(key, tray, step, Instant::now(), || {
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

/// A tray whose first menu waits to be shown, and no other can come while the lock is held.
fn unshown(mut brain: Stub) -> (&'static Stub, Tray, MutexGuard<'static, ()>) {
    brain.holds = "screen state";
    let brain: &'static Stub = Box::leak(Box::new(brain));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    wait(&mut tray, "the menu was not read", |_| {
        (brain.let_go.load(Ordering::Relaxed) == 1).then_some(())
    });
    let held = brain.held.lock().unwrap();
    tray.clicked(&words("stop"));
    // The second read begins once the first menu was sent.
    wait(&mut tray, "the menu was not read again", |_| {
        (brain.reads.load(Ordering::Relaxed) == 2).then_some(())
    });
    (brain, tray, held)
}

/// Clicks `line` and waits until its thread has ended, so what it had to say waits for a tick.
fn click_and_wait(brain: &Stub, tray: &mut Tray, line: &str) {
    tray.clicked(&words(line));
    wait(tray, "the click never ended", |_| {
        (brain.ran.lock().unwrap().contains(&line.to_string()) && brain.idle()).then_some(())
    });
}

/// The key is asked for with the menu that wants it, never in place of quitting.
#[test]
fn a_key_newly_wanted_does_not_hold_back_quitting() {
    let (brain, mut tray, _held) = unshown(stub("on\n"));
    click_and_wait(brain, &mut tray, "tray off");
    let step = tray.tick();
    let step = follow(
        &mut Key::<()>::new(),
        &mut tray,
        step,
        Instant::now(),
        || (Shortcut::Taken, None),
    );
    assert!(matches!(step, Step::Quit));
}

#[test]
fn quitting_comes_before_a_marks_answer_that_waits() {
    let (brain, mut tray, _held) = unshown(stub("on\n"));
    click_and_wait(brain, &mut tray, "screen mark");
    click_and_wait(brain, &mut tray, "tray off");
    assert!(matches!(tray.tick(), Step::Quit));
}

/// One tick says one thing, so the menu read before a mark's answer is shown after it.
#[test]
fn a_marks_answer_does_not_lose_the_menu_before_it() {
    let (brain, mut tray, _held) = unshown(stub("on\n"));
    click_and_wait(brain, &mut tray, "screen mark");
    assert!(matches!(tray.tick(), Step::Face(Face::Tick)));
    assert!(matches!(tray.tick(), Step::Show(_)));
}

/// Two answers wait for one tick, and a tick behind a cross would say both were recorded.
#[test]
fn a_cross_is_not_lost_to_a_tick_behind_it() {
    let mut brain = stub("on\n");
    brain.fails = "screen mark --tag=alpha";
    let (brain, mut tray, _held) = unshown(brain);
    click_and_wait(brain, &mut tray, brain.fails);
    click_and_wait(brain, &mut tray, "screen mark");
    assert!(matches!(tray.tick(), Step::Face(Face::Cross)));
}

#[test]
fn a_cross_behind_a_tick_is_still_shown() {
    let mut brain = stub("on\n");
    brain.fails = "screen mark --tag=alpha";
    let (brain, mut tray, _held) = unshown(brain);
    click_and_wait(brain, &mut tray, "screen mark");
    click_and_wait(brain, &mut tray, brain.fails);
    assert!(matches!(tray.tick(), Step::Face(Face::Cross)));
}

/// A tray with a cross on its icon for `flash`, and the answer to a mark that was recorded waiting.
/// Also a time from before the cross.
fn crossed(flash: Duration) -> (Tray, Instant) {
    let mut brain = stub("on\n");
    brain.fails = "screen mark --tag=alpha";
    let brain: &'static Stub = Box::leak(Box::new(brain));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, flash);
    let began = Instant::now();
    tray.clicked(&words(brain.fails));
    assert_eq!(face(&mut tray), Face::Cross);
    click_and_wait(brain, &mut tray, "screen mark");
    (tray, began)
}

#[test]
fn a_tick_does_not_replace_a_cross() {
    let (mut tray, _) = crossed(Duration::from_secs(3600));
    assert!(!matches!(tray.tick(), Step::Face(_)));
}

#[test]
fn a_tick_that_waited_for_a_cross_is_shown_after_it() {
    let flash = Duration::from_millis(500);
    let (mut tray, began) = crossed(flash);
    assert_eq!(face(&mut tray), Face::Tick);
    assert!(began.elapsed() >= flash);
    assert_eq!(face(&mut tray), Face::Ring);
}
