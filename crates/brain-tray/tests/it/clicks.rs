//! Clicks while another command runs.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};

use brain_platform::gui::{App, Step};
use brain_tray::{Brain, Controller, FLASH, LIMIT, Tray};

use super::shortcut::{until, wait};
use super::{Stub, lines, next_shown, settle, stub, words};

/// It may be made on one thread and run on another.
#[test]
fn the_tray_can_be_sent_to_a_thread() {
    fn sent<T: Send>() {}
    sent::<Tray>();
}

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
    wait(&mut tray, "the second click never came due", |_| {
        again(brain).then_some(())
    });
    // Quitting is the different line. Each click runs on its own thread, so it still runs.
    tray.clicked(&words("screen off"));
    tray.clicked(&words("tray off"));
    drop(held);
    until(&mut tray, |step| matches!(step, Step::Quit));
    settle();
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
        brain.reads.load(Ordering::Relaxed) == 2 && !brain.ran.lock().unwrap().is_empty()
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
        let late = format!("{line} waits for the answer");
        wait(&mut tray, &late, |_| ran(line).then_some(()));
    }
    until(&mut tray, |step| matches!(step, Step::Quit));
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
        wait(&mut tray, "the delete did not run", |_| {
            (brain.ran.lock().unwrap().len() >= times).then_some(())
        });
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
    wait(&mut tray, "the click was dropped", |_| {
        (offs() == 2).then_some(())
    });
}

/// Another command's menu still offers the line, so it is the old wish.
#[test]
fn a_line_still_offered_while_it_runs_runs_once() {
    for line in ["screen off", "screen again --site=example.test", "start"] {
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
        until(&mut tray, |step| matches!(step, Step::Quit));
        let runs = || {
            let ran = brain.ran.lock().unwrap();
            ran.iter().filter(|r| *r == line).count()
        };
        let late = format!("{line} did not run");
        wait(&mut tray, &late, |_| (runs() > 0).then_some(()));
        settle();
        assert_eq!(runs(), 1, "{line}");
    }
}

#[test]
fn a_line_runs_again_once_its_menu_is_read() {
    let brain: &'static Stub = Box::leak(Box::new(stub("on\n")));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    next_shown(&mut tray);
    for times in 1..=2 {
        tray.clicked(&words("screen pause --for 1h"));
        next_shown(&mut tray);
        let ran = || brain.ran.lock().unwrap().len();
        wait(&mut tray, "the pause did not run", |_| {
            (ran() >= times).then_some(())
        });
        settle();
        assert_eq!(ran(), times);
    }
}

/// The tray is ending, so nobody would see another menu.
#[test]
fn quitting_does_not_read_the_menu_again() {
    let brain: &'static Stub = Box::leak(Box::new(stub("on\n")));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    next_shown(&mut tray);
    tray.clicked(&words("tray off"));
    until(&mut tray, |step| matches!(step, Step::Quit));
    wait(&mut tray, "the click never ended", |_| {
        (brain.idle()).then_some(())
    });
    settle();
    assert_eq!(brain.reads.load(Ordering::Relaxed), 1);
}

/// A menu read before the click is not shown first.
#[test]
fn quitting_comes_before_a_menu_that_waits_to_be_shown() {
    let brain: &'static Stub = Box::leak(Box::new(stub("on\n")));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    tray.clicked(&words("screen mark"));
    // The second read begins once the first menu was sent, so that menu waits ahead of the quit.
    wait(&mut tray, "the menu was not read again", |_| {
        (brain.reads.load(Ordering::Relaxed) == 2).then_some(())
    });
    tray.clicked(&words("tray off"));
    wait(&mut tray, "the click never ended", |_| {
        (brain.ran.lock().unwrap().len() == 2 && brain.idle()).then_some(())
    });
    assert!(matches!(tray.tick(), Step::Quit));
}

