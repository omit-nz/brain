//! `pull` against invented answers: what it asks for and with which headers, what the note says,
//! what a stranger's path can do to it, and what is left when an answer fails. Every value is
//! invented, as in `tests`.

use std::cell::RefCell;
use std::path::PathBuf;

use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, create_dir_private, write_atomic};
use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::client::{Client, Http};
use super::pull_and_save;
use super::tests::{
    BASE, CODE, Fake, FakeStore, PATHS, SOURCES, STATS, fake, kept, link, metric_url, share_body,
    stats_url, token,
};
use super::{Link, Secrets};
use crate::config::Config;
use crate::zernio::tests_key::home;

struct Ran {
    result: anyhow::Result<()>,
    said: String,
    indexed: usize,
}

struct Home {
    dir: tempfile::TempDir,
    dirs: Dirs,
}

impl Home {
    fn new(pages: &[&str]) -> Home {
        let (dir, dirs) = home();
        create_dir_private(&dir.path().join("vault")).unwrap();
        let pages: Vec<String> = pages.iter().map(|p| p.to_string()).collect();
        Config::edit(&dirs, |c| c.feed.umami.pages = pages).unwrap();
        Home { dir, dirs }
    }

    fn pull_with(&self, t: &Fake, s: &dyn Secrets) -> Ran {
        let indexed = RefCell::new(0);
        let mut out = Vec::new();
        let result = pull_and_save(
            &self.dirs,
            t,
            s,
            "2026-12-22T08:00:00Z".parse::<Timestamp>().unwrap(),
            &TimeZone::UTC,
            None,
            &mut out,
            &mut |_, _, _| {
                *indexed.borrow_mut() += 1;
                Ok(())
            },
        );
        Ran {
            result,
            said: String::from_utf8(out).unwrap(),
            indexed: indexed.into_inner(),
        }
    }

    fn pull(&self, t: &Fake) -> Ran {
        self.pull_with(t, &kept())
    }

    fn note_path(&self) -> PathBuf {
        self.dir.path().join("vault/feeds/umami/2026-W51.md")
    }

    fn note(&self) -> String {
        std::fs::read_to_string(self.note_path()).unwrap()
    }
}

#[test]
fn client_asks_only_for_stats_paths_and_referrers() {
    let home = Home::new(&[]);
    let t = fake();
    home.pull(&t).result.unwrap();
    assert_eq!(
        t.urls(),
        [
            format!("{BASE}/api/share/{CODE}"),
            stats_url(),
            metric_url("path"),
            metric_url("referrer"),
        ]
    );
}

#[test]
fn both_share_headers_are_sent() {
    let home = Home::new(&[]);
    let t = fake();
    home.pull(&t).result.unwrap();
    let calls = t.calls.borrow();
    // The share itself is asked with nothing; every call after with the token and the context.
    assert!(calls[0].1.is_empty(), "{:?}", calls[0].1);
    for (url, headers) in &calls[1..] {
        assert!(
            headers.contains(&("x-umami-share-token".into(), token())),
            "{url}: {headers:?}"
        );
        assert!(
            headers.contains(&("x-umami-share-context".into(), "1".into())),
            "{url}: {headers:?}"
        );
    }
}

#[test]
fn client_makes_no_write_call() {
    // The transport has one method, a GET, and the real one asks its HTTP client for nothing
    // else.
    let source = include_str!("client.rs");
    for write in [
        ".post(",
        ".put(",
        ".patch(",
        ".delete(",
        ".request(",
        "Method::",
    ] {
        assert!(!source.contains(write), "the client names {write}");
    }
}

