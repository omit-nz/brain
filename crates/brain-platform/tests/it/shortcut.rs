use std::rc::Rc;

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
    let mut key = Key::new();
    assert_eq!(key.follow(false, grab), None);
    assert_eq!(Rc::strong_count(&held), 1, "taken before it was wanted");
    assert_eq!(key.follow(true, grab), Some(Shortcut::Held));
    assert_eq!(Rc::strong_count(&held), 2);
    assert_eq!(key.follow(true, grab), None, "asked for again each turn");
    assert_eq!(key.follow(false, grab), None);
    assert_eq!(Rc::strong_count(&held), 1, "kept when it was not wanted");
    assert_eq!(key.follow(true, grab), Some(Shortcut::Held));
}
