use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind};

use brain_platform::screen::{FakeProbe, Privacy};
use brain_screen::{Context, Gated, IDLE_SECS, Kind, Unreadable, Window, read};

use crate::{Rows, UNCATALOGUED, app, browser, editor, mail, never, on, probe, rules};

const S1: &[&str] = &["screen_locked", "idle_secs"];
const S2: &[&str] = &["frontmost", "secure_input", "window_id"];
const S3: &[&str] = &[
    "window_title",
    "password_present",
    "privacy",
    "web_area",
    "document",
];
const S4: &[&str] = &["browser_url"];
const S5: &[&str] = &["frontmost", "window_id", "password_present", "window_title"];

/// The calls of every stage up to `last`, in order, skipping the browser's stage when the app
/// is not one.
fn through(last: usize, is_browser: bool) -> Vec<&'static str> {
    [S1, S2, S3, S4, S5]
        .iter()
        .take(last)
        .enumerate()
        .filter(|(i, _)| *i != 3 || is_browser)
        .flat_map(|(_, s)| s.iter().copied())
        .collect()
}

fn name(g: &Gated) -> &'static str {
    match g {
        Gated::Off => "Off",
        Gated::Paused => "Paused",
        Gated::NoTray => "NoTray",
        Gated::OtherCapturer => "OtherCapturer",
        Gated::Unreadable => "Unreadable",
        Gated::Locked => "Locked",
        Gated::Idle => "Idle",
        Gated::SecureInput => "SecureInput",
        Gated::Never(_) => "Never",
        Gated::Sensitive => "Sensitive",
        Gated::Password => "Password",
        Gated::Private => "Private",
        Gated::UnknownPrivacy => "UnknownPrivacy",
        Gated::UncataloguedWeb => "UncataloguedWeb",
        Gated::Client => "Client",
        Gated::Folder => "Folder",
        Gated::NoAddress => "NoAddress",
        Gated::Changed => "Changed",
        Gated::NoTitle => "NoTitle",
    }
}

const EVERY: usize = 19;

struct Case {
    what: &'static str,
    ctx: Context,
    store: Rows,
    probe: FakeProbe,
    gated: Gated,
    /// The last stage whose calls are made; 0 is none.
    stage: usize,
    is_browser: bool,
}

fn case(what: &'static str, id: &str, gated: Gated, stage: usize) -> Case {
    Case {
        what,
        ctx: on(),
        store: Rows::default(),
        probe: probe(id),
        gated,
        stage,
        is_browser: id == browser(),
    }
}

fn cases() -> Vec<Case> {
    let mut out = Vec::new();
    let mut c = case("off", editor(), Gated::Off, 0);
    c.ctx.on = false;
    out.push(c);
    let mut c = case("paused", editor(), Gated::Paused, 0);
    c.ctx.paused_until = Some(1_000);
    out.push(c);
    let mut c = case("no tray", editor(), Gated::NoTray, 0);
    c.ctx.tray_held = false;
    out.push(c);
    let mut c = case("another capturer", editor(), Gated::OtherCapturer, 0);
    c.ctx.other_capturer = true;
    out.push(c);
    let mut c = case("unreadable never list", editor(), Gated::Unreadable, 0);
    c.store.never_fails = true;
    out.push(c);
    let c = case("locked", editor(), Gated::Locked, 1);
    c.probe.screen_locked.borrow_mut().push_back(true);
    out.push(c);
    let c = case("idle", editor(), Gated::Idle, 1);
    c.probe.idle_secs.borrow_mut().push_back(600);
    out.push(c);
    let c = case("secure input", editor(), Gated::SecureInput, 2);
    c.probe.secure_input.borrow_mut().push_back(true);
    out.push(c);
    let mut c = case("never app", editor(), Gated::Never(Kind::App), 2);
    c.store.never.push(never(Kind::App, editor()));
    out.push(c);
    out.push(case("sensitive app", mail(), Gated::Sensitive, 2));
    let mut c = case("password field", browser(), Gated::Password, 3);
    c.probe.password_present = [true].into();
    out.push(c);
    let mut c = case("private window", browser(), Gated::Private, 3);
    c.probe.privacy = [Privacy::Private].into();
    out.push(c);
    let mut c = case("privacy unknown", browser(), Gated::UnknownPrivacy, 3);
    c.probe.privacy = [Privacy::Unknown].into();
    out.push(c);
    let mut c = case(
        "web in an uncatalogued app",
        UNCATALOGUED,
        Gated::UncataloguedWeb,
        3,
    );
    c.probe.web_area = [true].into();
    out.push(c);
    let mut c = case("client in the title", browser(), Gated::Client, 3);
    c.store.never.push(never(Kind::Client, "tui"));
    c.probe.window_title = [
        Some("Quote for Tui Glassworks - Docs".into()),
        Some("Quote for Tui Glassworks - Docs".into()),
    ]
    .into();
    out.push(c);
    let mut c = case("private folder in the title", browser(), Gated::Folder, 3);
    c.store.never.push(never(Kind::Folder, "Private Letters"));
    c.probe.window_title = [
        Some("Private Letters - Files".into()),
        Some("Private Letters - Files".into()),
    ]
    .into();
    out.push(c);
    let mut c = case("no address", browser(), Gated::NoAddress, 4);
    c.probe.browser_url = [None].into();
    out.push(c);
    let mut c = case("never site", browser(), Gated::Never(Kind::Site), 4);
    c.store
        .never
        .push(never(Kind::Site, "made-up-wiki.example"));
    out.push(c);
    let mut c = case("sensitive site", browser(), Gated::Sensitive, 4);
    c.probe.browser_url = [Some("https://mail.google.com/mail/u/0".into())].into();
    out.push(c);
    let mut c = case("client by domain", browser(), Gated::Client, 4);
    c.store.never.push(never(Kind::Client, "tui"));
    c.probe.browser_url = [Some("https://portal.tuiglass.example/invoices".into())].into();
    out.push(c);
    // A title that cannot be read could hold a never client or folder.
    let mut c = case("no title", editor(), Gated::NoTitle, 3);
    c.probe.window_title = [None].into();
    out.push(c);
    // An empty title is no title, whatever the probe gave.
    for blank in ["", "  "] {
        let mut c = case("an empty title", editor(), Gated::NoTitle, 3);
        c.probe.window_title = [Some(blank.into())].into();
        out.push(c);
    }
    let mut c = case("changed", editor(), Gated::Changed, 5);
    let mut other = app(editor());
    other.pid = 8;
    c.probe.frontmost = [Some(app(editor())), Some(other)].into();
    out.push(c);
    out
}

