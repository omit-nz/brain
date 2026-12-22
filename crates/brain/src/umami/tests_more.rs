//! Round four of the Umami feed: one read decides a save, a share must show the overview, which
//! links are refused, how paths and pages are read, what is hidden, and what the config and note
//! hold. Every value is invented, as in `tests`.

use std::cell::RefCell;

use brain_platform::fs::{Privacy, write_atomic};
use jiff::civil::date;
use jiff::tz::TimeZone;

use super::Link;
use super::client::{Client, Stats};
use super::note::{self, Read};
use super::tests::{
    BASE, CODE, Fake, FakeStore, SITE, fake, link, metric_url, overview_url, share_body,
};
use super::tests_connect::connect_to;
use crate::config::Config;
use crate::feed::Week;
use crate::import::provider::{Rendered, write_keeping};
use crate::zernio::tests_key::home;

/// A pull of week 51 that read `views` page views for `website`, as its note.
fn read_of(website: &str, views: u64) -> (Read, Rendered) {
    let read = Read {
        website: website.into(),
        stats: Stats {
            visits: 1,
            visitors: 1,
            views,
        },
        paths: vec![("/".into(), 1)],
        sources: Vec::new(),
    };
    let r = note::render(&note::Parts {
        read: &read,
        week: Week::of(date(2026, 12, 16)),
        over: true,
        pages: &[],
        host: "stats.example.invalid",
        now: "2026-12-22T08:00:00Z".parse().unwrap(),
        tz: &TimeZone::UTC,
        me: "me",
    })
    .unwrap();
    (read, r)
}

#[test]
fn a_note_that_lands_after_the_read_is_never_replaced() {
    // A fuller note of this website, and a note of another website, each written by another pull
    // after this one read the path and decided.
    for (website, views) in [(SITE, 900), ("another-site", 1)] {
        let vault = tempfile::tempdir().unwrap();
        let (_, first) = read_of(SITE, 10);
        assert!(
            note::save(vault.path(), &first, &read_of(SITE, 10).0)
                .unwrap()
                .is_ok()
        );
        let (read, sparse) = read_of(SITE, 120);
        let (_, landed) = read_of(website, views);
        let asked = RefCell::new(Vec::new());
        let r = write_keeping(vault.path(), std::slice::from_ref(&sparse), &|old| {
            asked.borrow_mut().push(old.to_string());
            write_atomic(
                vault.path(),
                &landed.rel,
                landed.text.as_bytes(),
                Privacy::Normal,
            )
            .unwrap();
            note::kept(old, &read).is_some()
        });
        assert!(r.is_err(), "{website}: {r:?}");
        let now = std::fs::read_to_string(vault.path().join(&landed.rel)).unwrap();
        assert_eq!(now, landed.text, "{website}");
        assert_eq!(
            asked.into_inner(),
            std::slice::from_ref(&first.text),
            "{website}"
        );
    }
}

#[test]
fn a_note_of_another_website_is_kept_on_what_the_writer_read() {
    let vault = tempfile::tempdir().unwrap();
    let (read, other) = read_of("another-site", 5);
    note::save(vault.path(), &other, &read).unwrap().unwrap();
    let (read, ours) = read_of(SITE, 120);
    let kept = note::save(vault.path(), &ours, &read).unwrap().unwrap_err();
    assert!(kept.contains("it is for another website"), "{kept}");
    assert_eq!(
        std::fs::read_to_string(vault.path().join(&other.rel)).unwrap(),
        other.text
    );
}

