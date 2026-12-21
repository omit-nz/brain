//! Every reply here is invented, in the shape the client brain copies from reads: no real
//! account, post or key.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use jiff::Timestamp;
use jiff::civil::date;
use jiff::tz::TimeZone;

use super::client::{Api, Client, PER_MINUTE, Pace, Reply, Transport};
use super::pull::{Ask, Got, Origin, Week, pull};
use super::{Key, Secrets};
use crate::import::provider::write;

/// The fake key, put together at run time so no key shaped text sits in the repository.
pub(super) fn test_key() -> String {
    ["zk", "live", "Q7fake", "KEY", "doNotUse", "0123456789"].join("_")
}
pub(super) const BASE: &str = "https://zernio.invalid/api/v1";
pub(super) const BASE2: &str = "https://api.zernio.invalid/v2";
pub(super) const API: Api<'static> = Api {
    v1: BASE,
    v2: BASE2,
};

/// Answers each url from a queue (the last answer repeats), keeps every call with when it was
/// made, and is the clock: a wait moves it on, and each call takes 50 ms.
#[derive(Default)]
pub(super) struct Fake {
    answers: RefCell<BTreeMap<String, Vec<(u16, String)>>>,
    pub(super) calls: RefCell<Vec<(String, String, u64)>>,
    clock: Cell<u64>,
}

impl Fake {
    /// What a v1 `path` answers, in place of any answer before.
    pub(super) fn on(self, path: &str, status: u16, body: &str) -> Fake {
        self.at(&format!("{BASE}{path}"), vec![(status, body.to_string())])
    }

    pub(super) fn on_v2(self, path: &str, status: u16, body: &str) -> Fake {
        self.at(&format!("{BASE2}{path}"), vec![(status, body.to_string())])
    }

    pub(super) fn at(self, url: &str, queue: Vec<(u16, String)>) -> Fake {
        self.answers.borrow_mut().insert(url.to_string(), queue);
        self
    }

    pub(super) fn asked(&self, path: &str) -> bool {
        let url = format!("{BASE}{path}");
        self.calls.borrow().iter().any(|(u, _, _)| *u == url)
    }
}

impl Transport for Fake {
    fn get(&self, url: &str, key: &str) -> Result<Reply, String> {
        let now = self.clock.get();
        self.calls
            .borrow_mut()
            .push((url.to_string(), key.to_string(), now));
        self.clock.set(now + 50);
        let mut answers = self.answers.borrow_mut();
        let queue = answers.get_mut(url).ok_or(format!("no answer for {url}"))?;
        let (status, body) = if queue.len() > 1 {
            queue.remove(0)
        } else {
            queue[0].clone()
        };
        Ok(Reply {
            status,
            body,
            retry_after: None,
        })
    }
}

impl Pace for Fake {
    fn now_ms(&self) -> u64 {
        self.clock.get()
    }
    fn wait_ms(&self, ms: u64) {
        self.clock.set(self.clock.get() + ms);
    }
}

#[derive(Default)]
pub(super) struct FakeSecrets {
    pub(super) kept: RefCell<Option<String>>,
    pub(super) refuse: bool,
}

impl Secrets for FakeSecrets {
    fn store(&self, key: &Key) -> io::Result<()> {
        if self.refuse {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "no secret store here",
            ));
        }
        *self.kept.borrow_mut() = Some(key.expose().to_string());
        Ok(())
    }

    fn load(&self) -> io::Result<Option<Key>> {
        Ok(self
            .kept
            .borrow()
            .as_deref()
            .map(|k| Key::parse(k).unwrap()))
    }

    fn forget(&self) -> io::Result<()> {
        *self.kept.borrow_mut() = None;
        Ok(())
    }
}

/// Shapes as Zernio's published OpenAPI gives them (v1 for accounts, posts and analytics, v2 for
/// external posts); every value is invented. Usernames carry their `@`, as the spec's examples do.
pub(super) const ACCOUNTS: &str = r#"{"accounts":[
  {"_id":"acc_ig","platform":"instagram","profileId":{"_id":"prof_1","name":"Garden","slug":"garden"},
   "username":"@garden.notes","displayName":"Garden Notes","isActive":true,"followersCount":1520},
  {"_id":"acc_yt","platform":"youtube","profileId":{"_id":"prof_1","name":"Garden","slug":"garden"},
   "displayName":"Garden Notes Video","isActive":true},
  {"_id":"acc_other","platform":"instagram","profileId":{"_id":"prof_2","name":"Side","slug":"side"},
   "username":"@side.project","isActive":true,"followersCount":80}],
 "hasAnalyticsAccess":true}"#;

