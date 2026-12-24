use std::cell::Cell;
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};

use brain_platform::gui::{
    App, Entry, Face, KEYS, Key, Shortcut, Step, act, claim, mask, press, refusal, x11_session,
};
use global_hotkey::hotkey::{Code, HotKey};
use global_hotkey::{Error, HotKeyState};

/// An app that only counts the presses it is told of.
struct Presses(usize);

impl App for Presses {
    fn menu(&self) -> &[Entry] {
        &[]
    }

    fn wants_shortcut(&self) -> bool {
        true
    }

    fn shortcut(&mut self, _: Shortcut) {}

    fn pressed(&mut self) {
        self.0 += 1;
    }

    fn tick(&mut self) -> Step {
        Step::Stay
    }

    fn clicked(&mut self, _: &[String]) {}
}

/// Two quick presses may both wait for one turn of the loop. A release is no press.
#[test]
fn each_press_in_one_turn_is_told() {
    let (down, up) = (HotKeyState::Pressed, HotKeyState::Released);
    for (states, want) in [
        (vec![], 0),
        (vec![up], 0),
        (vec![down, up], 1),
        (vec![down, up, down, up], 2),
    ] {
        let mut app = Presses(0);
        press(states.into_iter(), &mut app);
        assert_eq!(app.0, want);
    }
}

#[test]
fn a_refused_manager_is_not_a_held_key() {
    let refused = || Err::<(), _>(Error::FailedToRegister("made up".into()));
    let got = claim(true, refused, |_, _| Ok(()));
    assert_eq!(got, (Shortcut::Failed, None));
}

#[test]
fn only_a_key_another_app_holds_is_called_taken() {
    let held = Error::AlreadyRegistered(HotKey::new(None, Code::KeyK));
    assert_eq!(refusal(&held), Shortcut::Taken);
    let failed = Error::FailedToRegister("made up".into());
    assert_eq!(refusal(&failed), Shortcut::Failed);
}

#[test]
fn each_face_has_its_own_shape() {
    let shapes = [Face::Ring, Face::Tick, Face::Cross].map(mask);
    for shape in &shapes {
        assert!(shape.contains(&true));
    }
    let [ring, tick, cross] = shapes;
    assert!(ring != tick && tick != cross && cross != ring);
}

#[test]
fn the_shortcut_registers() {
    let mut asked = None;
    let got = claim(
        true,
        || Ok("manager"),
        |_, key| {
            asked = Some(key.into_string());
            Ok(())
        },
    );
    assert_eq!(got, (Shortcut::Held, Some("manager")));
    let (want, named) = if cfg!(target_os = "macos") {
        ("control+alt+meta+KeyK", "Control+Option+Command+K")
    } else {
        ("shift+control+alt+KeyK", "Control+Alt+Shift+K")
    };
    assert_eq!(asked.as_deref(), Some(want));
    assert_eq!(KEYS, named, "the menu names another key");
}

#[test]
fn the_shortcut_is_skipped_on_wayland() {
    let session = |vars: &'static [(&'static str, &'static str)]| {
        x11_session(move |name| vars.iter().find(|(n, _)| *n == name).map(|(_, v)| v.into()))
    };
    assert!(session(&[("DISPLAY", ":0"), ("XDG_SESSION_TYPE", "x11")]));
    assert!(!session(&[("DISPLAY", ":0"), ("WAYLAND_DISPLAY", "w-0")]));
    assert!(!session(&[
        ("DISPLAY", ":0"),
        ("XDG_SESSION_TYPE", "wayland")
    ]));
    assert!(!session(&[("DISPLAY", ":0"), ("XDG_SESSION_TYPE", "tty")]));
    assert!(!session(&[]), "no display: a grab would never fire");
    let got = claim(
        false,
        || -> Result<(), Error> { panic!("asked for where it cannot fire") },
        |_, _| Ok(()),
    );
    assert_eq!(got, (Shortcut::Skipped, None));
}

#[test]
fn a_refused_key_keeps_no_manager() {
    let taken = |_: &(), key| Err(Error::AlreadyRegistered(key));
    assert_eq!(claim(true, || Ok(()), taken), (Shortcut::Taken, None));
}

