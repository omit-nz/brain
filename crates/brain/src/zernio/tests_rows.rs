//! Rows as a pull makes them: a post taken down, a platform out later than another, a platform's
//! own slot, a caption that would tag the note, a ticked id that would be a link, and posts with
//! no time on some platforms. Every value is invented, as in `tests`.

use jiff::Timestamp;
use jiff::civil::date;
use jiff::tz::TimeZone;

use super::Key;
use super::client::Client;
use super::note::Saved;
use super::pull::{Ask, Got, Pulled, Week, pull};
use super::tests::{
    ALL_READ, API, Fake, N1_NUMBERS, NATIVE_IG, NONE_V2, P1_NUMBERS, POSTS_1, chosen, fake,
    note_text, run, save, test_key,
};

const PAGE_1: &str = "/posts?limit=100&page=1&includeHidden=true";

/// Zernio with `posts` as the whole booked list and no native posts.
fn only(posts: &str) -> Fake {
    fake()
        .on(
            PAGE_1,
            200,
            &format!(r#"{{"posts":[{posts}],"pagination":{{"pages":1}}}}"#),
        )
        .on_v2(
            "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
            200,
            NONE_V2,
        )
}

/// A pull of week 2026-W51 as if it ran at `now`.
fn run_at(t: &Fake, now: &str) -> Pulled {
    let key = Key::parse(&test_key()).unwrap();
    pull(&Ask {
        client: Client::new(t, API, &key, t),
        chosen: &chosen(),
        week: Week::of(date(2026, 12, 16)),
        now: now.parse::<Timestamp>().unwrap(),
        tz: &TimeZone::UTC,
        me: "me",
    })
    .unwrap()
}

#[test]
fn an_unpublished_video_never_loses_its_numbers() {
    let vault = tempfile::tempdir().unwrap();
    let full = run(
        &fake().on("/analytics?postId=p2", 200, P1_NUMBERS),
        &chosen(),
    );
    assert!(matches!(
        save(vault.path(), &full).unwrap(),
        Saved::Written(_)
    ));
    let path = vault.path().join("feeds/zernio/2026-W51.md");
    let before = std::fs::read_to_string(&path).unwrap();

    // The video is taken down from YouTube: Zernio marks its target cancelled. It went out, so
    // the numbers the note holds for it are not to be lost.
    let posts = POSTS_1.replace(
        r#""platform":"youtube","status":"published""#,
        r#""platform":"youtube","status":"cancelled""#,
    );
    let t = fake()
        .on(PAGE_1, 200, &posts)
        .on("/analytics?postId=p2", 200, P1_NUMBERS);
    let after = run(&t, &chosen());
    let yt = after.rows.iter().find(|r| r.platform == "youtube").unwrap();
    assert_eq!(yt.got, Got::NotOut("cancelled"));
    assert!(matches!(
        save(vault.path(), &after).unwrap(),
        Saved::KeptFuller
    ));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn a_video_released_later_says_not_out_yet_beside_one_that_is_out() {
    // Wednesday: out on Instagram on Tuesday, on YouTube from Friday. Zernio already answers
    // zeros for YouTube.
    let post = r#"{"_id":"q2","content":"Two releases","status":"published",
        "scheduledFor":"2026-12-15T09:00:00.000Z",
        "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig",
                      "publishedAt":"2026-12-15T09:00:00.000Z"},
                     {"platform":"youtube","status":"published","accountId":"acc_yt",
                      "publishedAt":"2026-12-18T09:00:00.000Z"}]}"#;
    let numbers = r#"{"postId":"q2","platformAnalytics":[
      {"platform":"instagram","status":"published","syncStatus":"synced","accountId":"acc_ig",
       "analytics":{"likes":12}},
      {"platform":"youtube","status":"published","syncStatus":"synced","accountId":"acc_yt",
       "analytics":{"likes":0,"comments":0,"views":0}}]}"#;
    let t = only(post).on("/analytics?postId=q2", 200, numbers);
    let p = run_at(&t, "2026-12-16T12:00:00Z");
    let got = |platform: &str| &p.rows.iter().find(|r| r.platform == platform).unwrap().got;
    assert!(
        matches!(got("instagram"), Got::Numbers(n) if n.likes == Some(12.0)),
        "{:?}",
        p.rows
    );
    assert_eq!(*got("youtube"), Got::NotYet, "{:?}", p.rows);
}