#[test]
fn a_gated_window_is_never_read() {
    let mut seen = BTreeSet::new();
    for mut c in cases() {
        let rules = rules(&c.store);
        let expected = through(c.stage, c.is_browser);
        // The first call past the gating stage panics, so a read that went on would not return.
        // A name already called before it cannot be armed: the fake panics on its next call.
        let next = through(c.stage + 1, c.is_browser)
            .get(expected.len())
            .copied();
        let next = next.filter(|n| !expected.contains(n));
        *c.probe.panics.borrow_mut() = next;
        let got = catch_unwind(AssertUnwindSafe(|| read(&mut c.probe, &c.ctx, &rules)));
        let got = got.unwrap_or_else(|_| panic!("{}: read past its gate", c.what));
        assert_eq!(got.err(), Some(c.gated.clone()), "{}", c.what);
        assert_eq!(*c.probe.calls.borrow(), expected, "{}", c.what);
        seen.insert(name(&c.gated));
    }
    assert_eq!(seen.len(), EVERY, "one case per variant: {seen:?}");
}

#[test]
fn a_window_that_passes_every_gate_is_read_once_through() {
    for id in [editor(), browser()] {
        let mut p = probe(id);
        let got = read(&mut p, &on(), &rules(&Rows::default())).expect(id);
        let url = (id == browser()).then(|| "https://docs.made-up-wiki.example/plan?x=1".into());
        assert_eq!(
            got,
            Window {
                app: app(id),
                window_id: Some(11),
                title: "Plan - Made Up".into(),
                url,
            }
        );
        assert_eq!(*p.calls.borrow(), through(5, id == browser()));
    }
}

#[test]
fn a_sensitive_entry_turned_on_is_read() {
    let store = Rows {
        on: vec![(Kind::App, mail().into())],
        ..Rows::default()
    };
    assert!(read(&mut probe(mail()), &on(), &rules(&store)).is_ok());

    let mut p = probe(browser());
    p.browser_url = [Some("https://mail.google.com/mail/u/0".into())].into();
    let store = Rows {
        on: vec![(Kind::Site, "mail.google.com".into())],
        ..Rows::default()
    };
    assert!(read(&mut p, &on(), &rules(&store)).is_ok());

    // Turning one entry on leaves the others off.
    let mut p = probe(browser());
    p.browser_url = [Some("https://www.paypal.com/myaccount".into())].into();
    assert_eq!(read(&mut p, &on(), &rules(&store)), Err(Gated::Sensitive));
}