#[test]
fn the_token_is_never_written() {
    let home = Home::new(&["/thank-you"]);
    let ran = home.pull(&fake());
    ran.result.unwrap();
    assert!(!ran.said.contains(&token()));
    // A path that holds the token, as a stranger could send, is not written either.
    let holds = format!(r#"[{{"x":"/{}","y":1}}]"#, token());
    let ran = home.pull(&fake().on(&metric_url("path"), 200, &holds));
    ran.result.unwrap();
    let note = home.note();
    assert!(!note.contains(&token()), "{note}");
    assert!(!note.contains(CODE), "{note}");
    // An error that carries the token says it no more.
    let unreached = super::client::Error::Unreached(format!("closed while sending {}", token()));
    let l = Link::parse(&link()).unwrap();
    let t = Fake::default();
    let c = Client {
        transport: &t,
        link: &l,
    };
    assert!(
        !c.hide(&unreached.to_string(), Some(&token()))
            .contains(&token())
    );
}

/// Where a server on this computer answers nothing, ever, and the address it listens at.
fn silent() -> (std::net::TcpListener, String) {
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = server.local_addr().unwrap().to_string();
    (server, at)
}

#[test]
fn the_code_never_appears_in_an_error() {
    let home = Home::new(&[]);
    let check = |e: &anyhow::Error, what: &str| {
        let e = format!("{e:#}");
        assert!(!e.contains(CODE), "{what}: {e}");
        assert!(!e.contains(&link()), "{what}: {e}");
    };
    // A refused connection, from the real client: a port nobody listens on.
    let (server, at) = silent();
    drop(server);
    let http = Http::waiting(std::time::Duration::from_secs(5)).unwrap();
    let refused = FakeStore::default();
    *refused.kept.borrow_mut() = Some(format!("https://{at}/share/{CODE}"));
    let r = pull_and_save(
        &home.dirs,
        &http,
        &refused,
        "2026-12-22T08:00:00Z".parse::<Timestamp>().unwrap(),
        &TimeZone::UTC,
        None,
        &mut Vec::new(),
        &mut |_, _, _| Ok(()),
    );
    check(&r.unwrap_err(), "refused");

    // A timeout, from the real client: a server that takes the call and never answers.
    let (server, at) = silent();
    let http = Http::waiting(std::time::Duration::from_millis(300)).unwrap();
    let waits = FakeStore::default();
    *waits.kept.borrow_mut() = Some(format!("https://{at}/share/{CODE}"));
    let r = pull_and_save(
        &home.dirs,
        &http,
        &waits,
        "2026-12-22T08:00:00Z".parse::<Timestamp>().unwrap(),
        &TimeZone::UTC,
        None,
        &mut Vec::new(),
        &mut |_, _, _| Ok(()),
    );
    check(&r.unwrap_err(), "timeout");
    drop(server);

    // A transport whose own error names the URL it was given, the code in it.
    let t = Fake::default();
    check(
        &home.pull(&t).result.unwrap_err(),
        "an error naming the URL",
    );

    // A 500 whose body holds the code.
    let t = fake().on(
        &format!("{BASE}/api/share/{CODE}"),
        500,
        &format!("no share {CODE}"),
    );
    check(&home.pull(&t).result.unwrap_err(), "500");
}

#[test]
fn a_deleted_share_says_connect_again() {
    let home = Home::new(&[]);
    let t = fake().on(&format!("{BASE}/api/share/{CODE}"), 404, "{}");
    let ran = home.pull(&t);
    let e = format!("{:#}", ran.result.unwrap_err());
    assert!(e.contains("make a new share link in Umami"), "{e}");
    assert!(e.contains("brain feed umami connect again"), "{e}");
    assert!(!home.note_path().exists());
}

#[test]
fn a_named_page_with_no_visits_says_zero() {
    let home = Home::new(&["/thank-you", "/pricing"]);
    home.pull(&fake()).result.unwrap();
    let note = home.note();
    assert!(note.contains("| /thank-you | 3 |"), "{note}");
    assert!(note.contains("| /pricing | 0 |"), "{note}");
}

#[test]
fn a_named_page_outside_a_full_list_is_not_called_zero() {
    let home = Home::new(&["/pricing"]);
    let full: Vec<String> = (0..500)
        .map(|n| format!(r#"{{"x":"/p{n}","y":{}}}"#, 600 - n))
        .collect();
    let t = fake().on(&metric_url("path"), 200, &format!("[{}]", full.join(",")));
    home.pull(&t).result.unwrap();
    let note = home.note();
    assert!(
        note.contains("| /pricing | not in the first 500 pages |"),
        "{note}"
    );
    assert!(!note.contains("| /pricing | 0 |"), "{note}");
}

#[test]
fn a_week_of_zeros_names_the_script() {
    let home = Home::new(&[]);
    let zeros = r#"{"pageviews":0,"visitors":"0","visits":0,"bounces":0,"totaltime":0}"#;
    let t = fake()
        .on(&stats_url(), 200, zeros)
        .on(&metric_url("path"), 200, "[]")
        .on(&metric_url("referrer"), 200, "[]");
    home.pull(&t).result.unwrap();
    let note = home.note();
    assert!(
        note.contains(
            "No visits recorded; if the site had visits, check that its script is in place."
        ),
        "{note}"
    );
    assert!(!note.to_lowercase().contains("quiet"), "{note}");
    // A week with visits says nothing of the script.
    home.pull(&fake()).result.unwrap();
    assert!(!home.note().contains("script"));
}

#[test]
fn one_failed_answer_keeps_the_earlier_note() {
    let home = Home::new(&[]);
    home.pull(&fake()).result.unwrap();
    let before = home.note();
    for t in [
        fake().on(&stats_url(), 500, "{}"),
        fake().on(&metric_url("path"), 200, r#"{"not":"a list"}"#),
        fake().on(&metric_url("referrer"), 403, "{}"),
    ] {
        let ran = home.pull(&t);
        let e = format!("{:#}", ran.result.unwrap_err());
        assert!(e.contains("nothing was written"), "{e}");
        assert_eq!(ran.indexed, 0);
        assert_eq!(home.note(), before);
    }
}

#[test]
fn a_note_the_person_edited_is_kept() {
    let home = Home::new(&[]);
    home.pull(&fake()).result.unwrap();
    let mut text = home.note();
    text.push_str("\nThe launch post went out on Tuesday.\n");
    let path = home.note_path();
    write_atomic(
        path.parent().unwrap(),
        std::path::Path::new("2026-W51.md"),
        text.as_bytes(),
        Privacy::Normal,
    )
    .unwrap();
    let more = STATS.replace("\"pageviews\":120", "\"pageviews\":130");
    let ran = home.pull(&fake().on(&stats_url(), 200, &more));
    assert!(
        ran.said.contains("2026-W51.md: left as you changed it"),
        "{}",
        ran.said
    );
    assert_eq!(home.note(), text);
    assert_eq!(ran.indexed, 0);
}

#[test]
fn a_path_from_a_stranger_cannot_break_the_table_or_make_a_link() {
    let home = Home::new(&[]);
    let strange = r#"[{"x":"/a|b [[secret]] \u001b[31mred\n/two #no-ai","y":5},
                      {"x":"[[x]]","y":2}]"#;
    let sources = r#"[{"x":"evil.example | [[y]]","y":1}]"#;
    let t = fake()
        .on(&metric_url("path"), 200, strange)
        .on(&metric_url("referrer"), 200, sources);
    home.pull(&t).result.unwrap();
    let note = home.note();
    assert!(!note.contains("[["), "{note}");
    assert!(!note.contains('\u{1b}'), "{note}");
    assert!(!note.contains("#no-ai"), "{note}");
    assert!(
        !brain_note::kept_from_ai(&brain_note::Split::parse(&note)),
        "{note}"
    );
    for line in note.lines().filter(|l| l.starts_with("| /a")) {
        assert_eq!(line.matches('|').count(), 3, "{line}");
    }
    assert!(note.contains("| /a/b ((secret)) red /two | 5 |"), "{note}");
    assert!(note.contains("| evil.example / ((y)) | 1 |"), "{note}");
}

#[test]
fn a_query_in_a_path_is_dropped() {
    let home = Home::new(&["/thank-you?from=mail"]);
    let t = fake().on(
        &metric_url("path"),
        200,
        r#"[{"x":"/signup?email=someone@example.invalid","y":7},{"x":"/a#b","y":1},{"x":"/thank-you?ref=x","y":3}]"#,
    );
    home.pull(&t).result.unwrap();
    let note = home.note();
    assert!(!note.contains("someone@example.invalid"), "{note}");
    assert!(!note.contains('?'), "{note}");
    assert!(note.contains("| /signup | 7 |"), "{note}");
    assert!(note.contains("| /a | 1 |"), "{note}");
    assert!(note.contains("| /thank-you | 3 |"), "{note}");
    let _ = (SOURCES, PATHS, share_body());
}
