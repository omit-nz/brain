//! When a pull may replace the week's note, which answers are refused, and how numbers are read:
//! the metrics a platform does not report, an entry no account claims, a refused plan, and the
//! counts the pull says. Every value is invented, as in `tests`.

use jiff::Timestamp;
use jiff::civil::date;
use jiff::tz::TimeZone;

use super::Key;
use super::client::Client;
use super::note::Saved;
use super::pull::{Ask, Got, Week, pull};
use super::tests::save;
use super::tests::{
    ACCOUNTS, ALL_READ, API, Fake, P1_NUMBERS, POSTS_1, chosen, fake, note_text, run, test_key,
};

/// A pull with every post's numbers in: p1 on two platforms, p2 and n1.
fn full() -> Fake {
    fake().on("/analytics?postId=p2", 200, P1_NUMBERS)
}

/// A vault holding the note of a full pull, and that note's text.
fn vault_with_full_note() -> (tempfile::TempDir, std::path::PathBuf, String) {
    let vault = tempfile::tempdir().unwrap();
    let p = run(&full(), &chosen());
    assert_eq!(p.read, ALL_READ, "{:?}", p.rows);
    assert!(matches!(save(vault.path(), &p).unwrap(), Saved::Written(_)));
    let path = vault.path().join("feeds/zernio/2026-W51.md");
    let text = std::fs::read_to_string(&path).unwrap();
    (vault, path, text)
}

#[test]
fn metrics_youtube_does_not_report_say_no_data() {
    // Zernio writes 0 for a metric a platform does not report; YouTube reports no reach or saves.
    let zeros = r#"{"postId":"p1","status":"published","syncStatus":"synced","platformAnalytics":[
      {"platform":"youtube","status":"published","syncStatus":"synced","accountId":"acc_yt",
       "analytics":{"likes":9,"comments":0,"views":233,"reach":0,"saves":0}}]}"#;
    let p = run(&fake().on("/analytics?postId=p1", 200, zeros), &chosen());
    let yt = p
        .rows
        .iter()
        .find(|r| r.post == "p1" && r.platform == "youtube")
        .unwrap();
    let Got::Numbers(n) = &yt.got else {
        panic!("{:?}", yt.got)
    };
    assert_eq!(
        (n.likes, n.comments, n.views),
        (Some(9.0), Some(0.0), Some(233.0))
    );
    assert_eq!((n.reach, n.saves), (None, None), "{n:?}");
    let text = note_text(&p);
    let line = text
        .lines()
        .find(|l| l.contains("| youtube | booked"))
        .unwrap();
    assert!(
        line.ends_with("| 9 | 0 | 233 | no data | no data |"),
        "{line}"
    );
}

#[test]
fn a_pull_still_pending_never_replaces_numbers() {
    let (vault, path, before) = vault_with_full_note();
    let syncing =
        r#"{"postId":"p1","status":"published","syncStatus":"pending","platformAnalytics":[]}"#;
    let p = run(&full().on("/analytics?postId=p1", 202, syncing), &chosen());
    assert!(matches!(save(vault.path(), &p).unwrap(), Saved::KeptFuller));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn an_unavailable_post_never_replaces_numbers() {
    let (vault, path, before) = vault_with_full_note();
    let gone = r#"{"postId":"p1","status":"published","syncStatus":"unavailable","platformAnalytics":[
      {"platform":"instagram","status":"published","syncStatus":"unavailable","accountId":"acc_ig",
       "errorMessage":"The post was deleted.","analytics":null},
      {"platform":"youtube","status":"published","syncStatus":"unavailable","accountId":"acc_yt",
       "errorMessage":"The post was deleted.","analytics":null}]}"#;
    let p = run(&full().on("/analytics?postId=p1", 200, gone), &chosen());
    assert!(matches!(save(vault.path(), &p).unwrap(), Saved::KeptFuller));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn an_equal_pull_refreshes_the_note() {
    let (vault, path, before) = vault_with_full_note();
    // The same numbers in every row, and one more post Zernio is still counting: no row loses
    // any, so it replaces the note.
    let more = POSTS_1.replace(
        r#"{"_id":"p3""#,
        r#"{"_id":"p9","content":"One more","status":"published","scheduledFor":"2026-12-19T10:00:00.000Z",
            "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig"}]},
           {"_id":"p3""#,
    );
    let t = full()
        .on("/posts?limit=100&page=1&includeHidden=true", 200, &more)
        .on("/analytics?postId=p9", 202, "{}");
    let p = run(&t, &chosen());
    assert_eq!(p.read, ALL_READ);
    assert!(matches!(save(vault.path(), &p).unwrap(), Saved::Written(_)));
    let after = std::fs::read_to_string(&path).unwrap();
    assert_ne!(after, before);
    assert!(after.contains("One more"), "{after}");
}