#[test]
fn a_share_without_the_overview_keeps_the_earlier_link_and_pages() {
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
        .on(&overview_url(), 401, r#"{"error":"Unauthorized"}"#);
    let (r, said) = connect_to(&dirs, &t, &s, &format!("{other}\n/about\n"));
    let e = format!("{:#}", r.unwrap_err());
    assert!(
        e.contains(
            "this share does not show the overview; turn Overview on for this share in Umami"
        ),
        "{e}"
    );
    assert!(!said.contains("Connected"), "{said}");
    assert_eq!(s.kept.borrow().as_deref(), Some(link().as_str()));
    assert_eq!(
        Config::load(&dirs).unwrap().feed.umami.pages,
        ["/thank-you"]
    );
}

#[test]
fn a_link_with_share_twice_or_a_slash_before_it_is_refused() {
    for typed in [
        format!("{BASE}/share/{CODE}/share/OtherCode99"),
        format!("{BASE}/share/x/share/{CODE}"),
        format!("{BASE}//share/{CODE}"),
        format!("{BASE}/umami//share/{CODE}"),
    ] {
        assert!(Link::parse(&typed).is_err(), "{typed}");
    }
}

#[test]
fn a_host_the_client_reads_another_way_is_refused() {
    for host in [
        "0x7f000001",
        "2130706433",
        "[foo]",
        "a:b:c",
        "me@stats.example.invalid",
    ] {
        let typed = format!("https://{host}/share/{CODE}");
        assert!(Link::parse(&typed).is_err(), "{typed}");
    }
    for host in [
        "stats.example.invalid",
        "stats.example.invalid:8443",
        "Stats.Example.invalid",
        "127.0.0.1:3000",
        "[::1]:3000",
    ] {
        let typed = format!("https://{host}/share/{CODE}");
        assert!(Link::parse(&typed).is_ok(), "{typed}");
    }
}

#[test]
fn backticks_and_closing_slashes_go_before_a_path_is_compared() {
    for typed in [
        "/pricing `",
        "/pricing /",
        "/pricing//",
        "/pricing",
        "/pri`cing/ /",
    ] {
        assert_eq!(note::path(typed), "/pricing", "{typed:?}");
    }
    assert_eq!(note::path("/"), "/");
    assert_eq!(note::path("//"), "/");
}

#[test]
fn only_commas_for_pages_is_no_answer() {
    let (_dir, dirs) = home();
    let s = FakeStore::default();
    let (r, _) = connect_to(&dirs, &fake(), &s, &format!("{}\n,\n", link()));
    let e = format!("{:#}", r.unwrap_err());
    assert!(e.contains("type the pages to always show, or none"), "{e}");
    assert!(s.kept.borrow().is_none());
    let (r, _) = connect_to(&dirs, &fake(), &s, &format!("{}\n , ,\n", link()));
    assert!(r.is_err());
}

#[test]
fn a_token_that_holds_the_code_is_hidden_whole() {
    let l = Link::parse(&link()).unwrap();
    let t = Fake::default();
    let client = Client {
        transport: &t,
        link: &l,
    };
    let token = format!("ab{CODE}cd");
    assert_eq!(
        client.hide(&format!("said {token} here"), Some(&token)),
        "said [token] here"
    );
}

#[test]
fn a_metric_keeps_at_most_the_rows_it_asked_for() {
    let rows: Vec<String> = (0..600)
        .map(|i| format!(r#"{{"x":"/p{i}","y":1}}"#))
        .collect();
    let t = fake().on(&metric_url("path"), 200, &format!("[{}]", rows.join(",")));
    let l = Link::parse(&link()).unwrap();
    let client = Client {
        transport: &t,
        link: &l,
    };
    let share = client.share().unwrap();
    let got = client
        .metrics(
            &share,
            "path",
            (super::tests::WEEK_FROM, super::tests::WEEK_TO),
        )
        .unwrap();
    assert_eq!(got.len(), super::client::LIMIT);
}

#[test]
fn an_answer_with_no_website_and_no_token_is_not_an_old_umami() {
    for body in ["{}", r#"{"shareId":"s1"}"#] {
        let t = Fake::default().on(&format!("{BASE}/api/share/{CODE}"), 200, body);
        let l = Link::parse(&link()).unwrap();
        let e = Client {
            transport: &t,
            link: &l,
        }
        .share()
        .unwrap_err()
        .to_string();
        assert!(
            e.contains("Umami's answer could not be read"),
            "{body}: {e}"
        );
        assert!(!e.contains("3.1"), "{body}: {e}");
    }
}

#[test]
fn a_feed_not_set_up_writes_no_section() {
    let (_dir, dirs) = home();
    Config::edit(&dirs, |c| c.feed.umami.pages = vec!["/a".into()]).unwrap();
    let text = std::fs::read_to_string(dirs.config.join("config.toml")).unwrap();
    assert!(text.contains("[feed.umami]"), "{text}");
    assert!(!text.contains("[feed.zernio]"), "{text}");
    assert!(!text.contains("accounts"), "{text}");
}

#[test]
fn the_note_is_dated_by_the_weeks_monday() {
    let (_, r) = read_of(SITE, 1);
    assert!(r.text.contains("\ndate: 2026-12-14\n"), "{}", r.text);
}