#[test]
fn a_platforms_own_slot_beats_the_posts() {
    // The post's slot is next week; Instagram's own is this Wednesday. Neither went out with a
    // time of its own.
    let post = r#"{"_id":"q3","content":"Moved up on Instagram","status":"published",
        "scheduledFor":"2026-12-23T09:00:00.000Z",
        "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig",
                      "scheduledFor":"2026-12-16T09:00:00.000Z"}]}"#;
    let numbers = r#"{"postId":"q3","platformAnalytics":[
      {"platform":"instagram","status":"published","syncStatus":"synced","accountId":"acc_ig",
       "analytics":{"likes":3}}]}"#;
    let p = run(
        &only(post).on("/analytics?postId=q3", 200, numbers),
        &chosen(),
    );
    let row = p.rows.iter().find(|r| r.post == "q3");
    let row = row.unwrap_or_else(|| panic!("no row for q3: {:?}", p.rows));
    assert_eq!(row.at, "2026-12-16T09:00:00Z".parse::<Timestamp>().unwrap());
    assert!(matches!(&row.got, Got::Numbers(n) if n.likes == Some(3.0)));
}

#[test]
fn a_caption_cannot_hide_the_week_from_models() {
    // `#no-ai` anywhere in a note's body keeps the whole note from every model; a caption is
    // the person's words for the platform, not a tag on this note.
    let post = r#"{"_id":"q4","content":"Frost again #no-ai #garden","status":"published",
        "scheduledFor":"2026-12-16T09:00:00.000Z",
        "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig"}]}"#;
    let p = run(&only(post).on("/analytics?postId=q4", 200, "{}"), &chosen());
    let text = note_text(&p);
    assert!(text.contains("Frost again"), "{text}");
    assert!(
        !brain_note::kept_from_ai(&brain_note::Split::parse(&text)),
        "{text}"
    );
}

#[test]
fn a_ticked_id_cannot_make_a_link() {
    let mut ticked = chosen();
    ticked.push("acc_[[z]]".into());
    let p = run(&fake(), &ticked);
    let text = note_text(&p);
    assert!(text.contains("no longer shows 1 ticked account"), "{text}");
    assert!(!text.contains("[["), "{text}");
    assert!(p.lines.iter().all(|l| !l.contains("[[")), "{:?}", p.lines);
}

#[test]
fn a_post_with_no_time_on_some_platforms_says_some() {
    // Out on Instagram with a time, on YouTube with none: YouTube's row is in no week, and the
    // post is not wholly without a time.
    let post = r#"{"_id":"q5","content":"Half timed","status":"published",
        "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig",
                      "publishedAt":"2026-12-16T09:00:00.000Z"},
                     {"platform":"youtube","status":"published","accountId":"acc_yt"}]}"#;
    let p = run(&only(post).on("/analytics?postId=q5", 200, "{}"), &chosen());
    let some = "Some platforms of 1 booked posts have no time in Zernio, so they are in no \
                week's note.";
    assert!(p.lines.iter().any(|l| l == some), "{:?}", p.lines);
    assert!(note_text(&p).contains(some));

    // With no time on any platform, the plain line.
    let post = r#"{"_id":"q6","content":"No time","status":"published",
        "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig"},
                     {"platform":"youtube","status":"published","accountId":"acc_yt"}]}"#;
    let p = run(&only(post), &chosen());
    let plain = "1 booked posts have no time in Zernio, so they are in no week's note.";
    assert!(p.lines.iter().any(|l| l == plain), "{:?}", p.lines);
    assert!(!note_text(&p).contains("Some platforms"));
}

