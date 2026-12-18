use brain_platform::gui::{Face, Shortcut, counts, mask, refusal};
use global_hotkey::hotkey::{Code, HotKey};
use global_hotkey::{Error, HotKeyState};

#[test]
fn a_release_is_not_a_press() {
    assert!(counts(HotKeyState::Pressed));
    assert!(!counts(HotKeyState::Released));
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