#[test]
fn a_failed_flash_keeps_the_tray_running() {
    let failed = |_| Err(std::io::Error::other("made up"));
    assert!(act(Step::Face(Face::Tick), |_| Ok(()), failed).unwrap());
}

#[test]
fn the_key_is_held_only_while_it_is_wanted() {
    let held = Rc::new(());
    let grab = || (Shortcut::Held, Some(held.clone()));
    let (mut key, now) = (Key::new(), Instant::now());
    assert_eq!(key.follow(false, now, grab), None);
    assert_eq!(Rc::strong_count(&held), 1, "taken before it was wanted");
    assert_eq!(key.follow(true, now, grab), Some(Shortcut::Held));
    assert_eq!(Rc::strong_count(&held), 2);
    assert_eq!(
        key.follow(true, now, grab),
        None,
        "asked for again each turn"
    );
    assert_eq!(key.follow(false, now, grab), None);
    assert_eq!(Rc::strong_count(&held), 1, "kept when it was not wanted");
    assert_eq!(key.follow(true, now, grab), Some(Shortcut::Held));
}

/// A grab that answers `got` and counts that it was asked.
fn answer(got: Shortcut, asked: &Cell<u32>) -> impl Fn() -> (Shortcut, Option<()>) {
    move || {
        asked.set(asked.get() + 1);
        (got, (got == Shortcut::Held).then_some(()))
    }
}

/// A person told another app holds the key may quit that app.
#[test]
fn a_taken_key_is_asked_for_again_after_a_wait() {
    let (start, asked) = (Instant::now(), Cell::new(0));
    let at = |ms| start + Duration::from_millis(ms);
    let (taken, held) = (
        answer(Shortcut::Taken, &asked),
        answer(Shortcut::Held, &asked),
    );
    let mut key = Key::new();
    assert_eq!(key.follow(true, at(0), &taken), Some(Shortcut::Taken));
    assert_eq!(key.follow(true, at(9_999), &held), None);
    assert_eq!(asked.get(), 1, "asked before the wait");
    assert_eq!(
        key.follow(true, at(10_000), &taken),
        None,
        "nothing changed"
    );
    assert_eq!(asked.get(), 2, "not asked after the wait");
    assert_eq!(key.follow(true, at(19_999), &held), None);
    assert_eq!(asked.get(), 2, "the wait runs from the last ask");
    assert_eq!(key.follow(true, at(20_000), &held), Some(Shortcut::Held));

    // Let go, then wanted again: the key is asked for at once, and the answer is news.
    assert_eq!(key.follow(false, at(20_001), &taken), None);
    assert_eq!(key.follow(true, at(20_002), &taken), Some(Shortcut::Taken));
}

#[test]
fn only_a_taken_key_is_asked_for_again() {
    for got in [Shortcut::Held, Shortcut::Failed, Shortcut::Skipped] {
        let (start, asked) = (Instant::now(), Cell::new(0));
        let grab = answer(got, &asked);
        let mut key = Key::new();
        assert_eq!(key.follow(true, start, &grab), Some(got));
        let later = start + Duration::from_secs(3600);
        assert_eq!(key.follow(true, later, &grab), None);
        assert_eq!(asked.get(), 1, "{got:?}");
    }
}

/// A taken key is asked for again for as long as the other app runs, and the menu already says
/// it. A refusal the menu cannot explain still says why.
#[test]
fn a_taken_key_does_not_fill_the_log() {
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["shortcut::refusals_child", "--exact", "--ignored"])
        .arg("--nocapture")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let ran = String::from_utf8_lossy(&out.stdout);
    assert!(ran.contains("1 passed"), "the child ran no test: {ran}");
    let logged = String::from_utf8_lossy(&out.stderr);
    assert_eq!(logged.lines().count(), 1, "{logged}");
    assert!(logged.contains("made up"), "{logged}");
}

/// Run by `a_taken_key_does_not_fill_the_log`.
#[test]
#[ignore = "run by a_taken_key_does_not_fill_the_log"]
fn refusals_child() {
    let taken = |_: &(), key| Err(Error::AlreadyRegistered(key));
    assert_eq!(claim(true, || Ok(()), taken).0, Shortcut::Taken);
    let failed = |_: &(), _| Err(Error::FailedToRegister("made up".into()));
    assert_eq!(claim(true, || Ok(()), failed).0, Shortcut::Failed);
}
