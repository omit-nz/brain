//! The Wayland backend: the window in front from the accessibility tree and the desktop id its
//! process was started under, idle from GNOME's idle monitor or logind. On the headless GNOME
//! session CI starts (`BRAIN_SCREEN_DESKTOP=wayland`), each is read from the real desktop too.

use std::fs;
use std::path::Path;
use std::process::{Child, Command};
use std::thread;
use std::time::{Duration, Instant};

use brain_platform::clock::{Clock, SystemClock};
use brain_platform::screen::linux::{
    Atspi, Backend, Front, LinuxProbe, Logind, Node, Role, State, Unavailable, WALK, Wayland,
};
use brain_platform::screen::{Frontmost, Privacy, Probe};
use zbus::blocking::Connection;

use super::screen_linux::{Session1, URL, fake_logind, fake_tree, login_page, one_peer};

/// GNOME's idle monitor, as a test sets it.
struct Mutter(u64);

#[zbus::interface(name = "org.gnome.Mutter.IdleMonitor")]
impl Mutter {
    fn get_idletime(&self) -> u64 {
        self.0
    }
}

/// A session bus with GNOME's idle monitor on it when `idle_ms` is set, and nothing when not.
fn fake_mutter(idle_ms: Option<u64>) -> Connection {
    one_peer(move |b| match idle_ms {
        Some(ms) => b
            .serve_at("/org/gnome/Mutter/IdleMonitor/Core", Mutter(ms))
            .unwrap(),
        None => b,
    })
}

/// A `/proc` holding one process, 41, with this cgroup and command name.
fn procs(cgroup: &str, comm: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let pid = dir.path().join("41");
    fs::create_dir(&pid).unwrap();
    fs::write(pid.join("cgroup"), cgroup).unwrap();
    fs::write(pid.join("comm"), comm).unwrap();
    dir
}

/// The window in front of a Wayland backend over the fake browser of `login_page`, whose
/// process runs under `cgroup` as `comm`.
fn front_under(cgroup: &str, comm: &str) -> Option<Front> {
    let (tree, _) = fake_tree(login_page(Role::PasswordText), Duration::ZERO);
    let dir = procs(cgroup, comm);
    Wayland::new(tree, None, None, dir.path().into()).front()
}

const SLICE: &str = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/";

/// Whether this test runs on the headless GNOME session CI starts.
fn on_gnome() -> bool {
    std::env::var_os("BRAIN_SCREEN_DESKTOP").is_some_and(|d| d == "wayland")
}

#[test]
fn the_active_wayland_window_is_read() {
    let (tree, _) = fake_tree(login_page(Role::PasswordText), Duration::ZERO);
    let dir = procs(
        &format!("{SLICE}app-gnome-org.mozilla.firefox-4242.scope\n"),
        "firefox-bin\n",
    );
    let wayland = Wayland::new(tree.clone(), None, None, dir.path().into());
    let mut probe = LinuxProbe::new(Box::new(wayland), Some(tree), None);
    let front = probe.frontmost().expect("the active window's app");
    assert_eq!(
        front,
        Frontmost {
            bundle_id: "org.mozilla.firefox".into(),
            name: "Browser".into(),
            pid: 41,
        }
    );
    assert_eq!(probe.window_title(&front).as_deref(), Some("Log in"));
    assert!(probe.window_id(&front).is_some());
    // The rest of the window is read from the tree as on any Linux desktop.
    assert!(probe.password_present(&front));
    assert!(probe.web_area(&front));
    assert_eq!(probe.browser_url(&front).as_deref(), Some(URL));
    assert_eq!(probe.privacy(&front), Privacy::Unknown);

    // The desktop id of each way a desktop names an app's unit; a dash in it is escaped.
    for (unit, id) in [
        ("app-gnome-google\\x2dchrome-77.scope", "google-chrome"),
        (
            "app-flatpak-org.chromium.Chromium-9.scope",
            "org.chromium.Chromium",
        ),
        ("app-code-12.scope", "code"),
        (
            "app-gnome-org.gnome.TextEditor@3f2a.service",
            "org.gnome.TextEditor",
        ),
        ("app-firefox.service", "firefox"),
    ] {
        let front = front_under(&format!("{SLICE}{unit}\n"), "other\n").unwrap();
        assert_eq!(front.app.bundle_id, id, "{unit}");
    }
    // An app no desktop started, as one run from a terminal, is named by its command.
    let outside = "0::/user.slice/user-1000.slice/session-2.scope\n";
    let front = front_under(outside, "zenity\n").unwrap();
    assert_eq!(front.app.bundle_id, "zenity");
    // A process whose files cannot be read has no app to name, so its window is gated.
    assert_eq!(front_under("", ""), None);
    // Nor one whose cgroup cannot be read: its command is no stand in for the desktop id the
    // catalogue would gate it by.
    let dir = procs(
        &format!("{SLICE}app-gnome-org.mozilla.firefox-4242.scope\n"),
        "zenity\n",
    );
    fs::remove_file(dir.path().join("41").join("cgroup")).unwrap();
    let (tree, _) = fake_tree(login_page(Role::PasswordText), Duration::ZERO);
    assert_eq!(
        Wayland::new(tree, None, None, dir.path().into()).front(),
        None
    );
    // No accessibility tree to read, no window in front.
    let (tree, _) = fake_tree(vec![], Duration::ZERO);
    let mut empty = Wayland::new(tree, None, None, dir.path().into());
    assert_eq!(empty.front(), None);

    if on_gnome() {
        real_windows();
    }
}

