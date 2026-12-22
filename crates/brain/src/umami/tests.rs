//! Every answer here is invented, in the shape Umami 3.4.1's source gives: no real server, site,
//! share or token. The link and token are put together at run time.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io;

use jiff::civil::date;
use jiff::tz::TimeZone;

use super::client::{Client, Reply, Transport, count};
use super::{Link, Secrets};
use crate::feed::Fault;
use crate::feed::Week;

pub(super) const CODE: &str = "Zq9fakeSHAREcode";
pub(super) const BASE: &str = "https://stats.example.invalid";
pub(super) const SITE: &str = "0b1c2d3e-site";

pub(super) fn link() -> String {
    format!("{BASE}/share/{CODE}")
}

/// The token a share answers, put together so no token shaped text sits here.
pub(super) fn token() -> String {
    ["tok", "fake", "NOT", "a", "real", "token", "x9"].join(".")
}

pub(super) fn share_body() -> String {
    format!(
        r#"{{"shareId":"s1","shareType":1,"parameters":{{}},"websiteId":"{SITE}","token":"{}"}}"#,
        token()
    )
}

pub(super) const STATS: &str = r#"{"pageviews":120,"visitors":"45","visits":52,"bounces":20,
  "totaltime":3600,"comparison":{"pageviews":100,"visitors":40,"visits":44,"bounces":18,"totaltime":3000}}"#;
pub(super) const PATHS: &str =
    r#"[{"x":"/","y":40},{"x":"/blog/frost","y":"12"},{"x":"/thank-you?ref=mail","y":3}]"#;
pub(super) const SOURCES: &str = r#"[{"x":"example.com","y":9},{"x":"search.example","y":4}]"#;

/// A week in December 2026, in UTC: its first and last millisecond.
pub(super) const WEEK_FROM: i64 = 1_797_206_400_000;
pub(super) const WEEK_TO: i64 = 1_797_811_199_999;

pub(super) fn stats_url() -> String {
    format!("{BASE}/api/websites/{SITE}/stats?startAt={WEEK_FROM}&endAt={WEEK_TO}")
}

pub(super) fn metric_url(kind: &str) -> String {
    format!(
        "{BASE}/api/websites/{SITE}/metrics?type={kind}&limit=500&startAt={WEEK_FROM}&endAt={WEEK_TO}"
    )
}

/// One call: its url and the headers sent with it.
pub(super) type Call = (String, Vec<(String, String)>);

/// Answers each url, and keeps every call with its headers.
#[derive(Default)]
pub(super) struct Fake {
    answers: RefCell<BTreeMap<String, (u16, String)>>,
    pub(super) calls: RefCell<Vec<Call>>,
}

impl Fake {
    pub(super) fn on(self, url: &str, status: u16, body: &str) -> Fake {
        self.answers
            .borrow_mut()
            .insert(url.to_string(), (status, body.to_string()));
        self
    }

    pub(super) fn urls(&self) -> Vec<String> {
        self.calls.borrow().iter().map(|(u, _)| u.clone()).collect()
    }
}

impl Transport for Fake {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Reply, Fault> {
        self.calls.borrow_mut().push((
            url.to_string(),
            headers
                .iter()
                .map(|(n, v)| (n.to_string(), v.to_string()))
                .collect(),
        ));
        let (status, body) = self
            .answers
            .borrow()
            .get(url)
            .cloned()
            .ok_or(Fault::Unreached(format!("no answer for {url}")))?;
        Ok(Reply { status, body })
    }
}

/// Umami, answering a whole pull of the December week.
pub(super) fn fake() -> Fake {
    Fake::default()
        .on(&format!("{BASE}/api/share/{CODE}"), 200, &share_body())
        .on(&stats_url(), 200, STATS)
        .on(&metric_url("path"), 200, PATHS)
        .on(&metric_url("referrer"), 200, SOURCES)
}

#[derive(Default)]
pub(super) struct FakeStore {
    pub(super) kept: RefCell<Option<String>>,
}

impl Secrets for FakeStore {
    fn store(&self, link: &Link) -> io::Result<()> {
        *self.kept.borrow_mut() = Some(link.text().to_string());
        Ok(())
    }
    fn load(&self) -> io::Result<Option<Link>> {
        Ok(self
            .kept
            .borrow()
            .as_deref()
            .map(|l| Link::parse(l).unwrap()))
    }
    fn forget(&self) -> io::Result<()> {
        *self.kept.borrow_mut() = None;
        Ok(())
    }
}

pub(super) fn kept() -> FakeStore {
    let s = FakeStore::default();
    *s.kept.borrow_mut() = Some(link());
    s
}

#[test]
fn counts_read_as_numbers_or_strings() {
    let v = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
    assert_eq!(count(&v("45")), Some(45));
    assert_eq!(count(&v(r#""45""#)), Some(45));
    assert_eq!(
        count(&v(r#""9007199254740993""#)),
        Some(9_007_199_254_740_993)
    );
    for not in [
        r#""""#, r#""4.5""#, r#""-3""#, "-3", "4.5", "null", r#""x""#,
    ] {
        assert_eq!(count(&v(not)), None, "{not}");
    }
    let l = Link::parse(&link()).unwrap();
    let t = fake();
    let client = Client {
        transport: &t,
        link: &l,
    };
    let share = client.share().unwrap();
    let stats = client.stats(&share, (WEEK_FROM, WEEK_TO)).unwrap();
    assert_eq!((stats.views, stats.visitors, stats.visits), (120, 45, 52));
    let paths = client
        .metrics(&share, "path", (WEEK_FROM, WEEK_TO))
        .unwrap();
    assert_eq!(paths[1], ("/blog/frost".to_string(), 12));
}

#[test]
fn the_week_ends_before_the_next_begins() {
    let utc = Week::of(date(2026, 12, 16)).millis(&TimeZone::UTC).unwrap();
    assert_eq!(utc, (WEEK_FROM, WEEK_TO));
    let next = Week::of(date(2026, 12, 23)).millis(&TimeZone::UTC).unwrap();
    assert_eq!(utc.1 + 1, next.0, "a millisecond lost or read twice");
    // Central Europe leaves summer time on Sunday 25 October 2026: that week is 169 hours.
    let cet = TimeZone::posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
    let (from, to) = Week::of(date(2026, 10, 21)).millis(&cet).unwrap();
    assert_eq!(to - from + 1, 169 * 3_600_000);
    assert_eq!(
        from,
        "2026-10-18T22:00:00Z"
            .parse::<jiff::Timestamp>()
            .unwrap()
            .as_millisecond()
    );
    let after = Week::of(date(2026, 10, 28)).millis(&cet).unwrap();
    assert_eq!(to + 1, after.0);
}
