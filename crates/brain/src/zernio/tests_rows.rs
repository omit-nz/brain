//! Rows as a pull makes them: a post taken down, a platform out later than another, a platform's
//! own slot, a caption that would tag the note, a ticked id that would be a link, and posts with
//! no time on some platforms. Every value is invented, as in `tests`.

use brain_platform::fs::{Privacy, write_atomic};
use jiff::Timestamp;
use jiff::civil::date;
use jiff::tz::TimeZone;

use super::Key;
use super::client::Client;
use super::note::Saved;
use super::pull::{Ask, Got, Pulled, Week, pull};
use super::tests::{
    ACCOUNTS, ALL_READ, API, Fake, N1_NUMBERS, NATIVE_IG, NONE_V2, P1_NUMBERS, POSTS_1, chosen,
    fake, note_text, run, save, test_key,
};
use crate::import::provider::{id_of, note};

const PAGE_1: &str = "/posts?limit=100&page=1&includeHidden=true";

/// Zernio with `posts` as the whole booked list and no native posts.
fn only(posts: &str) -> Fake {
    fake()
        .on(
            PAGE_1,
            200,
            &format!(r#"{{"posts":[{posts}],"pagination":{{"pages":1}}}}"#),
        )
        .on_v2("/accounts/acc_ig/external-posts?limit=100", 200, NONE_V2)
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

/// The native list once n1 is deleted in the Instagram app: its id is another's, a week back.
fn without_n1() -> String {
    NATIVE_IG
        .replace(r#""id":"n1""#, r#""id":"n_gone""#)
        .replace(
            r#""publishedAt":"2026-12-18T07:15:00.000Z""#,
            r#""publishedAt":"2026-11-18T07:15:00.000Z""#,
        )
}

/// A vault holding the note of a pull that read all four numbers, the note's path and its text.
fn counted_week() -> (tempfile::TempDir, std::path::PathBuf, String) {
    let vault = tempfile::tempdir().unwrap();
    let full = run(
        &fake().on("/analytics?postId=p2", 200, P1_NUMBERS),
        &chosen(),
    );
    assert_eq!(full.read.len(), ALL_READ, "{:?}", full.rows);
    assert!(matches!(
        save(vault.path(), &full).unwrap(),
        Saved::Written(_)
    ));
    let path = vault.path().join("feeds/zernio/2026-W51.md");
    let text = std::fs::read_to_string(&path).unwrap();
    (vault, path, text)
}

/// A note that holds only the count of its numbers, as one from `main` or an earlier build does.
fn a_note_that_only_counts(path: &std::path::Path, read: usize) {
    let text = note(
        &id_of("zernio:2026-W51"),
        &[("numbers_read", &read.to_string())],
        "me",
        "# Zernio posts, week 2026-W51\n",
    )
    .unwrap();
    let (dir, name) = (path.parent().unwrap(), path.file_name().unwrap());
    write_atomic(dir, name.as_ref(), text.as_bytes(), Privacy::Private).unwrap();
}

#[test]
fn a_note_with_only_a_count_goes_by_the_count() {
    let (vault, path, full) = counted_week();
    let p = run(
        &fake().on("/analytics?postId=p2", 200, P1_NUMBERS),
        &chosen(),
    );
    a_note_that_only_counts(&path, ALL_READ + 1);
    assert!(matches!(save(vault.path(), &p).unwrap(), Saved::KeptFuller));
    a_note_that_only_counts(&path, ALL_READ);
    assert!(matches!(save(vault.path(), &p).unwrap(), Saved::Written(_)));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), full);
}

/// `main` reads `numbers_read` as a count, so a note must still say it.
#[test]
fn a_note_still_counts_its_numbers_beside_the_marks() {
    let (_vault, _path, text) = counted_week();
    let held = brain_note::Split::parse(&text).fm.unwrap().unwrap();
    assert_eq!(held.words("numbers_read"), Some(ALL_READ.to_string()));
    let marks = held.words("cells_read").unwrap();
    assert_eq!(marks.split_whitespace().count(), ALL_READ);
    assert!(marks.split_whitespace().all(|m| m.len() == 16), "{marks}");
}

#[test]
fn a_native_post_deleted_in_the_app_never_loses_its_numbers() {
    let (vault, path, before) = counted_week();
    // Deleted in the Instagram app: Zernio's list of native posts no longer holds it, and every
    // row left is read.
    let t = fake().on("/analytics?postId=p2", 200, P1_NUMBERS).on_v2(
        "/accounts/acc_ig/external-posts?limit=100",
        200,
        &without_n1(),
    );
    let p = run(&t, &chosen());
    assert!(p.rows.iter().all(|r| r.post != "n1"), "{:?}", p.rows);
    assert_eq!(p.read.len(), ALL_READ - 3);
    assert!(matches!(save(vault.path(), &p).unwrap(), Saved::KeptFuller));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn a_pull_that_gains_elsewhere_never_drops_a_counted_row() {
    let vault = tempfile::tempdir().unwrap();
    // Zernio is still counting p2: the note holds the numbers of p1 and n1.
    let first = run(&fake(), &chosen());
    assert!(matches!(
        save(vault.path(), &first).unwrap(),
        Saved::Written(_)
    ));
    let path = vault.path().join("feeds/zernio/2026-W51.md");
    let before = std::fs::read_to_string(&path).unwrap();
    // p2's numbers are in and n1 is deleted: more numbers than the note holds, none of them n1's.
    let t = fake().on("/analytics?postId=p2", 200, P1_NUMBERS).on_v2(
        "/accounts/acc_ig/external-posts?limit=100",
        200,
        &without_n1(),
    );
    let p = run(&t, &chosen());
    assert!(p.rows.iter().all(|r| r.post != "n1"), "{:?}", p.rows);
    assert!(
        p.rows
            .iter()
            .any(|r| r.post == "p2" && matches!(r.got, Got::Numbers(_))),
        "{:?}",
        p.rows
    );
    assert!(matches!(save(vault.path(), &p).unwrap(), Saved::KeptFuller));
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
    assert!(
        p.read.len() < ALL_READ && !p.read.is_empty(),
        "{:?}",
        p.rows
    );
    assert!(matches!(save(vault.path(), &p).unwrap(), Saved::KeptFuller));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn a_note_holding_no_numbers_is_replaced_by_any_pull() {
    let vault = tempfile::tempdir().unwrap();
    let refused = fake().on("/analytics?postId=p1", 402, r#"{"error":"no analytics"}"#);
    let first = run(&refused, &chosen());
    assert!(first.read.is_empty(), "{:?}", first.rows);
    assert!(matches!(
        save(vault.path(), &first).unwrap(),
        Saved::Written(_)
    ));
    let path = vault.path().join("feeds/zernio/2026-W51.md");
    let before = std::fs::read_to_string(&path).unwrap();
    let quota = r#"{"details":{"quotaExhausted":true,"resetsAt":"2026-12-22T00:00:00Z"}}"#;
    let second = run(&fake().on("/analytics?postId=p1", 429, quota), &chosen());
    assert!(second.read.is_empty(), "{:?}", second.rows);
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
    assert_eq!(p.read.len(), ALL_READ - 1);
    assert!(p.lines[0].ends_with("numbers for 4 rows."), "{:?}", p.lines);
    assert!(matches!(save(vault.path(), &p).unwrap(), Saved::KeptFuller));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

/// Post q7 on two targets, each a platform and an account, with the same one metric. A later pull
/// has numbers for the second only: the first's are in the note alone, so the note stays.
fn losing_the_first_of_two_targets_keeps_the_note(targets: [(&str, &str); 2], ticked: &[String]) {
    let booked = targets
        .map(|(platform, account)| {
            format!(r#"{{"platform":"{platform}","status":"published","accountId":"{account}"}}"#)
        })
        .join(",");
    let post = format!(
        r#"{{"_id":"q7","content":"Twice over","status":"published",
            "scheduledFor":"2026-12-16T09:00:00.000Z","platforms":[{booked}]}}"#
    );
    let entries = targets.map(|(platform, account)| {
        format!(
            r#"{{"platform":"{platform}","status":"published","syncStatus":"synced",
                "accountId":"{account}","analytics":{{"likes":5}}}}"#
        )
    });
    let zernio = |entries: &[String]| {
        let numbers = format!(
            r#"{{"postId":"q7","platformAnalytics":[{}]}}"#,
            entries.join(",")
        );
        only(&post)
            .on(
                "/accounts",
                200,
                &ACCOUNTS.replace("\"acc_other\"", "\"acc_ig2\""),
            )
            .on_v2("/accounts/acc_ig2/external-posts?limit=100", 200, NONE_V2)
            .on("/analytics?postId=q7", 200, &numbers)
    };
    let vault = tempfile::tempdir().unwrap();
    let both = run(&zernio(&entries), ticked);
    assert_eq!(both.rows.len(), 2, "{:?}", both.rows);
    assert!(
        matches!(save(vault.path(), &both).unwrap(), Saved::Written(_)),
        "{:?}",
        both.rows
    );
    let path = vault.path().join("feeds/zernio/2026-W51.md");
    let before = std::fs::read_to_string(&path).unwrap();
    let second = run(&zernio(&entries[1..]), ticked);
    assert!(
        matches!(save(vault.path(), &second).unwrap(), Saved::KeptFuller),
        "{:?}",
        second.rows
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn one_accounts_numbers_never_stand_in_for_anothers() {
    losing_the_first_of_two_targets_keeps_the_note(
        [("instagram", "acc_ig"), ("instagram", "acc_ig2")],
        &["acc_ig".into(), "acc_ig2".into()],
    );
}

#[test]
fn one_platforms_numbers_never_stand_in_for_anothers() {
    // One account id on both platforms, so only the platform tells the two apart.
    losing_the_first_of_two_targets_keeps_the_note(
        [("instagram", "acc_ig"), ("youtube", "acc_ig")],
        &chosen(),
    );
}
