//! When each platform of a post goes in a week: its own `publishedAt`, else its own
//! `scheduledFor`, else the post's. Posts with no time at all are counted. Every value is
//! invented, as in `tests`.

use super::pull::{Got, Origin};
use super::tests::{NATIVE_IG, NONE_V2, P1_NUMBERS, chosen, fake, note_text, run};

/// `posts` as page one of the booked list, with an empty page two.
fn booked(posts: &str) -> super::tests::Fake {
    fake()
        .on(
            "/posts?limit=100&page=1&includeHidden=true",
            200,
            &format!(r#"{{"posts":[{posts}],"pagination":{{"pages":1}}}}"#),
        )
        .on("/analytics?postId=q1", 200, P1_NUMBERS)
        // p1 is not booked here, so its native copy n_dup is a post of its own, read first: an
        // answer for it, as a post Zernio cannot be reached for ends the numbers.
        .on("/analytics?postId=n_dup", 200, P1_NUMBERS)
}

#[test]
fn each_platform_is_dated_by_its_own_time() {
    let t = booked(
        r#"{"_id":"q1","content":"Two days apart","status":"published","scheduledFor":"2026-12-15T09:00:00.000Z",
            "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig",
                          "publishedAt":"2026-12-15T09:00:04.000Z"},
                         {"platform":"youtube","status":"published","accountId":"acc_yt",
                          "publishedAt":"2026-12-17T20:00:00.000Z"}]}"#,
    );
    let p = run(&t, &chosen());
    let text = note_text(&p);
    assert!(
        text.contains("| 2026-12-15 | instagram | booked |"),
        "{text}"
    );
    assert!(text.contains("| 2026-12-17 | youtube | booked |"), "{text}");
}

#[test]
fn a_post_timed_only_by_its_platform_gets_a_row() {
    // No time on the post: only its platform's own slot, Zernio's per platform override.
    let t = booked(
        r#"{"_id":"q1","content":"Slot on the platform","status":"published",
            "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig",
                          "scheduledFor":"2026-12-16T09:00:00.000Z"}]}"#,
    );
    let p = run(&t, &chosen());
    let row = p.rows.iter().find(|r| r.post == "q1");
    assert!(
        matches!(row.map(|r| &r.got), Some(Got::Numbers(_))),
        "{:?} {:?}",
        p.rows,
        p.lines
    );
    assert!(
        !p.lines.iter().any(|l| l.contains("have no time")),
        "{:?}",
        p.lines
    );
}

#[test]
fn a_post_published_before_its_slot_is_read() {
    // Booked for the next week, sent out early this week: it went out, so it is this week's.
    let t = booked(
        r#"{"_id":"q1","content":"Out early","status":"published","scheduledFor":"2026-12-23T09:00:00.000Z",
            "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig",
                          "publishedAt":"2026-12-18T09:00:00.000Z"}]}"#,
    );
    let p = run(&t, &chosen());
    let row = p.rows.iter().find(|r| r.post == "q1");
    assert!(
        matches!(row.map(|r| &r.got), Some(Got::Numbers(n)) if n.likes == Some(42.0)),
        "{:?}",
        p.rows
    );
    assert!(
        note_text(&p).contains("| 2026-12-18 | instagram | booked | @garden.notes | Out early |")
    );
}

#[test]
fn a_published_post_with_no_time_is_counted() {
    let none = |status_ig: &str, status_yt: &str| {
        booked(&format!(
            r#"{{"_id":"q1","content":"No time","status":"partial",
                "platforms":[{{"platform":"instagram","status":"{status_ig}","accountId":"acc_ig"}},
                             {{"platform":"youtube","status":"{status_yt}","accountId":"acc_yt"}}]}}"#
        ))
    };
    for (ig, yt) in [("published", "published"), ("failed", "published")] {
        let p = run(&none(ig, yt), &chosen());
        assert!(
            p.lines
                .iter()
                .any(|l| l.contains("1 booked posts have no time")),
            "{ig} and {yt}: {:?}",
            p.lines
        );
        assert!(note_text(&p).contains("1 booked posts have no time"));
    }
}

#[test]
fn a_late_sunday_post_and_its_monday_copy_are_one_row() {
    // Booked for Sunday 23:50, out on Instagram at Monday 00:10: the next week's, once.
    let late = r#"{"_id":"q1","content":"Late","status":"published","scheduledFor":"2026-12-13T23:50:00.000Z",
        "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig","platformPostId":"ig9",
                      "publishedAt":"2026-12-14T00:10:00.000Z"}]}"#;
    let native = NATIVE_IG.replace("2026-12-18T07:15:00.000Z", "2026-12-14T00:10:00.000Z");
    let t = booked(late)
        .on_v2(
            "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
            200,
            &native,
        )
        .on_v2(
            "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100&cursor=c2",
            200,
            NONE_V2,
        );
    let p = run(&t, &chosen());
    let late_rows: Vec<_> = p
        .rows
        .iter()
        .filter(|r| r.post == "q1" || r.post == "n1")
        .map(|r| (r.post.as_str(), r.origin))
        .collect();
    assert_eq!(late_rows, [("q1", Origin::Booked)], "{:?}", p.rows);
}