#[test]
fn an_answer_without_its_list_is_refused() {
    let key = Key::parse(&test_key()).unwrap();
    let pulled = |t: &Fake| {
        pull(&Ask {
            client: Client::new(t, API, &key, t),
            chosen: &chosen(),
            week: Week::of(date(2026, 12, 16)),
            now: "2026-12-21T08:00:00Z".parse::<Timestamp>().unwrap(),
            tz: &TimeZone::UTC,
            me: "me",
        })
    };
    for t in [
        fake().on("/accounts", 200, r#"{"hasAnalyticsAccess":true}"#),
        fake().on(
            "/posts?limit=100&page=1&includeHidden=true",
            200,
            r#"{"pagination":{"pages":1}}"#,
        ),
        fake().on("/accounts", 200, r#"{"accounts":null}"#),
        fake().on(
            "/posts?limit=100&page=1&includeHidden=true",
            200,
            r#"{"posts":null,"pagination":{"pages":1}}"#,
        ),
    ] {
        let e = pulled(&t).expect_err("an answer without its list was read as an empty week");
        assert!(e.to_string().contains("could not be read"), "{e}");
    }
    // One account's list of native posts is said to be missing, and the others are read.
    for list in [
        r#"{"pagination":{"nextCursor":null,"hasMore":false}}"#,
        r#"{"data":null,"pagination":{"nextCursor":null,"hasMore":false}}"#,
    ] {
        let p = pulled(&fake().on_v2(
            "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
            200,
            list,
        ))
        .unwrap();
        let said = p.lines.join("\n");
        assert!(
            said.contains("The native posts of instagram @garden.notes could not be read"),
            "{said}"
        );
    }
}

#[test]
fn the_summary_counts_posts_not_rows() {
    // p1 on two platforms, p2 still counted by Zernio, n1: three posts, four rows, three with
    // numbers.
    let p = run(&fake(), &chosen());
    assert_eq!(p.rows.len(), 4);
    assert_eq!(
        p.lines[0], "Zernio, week 2026-W51: 3 posts this week, numbers for 3 rows.",
        "{:?}",
        p.lines
    );
}

#[test]
fn a_refused_analytics_plan_stops_asking() {
    let plan = r#"{"error":"Analytics add-on required"}"#;
    refused_once(402, plan);
    refused_once(403, plan);
    // Of the 401s, only the key's own is so for every post.
    refused_once(
        401,
        r#"{"error":"Unknown key","code":"invalid_credentials"}"#,
    );
}

fn refused_once(status: u16, refused: &str) {
    let t = fake().on("/analytics?postId=p1", status, refused);
    let p = run(&t, &chosen());
    assert!(
        !t.asked("/analytics?postId=p2"),
        "asked again after a refusal"
    );
    assert!(
        !t.asked("/analytics?postId=n1"),
        "asked again after a refusal"
    );
    assert!(p.rows.iter().all(|r| r.got == Got::NotRead), "{:?}", p.rows);
    let said = |text: &str| text.matches("Zernio refused to give numbers").count();
    assert_eq!(
        p.lines.iter().map(|l| said(l)).sum::<usize>(),
        1,
        "{:?}",
        p.lines
    );
    assert_eq!(said(&note_text(&p)), 1, "{}", note_text(&p));
    assert!(
        note_text(&p).contains(&format!("({status})")),
        "{}",
        note_text(&p)
    );
    // A refused pull reads no numbers of rows the note counts, and keeps the full note.
    let vault = tempfile::tempdir().unwrap();
    assert!(matches!(
        save(vault.path(), &run(&full(), &chosen())).unwrap(),
        Saved::Written(_)
    ));
    assert!(matches!(save(vault.path(), &p).unwrap(), Saved::KeptFuller));
}

#[test]
fn an_entry_with_no_account_is_not_shared_by_two() {
    let accounts = ACCOUNTS.replace("\"acc_other\"", "\"acc_ig2\"");
    let posts = r#"{"posts":[
      {"_id":"p1","content":"On two Instagram accounts","status":"published","scheduledFor":"2026-12-15T09:00:00.000Z",
       "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig"},
                    {"platform":"instagram","status":"published","accountId":"acc_ig2"}]}],
     "pagination":{"pages":1}}"#;
    let one = r#"{"postId":"p1","platformAnalytics":[
      {"platform":"instagram","status":"published","syncStatus":"synced","analytics":{"likes":42}}]}"#;
    let t = fake()
        .on("/accounts", 200, &accounts)
        .on("/posts?limit=100&page=1&includeHidden=true", 200, posts)
        .on("/analytics?postId=p1", 200, one)
        .on_v2(
            "/external-posts?accountId=acc_ig2&includeZernioPosts=true&limit=100",
            200,
            super::tests::NONE_V2,
        );
    let p = run(&t, &["acc_ig".into(), "acc_ig2".into()]);
    let p1: Vec<_> = p.rows.iter().filter(|r| r.post == "p1").collect();
    assert_eq!(p1.len(), 2);
    assert!(p1.iter().all(|r| r.got == Got::NoData(None)), "{p1:?}");

    // With only one of the two ticked, the post is still on Instagram twice: the entry could be
    // the other account's.
    let p = run(&t, &["acc_ig".into()]);
    let p1: Vec<_> = p.rows.iter().filter(|r| r.post == "p1").collect();
    assert_eq!(p1.len(), 1);
    assert_eq!(p1[0].got, Got::NoData(None), "{p1:?}");

    // On one account, the entry is that account's.
    let t = fake().on("/analytics?postId=p1", 200, one);
    let p = run(&t, &chosen());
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
fn a_synced_entry_with_no_known_metric_gives_no_reason() {
    let odd = r#"{"postId":"p1","platformAnalytics":[
      {"platform":"instagram","status":"published","syncStatus":"synced","accountId":"acc_ig",
       "analytics":{"impressions":120}}]}"#;
    let p = run(&fake().on("/analytics?postId=p1", 200, odd), &chosen());
    let ig = p
        .rows
        .iter()
        .find(|r| r.post == "p1" && r.platform == "instagram")
        .unwrap();
    assert_eq!(ig.got, Got::NoData(None));
    assert!(
        !note_text(&p).contains("Zernio says: synced"),
        "{}",
        note_text(&p)
    );
}

#[test]
fn a_key_in_an_account_name_still_lets_the_note_update() {
    let k = test_key();
    let named = ACCOUNTS.replace("Garden Notes Video", &format!("Video {k}"));
    let vault = tempfile::tempdir().unwrap();
    let first = run(&fake().on("/accounts", 200, &named), &chosen());
    assert!(!note_text(&first).contains(&k));
    save(vault.path(), &first).unwrap();
    let second = run(&full().on("/accounts", 200, &named), &chosen());
    let Saved::Written(out) = save(vault.path(), &second).unwrap() else {
        panic!("not written")
    };
    assert!(
        out.kept.is_empty(),
        "the note was taken for one the person edited: {out:?}"
    );
    assert_eq!(out.updated.len(), 1, "{out:?}");
}