/// Clicks that end while the menu is read are all followed by one read, and may all run again.
#[test]
fn clicks_that_end_together_share_one_read() {
    let mut brain = stub("on\n");
    brain.holds = "screen state";
    let brain: &'static Stub = Box::leak(Box::new(brain));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    next_shown(&mut tray);
    let reads = || brain.reads.load(Ordering::Relaxed);
    let held = brain.held.lock().unwrap();
    tray.clicked(&words("screen forget --last 15m"));
    wait(&mut tray, "the menu was not read again", |_| {
        (reads() == 2).then_some(())
    });
    let others = [
        "screen pause --for 1h",
        "screen never --front-app",
        "screen never --front-site",
    ];
    for line in others {
        tray.clicked(&words(line));
    }
    wait(&mut tray, "a click never ended", |_| {
        (brain.ran.lock().unwrap().len() == 4 && brain.idle()).then_some(())
    });
    drop(held);
    wait(&mut tray, "the last menu was not read", |_| {
        (reads() >= 3).then_some(())
    });
    settle();
    assert_eq!(reads(), 3);
    // The fourth read begins once the third menu was sent, so one tick takes what waits.
    tray.clicked(&words("stop"));
    wait(&mut tray, "the menu was not read for the stop", |_| {
        (reads() == 4).then_some(())
    });
    tray.tick();
    for line in others {
        tray.clicked(&words(line));
        let late = format!("{line} did not run again");
        wait(&mut tray, &late, |_| {
            let ran = brain.ran.lock().unwrap();
            (ran.iter().filter(|r| *r == line).count() >= 2).then_some(())
        });
    }
}

/// A `brain` whose "screen off" asks, and returns once for each answer sent.
struct Asks {
    state: Mutex<&'static str>,
    asked: AtomicUsize,
    /// How many have held `answers`. The one that does gets the next answer.
    waiting: AtomicUsize,
    answers: Mutex<Receiver<()>>,
}

impl Brain for &Asks {
    fn run(&self, args: &[String]) -> Option<String> {
        match args.join(" ").as_str() {
            "screen state" => return Some(self.state.lock().unwrap().to_string()),
            "screen off" => {
                self.asked.fetch_add(1, Ordering::Relaxed);
                let answers = self.answers.lock().unwrap();
                self.waiting.fetch_add(1, Ordering::Relaxed);
                let _ = answers.recv();
            }
            _ => {}
        }
        Some(String::new())
    }
}

/// A tray whose first menu has been taken, over a `brain` that asks.
fn asking() -> (&'static Asks, mpsc::Sender<()>, Tray) {
    let (answer, answers) = mpsc::channel();
    let brain: &'static Asks = Box::leak(Box::new(Asks {
        state: Mutex::new("on"),
        asked: AtomicUsize::new(0),
        waiting: AtomicUsize::new(0),
        answers: Mutex::new(answers),
    }));
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT, FLASH);
    next_shown(&mut tray);
    (brain, answer, tray)
}

/// Two questions of one line are open, and one is answered: the other still runs.
#[test]
fn an_answer_to_one_run_leaves_the_other_running() {
    let (brain, answer, mut tray) = asking();
    tray.clicked(&words("screen off"));
    // The first question holds the answers before there is a second.
    wait(&mut tray, "the first question did not open", |_| {
        (brain.waiting.load(Ordering::Relaxed) == 1).then_some(())
    });
    for (state, click) in [("off", "stop"), ("on", "screen on")] {
        *brain.state.lock().unwrap() = state;
        tray.clicked(&words(click));
        next_shown(&mut tray);
    }
    tray.clicked(&words("screen off"));
    answer.send(()).unwrap();
    next_shown(&mut tray);
    tray.clicked(&words("screen off"));
    let asked = || brain.asked.load(Ordering::Relaxed);
    wait(&mut tray, "a question did not open", |_| {
        (asked() >= 2).then_some(())
    });
    settle();
    assert_eq!(asked(), 2);
}

/// The state could not be read once, which says nothing of the line.
#[test]
fn an_unread_menu_does_not_offer_a_running_line_anew() {
    let (brain, _answer, mut tray) = asking();
    tray.clicked(&words("screen off"));
    for (state, click) in [("", "stop"), ("on", "start")] {
        *brain.state.lock().unwrap() = state;
        tray.clicked(&words(click));
        next_shown(&mut tray);
    }
    tray.clicked(&words("screen off"));
    let asked = || brain.asked.load(Ordering::Relaxed);
    wait(&mut tray, "a question did not open", |_| {
        (asked() >= 1).then_some(())
    });
    settle();
    assert_eq!(asked(), 1);
}