/// Two pages. Page 1: a post to Instagram and YouTube, one to Instagram that Zernio is still
/// counting, one on an account not ticked. Page 2: a LinkedIn only post, a draft with no time,
/// and one booked for the week after.
pub(super) const POSTS_1: &str = r#"{"posts":[
  {"_id":"p1","content":"Planting the | winter beds today","status":"published",
   "scheduledFor":"2026-12-15T09:00:00.000Z","publishedAt":"2026-12-15T09:00:05.000Z",
   "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig","platformPostId":"ig1",
                 "publishedAt":"2026-12-15T09:00:05.000Z"},
                {"platform":"youtube","status":"published","publishedAt":"2026-12-15T09:00:06.000Z",
                 "accountId":{"_id":"acc_yt","platform":"youtube","profileId":"prof_1","isActive":true}}]},
  {"_id":"p2","content":"Seed swap this weekend","status":"published",
   "scheduledFor":"2026-12-17T18:30:00.000Z","publishedAt":"2026-12-17T18:30:04.000Z",
   "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig"}]},
  {"_id":"p3","content":"Side project","status":"published","scheduledFor":"2026-12-16T10:00:00.000Z",
   "platforms":[{"platform":"instagram","status":"published","accountId":"acc_other"}]}],
 "pagination":{"page":1,"limit":100,"total":6,"pages":2}}"#;
pub(super) const POSTS_2: &str = r#"{"posts":[
  {"_id":"p4","content":"Only on another network","status":"published","scheduledFor":"2026-12-16T10:00:00.000Z",
   "platforms":[{"platform":"linkedin","status":"published","accountId":"acc_ig"}]},
  {"_id":"p5","content":"An idea for later","status":"draft",
   "platforms":[{"platform":"instagram","status":"pending","accountId":"acc_ig"}]},
  {"_id":"p6","content":"Next week","status":"scheduled","scheduledFor":"2026-12-22T10:00:00.000Z",
   "platforms":[{"platform":"instagram","status":"pending","accountId":"acc_ig"}]}],
 "pagination":{"page":2,"limit":100,"total":6,"pages":2}}"#;
/// The single post answer: each platform's `status` (published or failed) and `syncStatus`
/// (synced, pending or unavailable). Instagram's `views` is null.
pub(super) const P1_NUMBERS: &str = r#"{"postId":"p1","status":"published","syncStatus":"synced","platformAnalytics":[
  {"platform":"instagram","status":"published","syncStatus":"synced","accountId":"acc_ig",
   "platformPostId":"ig1","errorMessage":null,
   "analytics":{"likes":42,"comments":5,"reach":610,"saves":7,"views":null}},
  {"platform":"youtube","status":"published","syncStatus":"synced","accountId":"acc_yt",
   "platformPostId":"yt1","errorMessage":null,
   "analytics":{"likes":9,"comments":0,"views":233}}]}"#;
/// What a 202 holds: the post still syncing.
pub(super) const P2_SYNCING: &str = r#"{"postId":"p2","status":"published","syncStatus":"pending",
 "message":"Analytics are being synced.","platformAnalytics":[
  {"platform":"instagram","status":"published","syncStatus":"pending","accountId":"acc_ig","analytics":null}]}"#;

/// Native posts, API v2, every field the spec requires. `n_dup` is the Instagram copy of booked
/// p1 (same `platformPostId`), `n1` is published natively this week, `n_old` the week before.
pub(super) const NATIVE_IG: &str = r#"{"data":[
  {"id":"n_dup","platform":"instagram","platformPostId":"ig1","platformPostUrl":null,
   "content":"Planting the winter beds today","publishedAt":"2026-12-15T09:00:05.000Z",
   "mediaType":null,"thumbnailUrl":null,"mediaItems":[],"mediaProductType":null,
   "isAiGenerated":null,"isSharedToFeed":null,"mediaAudioType":null},
  {"id":"n1","platform":"instagram","platformPostId":"ig9","platformPostUrl":null,
   "content":"Frost on the kale this morning","publishedAt":"2026-12-18T07:15:00.000Z",
   "mediaType":null,"thumbnailUrl":null,"mediaItems":[],"mediaProductType":null,
   "isAiGenerated":null,"isSharedToFeed":null,"mediaAudioType":null}],
 "pagination":{"nextCursor":"c2","hasMore":true}}"#;