/// A vault holding the note of a pull that read all four numbers, the note's path and its text.
fn counted_week() -> (tempfile::TempDir, std::path::PathBuf, String) {
    let vault = tempfile::tempdir().unwrap();
    let full = run(
        &fake().on("/analytics?postId=p2", 200, P1_NUMBERS),
        &chosen(),
    );
    assert_eq!(full.read, ALL_READ, "{:?}", full.rows);
    assert!(matches!(
        save(vault.path(), &full).unwrap(),
        Saved::Written(_)
    ));
    let path = vault.path().join("feeds/zernio/2026-W51.md");
    let text = std::fs::read_to_string(&path).unwrap();
    (vault, path, text)
}

#[test]
fn a_native_post_deleted_in_the_app_never_loses_its_numbers() {
    let (vault, path, before) = counted_week();
    // Deleted in the Instagram app: Zernio's list of native posts no longer holds it, and every
    // row left is read.
    let without_n1 = NATIVE_IG
        .replace(r#""id":"n1""#, r#""id":"n_gone""#)
        .replace(
            r#""publishedAt":"2026-12-18T07:15:00.000Z""#,
            r#""publishedAt":"2026-11-18T07:15:00.000Z""#,
        );
    let t = fake().on("/analytics?postId=p2", 200, P1_NUMBERS).on_v2(
        "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
        200,
        &without_n1,
    );
    let p = run(&t, &chosen());
    assert!(p.rows.iter().all(|r| r.post != "n1"), "{:?}", p.rows);
    assert_eq!(p.read, ALL_READ - 3);
    assert!(matches!(save(vault.path(), &p).unwrap(), Saved::KeptFuller));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn a_deleted_posts_numbers_are_not_paid_for_by_another_rows_gain() {
    let vault = tempfile::tempdir().unwrap();
    // p2 is pending: 7 numbers of p1 and 3 of n1. Then n1 is deleted, and p2's 4 are in.
    let first = run(&fake(), &chosen());
    save(vault.path(), &first).unwrap();
    let path = vault.path().join("feeds/zernio/2026-W51.md");
    let before = std::fs::read_to_string(&path).unwrap();
    let t = fake().on("/analytics?postId=p2", 200, P1_NUMBERS).on_v2(
        "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
        200,
        NONE_V2,
    );
    let second = run(&t, &chosen());
    assert_eq!((first.read, second.read), (10, 11), "{:?}", second.rows);
    let saved = save(vault.path(), &second).unwrap();
    assert!(matches!(saved, Saved::KeptFuller), "{saved:?}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn another_account_with_fewer_numbers_never_replaces_a_counted_week() {
    let (vault, path, before) = counted_week();
    // Another Zernio account with the same Instagram and YouTube accounts connected, and none of
    // the posts booked in the first: every row it has is read.
    let t = fake()
        .on(PAGE_1, 200, r#"{"posts":[],"pagination":{"pages":1}}"#)
        .on("/analytics?postId=n_dup", 200, N1_NUMBERS);
    let p = run(&t, &chosen());
    assert!(p.read < ALL_READ && p.read > 0, "{:?}", p.rows);
    assert!(matches!(save(vault.path(), &p).unwrap(), Saved::KeptFuller));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

/// `NATIVE_IG`'s list as `status` answers it, with p2's numbers in.
fn list_fails(status: u16) -> Fake {
    fake().on("/analytics?postId=p2", 200, P1_NUMBERS).on_v2(
        "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
        status,
        "{}",
    )
}

#[test]
fn a_row_of_a_list_not_read_is_not_paid_for_by_another_rows_gain() {
    for status in [503, 429, 401] {
        let vault = tempfile::tempdir().unwrap();
        // p2 pending: 4 + 3 numbers of p1 and 3 of n1.
        let first = run(&fake(), &chosen());
        assert_eq!(first.read, 10);
        save(vault.path(), &first).unwrap();
        let path = vault.path().join("feeds/zernio/2026-W51.md");
        let before = std::fs::read_to_string(&path).unwrap();
        let second = run(&list_fails(status), &chosen());
        assert_eq!(second.read, 11, "{status}: {:?}", second.rows);
        let saved = save(vault.path(), &second).unwrap();
        assert!(matches!(saved, Saved::KeptFuller), "{status}: {saved:?}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        // The same week read whole takes its place.
        let whole = run(
            &fake().on("/analytics?postId=p2", 200, P1_NUMBERS),
            &chosen(),
        );
        assert!(matches!(
            save(vault.path(), &whole).unwrap(),
            Saved::Written(_)
        ));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), note_text(&whole));
    }
}

#[test]
fn a_row_that_failed_is_not_paid_for_by_another_rows_gain() {
    let posts = r#"{"_id":"pa","content":"First","status":"published","scheduledFor":"2026-12-15T09:00:00.000Z",
         "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig"}]},
        {"_id":"pb","content":"Second","status":"published","scheduledFor":"2026-12-16T09:00:00.000Z",
         "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig"}]}"#;
    let five = |id: &str| {
        format!(
            r#"{{"postId":"{id}","platformAnalytics":[{{"platform":"instagram","status":"published",
                "syncStatus":"synced","accountId":"acc_ig",
                "analytics":{{"likes":1,"comments":2,"views":3,"reach":4,"saves":5}}}}]}}"#
        )
    };
    let (a, b) = ("/analytics?postId=pa", "/analytics?postId=pb");
    let vault = tempfile::tempdir().unwrap();
    let first = run(
        &only(posts).on(a, 200, &five("pa")).on(b, 202, "{}"),
        &chosen(),
    );
    save(vault.path(), &first).unwrap();
    let path = vault.path().join("feeds/zernio/2026-W51.md");
    let before = std::fs::read_to_string(&path).unwrap();
    let second = run(
        &only(posts).on(a, 500, "{}").on(b, 200, &five("pb")),
        &chosen(),
    );
    assert_eq!((first.read, second.read), (5, 5));
    let saved = save(vault.path(), &second).unwrap();
    assert!(matches!(saved, Saved::KeptFuller), "{saved:?}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn a_post_on_two_accounts_of_one_platform_counts_a_row_for_each() {
    let post = r#"{"_id":"q7","content":"On two","status":"published","scheduledFor":"2026-12-16T09:00:00.000Z",
        "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig"},
                     {"platform":"instagram","status":"published","accountId":"acc_other"}]}"#;
    let numbers = |first: &str, second: &str| {
        format!(
            r#"{{"postId":"q7","platformAnalytics":[
              {{"platform":"instagram","syncStatus":"synced","accountId":"acc_ig","analytics":{{{first}}}}},
              {{"platform":"instagram","syncStatus":"synced","accountId":"acc_other","analytics":{{{second}}}}}]}}"#
        )
    };
    let ticked: Vec<String> = vec!["acc_ig".into(), "acc_other".into()];
    let pulled = |body: &str| run(&only(post).on("/analytics?postId=q7", 200, body), &ticked);
    let (one, two) = (r#""likes":1"#, r#""likes":1,"views":2"#);
    let vault = tempfile::tempdir().unwrap();
    let first = pulled(&numbers(two, one));
    assert_eq!(first.rows.len(), 2, "{:?}", first.rows);
    save(vault.path(), &first).unwrap();
    // As many in all, and one account's row has fewer.
    let second = pulled(&numbers(one, two));
    assert_eq!((first.read, second.read), (3, 3));
    let saved = save(vault.path(), &second).unwrap();
    assert!(matches!(saved, Saved::KeptFuller), "{saved:?}");
}

