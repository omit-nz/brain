//! `connect` with a share link: where it is kept, which links and shares are refused, the pages
//! question, and what each way a connect stops leaves kept, in Zernio's words. Every value is
//! invented, as in `tests`.

use std::io;

use super::tests::{
    BASE, CODE, CONNECTED_AT, Fake, FakeItems, FakeStore, SITE, STATS, fake, link, overview_at,
    overview_url, share_body, token,
};
use super::{SECRET, Secrets, connect};
use crate::config::Config;
use crate::zernio::tests_key::{every_file, holds, home};

/// One connect: what it gave back and what it said.
pub(super) fn connect_to(
    dirs: &brain_platform::dirs::Dirs,
    t: &Fake,
    s: &dyn Secrets,
    typed: &str,
) -> (anyhow::Result<Vec<String>>, String) {
    let mut out = Vec::new();
    let mut typed = io::Cursor::new(typed.as_bytes().to_vec());
    let r = connect(dirs, t, s, CONNECTED_AT, &mut typed, &mut out);
    (r, String::from_utf8(out).unwrap())
}

/// Why a connect of `typed` stopped, with nothing kept.
fn refused(t: &Fake, typed: &str) -> String {
    let (_dir, dirs) = home();
    let s = FakeStore::default();
    let (r, said) = connect_to(&dirs, t, &s, typed);
    let e = format!("{:#}", r.unwrap_err());
    assert!(s.kept.borrow().is_none(), "{e}");
    for text in [&e, &said] {
        assert!(!text.contains(CODE), "the code is in: {text}");
    }
    e
}

/// The config file made a folder, so it can be neither read nor saved.
fn break_config(dirs: &brain_platform::dirs::Dirs) {
    let config = dirs.config.join("config.toml");
    brain_platform::fs::remove(&config).unwrap();
    brain_platform::fs::create_dir_private(&config).unwrap();
}

fn share_answer(kind: u8, extra: &str) -> String {
    format!(
        r#"{{"shareId":"s1","shareType":{kind},"parameters":{{}},{extra}"token":"{}"}}"#,
        token()
    )
}

#[test]
fn share_link_is_kept_in_the_secret_store_not_a_file() {
    let (dir, dirs) = home();
    let items = FakeItems::default();
    let typed = format!("{}\n/thank-you, /about\n", link());
    let (r, said) = connect_to(&dirs, &fake(), &super::SystemSecrets(&items), &typed);
    assert_eq!(r.unwrap(), ["/thank-you", "/about"]);
    let feed = brain_platform::secret::Service::Feed.name().to_string();
    assert_eq!(
        items.0.borrow().get(&(feed, SECRET.to_string())),
        Some(&link().into_bytes())
    );
    assert!(
        said.contains("Checking the link with stats.example.invalid."),
        "{said}"
    );
    assert!(said.contains("with 2 pages you named"), "{said}");
    assert!(!said.contains(CODE), "{said}");
    let pages = Config::load(&dirs).unwrap().feed.umami.pages;
    assert_eq!(pages, ["/thank-you", "/about"]);
    for (path, bytes) in every_file(dir.path()) {
        assert!(!holds(&bytes, CODE), "the code is in {}", path.display());
        assert!(
            !holds(&bytes, &token()),
            "the token is in {}",
            path.display()
        );
    }
}

#[test]
fn a_link_that_is_not_https_is_refused() {
    let t = fake();
    for typed in [
        format!("http://stats.example.invalid/share/{CODE}"),
        format!("stats.example.invalid/share/{CODE}"),
        format!("ftp://stats.example.invalid/share/{CODE}"),
    ] {
        refused(&t, &format!("{typed}\nnone\n"));
    }
    assert!(
        t.calls.borrow().is_empty(),
        "a link that is not https was called"
    );
}

