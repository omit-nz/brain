//! Apps that build their trees only once asked: Chromium browsers and embedded web engines.

use super::*;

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
        ("com.google.Chrome", Ok(None)),
        ("com.example.Chat", Ok(Some(Embedded::Electron))),
        ("com.example.Shop", Ok(Some(Embedded::Chromium))),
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
        let electron = usize::from(web == Ok(Some(Embedded::Electron)));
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
    let asks = mac.asks.clone();
    let mut p = probe(mac);
    for _ in 0..3 {
        p.screen_locked();
        assert!(p.password_present(&chrome));
    }
    // Only Electron is asked to build its tree, on a later sample as on the first.
    assert_eq!(asks.load(Ordering::SeqCst), 0);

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
fn an_empty_web_area_is_not_a_built_tree() {
    // Chromium opens a frame with a placeholder page: one web area with nothing under it,
    // until the page's own tree arrives. A window that keeps its id through a navigation
    // shows the same.
    let chrome = app("com.google.Chrome");
    let placeholder = vec![
        node(&[("AXRole", "AXWindow")], &[1]),
        node(&[("AXRole", "AXWebArea")], &[]),
    ];
    // A page whose own frame has loaded while a frame inside it has not.
    let partial = vec![
        node(&[("AXRole", "AXWindow")], &[1, 2]),
        node(&[("AXRole", "AXWebArea")], &[3]),
        node(&[("AXRole", "AXWebArea")], &[]),
        node(&[("AXRole", "AXStaticText")], &[]),
    ];
    for (tree, nodes) in [("placeholder", placeholder), ("partial", partial)] {
        let mac = FakeMac {
            front: Some(chrome.clone()),
            nodes,
            ..FakeMac::default()
        };
        let mut p = probe(mac);
        for sample in 0..2 {
            p.screen_locked();
            assert!(p.password_present(&chrome), "{tree}, sample {sample}");
        }
    }
}

#[test]
fn a_new_web_host_window_waits_its_own_sample() {
    let chrome = app("com.google.Chrome");
    let mac = FakeMac {
        front: Some(chrome.clone()),
        nodes: vec![
            node(&[("AXRole", "AXWindow")], &[2]),
            node(&[("AXRole", "AXWindow")], &[3]),
            node(&[("AXRole", "AXWebArea")], &[4]),
            node(&[("AXRole", "AXWebArea")], &[4]),
            node(&[("AXRole", "AXStaticText")], &[]),
        ],
        ..FakeMac::default()
    };
    let focus = mac.focused.clone();
    let mut p = probe(mac);
    for first in [true, false] {
        p.screen_locked();
        p.window_id(&chrome);
        assert_eq!(p.password_present(&chrome), first);
    }

    // Another window of the browser takes the focus: its tree may be no more built than the
    // first window's was, so it waits a sample of its own.
    focus.store(1, Ordering::SeqCst);
    for first in [true, false] {
        p.screen_locked();
        p.window_id(&chrome);
        assert_eq!(p.password_present(&chrome), first, "the second window");
    }
}

#[test]
fn an_app_whose_bundle_cannot_be_read_is_a_web_host_that_gates() {
    // Whether the app carries a web engine is not known, so its tree may be partial however
    // built it looks, on every sample.
    let a = app("com.example.Writer");
    let mac = FakeMac {
        front: Some(a.clone()),
        nodes: vec![
            node(&[("AXRole", "AXWindow")], &[1]),
            node(&[("AXRole", "AXWebArea")], &[2]),
            node(&[("AXRole", "AXStaticText")], &[]),
        ],
        web: Err(Unread),
        ..FakeMac::default()
    };
    let asks = mac.asks.clone();
    let mut p = probe(mac);
    for sample in 0..3 {
        p.screen_locked();
        assert!(p.password_present(&a), "sample {sample}");
    }
    assert_eq!(asks.load(Ordering::SeqCst), 0);
}

#[test]
fn an_electron_app_with_no_web_area_on_a_later_sample_is_asked_again() {
    // An ask the app did not act on, or a tree it dropped, is asked again rather than the
    // window gated until the focus moves.
    let a = app("com.example.Chat");
    let mac = FakeMac {
        front: Some(a.clone()),
        nodes: vec![node(&[("AXRole", "AXWindow")], &[])],
        web: Ok(Some(Embedded::Electron)),
        ..FakeMac::default()
    };
    let asks = mac.asks.clone();
    let mut p = probe(mac);
    for sample in 1..=2 {
        p.screen_locked();
        p.window_id(&a);
        assert!(p.password_present(&a));
        assert_eq!(asks.load(Ordering::SeqCst), sample);
    }
}

#[test]
fn a_later_walk_stops_at_an_empty_web_area() {
    // Once an empty web area is seen on a later sample the window gates whatever follows, so
    // nothing after it is read.
    let chrome = app("com.google.Chrome");
    let mac = FakeMac {
        front: Some(chrome.clone()),
        nodes: vec![
            node(&[("AXRole", "AXWindow")], &[1, 2]),
            node(&[("AXRole", "AXWebArea")], &[]),
            node(&[("AXRole", "AXGroup")], &[3]),
            node(&[("AXRole", "AXStaticText")], &[]),
        ],
        ..FakeMac::default()
    };
    let read = mac.read.clone();
    let mut p = probe(mac);
    p.screen_locked();
    assert!(p.password_present(&chrome));
    // The first walk reads on past it, which prompts Chromium to build the rest of the tree.
    assert!(read.lock().unwrap().contains(&2), "the first walk stopped");
    p.screen_locked();
    read.lock().unwrap().clear();
    assert!(p.password_present(&chrome));
    let read = read.lock().unwrap().clone();
    assert!(!read.contains(&2), "read past the empty web area: {read:?}");
}