#[test]
fn a_note_with_a_total_alone_is_judged_by_it() {
    // As a brain before this one wrote it: the total, and its own hash of what it wrote.
    let old = |vault: &std::path::Path, read: usize| {
        let me = [
            ("title", "Zernio posts, week 2026-W51"),
            ("numbers_read", &read.to_string()),
        ];
        let rel = std::path::PathBuf::from("feeds/zernio/2026-W51.md");
        let text = crate::import::provider::note(
            &crate::import::provider::id_of("zernio:2026-W51"),
            &me,
            "me",
            "Old\n",
        )
        .unwrap();
        let first = rel.clone();
        crate::import::provider::write(
            vault,
            &[crate::import::provider::Rendered { rel, first, text }],
        )
        .unwrap();
    };
    let p = run(&fake(), &chosen());
    for (read, kept) in [(p.read, false), (p.read + 1, true)] {
        let vault = tempfile::tempdir().unwrap();
        old(vault.path(), read);
        let saved = save(vault.path(), &p).unwrap();
        assert_eq!(
            matches!(saved, Saved::KeptFuller),
            kept,
            "{read}: {saved:?}"
        );
    }
}

#[test]
fn the_counts_kept_for_each_row_hold_nothing_of_zernios_and_do_not_move() {
    let t = fake().on("/analytics?postId=p2", 200, P1_NUMBERS);
    let text = note_text(&run(&t, &chosen()));
    let line = text
        .lines()
        .find_map(|l| l.strip_prefix("numbers_by_row: "))
        .unwrap_or_else(|| panic!("{text}"));
    let rows: Vec<Vec<&str>> = line.split(' ').map(|r| r.split('.').collect()).collect();
    assert_eq!(rows.len(), 4, "{line}");
    let mut total = 0;
    for row in &rows {
        let [digest, count] = row[..] else {
            panic!("{line}");
        };
        assert_eq!(digest.len(), 8, "{line}");
        assert!(digest.bytes().all(|b| b.is_ascii_hexdigit()), "{line}");
        total += count.parse::<usize>().unwrap();
    }
    assert_eq!(total, ALL_READ);
    assert_eq!(note_text(&run(&t, &chosen())), text);
    // A week with no numbers keeps none.
    let none = run(&fake().on("/analytics?postId=p1", 402, "{}"), &chosen());
    assert!(!note_text(&none).contains("numbers_by_row"));
}

