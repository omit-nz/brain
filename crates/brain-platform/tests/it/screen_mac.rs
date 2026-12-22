//! The macOS probe over a fake of the calls it makes to macOS, and AppleScript through a stub.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use brain_platform::screen::mac::{
    Embedded, Mac, MacProbe, Osascript, Unavailable, Unread, document_path,
};
use brain_platform::screen::{Frontmost, Privacy, Probe};

/// One element of a made-up accessibility tree: its attributes, its children by index, and
/// whether reading it, or only its children, fails.
#[derive(Clone, Default)]
struct Node {
    attrs: Vec<(&'static str, String)>,
    children: Vec<usize>,
    unreadable: bool,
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
    web: Option<Embedded>,
    /// How many times the app was asked to build its tree.
    asks: Arc<AtomicUsize>,
    /// How long reading the window's own children takes, to run a walk past its deadline.
    slow: Duration,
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
            web: None,
            asks: Arc::new(AtomicUsize::new(0)),
            slow: Duration::ZERO,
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
    fn embedded_web(&self, _pid: i32) -> Option<Embedded> {
        self.web
    }
    fn ask_for_tree(&self, _pid: i32) {
        self.asks.fetch_add(1, Ordering::SeqCst);
    }
    fn attribute(&self, e: &usize, name: &str) -> Result<Option<String>, Unread> {
        let n = &self.nodes[*e];
        if n.unreadable {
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
fn a_chrome_family_address_comes_from_applescript() {
    let dir = tempfile::tempdir().unwrap();
    let args = dir.path().join("args");
    let script = stub(
        dir.path(),
        "osascript",
        &format!(
            "printf '%s\\n' \"$@\" >> '{}'\necho 'https://example.com/a/page'",
            args.display()
        ),
    );
    let chrome = app("com.google.Chrome");
    let mac = FakeMac {
        front: Some(chrome.clone()),
        ..FakeMac::default()
    };
    let mut p = MacProbe::with(mac, Osascript::at(script.clone())).unwrap();
    assert_eq!(
        p.browser_url(&chrome).as_deref(),
        Some("https://example.com/a/page")
    );
    let said = fs::read_to_string(&args).unwrap();
    assert!(
        said.contains("tell application id \"com.google.Chrome\""),
        "{said}"
    );
    assert!(said.contains("URL of active tab of front window"), "{said}");
    // A browser that has just quit is not started again to be asked.
    assert!(
        said.contains("if application id \"com.google.Chrome\" is running then"),
        "{said}"
    );

    // In a debug build the probe runs the stub `BRAIN_OSASCRIPT` names. That a release build
    // ignores it is not run here, since CI tests debug builds: the source scan
    // `new_tool_stubs_are_debug_only` (Task 2a, not on main yet) is to pin it.
    let named = Osascript::from_var(|name| {
        (name == "BRAIN_OSASCRIPT").then(|| script.clone().into_os_string())
    });
    let mac = FakeMac {
        front: Some(chrome.clone()),
        ..FakeMac::default()
    };
    let mut p = MacProbe::with(mac, named).unwrap();
    assert_eq!(
        p.browser_url(&chrome).as_deref(),
        Some("https://example.com/a/page")
    );

    // An address AppleScript cannot give, as when Automation is not allowed, gates the window.
    let refused = stub(dir.path(), "refused", "echo 'not allowed' >&2\nexit 1");
    let mac = FakeMac {
        front: Some(chrome.clone()),
        ..FakeMac::default()
    };
    let mut p = MacProbe::with(mac, Osascript::at(refused)).unwrap();
    assert_eq!(p.browser_url(&chrome), None);

    // AppleScript says `missing value` for a tab with no page: no address, so the window gates.
    let missing = stub(dir.path(), "missing", "echo 'missing value'");
    let mac = FakeMac {
        front: Some(chrome.clone()),
        ..FakeMac::default()
    };
    let mut p = MacProbe::with(mac, Osascript::at(missing)).unwrap();
    assert_eq!(p.browser_url(&chrome), None);

    // Only Chromium browsers are asked; an app that is no browser has no address.
    let writer = app("com.example.Writer");
    let mut p = MacProbe::with(FakeMac::default(), Osascript::at(script)).unwrap();
    assert_eq!(p.browser_url(&writer), None);
}

#[test]
fn a_chrome_family_window_says_whether_it_is_private() {
    let dir = tempfile::tempdir().unwrap();
    let chrome = app("com.google.Chrome");
    for (said, want) in [
        ("incognito", Privacy::Private),
        ("normal", Privacy::Normal),
        ("", Privacy::Unknown),
    ] {
        let script = stub(
            dir.path(),
            &format!("mode-{said}"),
            &format!("echo '{said}'"),
        );
        let mut p = MacProbe::with(FakeMac::default(), Osascript::at(script)).unwrap();
        assert_eq!(p.privacy(&chrome), want, "{said}");
    }
    // A browser with no known signal cannot be told; an app that is none is normal.
    let mut p = probe(FakeMac::default());
    assert_eq!(p.privacy(&app("com.apple.Safari")), Privacy::Unknown);
    assert_eq!(p.privacy(&app("com.example.Writer")), Privacy::Normal);
}

#[test]
fn a_hung_applescript_is_killed_and_gates() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("child");
    // A stub that never answers, with a child of its own that must die with it.
    let script = stub(
        dir.path(),
        "osascript",
        &format!("sleep 60 &\necho $! > '{}'\nwait", pid_file.display()),
    );
    let chrome = app("com.google.Chrome");
    let mac = FakeMac {
        front: Some(chrome.clone()),
        ..FakeMac::default()
    };
    let mut p = MacProbe::with(mac, Osascript::at(script)).unwrap();
    let started = Instant::now();
    assert_eq!(p.browser_url(&chrome), None);
    let took = started.elapsed();
    assert!(took >= Duration::from_secs(2), "{took:?}");
    assert!(took < Duration::from_secs(5), "{took:?}");

    let child = fs::read_to_string(&pid_file).unwrap();
    let alive = || {
        std::process::Command::new("kill")
            .args(["-0", child.trim()])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success()
    };
    let until = Instant::now() + Duration::from_secs(2);
    while alive() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!alive(), "the stub's child outlived it");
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
fn a_web_host_whose_tree_is_not_built_reads_present() {
    // Chromium builds a window's tree only once something asks for it, so a window and an
    // empty group may be all there is at first.
    let chrome = app("com.google.Chrome");
    let mac = FakeMac {
        front: Some(chrome.clone()),
        nodes: vec![
            node(&[("AXRole", "AXWindow")], &[1]),
            node(&[("AXRole", "AXGroup")], &[]),
        ],
        ..FakeMac::default()
    };
    let mut p = probe(mac);
    assert!(p.password_present(&chrome));
    assert!(p.web_area(&chrome));
}

#[test]
fn a_web_host_is_read_once_its_tree_shows_web_content_on_a_later_sample() {
    let built = || {
        vec![
            node(&[("AXRole", "AXWindow")], &[1]),
            node(&[("AXRole", "AXWebArea")], &[2]),
            node(&[("AXRole", "AXStaticText")], &[]),
        ]
    };
    for (bundle, web) in [
        ("com.google.Chrome", None),
        ("com.example.Chat", Some(Embedded::Electron)),
        ("com.example.Shop", Some(Embedded::Chromium)),
    ] {
        let a = app(bundle);
        let mac = FakeMac {
            front: Some(a.clone()),
            nodes: built(),
            web,
            ..FakeMac::default()
        };
        let asks = mac.asks.clone();
        let mut p = probe(mac);
        assert!(!p.screen_locked());
        assert!(p.web_area(&a), "{bundle}");
        assert!(p.password_present(&a), "{bundle}: the first sample");
        assert!(p.password_present(&a), "{bundle}: the same sample");
        // Only Electron is asked to build its tree, once; Chrome is never asked.
        let electron = usize::from(web == Some(Embedded::Electron));
        assert_eq!(asks.load(Ordering::SeqCst), electron, "{bundle}");
        assert!(!p.screen_locked());
        assert!(!p.password_present(&a), "{bundle}: a later sample");
        assert_eq!(
            asks.load(Ordering::SeqCst),
            electron,
            "{bundle}: asked once"
        );
    }

    // A web host whose tree shows no web content stays gated on every sample.
    let chrome = app("com.google.Chrome");
    let mac = FakeMac {
        front: Some(chrome.clone()),
        nodes: vec![
            node(&[("AXRole", "AXWindow")], &[1]),
            node(&[("AXRole", "AXGroup")], &[]),
        ],
        ..FakeMac::default()
    };
    let mut p = probe(mac);
    for _ in 0..3 {
        p.screen_locked();
        assert!(p.password_present(&chrome));
    }

    // An app that carries no web engine is read on its first sample.
    let mac = FakeMac {
        nodes: vec![node(&[("AXRole", "AXWindow")], &[])],
        ..FakeMac::default()
    };
    let mut p = probe(mac);
    p.screen_locked();
    assert!(!p.password_present(&app("com.example.Writer")));
}

#[test]
fn a_long_answer_from_applescript_is_read_whole() {
    let dir = tempfile::tempdir().unwrap();
    // More than a pipe holds before its reader takes any.
    let long = stub(
        dir.path(),
        "osascript",
        "printf 'https://example.com/'\nhead -c 200000 /dev/zero | tr '\\0' a\necho",
    );
    let chrome = app("com.google.Chrome");
    let mac = FakeMac {
        front: Some(chrome.clone()),
        ..FakeMac::default()
    };
    let mut p = MacProbe::with(mac, Osascript::at(long)).unwrap();
    let started = Instant::now();
    let address = p.browser_url(&chrome).expect("the whole address");
    assert_eq!(address.len(), "https://example.com/".len() + 200_000);
    assert!(started.elapsed() < Duration::from_secs(2));
}