pub(super) const NATIVE_IG_2: &str = r#"{"data":[
  {"id":"n_old","platform":"instagram","platformPostId":"ig8","platformPostUrl":null,
   "content":"Last week","publishedAt":"2026-12-09T07:15:00.000Z",
   "mediaType":null,"thumbnailUrl":null,"mediaItems":[],"mediaProductType":null,
   "isAiGenerated":null,"isSharedToFeed":null,"mediaAudioType":null}],
 "pagination":{"nextCursor":null,"hasMore":false}}"#;
pub(super) const NONE_V2: &str = r#"{"data":[],"pagination":{"nextCursor":null,"hasMore":false}}"#;
pub(super) const N1_NUMBERS: &str = r#"{"postId":"n1","status":"published","syncStatus":"synced","isExternal":true,
 "platformAnalytics":[{"platform":"instagram","status":"published","syncStatus":"synced",
  "accountId":"acc_ig","analytics":{"likes":30,"comments":2,"reach":400}}]}"#;

pub(super) fn fake() -> Fake {
    Fake::default()
        .on("/accounts", 200, ACCOUNTS)
        .on("/posts?limit=100&page=1", 200, POSTS_1)
        .on("/posts?limit=100&page=2", 200, POSTS_2)
        .on("/analytics?postId=p1", 200, P1_NUMBERS)
        .on("/analytics?postId=p2", 202, P2_SYNCING)
        .on("/analytics?postId=n1", 200, N1_NUMBERS)
        .on_v2("/accounts/acc_ig/external-posts?limit=100", 200, NATIVE_IG)
        .on_v2(
            "/accounts/acc_ig/external-posts?limit=100&cursor=c2",
            200,
            NATIVE_IG_2,
        )
        .on_v2("/accounts/acc_yt/external-posts?limit=100", 200, NONE_V2)
        .on_v2("/accounts/acc_other/external-posts?limit=100", 200, NONE_V2)
}

pub(super) fn chosen() -> Vec<String> {
    vec!["acc_ig".into(), "acc_yt".into()]
}

pub(super) fn run(t: &Fake, chosen: &[String]) -> super::pull::Pulled {
    let key = Key::parse(&test_key()).unwrap();
    pull(&Ask {
        client: Client::new(t, API, &key, t),
        chosen,
        week: Week::of(date(2026, 12, 16)),
        now: "2026-12-21T08:00:00Z".parse::<Timestamp>().unwrap(),
        tz: &TimeZone::UTC,
        me: "me",
    })
    .unwrap()
}

pub(super) fn note_text(p: &super::pull::Pulled) -> String {
    p.note.as_ref().unwrap().text.clone()
}

#[test]
fn pull_maps_posts_and_numbers_from_recorded_responses() {
    let p = run(&fake(), &chosen());
    let text = note_text(&p);
    assert_eq!(
        p.note.as_ref().unwrap().rel,
        Path::new("feeds/zernio/2026-W51.md")
    );
    assert!(
        text.contains("title: Zernio posts, week 2026-W51"),
        "{text}"
    );
    assert!(
        text.contains("| 2026-12-15 | instagram | booked | @garden.notes | Planting the / winter beds today | 42 | 5 | no data | 610 | 7 |"),
        "{text}"
    );
    assert!(
        text.contains("| 2026-12-15 | youtube | booked | Garden Notes Video | Planting the / winter beds today | 9 | 0 | 233 | no data | no data |"),
        "{text}"
    );
    assert!(
        text.contains("- instagram @garden.notes: followers 1520"),
        "{text}"
    );
    assert!(
        text.contains("- youtube Garden Notes Video: followers no data"),
        "{text}"
    );
    assert!(!text.contains("Only on another network"), "{text}");
    assert!(!text.contains("Next week"), "{text}");
    // A draft with no time is in no week, and is not a post that lost its time.
    assert!(!text.contains("An idea for later"), "{text}");
    assert!(!text.contains("have no time"), "{text}");
    assert!(!text.contains("@@"), "{text}");
}

