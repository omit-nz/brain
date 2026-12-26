//! Answers as Zernio's published OpenAPI describes them (v1 and v2), against the cases a reading
//! of that spec found: a post published at once, a 424, sync state per platform, drafts, a pull
//! cut short over a fuller note, accounts gone, and names that would break the note or the
//! terminal. Every value is invented, as in `tests`.

use super::note::Saved;
use super::pull::{Got, Origin};
use super::tests::save;
use super::tests::{
    ACCOUNTS, FakeSecrets, NATIVE_IG, NONE_V2, P1_NUMBERS, POSTS_1, chosen, fake, note_text, run,
    test_key,
};
use super::tests_key::{connect_with, home};

/// A post sent with `publishNow`: no slot, only when it went out.
const PUBLISHED_AT_ONCE: &str = r#"{"posts":[
  {"_id":"p7","content":"Straight out","status":"published","publishedAt":"2026-12-18T07:15:00.000Z",
   "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig","platformPostId":"ig9",
                 "publishedAt":"2026-12-18T07:15:00.000Z"}]}],
 "pagination":{"page":1,"limit":100,"total":1,"pages":1}}"#;

#[test]
fn publish_now_post_with_a_native_copy_gets_one_row() {
    // `n1` in the native list carries `ig9`, the platform id of the booked post.
    let t = fake()
        .on(
            "/posts?limit=100&page=1&includeHidden=true",
            200,
            PUBLISHED_AT_ONCE,
        )
        .on("/analytics?postId=p7", 200, P1_NUMBERS);
    let p = run(&t, &chosen());
    let rows: Vec<_> = p
        .rows
        .iter()
        .filter(|r| r.post == "p7" || r.post == "n1")
        .collect();
    assert_eq!(rows.len(), 1, "{:?}", p.rows);
    assert_eq!(rows[0].post, "p7");
    assert_eq!(rows[0].origin, Origin::Booked);
    assert!(note_text(&p).contains("Straight out"));
}

#[test]
fn analytics_424_says_failed_not_pending() {
    let gone = r#"{"postId":"p1","status":"failed","syncStatus":"unavailable",
      "message":"The post failed on every platform.","platformAnalytics":[]}"#;
    let p = run(&fake().on("/analytics?postId=p1", 424, gone), &chosen());
    let p1: Vec<_> = p.rows.iter().filter(|r| r.post == "p1").collect();
    assert_eq!(p1.len(), 2);
    assert!(p1.iter().all(|r| r.got == Got::PostFailed), "{p1:?}");
    let text = note_text(&p);
    let line = text
        .lines()
        .find(|l| l.contains("| youtube | booked"))
        .unwrap();
    assert!(
        line.ends_with("| failed | failed | failed | failed | failed |"),
        "{line}"
    );
}

#[test]
fn one_platform_synced_and_one_pending_each_say_so() {
    let half = r#"{"postId":"p1","status":"published","syncStatus":"partial","platformAnalytics":[
      {"platform":"instagram","status":"published","syncStatus":"synced","accountId":"acc_ig",
       "analytics":{"likes":42,"comments":5}},
      {"platform":"youtube","status":"published","syncStatus":"pending","accountId":"acc_yt",
       "analytics":{"likes":0,"comments":0,"views":0}}]}"#;
    let p = run(&fake().on("/analytics?postId=p1", 200, half), &chosen());
    let of = |platform: &str| {
        &p.rows
            .iter()
            .find(|r| r.post == "p1" && r.platform == platform)
            .unwrap()
            .got
    };
    assert!(matches!(of("instagram"), Got::Numbers(n) if n.likes == Some(42.0)));
    assert_eq!(of("youtube"), &Got::Pending(None));
}

#[test]
fn drafts_cancelled_and_failed_posts_say_so_and_are_not_asked() {
    let posts = r#"{"posts":[
      {"_id":"d1","content":"A draft with a slot","status":"draft","scheduledFor":"2026-12-16T09:00:00.000Z",
       "platforms":[{"platform":"instagram","status":"pending","accountId":"acc_ig"}]},
      {"_id":"c1","content":"Taken down","status":"cancelled","scheduledFor":"2026-12-16T10:00:00.000Z",
       "platforms":[{"platform":"instagram","status":"cancelled","accountId":"acc_ig"}]},
      {"_id":"f1","content":"Never went","status":"failed","scheduledFor":"2026-12-16T11:00:00.000Z",
       "platforms":[{"platform":"instagram","status":"failed","accountId":"acc_ig"}]}],
     "pagination":{"page":1,"limit":100,"total":3,"pages":1}}"#;
    let t = fake().on("/posts?limit=100&page=1&includeHidden=true", 200, posts);
    let p = run(&t, &chosen());
    let got = |id: &str| &p.rows.iter().find(|r| r.post == id).unwrap().got;
    assert_eq!(got("d1"), &Got::NotOut("draft"));
    assert_eq!(got("c1"), &Got::NotOut("cancelled"));
    assert_eq!(got("f1"), &Got::PostFailed);
    for id in ["d1", "c1", "f1"] {
        assert!(
            !t.asked(&format!("/analytics?postId={id}")),
            "{id} was asked about"
        );
    }
    let text = note_text(&p);
    let line = text
        .lines()
        .find(|l| l.contains("A draft with a slot"))
        .unwrap();
    assert!(
        line.ends_with("| draft | draft | draft | draft | draft |"),
        "{line}"
    );
}

