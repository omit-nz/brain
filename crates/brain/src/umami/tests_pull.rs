//! `pull` against invented answers: what it asks for and with which headers, what the note says,
//! what a stranger's path can do to it, and what is left when an answer fails. Every value is
//! invented, as in `tests`.

use std::cell::RefCell;
use std::path::PathBuf;

use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, create_dir_private, write_atomic};
use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::Secrets;
use super::client::{Http, Transport};
use super::pull_and_save;
use super::tests::{
    BASE, CODE, Fake, FakeStore, STATS, fake, kept, link, metric_url, stats_url, token,
};
use crate::config::Config;
use crate::feed::{Fault, Week};
use crate::zernio::tests_key::home;
use jiff::civil::Date;

const NOW: &str = "2026-12-22T08:00:00Z";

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

    fn pull_with(&self, t: &dyn Transport, s: &dyn Secrets) -> Ran {
        self.pull_on(t, s, None)
    }

    /// A pull on Tuesday 22 December 2026, of the week of `week` if given.
    fn pull_on(&self, t: &dyn Transport, s: &dyn Secrets, week: Option<Date>) -> Ran {
        let indexed = RefCell::new(0);
        let mut out = Vec::new();
        let result = pull_and_save(
            &self.dirs,
            t,
            s,
            NOW.parse::<Timestamp>().unwrap(),
            &TimeZone::UTC,
            week,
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

    /// The note after a pull of `paths` as the path list, with `pages` named.
    fn note_of(&self, paths: &str) -> String {
        let ran = self.pull(&fake().on(&metric_url("path"), 200, paths));
        ran.result.unwrap();
        assert!(ran.said.contains("2026-W51.md: written"), "{}", ran.said);
        self.note()
    }
}

/// Umami answering a whole pull of the week `from` to `to` for website `site`.
fn fake_for(site: &str, (from, to): (i64, i64)) -> Fake {
    let api = format!("{BASE}/api/websites/{site}");
    let metric = |k: &str| format!("{api}/metrics?type={k}&limit=500&startAt={from}&endAt={to}");
    let share = super::tests::share_body().replace(super::tests::SITE, site);
    Fake::default()
        .on(&format!("{BASE}/api/share/{CODE}"), 200, &share)
        .on(
            &format!("{api}/stats?startAt={from}&endAt={to}"),
            200,
            STATS,
        )
        .on(&metric("path"), 200, super::tests::PATHS)
        .on(&metric("referrer"), 200, super::tests::SOURCES)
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
    let note = home.note_of(&format!(r#"[{{"x":"/{}","y":1}}]"#, token()));
    assert!(!note.contains(&token()), "{note}");
    assert!(!note.contains(CODE), "{note}");
}

#[test]
fn an_error_after_the_share_never_holds_the_token() {
    let home = Home::new(&[]);
    let why = format!("closed while sending {}", token());
    for (unread, said) in [(false, "could not be reached"), (true, "could not be read")] {
        let t = fake().fail(&stats_url(), unread, &why);
        let e = format!("{:#}", home.pull(&t).result.unwrap_err());
        assert!(e.contains(said), "{e}");
        assert!(e.contains("closed while sending [token]"), "{e}");
        assert!(!e.contains(&token()), "{e}");
    }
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
    let check = |e: anyhow::Error, what: &str, said: &str| {
        let e = format!("{e:#}");
        assert!(e.contains(said), "{what}: {e}");
        assert!(!e.contains(CODE), "{what}: {e}");
        assert!(!e.contains(&link()), "{what}: {e}");
    };
    let at_link = |at: &str| {
        let s = FakeStore::default();
        *s.kept.borrow_mut() = Some(format!("https://{at}/share/{CODE}"));
        s
    };
    // A refused connection, from the real client: a port nobody listens on.
    let (server, at) = silent();
    drop(server);
    let http = Http::waiting(std::time::Duration::from_secs(5)).unwrap();
    let r = home.pull_with(&http, &at_link(&at)).result;
    check(r.unwrap_err(), "refused", "Umami could not be reached");

    // A timeout, from the real client: a server that takes the call and never answers.
    let (server, at) = silent();
    let http = Http::waiting(std::time::Duration::from_millis(300)).unwrap();
    let r = home.pull_with(&http, &at_link(&at)).result;
    check(r.unwrap_err(), "timeout", "Umami could not be reached");
    drop(server);

    // A transport whose own error names the URL it was given, the code in it.
    let r = home.pull(&Fake::default()).result;
    check(
        r.unwrap_err(),
        "an error naming the URL",
        "Umami could not be reached",
    );

    // A 500 whose body holds the code.
    let share = format!("{BASE}/api/share/{CODE}");
    let r = home
        .pull(&fake().on(&share, 500, &format!("no share {CODE}")))
        .result;
    check(r.unwrap_err(), "500", "Umami answered 500");
}

#[test]
fn http_get_s_own_error_holds_neither_the_path_nor_the_code() {
    let (server, at) = silent();
    drop(server);
    let http = Http::new().unwrap();
    let url = format!("http://{at}/api/share/{CODE}");
    match http.get(&url, &[]) {
        Err(Fault::Unreached(why)) => {
            assert!(!why.contains("api/share"), "{why}");
            assert!(!why.contains(CODE), "{why}");
        }
        other => panic!("{:?}", other.map(|r| r.status)),
    }
}

#[test]
fn a_redirect_is_not_followed() {
    use std::io::{Read, Write};
    let (second, there) = silent();
    second.set_nonblocking(true).unwrap();
    let (first, here) = silent();
    let serve = std::thread::spawn(move || {
        let (mut c, _) = first.accept().unwrap();
        let mut asked = [0u8; 4096];
        let _ = c.read(&mut asked).unwrap();
        let moved = format!(
            "HTTP/1.1 302 Found\r\nLocation: http://{there}/next\r\nContent-Length: 0\r\n\
             Connection: close\r\n\r\n"
        );
        c.write_all(moved.as_bytes()).unwrap();
    });
    let token = token();
    let headers = [("x-umami-share-token", token.as_str())];
    let reply = Http::new()
        .unwrap()
        .get(&format!("http://{here}/api/websites/x/stats"), &headers)
        .unwrap_or_else(|f| panic!("{f:?}"));
    serve.join().unwrap();
    assert_eq!(reply.status, 302);
    let reached = second.accept();
    assert!(
        matches!(&reached, Err(e) if e.kind() == std::io::ErrorKind::WouldBlock),
        "the second server was called"
    );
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
fn a_share_without_the_overview_says_what_to_turn_on() {
    let home = Home::new(&[]);
    for t in [
        fake().on(&stats_url(), 401, "{}"),
        fake().on(&metric_url("referrer"), 401, "{}"),
    ] {
        let e = format!("{:#}", home.pull(&t).result.unwrap_err());
        assert!(
            e.contains("turn Overview on for this share in Umami"),
            "{e}"
        );
        assert!(e.contains("nothing was written"), "{e}");
    }
}

#[test]
fn a_metric_row_with_no_name_is_refused() {
    let home = Home::new(&["/pricing"]);
    for rows in [
        r#"[{"name":"/pricing","y":3}]"#,
        r#"[{"x":"","y":3}]"#,
        r#"[{"x":4,"y":3}]"#,
    ] {
        let ran = home.pull(&fake().on(&metric_url("path"), 200, rows));
        let e = format!("{:#}", ran.result.unwrap_err());
        assert!(e.contains("a metric row has no name"), "{e}");
        assert!(e.contains("nothing was written"), "{e}");
        assert!(!home.note_path().exists());
    }
}

#[test]
fn a_named_page_with_no_visits_says_zero() {
    let home = Home::new(&["/thank-you", "/pricing"]);
    home.pull(&fake()).result.unwrap();
    let note = home.note();
    assert!(note.contains("| `/thank-you` | 3 |"), "{note}");
    assert!(note.contains("| `/pricing` | 0 |"), "{note}");
}

#[test]
fn a_named_page_outside_a_full_list_is_not_called_zero() {
    let home = Home::new(&["/pricing"]);
    let full: Vec<String> = (0..500)
        .map(|n| format!(r#"{{"x":"/p{n}","y":{}}}"#, 600 - n))
        .collect();
    let note = home.note_of(&format!("[{}]", full.join(",")));
    assert!(
        note.contains("| `/pricing` | not in the first 500 pages |"),
        "{note}"
    );
    assert!(!note.contains("| `/pricing` | 0 |"), "{note}");
}

#[test]
fn a_named_page_matches_with_or_without_its_last_slash() {
    let home = Home::new(&["/thank-you"]);
    let note = home.note_of(r#"[{"x":"/thank-you/","y":3},{"x":"/","y":2}]"#);
    assert_eq!(note.matches("| `/thank-you` | 3 |").count(), 2, "{note}");
    assert!(note.contains("| `/` | 2 |"), "{note}");
}

#[test]
fn rows_that_differ_only_after_a_hash_are_one_row() {
    let home = Home::new(&["/"]);
    let note = home.note_of(
        r#"[{"x":"/","y":40},{"x":"/#contact","y":12},{"x":"/#about","y":9},{"x":"/a","y":10}]"#,
    );
    assert_eq!(note.matches("| `/` | at least 40 |").count(), 2, "{note}");
    assert_eq!(note.matches("| `/` |").count(), 2, "{note}");
    assert!(note.contains("| `/a` | 10 |"), "{note}");
    // Merged first, so the merged row takes one place in the ten.
    let rows: Vec<String> = (0..12)
        .map(|n| {
            format!(
                r#"{{"x":"/{}#{n}","y":{}}},{{"x":"/p{n}","y":1}}"#,
                "x",
                50 - n
            )
        })
        .collect();
    let note = home.note_of(&format!("[{}]", rows.join(",")));
    assert_eq!(note.matches("| `/x` | at least 50 |").count(), 1, "{note}");
    assert!(note.contains("| `/p0` | 1 |"), "{note}");
}

#[test]
fn two_long_paths_that_start_alike_stay_two_rows() {
    let home = Home::new(&[]);
    let long = format!("/{}", "a".repeat(150));
    let note = home.note_of(&format!(
        r#"[{{"x":"{long}1","y":5}},{{"x":"{long}2","y":4}}]"#
    ));
    let rows: Vec<&str> = note.lines().filter(|l| l.starts_with("| `/aaa")).collect();
    assert_eq!(rows.len(), 2, "{note}");
    assert!(
        rows[0].ends_with("| 5 |") && rows[1].ends_with("| 4 |"),
        "{rows:?}"
    );
    assert!(!note.contains("at least"), "{note}");
}

#[test]
fn a_path_that_looks_like_a_key_does_not_stop_the_note() {
    let home = Home::new(&[]);
    // Put together here, so no key shaped text sits in the source.
    let key = ["AKIA", &"Q".repeat(16)].concat();
    let note = home.note_of(&format!(r#"[{{"x":"/{key}","y":1}},{{"x":"/","y":9}}]"#));
    assert!(!note.contains(&key), "{note}");
    assert!(
        note.contains("| (hidden, it looks like a key) | 1 |"),
        "{note}"
    );
    assert!(note.contains("| 52 | 45 | 120 |"), "{note}");
    assert!(note.contains("| `/` | 9 |"), "{note}");
}

#[test]
fn a_path_from_a_stranger_is_never_html_or_an_address() {
    let home = Home::new(&[]);
    let note = home.note_of(
        r#"[{"x":"/<img src=//evil.example/x.png>","y":2},{"x":"/a https://evil.example/login","y":1},
            {"x":"/`<b>`x","y":1}]"#,
    );
    assert!(
        note.contains("| `/<img src=//evil.example/x.png>` | 2 |"),
        "{note}"
    );
    assert!(
        note.contains("| `/a https://evil.example/login` | 1 |"),
        "{note}"
    );
    assert!(note.contains("| `/<b>x` | 1 |"), "{note}");
    for line in note
        .lines()
        .filter(|l| l.contains("evil.example") || l.contains("<b>"))
    {
        assert_eq!(line.matches('`').count(), 2, "{line}");
    }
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
    for line in note.lines().filter(|l| l.starts_with("| `/a")) {
        assert_eq!(line.matches('|').count(), 3, "{line}");
    }
    assert!(
        note.contains("| `/a/b ((secret)) red /two` | 5 |"),
        "{note}"
    );
    assert!(note.contains("| `evil.example / ((y))` | 1 |"), "{note}");
}

#[test]
fn a_query_in_a_path_is_dropped() {
    let home = Home::new(&["/thank-you"]);
    let note = home.note_of(
        r#"[{"x":"/signup?email=someone@example.invalid","y":7},{"x":"/a#b","y":1},{"x":"/thank-you?ref=x","y":3}]"#,
    );
    assert!(!note.contains("someone@example.invalid"), "{note}");
    assert!(!note.contains('?'), "{note}");
    assert!(note.contains("| `/signup` | 7 |"), "{note}");
    assert!(note.contains("| `/a` | 1 |"), "{note}");
    assert_eq!(note.matches("| `/thank-you` | 3 |").count(), 2, "{note}");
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
    // A week with visits says nothing of the script.
    home.pull(&fake()).result.unwrap();
    assert!(!home.note().contains("script"));
}

#[test]
fn a_week_of_zeros_never_replaces_a_note_with_visits() {
    let home = Home::new(&[]);
    home.pull(&fake()).result.unwrap();
    let before = home.note();
    let zeros = r#"{"pageviews":0,"visitors":0,"visits":0}"#;
    let ran = home.pull(&fake().on(&stats_url(), 200, zeros));
    ran.result.unwrap();
    assert!(
        ran.said.contains(
            "2026-W51.md: kept as it was; it holds more page views than this pull read; to take \
             this pull instead, delete the note and pull again, and lines you added to it go too"
        ),
        "{}",
        ran.said
    );
    assert_eq!(home.note(), before);
    assert_eq!(ran.indexed, 0);
    // As many page views or more replaces it.
    let more = STATS.replace("\"pageviews\":120", "\"pageviews\":130");
    home.pull(&fake().on(&stats_url(), 200, &more))
        .result
        .unwrap();
    assert!(home.note().contains("| 52 | 45 | 130 |"));
}

#[test]
fn another_sites_pull_keeps_the_first_note() {
    let home = Home::new(&[]);
    home.pull(&fake()).result.unwrap();
    let before = home.note();
    let more = STATS.replace("\"pageviews\":120", "\"pageviews\":900");
    let span = Week::of(jiff::civil::date(2026, 12, 16))
        .millis(&TimeZone::UTC)
        .unwrap();
    let other = "9f8e7d6c-other";
    let stats = format!(
        "{BASE}/api/websites/{other}/stats?startAt={}&endAt={}",
        span.0, span.1
    );
    let ran = home.pull(&fake_for(other, span).on(&stats, 200, &more));
    ran.result.unwrap();
    assert!(
        ran.said
            .contains("kept as it was; it is for another website"),
        "{}",
        ran.said
    );
    assert!(
        ran.said.contains(
            "to take this pull instead, delete the note and pull again, and lines you added to \
             it go too"
        ),
        "{}",
        ran.said
    );
    assert_eq!(home.note(), before);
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
fn a_week_not_begun_is_refused() {
    let home = Home::new(&[]);
    let t = fake();
    let ran = home.pull_on(&t, &kept(), Some(jiff::civil::date(2027, 1, 5)));
    let e = format!("{:#}", ran.result.unwrap_err());
    assert!(
        e.contains("the week 2027-W01 has not begun; nothing was written"),
        "{e}"
    );
    assert!(
        t.calls.borrow().is_empty(),
        "Umami was asked of a week to come"
    );
}

#[test]
fn a_week_not_over_says_so() {
    let home = Home::new(&[]);
    let day = jiff::civil::date(2026, 12, 22);
    let span = Week::of(day).millis(&TimeZone::UTC).unwrap();
    let ran = home.pull_on(&fake_for(super::tests::SITE, span), &kept(), Some(day));
    ran.result.unwrap();
    let words = "This week is not over; read it again after Sunday.";
    assert!(ran.said.contains(words), "{}", ran.said);
    let note =
        std::fs::read_to_string(home.dir.path().join("vault/feeds/umami/2026-W52.md")).unwrap();
    assert!(note.contains(words), "{note}");
    // A week that is over says nothing of it.
    let ran = home.pull(&fake());
    assert!(!ran.said.contains(words));
    assert!(!home.note().contains(words));
}

#[test]
fn one_of_each_is_said_as_one() {
    let home = Home::new(&[]);
    let one = r#"{"pageviews":1,"visitors":1,"visits":1}"#;
    let ran = home.pull(&fake().on(&stats_url(), 200, one));
    assert!(
        ran.said
            .contains("Umami, week 2026-W51: 1 visit, 1 visitor, 1 page view."),
        "{}",
        ran.said
    );
}

#[test]
fn a_long_path_cut_into_a_key_shape_does_not_stop_the_note() {
    for odd in [
        format!("/{}token=abc defg", "a".repeat(87)),
        format!("/token={{{}}}", "a".repeat(100)),
    ] {
        let home = Home::new(&[]);
        let note = home.note_of(&format!(r#"[{{"x":"{odd}","y":1}},{{"x":"/","y":9}}]"#));
        assert!(
            note.contains("| (hidden, it looks like a key) | 1 |"),
            "{note}"
        );
        assert!(note.contains("| 52 | 45 | 120 |"), "{note}");
    }
    let home = Home::new(&[]);
    // A real key past what is shown is hidden too, though the cut leaves none of it.
    let key = ["AKIA", &"Q".repeat(16)].concat();
    let note = home.note_of(&format!(
        r#"[{{"x":"/{}{key}","y":1}},{{"x":"/","y":9}}]"#,
        "a".repeat(100)
    ));
    assert!(
        note.contains("| (hidden, it looks like a key) | 1 |"),
        "{note}"
    );
}

#[test]
fn a_count_from_a_full_list_says_at_least() {
    let home = Home::new(&["/thank-you"]);
    let mut rows: Vec<String> = (0..499)
        .map(|n| format!(r#"{{"x":"/p{n}","y":{}}}"#, 600 - n))
        .collect();
    rows.push(r#"{"x":"/thank-you#form","y":3}"#.into());
    let note = home.note_of(&format!("[{}]", rows.join(",")));
    assert!(note.contains("| `/thank-you` | at least 3 |"), "{note}");
    assert!(note.contains("| `/p0` | at least 600 |"), "{note}");
}

#[test]
fn a_full_list_that_folds_is_still_full() {
    let home = Home::new(&["/pricing"]);
    let mut rows: Vec<String> = (0..499)
        .map(|n| format!(r#"{{"x":"/p{n}","y":{}}}"#, 600 - n))
        .collect();
    rows.push(r#"{"x":"/p0#a","y":1}"#.into());
    let note = home.note_of(&format!("[{}]", rows.join(",")));
    assert!(
        note.contains("| `/pricing` | not in the first 500 pages |"),
        "{note}"
    );
}

#[test]
fn rows_that_differ_only_by_a_backtick_are_one_row() {
    let home = Home::new(&["/pricing"]);
    let note =
        home.note_of(r#"[{"x":"/pricing","y":7},{"x":"/pricing`","y":1},{"x":"/a`/","y":2}]"#);
    assert_eq!(
        note.matches("| `/pricing` | at least 7 |").count(),
        2,
        "{note}"
    );
    assert_eq!(note.matches("`/pricing`").count(), 2, "{note}");
    assert!(note.contains("| `/a` | 2 |"), "{note}");
}

#[test]
fn stats_without_a_count_are_refused() {
    let home = Home::new(&[]);
    let ran = home.pull(&fake().on(&stats_url(), 200, r#"{"pageviews":120,"visitors":45}"#));
    let e = format!("{:#}", ran.result.unwrap_err());
    assert!(e.contains("the stats gave no visits"), "{e}");
    assert!(e.contains("nothing was written"), "{e}");
    assert!(!home.note_path().exists());
}

#[test]
fn a_metric_row_with_no_count_is_refused() {
    let home = Home::new(&[]);
    for rows in [r#"[{"x":"/pricing"}]"#, r#"[{"x":"/pricing","y":null}]"#] {
        let ran = home.pull(&fake().on(&metric_url("path"), 200, rows));
        let e = format!("{:#}", ran.result.unwrap_err());
        assert!(e.contains("a metric row has no count"), "{e}");
        assert!(!home.note_path().exists());
    }
}

#[test]
fn a_website_id_that_is_not_an_id_is_refused() {
    let home = Home::new(&[]);
    let share = super::tests::share_body().replace(super::tests::SITE, "../../x");
    let t = fake().on(&format!("{BASE}/api/share/{CODE}"), 200, &share);
    let e = format!("{:#}", home.pull(&t).result.unwrap_err());
    assert!(e.contains("the website id is not an id"), "{e}");
    assert_eq!(t.urls(), [format!("{BASE}/api/share/{CODE}")]);
}

#[test]
fn the_same_week_pulled_twice_is_up_to_date() {
    let home = Home::new(&[]);
    home.pull(&fake()).result.unwrap();
    let ran = home.pull(&fake());
    ran.result.unwrap();
    assert!(
        ran.said.contains("2026-W51.md: already up to date"),
        "{}",
        ran.said
    );
}
