//! `connect` with a share link: where it is kept, which links are refused, and what a connect
//! that stops leaves. Every value is invented, as in `tests`.

use std::io;

use super::tests::{BASE, CODE, Fake, FakeStore, SITE, fake, link, share_body, token};
use super::{SECRET, connect};
use crate::config::Config;
use crate::zernio::tests_key::home;

/// One connect: what it gave back and what it said.
fn connect_to(
    dirs: &brain_platform::dirs::Dirs,
    t: &Fake,
    s: &FakeStore,
    typed: &str,
) -> (anyhow::Result<Vec<String>>, String) {
    let mut out = Vec::new();
    let mut typed = io::Cursor::new(typed.as_bytes().to_vec());
    let r = connect(dirs, t, s, &mut typed, &mut out);
    (r, String::from_utf8(out).unwrap())
}

/// Every file under `root`, read as text where it is.
fn every_file(root: &std::path::Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for entry in walkdir(root) {
        let text = std::fs::read(&entry).unwrap_or_default();
        out.push((
            entry.display().to_string(),
            String::from_utf8_lossy(&text).into_owned(),
        ));
    }
    out
}

fn walkdir(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    if let Ok(dir) = std::fs::read_dir(root) {
        for e in dir.flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(walkdir(&p));
            } else {
                out.push(p);
            }
        }
    }
    out
}

#[test]
fn share_link_is_kept_in_the_secret_store_not_a_file() {
    let (dir, dirs) = home();
    let s = FakeStore::default();
    let (r, said) = connect_to(
        &dirs,
        &fake(),
        &s,
        &format!("{}\n/thank-you /about?x=1\n", link()),
    );
    assert_eq!(r.unwrap(), ["/thank-you", "/about"]);
    assert_eq!(s.kept.borrow().as_deref(), Some(link().as_str()));
    assert!(
        said.contains("Checking the link with stats.example.invalid."),
        "{said}"
    );
    assert!(!said.contains(CODE), "{said}");
    assert_eq!(
        Config::load(&dirs).unwrap().feed.umami.pages,
        ["/thank-you", "/about"]
    );
    for (path, text) in every_file(dir.path()) {
        assert!(!text.contains(CODE), "the code is in {path}");
        assert!(!text.contains(&token()), "the token is in {path}");
    }
    assert_ne!(SECRET, "");
}

#[test]
fn a_link_that_is_not_https_is_refused() {
    let (_dir, dirs) = home();
    let s = FakeStore::default();
    let t = fake();
    for typed in [
        format!("http://stats.example.invalid/share/{CODE}"),
        format!("stats.example.invalid/share/{CODE}"),
        format!("ftp://stats.example.invalid/share/{CODE}"),
    ] {
        let (r, _) = connect_to(&dirs, &t, &s, &format!("{typed}\n\n"));
        let e = format!("{:#}", r.unwrap_err());
        assert!(!e.contains(CODE), "{e}");
        assert!(s.kept.borrow().is_none());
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
    let t = Fake::default().on(
        &format!("https://example.invalid/tools/umami/api/share/{CODE}"),
        200,
        &share_body(),
    );
    let (r, said) = connect_to(&dirs, &t, &s, &format!("{under}/\n\n"));
    r.unwrap();
    assert!(
        said.contains("Checking the link with example.invalid."),
        "{said}"
    );
    assert_eq!(s.kept.borrow().as_deref(), Some(under.as_str()));
}

#[test]
fn a_share_for_no_single_website_is_refused() {
    let (_dir, dirs) = home();
    let s = FakeStore::default();
    let no_site = format!(
        r#"{{"shareId":"s1","shareType":2,"parameters":{{}},"token":"{}"}}"#,
        token()
    );
    let t = Fake::default().on(&format!("{BASE}/api/share/{CODE}"), 200, &no_site);
    let (r, _) = connect_to(&dirs, &t, &s, &format!("{}\n\n", link()));
    let e = format!("{:#}", r.unwrap_err());
    assert!(e.contains("not for one website"), "{e}");
    assert!(e.contains("Nothing was kept"), "{e}");
    assert!(s.kept.borrow().is_none());
    let _ = SITE;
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
fn the_two_feeds_never_read_each_others_secret() {
    // Both feeds keep their secret under the feeds' service, each under its own item name; the
    // platform's own tests hold that two names in one service are two items. A key must never
    // be read as a link.
    assert_ne!(SECRET, crate::zernio::SECRET);
    assert!(super::Link::parse("zk_live_fakeKEY_0123456789").is_err());
    let umami = include_str!("mod.rs");
    let zernio = include_str!("../zernio/mod.rs");
    assert!(umami.contains("secret::load_in(secret::Service::Feed, self.0, SECRET)"));
    assert!(zernio.contains("secret::load_in(STORED_UNDER, self.0, SECRET)"));
}
