//! The macOS probe over a fake of the calls it makes to macOS, and AppleScript through a stub.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use brain_platform::screen::mac::{
    Embedded, Mac, MacProbe, Osascript, Unavailable, Unread, document_path,
};
use brain_platform::screen::{Frontmost, Privacy, Probe};

/// One element of a made-up accessibility tree: its attributes, its children by index, and
/// whether reading it, only its subrole, or only its children, fails.
#[derive(Clone, Default)]
struct Node {
    attrs: Vec<(&'static str, String)>,
    children: Vec<usize>,
    unreadable: bool,
    subrole_unreadable: bool,
    children_unreadable: bool,
}

fn node(attrs: &[(&'static str, &str)], children: &[usize]) -> Node {
    Node {
        attrs: attrs.iter().map(|(k, v)| (*k, v.to_string())).collect(),
        children: children.to_vec(),
        ..Node::default()
    }
}

struct FakeMac {
    /// Shared, so a test can take the grant back from a probe it has handed the fake to.
    trusted: Arc<AtomicBool>,
    front: Option<Frontmost>,
    secure: bool,
    idle: Option<u64>,
    locked: Option<bool>,
    /// The focused window is the node `focused` names, when there are nodes. Shared, so a
    /// test can move the focus while a probe holds the fake.
    nodes: Vec<Node>,
    focused: Arc<AtomicUsize>,
    /// The web engine the app's bundle carries.
    web: Result<Option<Embedded>, Unread>,
    /// How many times the app was asked to build its tree.
    asks: Arc<AtomicUsize>,
    /// How many asks the app takes to build its tree; until then its window has no children.
    builds_on: usize,
    /// How long reading the window's own children takes, to run a walk past its deadline.
    slow: Duration,
    /// The elements whose children were read, in order.
    read: Arc<Mutex<Vec<usize>>>,
    /// The attributes read, by element, in order.
    attributes: Arc<Mutex<Vec<(usize, String)>>>,
}

impl Default for FakeMac {
    fn default() -> Self {
        FakeMac {
            trusted: Arc::new(AtomicBool::new(true)),
            front: Some(app("com.example.Writer")),
            secure: false,
            idle: Some(0),
            locked: Some(false),
            nodes: Vec::new(),
            focused: Arc::new(AtomicUsize::new(0)),
            web: Ok(None),
            asks: Arc::new(AtomicUsize::new(0)),
            builds_on: 0,
            slow: Duration::ZERO,
            read: Arc::default(),
            attributes: Arc::default(),
        }
    }
}

impl Mac for FakeMac {
    type Element = usize;

    fn trusted(&self) -> bool {
        self.trusted.load(Ordering::SeqCst)
    }
    fn frontmost(&self) -> Option<Frontmost> {
        self.front.clone()
    }
    fn secure_input(&self) -> bool {
        self.secure
    }
    fn idle_secs(&self) -> Option<u64> {
        self.idle
    }
    fn locked(&self) -> Option<bool> {
        self.locked
    }
    fn focused_window(&self, _pid: i32) -> Option<usize> {
        (!self.nodes.is_empty()).then(|| self.focused.load(Ordering::SeqCst))
    }
    fn embedded_web(&self, _pid: i32) -> Result<Option<Embedded>, Unread> {
        self.web
    }
    fn ask_for_tree(&self, _pid: i32) {
        self.asks.fetch_add(1, Ordering::SeqCst);
    }
    fn attribute(&self, e: &usize, name: &str) -> Result<Option<String>, Unread> {
        self.attributes.lock().unwrap().push((*e, name.into()));
        let n = &self.nodes[*e];
        if n.unreadable || (n.subrole_unreadable && name == "AXSubrole") {
            return Err(Unread);
        }
        Ok(n.attrs
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.clone()))
    }
    fn children(&self, e: &usize) -> Result<Vec<usize>, Unread> {
        if *e == 0 {
            std::thread::sleep(self.slow);
        }
        self.read.lock().unwrap().push(*e);
        if *e == 0 && self.asks.load(Ordering::SeqCst) < self.builds_on {
            return Ok(Vec::new());
        }
        let n = &self.nodes[*e];
        if n.unreadable || n.children_unreadable {
            return Err(Unread);
        }
        Ok(n.children.clone())
    }
}

fn app(bundle_id: &str) -> Frontmost {
    Frontmost {
        bundle_id: bundle_id.into(),
        name: "An App".into(),
        pid: 501,
    }
}

/// An `osascript` that is never there, for a probe whose test reads no address.
fn no_script() -> Osascript {
    Osascript::at(PathBuf::from("/nonexistent/osascript"))
}

fn probe(mac: FakeMac) -> MacProbe<FakeMac> {
    MacProbe::with(mac, no_script()).unwrap()
}

/// A shell script at `dir/name` that runs `body`.
fn stub(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn an_ax_secure_text_field_is_password_present() {
    let window = |field: Node| FakeMac {
        nodes: vec![
            node(&[("AXRole", "AXWindow")], &[1]),
            node(&[("AXRole", "AXGroup")], &[2, 3]),
            node(&[("AXRole", "AXStaticText")], &[]),
            field,
        ],
        ..FakeMac::default()
    };
    let a = app("com.example.Writer");
    let secure = node(
        &[
            ("AXRole", "AXTextField"),
            ("AXSubrole", "AXSecureTextField"),
        ],
        &[],
    );
    assert!(probe(window(secure)).password_present(&a));

    let plain = node(&[("AXRole", "AXTextField")], &[]);
    assert!(!probe(window(plain)).password_present(&a));

    // A node that cannot be read might be the field: the window counts as holding one.
    let unreadable = Node {
        unreadable: true,
        ..Node::default()
    };
    assert!(probe(window(unreadable)).password_present(&a));

    // No window to walk is not known to be free of one either.
    assert!(probe(FakeMac::default()).password_present(&a));
}

#[test]
fn secure_input_gates() {
    let on = FakeMac {
        secure: true,
        ..FakeMac::default()
    };
    assert!(probe(on).secure_input());
    assert!(!probe(FakeMac::default()).secure_input());
}

#[test]
fn ax_document_is_read() {
    let mac = FakeMac {
        nodes: vec![node(
            &[
                ("AXRole", "AXWindow"),
                ("AXTitle", "a b.md"),
                ("AXDocument", "file:///Users/someone/notes/a%20b.md"),
            ],
            &[],
        )],
        ..FakeMac::default()
    };
    let a = app("com.example.Writer");
    let mut p = probe(mac);
    assert_eq!(
        p.document(&a),
        Some(PathBuf::from("/Users/someone/notes/a b.md"))
    );
    assert_eq!(p.window_title(&a).as_deref(), Some("a b.md"));
    assert!(p.window_id(&a).is_some());

    assert_eq!(
        document_path("file://localhost/tmp/x%2Fy.txt"),
        Some(PathBuf::from("/tmp/x%2Fy.txt"))
    );
    assert_eq!(
        document_path("file:///tmp/caf%C3%A9.md"),
        Some("/tmp/café.md".into())
    );
    for not_a_file in [
        "https://example.com/a",
        "file://server/share/a",
        "",
        "file:///a%2",
    ] {
        assert_eq!(document_path(not_a_file), None, "{not_a_file}");
    }
    // A window that names no file has none.
    assert_eq!(probe(FakeMac::default()).document(&a), None);
}

#[test]
fn lock_and_idle_are_read() {
    let read = |idle, locked| {
        let p = probe(FakeMac {
            idle,
            locked,
            ..FakeMac::default()
        });
        (p.idle_secs(), p.screen_locked())
    };
    assert_eq!(read(Some(42), Some(false)), (42, false));
    assert_eq!(read(Some(0), Some(true)), (0, true));
    // What cannot be read counts as idle and locked, so nothing is read.
    assert_eq!(read(None, None), (u64::MAX, true));
}

#[test]
fn no_accessibility_grant_keeps_capture_off() {
    let untrusted = FakeMac::default();
    untrusted.trusted.store(false, Ordering::SeqCst);
    let refused = MacProbe::with(untrusted, no_script()).err();
    assert_eq!(refused, Some(Unavailable::NoAccessibility));
    assert!(
        Unavailable::NoAccessibility
            .to_string()
            .contains("Accessibility")
    );

    // A grant taken back while brain runs: no app is in front, so nothing is read.
    let mac = FakeMac::default();
    let grant = mac.trusted.clone();
    let mut p = probe(mac);
    assert!(p.frontmost().is_some());
    grant.store(false, Ordering::SeqCst);
    assert_eq!(p.frontmost(), None);
}

#[test]
fn a_web_area_and_its_address_are_read_from_the_tree() {
    let safari = app("com.apple.Safari");
    let mac = FakeMac {
        front: Some(safari.clone()),
        nodes: vec![
            node(&[("AXRole", "AXWindow")], &[1]),
            node(&[("AXRole", "AXGroup")], &[2]),
            node(
                &[("AXRole", "AXWebArea"), ("AXURL", "https://example.org/x")],
                &[],
            ),
        ],
        ..FakeMac::default()
    };
    let mut p = probe(mac);
    assert!(p.web_area(&safari));
    assert_eq!(
        p.browser_url(&safari).as_deref(),
        Some("https://example.org/x")
    );

    // A web area whose address is no address names none.
    let mac = FakeMac {
        front: Some(safari.clone()),
        nodes: vec![
            node(&[("AXRole", "AXWindow")], &[1]),
            node(&[("AXRole", "AXWebArea"), ("AXURL", "missing value")], &[]),
        ],
        ..FakeMac::default()
    };
    assert_eq!(probe(mac).browser_url(&safari), None);

    let mac = FakeMac {
        nodes: vec![node(&[("AXRole", "AXWindow")], &[])],
        ..FakeMac::default()
    };
    assert!(!probe(mac).web_area(&app("com.example.Writer")));
}

/// A window of `n` plain elements, each the child of the one before, with `last` at the end.
fn chain(n: usize, last: Node) -> Vec<Node> {
    let mut nodes: Vec<Node> = (0..n)
        .map(|i| node(&[("AXRole", "AXGroup")], &[i + 1]))
        .collect();
    nodes.push(last);
    nodes
}

#[test]
fn a_walk_past_its_budget_reads_present() {
    let a = app("com.example.Writer");
    let plain = node(&[("AXRole", "AXStaticText")], &[]);
    let secure = node(
        &[
            ("AXRole", "AXTextField"),
            ("AXSubrole", "AXSecureTextField"),
        ],
        &[],
    );
    // Past the budget of 2,000 elements the rest of the window is not known to be free of a
    // password field, whatever it holds.
    for last in [plain.clone(), secure] {
        let mac = FakeMac {
            nodes: chain(2_100, last),
            ..FakeMac::default()
        };
        assert!(probe(mac).password_present(&a));
    }
    // A window inside the budget is read to its end.
    let mac = FakeMac {
        nodes: chain(100, plain.clone()),
        ..FakeMac::default()
    };
    assert!(!probe(mac).password_present(&a));
    // At the edge: exactly 2,000 elements are all read, and one more is past the budget.
    // `chain(n, _)` holds n + 1 elements.
    for (elements, present) in [(2_000, false), (2_001, true)] {
        let mac = FakeMac {
            nodes: chain(elements - 1, plain.clone()),
            ..FakeMac::default()
        };
        assert_eq!(probe(mac).password_present(&a), present, "{elements}");
    }
}

#[test]
fn a_walk_past_its_deadline_reads_present() {
    let a = app("com.example.Writer");
    let tree = || {
        vec![
            node(&[("AXRole", "AXWindow")], &[1]),
            node(&[("AXRole", "AXStaticText")], &[]),
        ]
    };
    // The window's first read outlasts the walk's 1.5 s, so no element after it is read.
    let slow = FakeMac {
        nodes: tree(),
        slow: Duration::from_millis(1_700),
        ..FakeMac::default()
    };
    assert!(probe(slow).password_present(&a));
    let quick = FakeMac {
        nodes: tree(),
        ..FakeMac::default()
    };
    assert!(!probe(quick).password_present(&a));
}

#[test]
fn an_unreadable_child_reads_present() {
    let a = app("com.example.Writer");
    // The window reads; one element in it says its role, then cannot give its children.
    let mac = FakeMac {
        nodes: vec![
            node(&[("AXRole", "AXWindow")], &[1, 2]),
            Node {
                children_unreadable: true,
                ..node(&[("AXRole", "AXGroup")], &[])
            },
            node(&[("AXRole", "AXStaticText")], &[]),
        ],
        ..FakeMac::default()
    };
    let mut p = probe(mac);
    assert!(p.password_present(&a));
    assert!(p.web_area(&a));
}

#[test]
fn an_unreadable_subrole_reads_present() {
    let a = app("com.example.Writer");
    // A text field whose subrole, which would say whether it is a password field, cannot be
    // read.
    let mac = FakeMac {
        nodes: vec![
            node(&[("AXRole", "AXWindow")], &[1]),
            Node {
                subrole_unreadable: true,
                ..node(&[("AXRole", "AXTextField")], &[])
            },
        ],
        ..FakeMac::default()
    };
    let mut p = probe(mac);
    assert!(p.password_present(&a));
    assert!(p.web_area(&a));
}

#[test]
fn a_window_that_changes_gets_a_new_id_and_is_not_read() {
    let a = app("com.example.Writer");
    let mac = FakeMac {
        nodes: vec![
            node(&[("AXRole", "AXWindow"), ("AXTitle", "first")], &[]),
            node(&[("AXRole", "AXWindow"), ("AXTitle", "second")], &[]),
        ],
        ..FakeMac::default()
    };
    let focus = mac.focused.clone();
    let mut p = probe(mac);
    let first = p.window_id(&a);
    assert!(first.is_some());
    assert_eq!(p.window_id(&a), first, "one window keeps its id");
    assert_eq!(p.window_title(&a).as_deref(), Some("first"));

    // Another window of the same app takes the focus mid-sample, as a panel does: the window
    // the sample named is not the one read, so nothing is read of it.
    focus.store(1, Ordering::SeqCst);
    assert_eq!(p.window_title(&a), None);
    assert_eq!(p.document(&a), None);
    assert!(p.password_present(&a));
    let second = p.window_id(&a);
    assert!(second.is_some());
    assert_ne!(second, first);
    assert_eq!(p.window_title(&a).as_deref(), Some("second"));
}

#[test]
fn an_element_whose_role_matches_has_no_subrole_read() {
    let a = app("com.example.Writer");
    let mac = FakeMac {
        nodes: vec![
            node(&[("AXRole", "AXWindow")], &[1]),
            node(&[("AXRole", "AXWebArea")], &[]),
        ],
        ..FakeMac::default()
    };
    let attributes = mac.attributes.clone();
    let mut p = probe(mac);
    assert!(p.web_area(&a));
    let read = attributes.lock().unwrap().clone();
    assert!(read.contains(&(1, "AXRole".into())), "{read:?}");
    assert!(!read.contains(&(1, "AXSubrole".into())), "{read:?}");
}

mod applescript;
mod web_host;