#[test]
fn a_link_with_a_path_before_share_works() {
    let (_dir, dirs) = home();
    let s = FakeStore::default();
    let under = format!("https://example.invalid/tools/umami/share/{CODE}");
    let t = Fake::default()
        .on(
            &format!("https://example.invalid/tools/umami/api/share/{CODE}"),
            200,
            &share_body(),
        )
        .on(
            &overview_at("https://example.invalid/tools/umami"),
            200,
            STATS,
        );
    let (r, said) = connect_to(&dirs, &t, &s, &format!("{under}/\nnone\n"));
    assert_eq!(r.unwrap(), Vec::<String>::new());
    assert!(
        said.contains("Checking the link with example.invalid."),
        "{said}"
    );
    assert!(said.contains("with 0 pages you named"), "{said}");
    assert_eq!(s.kept.borrow().as_deref(), Some(under.as_str()));
}

#[test]
fn a_link_whose_host_reads_two_ways_is_refused() {
    let t = fake();
    for host in ["a.example\\b.example", "st%61ts.example.invalid"] {
        refused(&t, &format!("https://{host}/share/{CODE}\nnone\n"));
    }
    // A backslash in the path before /share/ is refused too.
    refused(
        &t,
        &format!("https://stats.example.invalid/x\\y/share/{CODE}\nnone\n"),
    );
    assert!(t.calls.borrow().is_empty(), "a two way host was called");
    // A port and an IPv6 address are hosts.
    for host in ["stats.example.invalid:8443", "[2001:db8::1]"] {
        let l = super::Link::parse(&format!("https://{host}/share/{CODE}")).unwrap();
        assert_eq!(l.host(), host);
    }
}

#[test]
fn a_code_too_short_to_hide_is_refused() {
    let t = Fake::default().on(&format!("{BASE}/api/share/blog"), 200, &share_body());
    let e = refused(&t, &format!("{BASE}/share/blog\n/blog\n"));
    assert!(e.contains("too short"), "{e}");
    assert!(e.contains("make a new share link in Umami"), "{e}");
    assert!(t.calls.borrow().is_empty());
}

#[test]
fn a_link_from_the_address_bar_keeps_only_its_code() {
    for tail in ["/events", "?x=1", "#top", "/"] {
        let l = super::Link::parse(&format!("{}{tail}", link())).unwrap();
        assert_eq!(l.text(), link(), "{tail}");
        assert_eq!(l.code(), CODE, "{tail}");
    }
}