#[test]
fn a_tree_built_after_a_second_ask_waits_a_sample_of_its_own() {
    // The app builds its tree only at the second ask, made on the second sample; a second
    // look in that sample sees it built, and still does not believe it until a later sample.
    let a = app("com.example.Chat");
    let mac = FakeMac {
        front: Some(a.clone()),
        nodes: vec![
            node(&[("AXRole", "AXWindow")], &[1]),
            node(&[("AXRole", "AXWebArea")], &[2]),
            node(&[("AXRole", "AXStaticText")], &[]),
        ],
        web: Ok(Some(Embedded::Electron)),
        builds_on: 2,
        ..FakeMac::default()
    };
    let asks = mac.asks.clone();
    let mut p = probe(mac);
    p.screen_locked();
    assert!(p.password_present(&a));
    p.screen_locked();
    assert!(p.password_present(&a));
    assert_eq!(asks.load(Ordering::SeqCst), 2);
    assert!(
        p.password_present(&a),
        "the same sample, built after its ask"
    );
    p.screen_locked();
    assert!(!p.password_present(&a));
}

#[test]
fn an_unreadable_subrole_in_web_content_reads_present() {
    // A text field in a web page whose subrole, which would say whether it is a password
    // field, cannot be read, on a sample after the window's ask.
    let a = app("com.example.Shop");
    let mac = FakeMac {
        front: Some(a.clone()),
        nodes: vec![
            node(&[("AXRole", "AXWindow")], &[1]),
            node(&[("AXRole", "AXWebArea")], &[2]),
            Node {
                subrole_unreadable: true,
                ..node(&[("AXRole", "AXTextField")], &[])
            },
        ],
        web: Ok(Some(Embedded::Chromium)),
        ..FakeMac::default()
    };
    let mut p = probe(mac);
    p.password_present(&a);
    p.screen_locked();
    assert!(p.password_present(&a));
}

#[test]
fn a_chromium_channel_or_web_app_whose_tree_is_not_built_reads_present() {
    // Channels of a catalogued browser, and the shims its installed web apps run as, carry no
    // engine framework of their own, and build their trees as the browser does.
    for bundle in [
        "com.google.Chrome.dev",
        "com.brave.Browser.beta",
        "com.microsoft.edgemac.Beta",
        "com.google.Chrome.app.abcdefghijklmnopabcdefghijklmnop",
        "com.vivaldi.Vivaldi.app.abcdefghijklmnopabcdefghijklmnop",
        "com.operasoftware.OperaGX",
        "org.chromium.Chromium.app.abcdefghijklmnopabcdefghijklmnop",
    ] {
        let a = app(bundle);
        let mac = FakeMac {
            front: Some(a.clone()),
            nodes: vec![
                node(&[("AXRole", "AXWindow")], &[1]),
                node(&[("AXRole", "AXGroup")], &[]),
            ],
            ..FakeMac::default()
        };
        let mut p = probe(mac);
        for sample in 0..2 {
            p.screen_locked();
            assert!(p.web_area(&a), "{bundle}, sample {sample}");
            assert!(p.password_present(&a), "{bundle}, sample {sample}");
        }
        // Its private mode is asked like the browser's, and gates when unanswered.
        assert_eq!(p.privacy(&a), Privacy::Unknown, "{bundle}");
    }
}

#[test]
fn a_firefox_channel_whose_tree_is_not_built_is_of_unknown_privacy() {
    // Firefox says nothing of a private window, so a channel the catalogue did not know would
    // read as a native app and keep a private window's title.
    let nightly = app("org.mozilla.nightly");
    let mac = FakeMac {
        front: Some(nightly.clone()),
        nodes: vec![
            node(&[("AXRole", "AXWindow")], &[1]),
            node(&[("AXRole", "AXGroup")], &[]),
        ],
        web: Ok(None),
        ..FakeMac::default()
    };
    assert_eq!(probe(mac).privacy(&nightly), Privacy::Unknown);
}

#[test]
fn a_chromium_browser_the_catalogue_does_not_name_is_a_web_host_that_gates() {
    // Its bundle says what it is. Whether its window is private is not known, so it gates even
    // once its page's tree is built.
    let a = app("com.example.Browser");
    let mac = FakeMac {
        front: Some(a.clone()),
        nodes: vec![
            node(&[("AXRole", "AXWindow")], &[1]),
            node(&[("AXRole", "AXWebArea")], &[2]),
            node(&[("AXRole", "AXStaticText")], &[]),
        ],
        web: Ok(Some(Embedded::Browser)),
        ..FakeMac::default()
    };
    let asks = mac.asks.clone();
    let mut p = probe(mac);
    for sample in 0..3 {
        p.screen_locked();
        assert_eq!(p.privacy(&a), Privacy::Unknown, "sample {sample}");
        assert!(p.web_area(&a), "sample {sample}");
        assert_eq!(p.password_present(&a), sample == 0, "sample {sample}");
    }
    // Only Electron is asked to build its tree.
    assert_eq!(asks.load(Ordering::SeqCst), 0);
}