#[test]
fn a_window_changed_mid_read_drops_the_sample() {
    let rules = rules(&Rows::default());
    let mut p = probe(editor());
    p.window_id = [Some(11), Some(12)].into();
    assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Changed));

    let mut p = probe(editor());
    let mut other = app(editor());
    other.pid = 99;
    p.frontmost = [Some(app(editor())), Some(other)].into();
    assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Changed));

    let mut p = probe(editor());
    p.frontmost = [Some(app(editor())), None].into();
    assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Changed));

    // A window with no id cannot be told from another window of its app.
    let mut p = probe(editor());
    p.window_id = [None, None].into();
    assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Changed));

    // The same pid now names another app.
    let mut p = probe(editor());
    let mut other = app(editor());
    other.bundle_id = UNCATALOGUED.into();
    p.frontmost = [Some(app(editor())), Some(other)].into();
    assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Changed));
}

#[test]
fn a_tab_switched_mid_read_drops_the_sample() {
    let rules = rules(&Rows::default());
    // Mail's title, then a documentation tab's address: the window and its id are the same.
    let mut p = probe(browser());
    p.window_title = [
        Some("Inbox (3) - Mail".into()),
        Some("Plan - Made Up".into()),
    ]
    .into();
    assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Changed));
    assert_eq!(*p.calls.borrow(), through(5, true));

    // An editor's title from one tab, its document from another.
    let notes = tempfile::tempdir().unwrap();
    std::fs::write(notes.path().join("b.md"), "Plan.\n").unwrap();
    let mut p = probe(editor());
    p.window_title = [Some("a.md - Editor".into()), Some("b.md - Editor".into())].into();
    p.document = [Some(notes.path().join("b.md"))].into();
    assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Changed));

    // A title gone by the end is a change too.
    let mut p = probe(editor());
    p.window_title = [Some("a.md - Editor".into()), None].into();
    assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Changed));
}

#[test]
fn idle_gates_from_its_limit() {
    let rules = rules(&Rows::default());
    let mut p = probe(editor());
    p.idle_secs.borrow_mut().push_back(IDLE_SECS);
    assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Idle));
    let mut p = probe(editor());
    p.idle_secs.borrow_mut().push_back(IDLE_SECS - 1);
    assert!(read(&mut p, &on(), &rules).is_ok());
}

#[test]
fn an_address_is_a_web_page_or_gated() {
    let rules = rules(&Rows::default());
    let address = |url: &str| {
        let mut p = probe(browser());
        p.browser_url = [Some(url.into())].into();
        read(&mut p, &on(), &rules)
    };
    // Only an http or https address names a page's host.
    assert_eq!(
        address("docs.made-up-wiki.example/plan"),
        Err(Gated::NoAddress)
    );
    assert_eq!(address("data:,a.b"), Err(Gated::NoAddress));
    assert_eq!(address("file:///tmp/a.b.html"), Err(Gated::NoAddress));
    assert_eq!(address("https://intranet/"), Err(Gated::NoAddress));
    assert!(address("http://localhost:8080/plan").is_ok());
    assert!(address("https://docs.made-up-wiki.example/plan").is_ok());
}

#[test]
fn an_unreadable_directory_gates_every_window() {
    let unreadable = Rows::default().load(&Err(anyhow::anyhow!("no hours store")));
    assert_eq!(
        unreadable.as_ref().err(),
        Some(&Unreadable { what: "directory" })
    );
    let never = Rows {
        never_fails: true,
        ..Rows::default()
    };
    assert_eq!(rules(&never).err(), Some(Unreadable { what: "never" }));
    let catalogue = Rows {
        on_fails: true,
        ..Rows::default()
    };
    assert_eq!(
        rules(&catalogue).err(),
        Some(Unreadable { what: "catalogue" })
    );

    // A never client row with no name, whose id the directory no longer holds, names nothing to
    // gate by: the directory is read as unreadable.
    let gone = Rows {
        never: vec![crate::never(Kind::Client, "gone")],
        ..Rows::default()
    };
    assert_eq!(rules(&gone).err(), Some(Unreadable { what: "directory" }));

    for rules in [unreadable, rules(&never), rules(&catalogue)] {
        for id in [editor(), browser(), UNCATALOGUED] {
            let mut p = probe(id);
            assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Unreadable));
            assert!(p.calls.borrow().is_empty());
        }
    }
}

#[test]
fn a_password_field_anywhere_gates() {
    let rules = rules(&Rows::default());
    // Not focused: the probe reports a field anywhere in the window.
    let mut p = probe(editor());
    p.password_present = [true].into();
    assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Password));

    // Appearing after stage 3 read none.
    let mut p = probe(browser());
    p.password_present = [false, true].into();
    assert_eq!(read(&mut p, &on(), &rules), Err(Gated::Password));
    assert_eq!(*p.calls.borrow(), through(5, true));
}