#[test]
fn a_note_holding_no_numbers_is_replaced_by_any_pull() {
    let vault = tempfile::tempdir().unwrap();
    let refused = fake().on("/analytics?postId=p1", 402, r#"{"error":"no analytics"}"#);
    let first = run(&refused, &chosen());
    assert_eq!(first.read, 0);
    assert!(matches!(
        save(vault.path(), &first).unwrap(),
        Saved::Written(_)
    ));
    let path = vault.path().join("feeds/zernio/2026-W51.md");
    let before = std::fs::read_to_string(&path).unwrap();
    let quota = r#"{"details":{"quotaExhausted":true,"resetsAt":"2026-12-22T00:00:00Z"}}"#;
    let second = run(&fake().on("/analytics?postId=p1", 429, quota), &chosen());
    assert_eq!(second.read, 0);
    assert!(matches!(
        save(vault.path(), &second).unwrap(),
        Saved::Written(_)
    ));
    assert_ne!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn a_row_that_lost_a_metric_never_replaces_a_fuller_one() {
    let (vault, path, before) = counted_week();
    // Every row read again, and Instagram no longer gives p1's saves.
    let fewer = P1_NUMBERS.replace(r#""saves":7,"#, "");
    let t =
        fake()
            .on("/analytics?postId=p1", 200, &fewer)
            .on("/analytics?postId=p2", 200, P1_NUMBERS);
    let p = run(&t, &chosen());
    assert!(
        p.rows.iter().all(|r| matches!(r.got, Got::Numbers(_))),
        "{:?}",
        p.rows
    );
    assert_eq!(p.read, ALL_READ - 1);
    assert!(p.lines[0].ends_with("numbers for 4 rows."), "{:?}", p.lines);
    assert!(matches!(save(vault.path(), &p).unwrap(), Saved::KeptFuller));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}