/// A process this test started, stopped when the test ends however it ends.
struct Started(Child);

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A keyboard on the headless seat. A toolkit takes a window as active only once the seat's
/// keyboard is in it, and a headless seat has no keyboard until Mutter's remote desktop adds
/// one at its first key. The session lasts as long as the returned connection.
fn seat_keyboard(session: &Connection) -> Connection {
    let bus = Connection::session().unwrap();
    let service = Some("org.gnome.Mutter.RemoteDesktop");
    let path: zbus::zvariant::OwnedObjectPath = bus
        .call_method(
            service,
            "/org/gnome/Mutter/RemoteDesktop",
            Some("org.gnome.Mutter.RemoteDesktop"),
            "CreateSession",
            &(),
        )
        .unwrap()
        .body()
        .deserialize()
        .unwrap();
    let call = |method: &str, body: &(u32, bool)| {
        let at = Some("org.gnome.Mutter.RemoteDesktop.Session");
        bus.call_method(service, path.as_str(), at, method, body)
    };
    bus.call_method(
        service,
        path.as_str(),
        Some("org.gnome.Mutter.RemoteDesktop.Session"),
        "Start",
        &(),
    )
    .unwrap();
    // Shift, pressed and let go: it types nothing.
    call("NotifyKeyboardKeysym", &(0xffe1, true)).unwrap();
    call("NotifyKeyboardKeysym", &(0xffe1, false)).unwrap();
    // GNOME starts in its overview, where no window is active.
    let properties = Some("org.freedesktop.DBus.Properties");
    let hide = (
        "org.gnome.Shell",
        "OverviewActive",
        zbus::zvariant::Value::from(false),
    );
    session
        .call_method(
            Some("org.gnome.Shell"),
            "/org/gnome/Shell",
            properties,
            "Set",
            &hide,
        )
        .unwrap();
    bus
}

/// A GTK 4 window titled by its first argument, holding a password field when its second is
/// `password` and a plain one otherwise. A plain window, since GTK 4 marks no dialog active.
const WINDOW: &str = r#"
imports.gi.versions.Gtk = "4.0";
const { Gtk, GLib } = imports.gi;
Gtk.init();
const window = new Gtk.Window({ title: ARGV[0] });
window.set_child(ARGV[1] === "password" ? new Gtk.PasswordEntry() : new Gtk.Entry());
window.present();
GLib.MainLoop.new(null, false).run();
"#;

/// A window titled `title`, with a field of `kind`, and what the backend reads in front once
/// it is the active one.
fn window(backend: &mut Wayland, title: &str, kind: &str) -> (Started, Front) {
    let child = Command::new("gjs")
        .args(["-c", WINDOW, title, kind])
        .spawn()
        .expect("gjs, which CI installs");
    let child = Started(child);
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(front) = backend.front()
            && front.title.as_deref() == Some(title)
        {
            return (child, front);
        }
        assert!(
            Instant::now() < until,
            "{title} never became the active window"
        );
        thread::sleep(Duration::from_millis(200));
    }
}

