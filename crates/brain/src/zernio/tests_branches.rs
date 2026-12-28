//! Branches that were right with no test that would see them go: the wait on a 429, the states a
//! post and its platform can be in, and Zernio's ids and times in the note. Every value is
//! invented, as in `tests`.

use jiff::Timestamp;
use jiff::civil::date;
use jiff::tz::TimeZone;

use super::Key;
use super::client::Client;
use super::pull::{Ask, Got, Week, pull};
use super::tests::{ACCOUNTS, API, Fake, NONE_V2, chosen, fake, note_text, run, test_key};
use super::tests_edges::got_for;

/// How long, on the fake clock, reading the accounts took when the first answer was `first`.
fn waited(t: Fake, first: &str) -> u64 {
    let t = t.at(
        "https://zernio.invalid/api/v1/accounts",
        vec![(429, first.into()), (200, ACCOUNTS.into())],
    );
    let key = Key::parse(&test_key()).unwrap();
    Client::new(&t, API, &key, &t).accounts().unwrap();
    t.now()
}

#[test]
fn a_long_retry_after_waits_the_cap_not_hours() {
    let ms = waited(
        Fake::default(),
        r#"{"error":"Rate limit exceeded.","details":{"retryAfterSeconds":40000}}"#,
    );
    assert!((60_000..61_000).contains(&ms), "waited {ms} ms");
}

#[test]
fn the_retry_after_header_is_what_is_waited() {
    let ms = waited(
        Fake::default().retry_after(7),
        r#"{"error":"Rate limit exceeded.","details":{"retryAfterSeconds":12}}"#,
    );
    assert!((7_000..8_000).contains(&ms), "waited {ms} ms");
}

#[test]
fn an_analytics_entry_that_failed_says_failed() {
    let failed = r#"{"postId":"p1","platformAnalytics":[
      {"platform":"instagram","status":"failed","syncStatus":"synced","accountId":"acc_ig",
       "errorMessage":"Media could not be processed.","analytics":{"likes":0}}]}"#;
    let p = run(&fake().on("/analytics?postId=p1", 200, failed), &chosen());
    let ig = p
        .rows
        .iter()
        .find(|r| r.post == "p1" && r.platform == "instagram");
    assert_eq!(ig.map(|r| &r.got), Some(&Got::PostFailed), "{:?}", p.rows);
}

#[test]
fn numbers_with_no_sync_status_are_read() {
    let plain = r#"{"postId":"p1","platformAnalytics":[
      {"platform":"instagram","status":"published","accountId":"acc_ig","analytics":{"likes":42}}]}"#;
    let p = run(&fake().on("/analytics?postId=p1", 200, plain), &chosen());
    let ig = p
        .rows
        .iter()
        .find(|r| r.post == "p1" && r.platform == "instagram");
    assert!(
        matches!(ig.map(|r| &r.got), Some(Got::Numbers(n)) if n.likes == Some(42.0)),
        "{:?}",
        p.rows
    );
}

#[test]
fn a_published_post_with_no_target_status_is_read() {
    let (got, asked) = got_for("published", None);
    assert!(asked);
    assert!(
        matches!(&got, Got::Numbers(n) if n.likes == Some(42.0)),
        "{got:?}"
    );
}

#[test]
fn a_cancelled_post_with_a_pending_target_says_cancelled() {
    assert_eq!(
        got_for("cancelled", Some("pending")),
        (Got::NotOut("cancelled"), false)
    );
}

#[test]
fn a_cancelled_target_of_a_published_post_says_cancelled() {
    assert_eq!(
        got_for("published", Some("cancelled")),
        (Got::NotOut("cancelled"), false)
    );
}

#[test]
fn a_slot_still_ahead_says_not_out_yet() {
    // The pull runs on Tuesday of the same week; the post, with no status from Zernio, is booked
    // for Friday.
    let posts = r#"{"posts":[{"_id":"q1","content":"Friday",
        "scheduledFor":"2026-12-18T09:00:00.000Z",
        "platforms":[{"platform":"instagram","accountId":"acc_ig"}]}],"pagination":{"pages":1}}"#;
    let t = fake()
        .on("/posts?limit=100&page=1&includeHidden=true", 200, posts)
        .on_v2(
            "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
            200,
            NONE_V2,
        );
    let key = Key::parse(&test_key()).unwrap();
    let p = pull(&Ask {
        client: Client::new(&t, API, &key, &t),
        chosen: &chosen(),
        week: Week::of(date(2026, 12, 16)),
        now: "2026-12-15T08:00:00Z".parse::<Timestamp>().unwrap(),
        tz: &TimeZone::UTC,
        me: "me",
    })
    .unwrap();
    let row = p.rows.iter().find(|r| r.post == "q1").unwrap();
    assert_eq!(row.got, Got::NotYet);
    assert!(
        !t.asked("/analytics?postId=q1"),
        "a post not out yet was asked about"
    );
}

#[test]
fn ids_and_quota_times_never_make_a_link() {
    let posts = r#"{"posts":[{"_id":"[[x]]","content":"Odd id","status":"published",
        "scheduledFor":"2026-12-15T09:00:00.000Z",
        "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig"}]},
       {"_id":"q2","content":"Second","status":"published","scheduledFor":"2026-12-16T09:00:00.000Z",
        "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig"}]}],
       "pagination":{"pages":1}}"#;
    let gone = r#"{"platformAnalytics":[{"platform":"instagram","status":"published",
        "syncStatus":"unavailable","accountId":"acc_ig","errorMessage":"Deleted."}]}"#;
    let quota = r#"{"details":{"quotaExhausted":true,"resetsAt":"[[y]]"}}"#;
    let t = fake()
        .on("/posts?limit=100&page=1&includeHidden=true", 200, posts)
        .on("/analytics?postId=%5B%5Bx%5D%5D", 200, gone)
        .on("/analytics?postId=q2", 429, quota)
        // p1 is not booked here, so its native copy n_dup is a post of its own, read before q2.
        .on("/analytics?postId=n_dup", 200, gone);
    let p = run(&t, &chosen());
    let text = note_text(&p);
    assert!(text.contains("Deleted."), "{text}");
    assert!(text.contains("(y)"), "{text}");
    assert!(!text.contains("[["), "{text}");
    assert!(!text.contains("]]"), "{text}");
}
