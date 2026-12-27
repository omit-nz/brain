//! The real `zenity` window on the X11 desktop CI starts for the screen tests
//! (`BRAIN_SCREEN_DESKTOP`): Return on a window that has just opened says no yes. The stand-in
//! tests in `dialog` cannot show which button Return presses.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use brain_platform::dialog::{Ask, zenity_window};

/// Waits for the viewable window of class `zenity`, gives it the keyboard and presses Return,
/// through the X libraries the desktop packages bring. `zenity` 4 shows `--title` as a heading in
/// the window, so the window cannot be found by it.
const PRESS_RETURN: &str = r#"
import ctypes, sys, time
from ctypes import POINTER, byref, c_char_p, c_int, c_long, c_uint, c_ulong, c_void_p
x = ctypes.CDLL("libX11.so.6")
t = ctypes.CDLL("libXtst.so.6")
x.XOpenDisplay.restype = c_void_p
x.XOpenDisplay.argtypes = [c_char_p]
x.XDefaultRootWindow.restype = c_ulong
x.XDefaultRootWindow.argtypes = [c_void_p]
x.XQueryTree.argtypes = [c_void_p, c_ulong, POINTER(c_ulong), POINTER(c_ulong),
                         POINTER(POINTER(c_ulong)), POINTER(c_uint)]
class Hint(ctypes.Structure):
    _fields_ = [("name", c_char_p), ("group", c_char_p)]

class Attributes(ctypes.Structure):
    _fields_ = [(n, c_int) for n in ("x", "y", "width", "height", "border", "depth")] + [
        ("visual", c_void_p), ("root", c_ulong), ("kind", c_int), ("bit_gravity", c_int),
        ("win_gravity", c_int), ("backing_store", c_int), ("backing_planes", c_ulong),
        ("backing_pixel", c_ulong), ("save_under", c_int), ("colormap", c_ulong),
        ("map_installed", c_int), ("map_state", c_int), ("all_events", c_long),
        ("your_events", c_long), ("not_propagated", c_long), ("override", c_int),
        ("screen", c_void_p)]

x.XGetClassHint.argtypes = [c_void_p, c_ulong, POINTER(Hint)]
x.XGetWindowAttributes.argtypes = [c_void_p, c_ulong, POINTER(Attributes)]
x.XSetInputFocus.argtypes = [c_void_p, c_ulong, c_int, c_ulong]
x.XKeysymToKeycode.restype = ctypes.c_ubyte
x.XKeysymToKeycode.argtypes = [c_void_p, c_ulong]
x.XSync.argtypes = [c_void_p, c_int]
t.XTestFakeKeyEvent.argtypes = [c_void_p, c_uint, c_int, c_ulong]
display = x.XOpenDisplay(None)
root = x.XDefaultRootWindow(display)

def window():
    top, parent, kids, count = c_ulong(), c_ulong(), POINTER(c_ulong)(), c_uint()
    x.XQueryTree(display, root, byref(top), byref(parent), byref(kids), byref(count))
    for i in range(count.value):
        hint, seen = Hint(), Attributes()
        if not x.XGetClassHint(display, kids[i], byref(hint)):
            continue
        x.XGetWindowAttributes(display, kids[i], byref(seen))
        # 2 is viewable: only such a window can be given the keyboard.
        if (hint.name or b"").lower() == b"zenity" and seen.map_state == 2:
            return kids[i]

for _ in range(100):
    found = window()
    if found:
        break
    time.sleep(0.1)
else:
    sys.exit("no zenity window")
time.sleep(2)
x.XSetInputFocus(display, found, 2, 0)
enter = x.XKeysymToKeycode(display, 0xff0d)
t.XTestFakeKeyEvent(display, enter, 1, 0)
t.XTestFakeKeyEvent(display, enter, 0, 0)
x.XSync(display, 0)
"#;

#[test]
#[ignore = "needs the zenity package, which the CI job does not install"]
fn screen_return_on_a_zenity_window_is_no_yes() {
    if std::env::var_os("BRAIN_SCREEN_DESKTOP").is_none_or(|desktop| desktop != "x11") {
        return;
    }
    for ask in [
        Ask::Confirm {
            title: "Join a team",
            text: "Join?",
            yes: "Join",
        },
        Ask::Show {
            title: "Your code",
            text: "orbit lamp",
            done: "Done",
        },
    ] {
        let mut window = zenity_window(&ask);
        // The sixth argument is the seconds the window stays open.
        window.args[5] = "30".to_string();
        let opened = Instant::now();
        let mut child = Command::new(&window.program)
            .args(&window.args)
            .env("GDK_BACKEND", "x11")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&window.stdin)
            .unwrap();
        let pressed = Command::new("python3")
            .args(["-I", "-c", PRESS_RETURN])
            .status()
            .unwrap();
        let status = child.wait().unwrap();
        assert!(pressed.success(), "Return was not pressed: {pressed}");
        assert_eq!(status.code(), Some(3), "Return is Not now");
        // Ended by the Return, not by giving up, or nothing was learned about the key.
        assert!(
            opened.elapsed() < Duration::from_secs(25),
            "Return did not close the window"
        );
    }
}