#[test]
fn a_pull_cut_short_never_replaces_a_fuller_note() {
    let vault = tempfile::tempdir().unwrap();
    let counted = fake().on("/analytics?postId=p2", 200, P1_NUMBERS);
    let full = run(&counted, &chosen());
    assert!(matches!(
        save(vault.path(), &full).unwrap(),
        Saved::Written(_)
    ));
    let path = vault.path().join("feeds/zernio/2026-W51.md");
    let before = std::fs::read_to_string(&path).unwrap();

    let quota = r#"{"error":"Quota exceeded","details":{"quotaExhausted":true,"resetsAt":"2026-12-22T00:00:00Z"}}"#;
    let cut = run(&fake().on("/analytics?postId=p1", 429, quota), &chosen());
    assert!(matches!(
        save(vault.path(), &cut).unwrap(),
        Saved::KeptFuller
    ));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

    // Every other post read, p1 failing: its rows would lose the numbers the note holds.
    let failing = run(
        &fake()
            .on("/analytics?postId=p1", 500, "{}")
            .on("/analytics?postId=p2", 200, P1_NUMBERS),
        &chosen(),
    );
    assert!(matches!(
        save(vault.path(), &failing).unwrap(),
        Saved::KeptFuller
    ));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

    // A pull that reads all four does replace it.
    let all = run(
        &fake().on("/analytics?postId=p2", 200, P1_NUMBERS),
        &chosen(),
    );
    assert_eq!(all.read, super::tests::ALL_READ);
    assert!(matches!(
        save(vault.path(), &all).unwrap(),
        Saved::Written(_)
    ));
}

#[test]
fn a_ticked_account_zernio_no_longer_shows_is_named() {
    let vault = tempfile::tempdir().unwrap();
    let full = run(&fake(), &chosen());
    save(vault.path(), &full).unwrap();
    let path = vault.path().join("feeds/zernio/2026-W51.md");
    let before = std::fs::read_to_string(&path).unwrap();

    let only_yt = ACCOUNTS.replace(r#""_id":"acc_ig""#, r#""_id":"acc_moved""#);
    let p = run(&fake().on("/accounts", 200, &only_yt), &chosen());
    assert!(
        p.lines
            .iter()
            .any(|l| l.contains("no longer shows 1 ticked account(s): acc_ig")),
        "{:?}",
        p.lines
    );
    assert!(note_text(&p).contains("acc_ig"), "{}", note_text(&p));
    assert!(matches!(save(vault.path(), &p).unwrap(), Saved::KeptFuller));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn names_and_text_cannot_break_the_table_or_make_a_link() {
    let named = ACCOUNTS.replace("Garden Notes Video", "Garden | Notes [[Video]]");
    let posts = POSTS_1.replace("Seed swap this weekend", "Seed swap, see [[Swap list]]");
    let t = fake().on("/accounts", 200, &named).on(
        "/posts?limit=100&page=1&includeHidden=true",
        200,
        &posts,
    );
    let text = note_text(&run(&t, &chosen()));
    let yt = text
        .lines()
        .find(|l| l.contains("| youtube | booked"))
        .unwrap();
    assert_eq!(yt.matches('|').count(), 11, "{yt}");
    assert!(!text.contains("[["), "{text}");
    assert!(!text.contains("]]"), "{text}");
}

#[test]
fn native_post_with_no_readable_time_is_counted() {
    let undated = NATIVE_IG.replace("2026-12-18T07:15:00.000Z", "sometime");
    let t = fake()
        .on_v2(
            "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
            200,
            &undated,
        )
        .on_v2(
            "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100&cursor=c2",
            200,
            NONE_V2,
        );
    let p = run(&t, &chosen());
    assert!(
        p.lines
            .iter()
            .any(|l| l.contains("1 native posts have no publish time")),
        "{:?}",
        p.lines
    );
    assert!(note_text(&p).contains("1 native posts have no publish time"));
}

#[test]
fn account_names_are_shown_once_at_and_never_as_terminal_controls() {
    let (_dir, dirs) = home();
    let s = FakeSecrets::default();
    let k = test_key();
    let accounts = ACCOUNTS.replace("Garden Notes Video", r"Video\u001b[2J\u001b]0;owned\u0007");
    let t = fake().on("/accounts", 200, &accounts);
    let (r, said) = connect_with(&dirs, &t, &s, &format!("{k}\nall\n"));
    r.unwrap();
    assert!(
        said.contains("1. instagram: @garden.notes (Garden Notes)"),
        "{said}"
    );
    assert!(!said.contains("@@"), "{said}");
    assert!(
        !said.contains('\u{1b}') && !said.contains('\u{7}'),
        "{said:?}"
    );
}

#[test]
fn a_bad_new_key_says_the_old_one_is_still_kept() {
    let (_dir, dirs) = home();
    let s = FakeSecrets::default();
    let k = test_key();
    connect_with(&dirs, &fake(), &s, &format!("{k}\nall\n"))
        .0
        .unwrap();
    let refused = fake().on("/accounts", 401, r#"{"error":"Invalid API key"}"#);
    let typo = ["zk", "live", "TYPOfake", "0000000000"].join("_");
    let (r, _) = connect_with(&dirs, &refused, &s, &format!("{typo}\nall\n"));
    let e = format!("{:#}", r.unwrap_err());
    assert!(e.contains("the key connected before is still kept"), "{e}");
    assert!(!e.contains("Nothing was kept"), "{e}");
    assert_eq!(s.kept.borrow().as_deref(), Some(k.as_str()));
}