#[test]
fn unsynced_analytics_say_pending_not_zero() {
    // 202 is the one answer that means still syncing; its body says so too.
    let syncing = P2_SYNCING.replace("\"p2\"", "\"p1\"");
    let p = run(&fake().on("/analytics?postId=p1", 202, &syncing), &chosen());
    assert!(
        p.rows
            .iter()
            .filter(|r| r.post != "n1")
            .all(|r| r.got == Got::Pending),
        "{:?}",
        p.rows
    );
    let text = note_text(&p);
    let seed = text.lines().find(|l| l.contains("Seed swap")).unwrap();
    assert!(
        seed.ends_with("| pending | pending | pending | pending | pending |"),
        "{seed}"
    );
    let rows: Vec<&str> = text.lines().filter(|l| l.starts_with("| 2026")).collect();
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().all(|l| !l.contains("| 0 |")), "{rows:?}");
}

#[test]
fn quota_exhausted_says_try_again_after_reset() {
    let quota =
        r#"{"error":"quota","details":{"quotaExhausted":true,"resetsAt":"2026-12-22T00:00:00Z"}}"#;
    let p = run(&Fake::default().on("/accounts", 429, quota), &chosen());
    assert!(p.note.is_none());
    assert_eq!(
        p.lines,
        ["Zernio's quota is used up; try again after 2026-12-22T00:00:00Z."]
    );

    let mid = fake().on("/analytics?postId=p1", 429, quota);
    let p = run(&mid, &chosen());
    assert!(
        p.lines
            .iter()
            .any(|l| l.contains("try again after 2026-12-22T00:00:00Z")),
        "{:?}",
        p.lines
    );
    assert!(p.rows.iter().all(|r| r.got == Got::NotRead), "{:?}", p.rows);
    assert!(
        !mid.asked("/analytics?postId=p2"),
        "asked again after the quota ran out"
    );
}

#[test]
fn one_post_two_platforms_gives_two_rows() {
    let p = run(&fake(), &chosen());
    let p1: Vec<&str> = p
        .rows
        .iter()
        .filter(|r| r.excerpt.starts_with("Planting"))
        .map(|r| r.platform.as_str())
        .collect();
    assert_eq!(p1, ["instagram", "youtube"]);
}

#[test]
fn accounts_not_ticked_are_never_read() {
    let t = fake().on("/analytics?postId=p3", 200, P1_NUMBERS);
    let p = run(&t, &["acc_ig".to_string()]);
    let text = note_text(&p);
    assert!(
        !t.asked("/analytics?postId=p3"),
        "numbers of an account not ticked were asked for"
    );
    assert!(
        !text.contains("side.project") && !text.contains("Side project"),
        "{text}"
    );
    assert!(!text.contains("| youtube |"), "{text}");
    assert!(
        p.rows.iter().all(|r| r.account == "@garden.notes"),
        "{:?}",
        p.rows
    );
}

#[test]
fn rerun_replaces_the_weeks_note() {
    let vault = tempfile::tempdir().unwrap();
    let first = run(&fake(), &chosen());
    write(vault.path(), &[first.note.unwrap()]).unwrap();
    let counted = fake().on("/analytics?postId=p2", 200, P1_NUMBERS);
    let again = run(&counted, &chosen());
    let out = write(vault.path(), &[again.note.unwrap()]).unwrap();
    assert_eq!(out.updated.len(), 1, "{out:?}");
    let dir = vault.path().join("feeds/zernio");
    let names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["2026-W51.md"]);
    let text = std::fs::read_to_string(dir.join("2026-W51.md")).unwrap();
    let seed = text.lines().find(|l| l.contains("Seed swap")).unwrap();
    assert!(seed.contains("| 42 | 5 |"), "{seed}");
}

#[test]
fn native_posts_are_merged_with_booked_by_post_id() {
    let p = run(&fake(), &chosen());
    let ids: Vec<&str> = p.rows.iter().map(|r| r.post.as_str()).collect();
    // p1 on two platforms, then n1; its native copy n_dup shares p1's platformPostId and is not a
    // second row, and n_old is the week before.
    assert_eq!(ids, ["p1", "p1", "p2", "n1"], "{:?}", p.rows);
    let text = note_text(&p);
    assert_eq!(text.matches("Planting the").count(), 2, "{text}");
    assert!(
        text.contains("| 2026-12-18 | instagram | native | @garden.notes | Frost on the kale this morning | 30 | 2 | no data | 400 | no data |"),
        "{text}"
    );
    assert!(!text.contains("Last week"), "{text}");
}

