use std::time::{Duration, Instant};

use brain_platform::gui::{App, Entry, Face, Shortcut, Step, claim, x11_session};
use brain_tray::{Controller, LIMIT, Tray};

use super::{Stub, lines, stub};

#[test]
fn the_shortcut_registers() {
    let mut asked = None;
    let got = claim(true, |key| {
        asked = Some(key.into_string());
        true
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
    let mut tray = Tray::new(Controller::new(brain), || true, LIMIT);
    let said = |tray: &Tray| {
        tray.menu()
            .iter()
            .filter(|e| matches!(e, Entry::Text(t) if t.contains("shortcut")))
            .count()
    };
    tray.shortcut(claim(true, |_| false));
    tray.shortcut(Shortcut::Refused);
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

#[test]
fn a_mark_flashes_a_tick_and_a_gated_mark_a_cross() {
    for (gated, face) in [(false, Face::Tick), (true, Face::Cross)] {
        let mut brain = stub("on\n");
        brain.gated = gated;
        let brain: &'static Stub = Box::leak(Box::new(brain));
        let mut tray = Tray::new(Controller::new(brain), || true, LIMIT);
        let faces = |steps: Vec<Step>| {
            steps
                .into_iter()
                .filter_map(|s| match s {
                    Step::Face(face) => Some(face),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        tray.pressed();
        assert_eq!(faces(watch(&mut tray, Duration::from_millis(500))), [face]);
        assert_eq!(
            faces(watch(&mut tray, Duration::from_secs(1))),
            [Face::Ring]
        );
    }
}