/// On the headless GNOME session: a real window's app, title, role, states and children are
/// read, and a password field in it is found.
fn real_windows() {
    let session = Connection::session().unwrap();
    let _keyboard = seat_keyboard(&session);
    let tree = Atspi::on_session(&session).unwrap();
    let mut backend = Wayland::open(tree.clone(), &session, None).unwrap();

    let (child, front) = window(&mut backend, "Unlock the vault", "password");
    assert_eq!(front.app.bundle_id, "gjs");
    assert_eq!(u32::try_from(front.app.pid).ok(), Some(child.0.id()));
    let found = tree
        .window_of(front.app.pid, Instant::now() + WALK)
        .expect("the window");
    let node = found.node();
    assert_eq!(node.role(), Some(Role::Frame));
    assert!(node.states().unwrap().contains(State::Active));
    assert!(!node.children().unwrap().is_empty());
    assert!(tree.password_present(&found));
    assert!(!tree.web_area(&found));
    drop(child);

    let (_child, front) = window(&mut backend, "Name the note", "plain");
    let mut probe = LinuxProbe::new(Box::new(backend), Some(tree), None);
    let app = probe.frontmost().unwrap();
    assert_eq!(app, front.app);
    assert_eq!(probe.window_title(&app).as_deref(), Some("Name the note"));
    assert!(!probe.password_present(&app));
    assert!(!probe.web_area(&app));
}

#[test]
fn wayland_idle_is_read() {
    let tree = || Atspi::on(&fake_mutter(None));
    let nowhere = Path::new("/nonexistent").to_path_buf();
    let gnome = Wayland::new(
        tree(),
        Some(fake_mutter(Some(90_500))),
        None,
        nowhere.clone(),
    );
    assert_eq!(gnome.idle_secs(), Some(90));

    // Where GNOME's idle monitor is absent, logind's hint: idle for 90 seconds.
    let now = SystemClock.now().as_microsecond();
    let since = u64::try_from(now).unwrap() - 90_000_000;
    let idle = Session1 {
        locked: false,
        idle: true,
        idle_since: since,
    };
    let logind = Logind::on(&fake_logind(Some(idle)));
    let elsewhere = Wayland::new(
        tree(),
        Some(fake_mutter(None)),
        Some(logind.clone()),
        nowhere.clone(),
    );
    let secs = elsewhere.idle_secs().unwrap();
    assert!((90..95).contains(&secs), "{secs}");
    // GNOME's monitor counts every input, so it is asked first.
    let both = Wayland::new(
        tree(),
        Some(fake_mutter(Some(2_000))),
        Some(logind),
        nowhere,
    );
    assert_eq!(both.idle_secs(), Some(2));
    let mut probe = LinuxProbe::new(Box::new(both), None, None);
    assert_eq!(probe.idle_secs(), 2);
    assert_eq!(probe.frontmost(), None);

    if on_gnome() {
        let session = Connection::session().unwrap();
        let tree = Atspi::on_session(&session).unwrap();
        let backend = Wayland::open(tree, &session, None).unwrap();
        let secs = backend.idle_secs().expect("Mutter's idle monitor");
        assert!(secs < 3600, "{secs}");
    }
}

#[test]
fn no_idle_signal_keeps_capture_off() {
    let silent = fake_mutter(None);
    let tree = Atspi::on(&silent);
    let quiet = Logind::on(&fake_logind(None));
    let opened = Wayland::open(tree.clone(), &silent, Some(quiet.clone()));
    assert_eq!(opened.err(), Some(Unavailable::NoIdleSignal));
    assert_eq!(
        Wayland::open(tree.clone(), &silent, None).err(),
        Some(Unavailable::NoIdleSignal)
    );
    assert!(Unavailable::NoIdleSignal.to_string().contains("idle"));

    // A backend that lost its idle signal after it opened reads as idle for ever.
    let lost = Wayland::new(tree, Some(silent), Some(quiet), "/nonexistent".into());
    assert_eq!(lost.idle_secs(), None);
    let probe = LinuxProbe::new(Box::new(lost), None, None);
    assert_eq!(probe.idle_secs(), u64::MAX);
}