#[test]
fn rows_say_whether_booked_or_native() {
    let p = run(&fake(), &chosen());
    let origins: Vec<(&str, Origin)> = p.rows.iter().map(|r| (r.post.as_str(), r.origin)).collect();
    assert_eq!(
        origins,
        [
            ("p1", Origin::Booked),
            ("p1", Origin::Booked),
            ("p2", Origin::Booked),
            ("n1", Origin::Native)
        ]
    );
    assert!(note_text(&p).contains("| Date | Platform | Origin |"));
}

#[test]
fn analytics_calls_stay_under_the_rate_limit() {
    // 150 booked posts this week, each with numbers to read.
    let posts: Vec<String> = (0..150)
        .map(|n| {
            format!(
                r#"{{"_id":"m{n}","content":"post {n}","scheduledFor":"2026-12-16T10:00:00.000Z",
                "platforms":[{{"platform":"instagram","accountId":"acc_ig"}}]}}"#
            )
        })
        .collect();
    let mut t = fake().on(
        "/posts?limit=100&page=1",
        200,
        &format!(
            r#"{{"posts":[{}],"pagination":{{"pages":1}}}}"#,
            posts.join(",")
        ),
    );
    for n in 0..150 {
        t = t.on(&format!("/analytics?postId=m{n}"), 200, N1_NUMBERS);
    }
    // One 429 is waited out and tried once more.
    let busy = r#"{"error":"Rate limit exceeded.","details":{"retryAfterSeconds":12}}"#;
    let url = format!("{BASE}/analytics?postId=m7");
    let t = t.at(&url, vec![(429, busy.into()), (200, N1_NUMBERS.into())]);
    let p = run(&t, &chosen());
    assert_eq!(
        p.rows
            .iter()
            .filter(|r| matches!(r.got, Got::Numbers(_)))
            .count(),
        151
    );
    let calls = t.calls.borrow();
    let times: Vec<u64> = calls.iter().map(|c| c.2).collect();
    let analytics: Vec<u64> = calls
        .iter()
        .filter(|c| c.0.contains("/analytics"))
        .map(|c| c.2)
        .collect();
    let most = |at: &[u64], window: u64| {
        at.iter()
            .map(|s| at.iter().filter(|t| **t >= *s && **t < s + window).count())
            .max()
            .unwrap()
    };
    assert!(
        most(&times, 60_000) <= PER_MINUTE,
        "{} in a minute",
        most(&times, 60_000)
    );
    assert!(most(&times, 60_000) < 60);
    assert!(
        most(&analytics, 10_000) < 60,
        "{} analytics in ten seconds",
        most(&analytics, 10_000)
    );

    // Twice in a row: the pull says try again later.
    let t = fake().at(&format!("{BASE}/accounts"), vec![(429, busy.into())]);
    let key = Key::parse(&test_key()).unwrap();
    let e = Client::new(&t, API, &key, &t).accounts().unwrap_err();
    assert_eq!(e.to_string(), "Zernio is busy; try again later");
    assert_eq!(t.calls.borrow().len(), 2);
}

#[test]
fn status_pending_renders_pending() {
    let pending = r#"{"platformAnalytics":[
      {"platform":"instagram","status":"published","syncStatus":"pending","accountId":"acc_ig",
       "analytics":null}]}"#;
    let p = run(&fake().on("/analytics?postId=p1", 200, pending), &chosen());
    let ig = p
        .rows
        .iter()
        .find(|r| r.post == "p1" && r.platform == "instagram")
        .unwrap();
    assert_eq!(ig.got, Got::Pending, "{:?}", p.rows);
    let text = note_text(&p);
    let line = text
        .lines()
        .find(|l| l.contains("| instagram | booked") && l.contains("Planting"))
        .unwrap();
    assert!(
        line.ends_with("| pending | pending | pending | pending | pending |"),
        "{line}"
    );
}

#[test]
fn unmatched_native_and_booked_both_shown() {
    // The booked post carries no platformPostId, so its native copy cannot be matched by id.
    let unmatched = POSTS_1.replace(r#","platformPostId":"ig1""#, "");
    let p = run(
        &fake().on("/posts?limit=100&page=1", 200, &unmatched),
        &chosen(),
    );
    let planting: Vec<(&str, Origin)> = p
        .rows
        .iter()
        .filter(|r| r.excerpt.contains("winter beds") && r.platform == "instagram")
        .map(|r| (r.post.as_str(), r.origin))
        .collect();
    assert_eq!(
        planting,
        [("p1", Origin::Booked), ("n_dup", Origin::Native)],
        "{:?}",
        p.rows
    );
}