#[test]
fn a_share_for_no_single_website_is_refused() {
    // A board's share, as Umami gives it: no one website.
    let board = share_answer(4, r#""boardId":"b1","websiteIds":["w1","w2"],"#);
    let t = Fake::default().on(&format!("{BASE}/api/share/{CODE}"), 200, &board);
    let e = refused(&t, &format!("{}\nnone\n", link()));
    assert!(e.contains("not for one website"), "{e}");
    assert!(e.contains("Nothing was kept"), "{e}");
}

#[test]
fn a_share_for_a_link_or_a_pixel_is_refused() {
    for answer in [
        share_answer(2, &format!(r#""websiteId":"{SITE}","linkId":"l1","#)),
        share_answer(3, &format!(r#""websiteId":"{SITE}","pixelId":"p1","#)),
    ] {
        let t = Fake::default().on(&format!("{BASE}/api/share/{CODE}"), 200, &answer);
        let e = refused(&t, &format!("{}\nnone\n", link()));
        assert!(e.contains("not for one website"), "{e}");
    }
}

#[test]
fn a_blank_line_after_the_link_is_skipped() {
    let (_dir, dirs) = home();
    let s = FakeStore::default();
    // The link pasted with its own newline, then Enter.
    let (r, said) = connect_to(&dirs, &fake(), &s, &format!("{}\n\n/thank-you\n", link()));
    assert_eq!(r.unwrap(), ["/thank-you"], "{said}");
    assert!(said.contains("with 1 page you named."), "{said}");
    // Blank lines without end are no answer.
    let e = refused(&fake(), &format!("{}\n\n\n\n\n\n/thank-you\n", link()));
    assert!(e.contains("type the pages to always show, or none"), "{e}");
}

#[test]
fn the_end_of_input_at_the_pages_is_a_connect_that_stopped() {
    let (_dir, dirs) = home();
    let s = FakeStore::default();
    connect_to(&dirs, &fake(), &s, &format!("{}\n/thank-you\n", link()))
        .0
        .unwrap();
    let other = format!("{BASE}/share/AnotherCode1");
    let t = Fake::default()
        .on(
            &format!("{BASE}/api/share/AnotherCode1"),
            200,
            &share_body(),
        )
        .on(&overview_url(), 200, STATS);
    for typed in [format!("{other}\n"), format!("{other}\n\n")] {
        let e = format!("{:#}", connect_to(&dirs, &t, &s, &typed).0.unwrap_err());
        assert!(
            e.contains("the input ended before the pages were given"),
            "{e}"
        );
        assert!(e.contains("the link connected before is still kept"), "{e}");
        assert_eq!(s.kept.borrow().as_deref(), Some(link().as_str()));
        assert_eq!(
            Config::load(&dirs).unwrap().feed.umami.pages,
            ["/thank-you"]
        );
    }
}

#[test]
fn the_code_typed_as_a_page_is_refused() {
    for page in [format!("/share/{CODE}"), format!("/x{CODE}y")] {
        let e = refused(&fake(), &format!("{}\n{page}\n", link()));
        assert!(e.contains("holds the share link's code"), "{e}");
    }
    // A page is typed as it reads on the page, not as an address writes it.
    for page in ["/caf%C3%A9", "/a?b=1", "/#contact"] {
        let e = refused(&fake(), &format!("{}\n{page}\n", link()));
        assert!(e.contains("without ?, # or %"), "{e}");
        assert!(!e.contains(page), "{e}");
    }
}

#[test]
fn pages_are_parted_by_spaces_or_commas_and_lose_their_last_slash() {
    let (_dir, dirs) = home();
    let s = FakeStore::default();
    let typed = format!("{}\n/thank-you/, /about,/ /thank-you\n", link());
    let (r, _) = connect_to(&dirs, &fake(), &s, &typed);
    assert_eq!(r.unwrap(), ["/thank-you", "/about", "/"]);
}

#[test]
fn a_failed_reconnect_keeps_the_working_link() {
    let (_dir, dirs) = home();
    let s = FakeStore::default();
    connect_to(&dirs, &fake(), &s, &format!("{}\n/thank-you\n", link()))
        .0
        .unwrap();
    // A second link, to a share since deleted.
    let other = format!("{BASE}/share/AnotherCode1");
    let gone = Fake::default().on(&format!("{BASE}/api/share/AnotherCode1"), 404, "{}");
    let (r, _) = connect_to(&dirs, &gone, &s, &format!("{other}\n/about\n"));
    let e = format!("{:#}", r.unwrap_err());
    assert!(
        e.contains("Nothing changed: the link connected before is still kept."),
        "{e}"
    );
    assert!(!e.contains("AnotherCode1"), "{e}");
    assert_eq!(s.kept.borrow().as_deref(), Some(link().as_str()));
    assert_eq!(
        Config::load(&dirs).unwrap().feed.umami.pages,
        ["/thank-you"]
    );

    // A page answer that is not pages: the earlier link and pages stand, and what was typed is
    // not repeated.
    let (r, _) = connect_to(&dirs, &fake(), &s, &format!("{}\n{}\n", link(), link()));
    let e = format!("{:#}", r.unwrap_err());
    assert!(e.contains("each page starts with /"), "{e}");
    assert!(!e.contains(CODE), "{e}");
    assert_eq!(
        Config::load(&dirs).unwrap().feed.umami.pages,
        ["/thank-you"]
    );
}

#[test]
fn a_refused_store_keeps_no_link() {
    let (_dir, dirs) = home();
    let s = FakeStore::default();
    s.stores_left.set(Some(0));
    let (r, _) = connect_to(&dirs, &fake(), &s, &format!("{}\n/thank-you\n", link()));
    let e = format!("{:#}", r.unwrap_err());
    assert!(
        e.contains("keeps the link only in this computer's secret store"),
        "{e}"
    );
    assert!(e.contains("Nothing was kept."), "{e}");
    assert!(Config::load(&dirs).unwrap().feed.umami.pages.is_empty());
}

#[test]
fn a_failed_config_save_forgets_a_first_link() {
    let (_dir, dirs) = home();
    let s = FakeStore::default();
    break_config(&dirs);
    let (r, _) = connect_to(&dirs, &fake(), &s, &format!("{}\n/thank-you\n", link()));
    let e = format!("{:#}", r.unwrap_err());
    assert!(
        e.contains("the pages could not be saved in the config"),
        "{e}"
    );
    assert!(e.contains("Nothing was kept."), "{e}");
    assert!(
        s.kept.borrow().is_none(),
        "the link was kept with no pages saved"
    );
    assert_eq!(s.forgot.get(), 1);
}

#[test]
fn a_failed_config_save_puts_the_old_link_back() {
    let (_dir, dirs) = home();
    let s = FakeStore::default();
    connect_to(&dirs, &fake(), &s, &format!("{}\n/thank-you\n", link()))
        .0
        .unwrap();
    break_config(&dirs);
    let other = format!("{BASE}/share/AnotherCode1");
    let t = Fake::default()
        .on(
            &format!("{BASE}/api/share/AnotherCode1"),
            200,
            &share_body(),
        )
        .on(&overview_url(), 200, STATS);
    let (r, _) = connect_to(&dirs, &t, &s, &format!("{other}\n/about\n"));
    let e = format!("{:#}", r.unwrap_err());
    assert!(e.contains("the link that worked before is kept"), "{e}");
    assert_eq!(s.kept.borrow().as_deref(), Some(link().as_str()));
}

#[test]
fn a_failed_save_that_cannot_put_the_old_link_back_says_connect_again() {
    let (_dir, dirs) = home();
    let s = FakeStore::default();
    connect_to(&dirs, &fake(), &s, &format!("{}\n/thank-you\n", link()))
        .0
        .unwrap();
    break_config(&dirs);
    // The new link is stored; putting the old one back is refused.
    s.stores_left.set(Some(1));
    let other = format!("{BASE}/share/AnotherCode1");
    let t = Fake::default()
        .on(
            &format!("{BASE}/api/share/AnotherCode1"),
            200,
            &share_body(),
        )
        .on(&overview_url(), 200, STATS);
    let (r, _) = connect_to(&dirs, &t, &s, &format!("{other}\n/about\n"));
    let e = format!("{:#}", r.unwrap_err());
    assert!(
        e.contains("the secret store could not be put back as it was"),
        "{e}"
    );
    assert!(e.contains("connect again"), "{e}");
    assert!(!e.contains("AnotherCode1"), "{e}");
}

#[test]
fn an_unreadable_old_link_is_not_called_nothing() {
    let (_dir, dirs) = home();
    let s = FakeStore::default();
    s.unreadable.set(true);
    let gone = Fake::default().on(&format!("{BASE}/api/share/{CODE}"), 404, "{}");
    let (r, _) = connect_to(&dirs, &gone, &s, &format!("{}\n/thank-you\n", link()));
    let e = format!("{:#}", r.unwrap_err());
    assert!(!e.contains("Nothing was kept"), "{e}");
    assert!(
        e.contains("whether a link was kept before could not be read"),
        "{e}"
    );
    assert!(e.contains("nothing there was changed"), "{e}");
    assert_eq!(s.forgot.get(), 0);
}

#[test]
fn a_failed_save_after_an_unreadable_link_forgets_nothing() {
    let (_dir, dirs) = home();
    let s = FakeStore::default();
    s.unreadable.set(true);
    break_config(&dirs);
    let (r, _) = connect_to(&dirs, &fake(), &s, &format!("{}\n/thank-you\n", link()));
    let e = format!("{:#}", r.unwrap_err());
    assert_eq!(
        s.forgot.get(),
        0,
        "a link brain could not read was forgotten: {e}"
    );
    assert!(
        e.contains("whether a link was kept before could not be read"),
        "{e}"
    );
    assert!(e.contains("connect again"), "{e}");
}

/// Typing that ends in Ctrl-C at the hidden prompt, as `console::read_line_hidden` reports it.
struct CtrlC;

impl crate::feed::Input for CtrlC {
    fn key(&mut self) -> io::Result<zeroize::Zeroizing<String>> {
        Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "stopped with Ctrl-C",
        ))
    }
    fn line(&mut self) -> io::Result<String> {
        panic!("asked for pages after Ctrl-C")
    }
}

#[test]
fn ctrl_c_at_the_link_prompt_keeps_nothing() {
    let (_dir, dirs) = home();
    let s = FakeStore::default();
    let t = fake();
    let e = connect(&dirs, &t, &s, CONNECTED_AT, &mut CtrlC, &mut Vec::new()).unwrap_err();
    assert_eq!(format!("{e:#}"), "stopped with Ctrl-C. Nothing was kept.");
    assert!(t.calls.borrow().is_empty(), "Umami was asked after Ctrl-C");
    assert!(s.kept.borrow().is_none());
}

#[test]
fn the_two_feeds_never_read_each_others_secret() {
    // One store for both, keyed by service and item name, as the system's is.
    let items = FakeItems::default();
    let umami = super::SystemSecrets(&items);
    let zernio = crate::zernio::SystemSecrets(&items);
    let key = ["zk", "live", "fake", "0123456789"].join("_");
    umami.store(&super::Link::parse(&link()).unwrap()).unwrap();
    assert!(crate::zernio::Secrets::load(&zernio).unwrap().is_none());
    crate::zernio::Secrets::store(&zernio, &crate::zernio::Key::parse(&key).unwrap()).unwrap();
    assert_eq!(umami.load().unwrap().unwrap().text(), link());
    let feed = brain_platform::secret::Service::Feed.name().to_string();
    let names: Vec<_> = items.0.borrow().keys().cloned().collect();
    assert_eq!(
        names,
        [
            (feed.clone(), SECRET.to_string()),
            (feed, crate::zernio::SECRET.to_string())
        ]
    );
    umami.forget().unwrap();
    assert!(umami.load().unwrap().is_none());
    let left = crate::zernio::Secrets::load(&zernio).unwrap().unwrap();
    assert_eq!(left.expose(), key);
}

#[test]
fn a_share_that_does_not_say_its_type_names_the_version() {
    let old = format!(r#"{{"websiteId":"{SITE}","token":"{}"}}"#, token());
    let t = Fake::default().on(&format!("{BASE}/api/share/{CODE}"), 200, &old);
    let e = refused(&t, &format!("{}\nnone\n", link()));
    assert!(e.contains("brain needs Umami 3.1 or newer"), "{e}");
    assert!(e.contains("Nothing was kept"), "{e}");
}

#[test]
fn more_than_twenty_pages_are_refused() {
    let pages: Vec<String> = (0..21).map(|n| format!("/p{n}")).collect();
    let e = refused(&fake(), &format!("{}\n{}\n", link(), pages.join(" ")));
    assert!(e.contains("name at most 20 pages"), "{e}");
    let (_dir, dirs) = home();
    let s = FakeStore::default();
    let twenty = pages[..20].join(" ");
    let (r, _) = connect_to(&dirs, &fake(), &s, &format!("{}\n{twenty}\n", link()));
    assert_eq!(r.unwrap().len(), 20);
}

/// One log for the store and the screen, so the order they were used in can be read back.
type Log = std::cell::RefCell<Vec<String>>;

struct LoggedStore<'a>(&'a Log, FakeStore);

impl Secrets for LoggedStore<'_> {
    fn store(&self, link: &super::Link) -> io::Result<()> {
        self.1.store(link)
    }
    fn load(&self) -> io::Result<Option<super::Link>> {
        self.0.borrow_mut().push("load".into());
        self.1.load()
    }
    fn forget(&self) -> io::Result<()> {
        self.1.forget()
    }
}

struct LoggedOut<'a>(&'a Log);

impl io::Write for LoggedOut<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().push("out".into());
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn the_store_is_read_before_the_link_is_asked_for() {
    let (_dir, dirs) = home();
    let log = Log::default();
    let s = LoggedStore(&log, FakeStore::default());
    let mut typed = io::Cursor::new(format!("{}\nnone\n", link()).into_bytes());
    connect(
        &dirs,
        &fake(),
        &s,
        CONNECTED_AT,
        &mut typed,
        &mut LoggedOut(&log),
    )
    .unwrap();
    let log = log.borrow();
    assert_eq!(log.first().map(String::as_str), Some("load"), "{log:?}");
}
