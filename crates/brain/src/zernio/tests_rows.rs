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
    API, Fake, NONE_V2, P1_NUMBERS, POSTS_1, chosen, fake, note_text, run, save, test_key,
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
    assert!(full.complete);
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
    assert!(
        !after.complete,
        "a pull that lost a post's numbers was taken as complete"
    );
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
