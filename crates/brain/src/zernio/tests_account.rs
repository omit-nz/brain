//! What a real account does to the feed: one platform's numbers in before another's, a login that
//! ran out, a story, a text of a platform's own, a Premiere still to air. Every value is invented,
//! as in `tests`; the shapes are from Zernio's v1 and v2 descriptions.

use jiff::civil::date;
use jiff::tz::TimeZone;

use super::Key;
use super::client::Client;
use super::pull::{Ask, Pulled, Week, pull};
use super::tests::{
    API, Fake, N1_NUMBERS, NATIVE_IG_2, NONE_V2, P1_NUMBERS, POSTS_1, chosen, fake, note_text, run,
    save, test_key,
};

const NATIVE: &str = "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100";
const NATIVE_YT: &str = "/external-posts?accountId=acc_yt&includeZernioPosts=true&limit=100";
const POSTS: &str = "/posts?limit=100&page=1&includeHidden=true";
const OUT: &str = "left out, it looks like it holds a key";

/// The row of `text` that holds every part given.
fn row<'t>(text: &'t str, parts: &[&str]) -> &'t str {
    text.lines()
        .find(|l| l.starts_with("| 2026") && parts.iter().all(|p| l.contains(p)))
        .unwrap_or_else(|| panic!("no row with {parts:?} in {text}"))
}

/// A page of native posts of which this is the one.
fn page(post: &str) -> String {
    format!(r#"{{"data":[{post}],"pagination":{{"nextCursor":null,"hasMore":false}}}}"#)
}

#[test]
fn a_202_with_one_platform_synced_keeps_its_numbers() {
    let half = r#"{"postId":"p1","status":"scheduled","syncStatus":"pending","platformAnalytics":[
      {"platform":"instagram","status":"published","syncStatus":"synced","accountId":"acc_ig",
       "analytics":{"likes":42,"comments":5}},
      {"platform":"youtube","status":"published","syncStatus":"pending","accountId":"acc_yt",
       "analytics":{"likes":0,"comments":0,"views":0}}]}"#;
    let p = run(&fake().on("/analytics?postId=p1", 202, half), &chosen());
    let text = note_text(&p);
    let ig = row(&text, &["instagram", "Planting"]);
    assert!(
        ig.ends_with("| 42 | 5 | no data | no data | no data |"),
        "{ig}"
    );
    let yt = row(&text, &["youtube", "Planting"]);
    assert!(
        yt.ends_with("| pending | pending | pending | pending | pending |"),
        "{yt}"
    );
}

#[test]
fn a_202_that_says_nothing_of_a_platform_leaves_it_pending() {
    for body in [
        "not JSON",
        r#"{"postId":"p1","platformAnalytics":[]}"#,
        r#"{"postId":"p1","platformAnalytics":"none"}"#,
        r#"{"postId":"p1","platformAnalytics":[{"platform":"instagram","accountId":"acc_ig",
            "analytics":{"likes":0}}]}"#,
    ] {
        let text = note_text(&run(
            &fake().on("/analytics?postId=p1", 202, body),
            &chosen(),
        ));
        let ig = row(&text, &["instagram", "Planting"]);
        assert!(ig.ends_with("| pending | pending |"), "{body}: {ig}");
    }
}

/// `fake()` where YouTube has a native post with numbers and Instagram's list answers `status`.
fn instagram_answers(status: u16, body: &str) -> Fake {
    let video = page(
        r#"{"id":"v1","platform":"youtube","platformPostId":"yt9","content":"Pruning the pear",
            "publishedAt":"2026-12-17T10:00:00.000Z"}"#,
    );
    let numbers = N1_NUMBERS
        .replace("\"n1\"", "\"v1\"")
        .replace("instagram", "youtube")
        .replace("acc_ig", "acc_yt");
    fake()
        .on_v2(NATIVE, status, body)
        .on_v2(NATIVE_YT, 200, &video)
        .on("/analytics?postId=v1", 200, &numbers)
}

const RECONNECT: &str = r#"{"error":{"code":"reconnect_required","type":"authentication_error","message":"Reconnect the account"}}"#;

#[test]
fn one_account_to_reconnect_does_not_stop_the_others() {
    let p = run(&instagram_answers(401, RECONNECT), &chosen());
    let text = note_text(&p);
    let video = row(&text, &["youtube", "Pruning the pear"]);
    assert!(video.contains("| 30 | 2 |"), "{video}");
    // The booked posts of the account are read all the same.
    row(&text, &["instagram", "Planting", "| 42 | 5 |"]);
    for said in [&text, &p.lines.join("\n")] {
        let line = said
            .lines()
            .find(|l| {
                l.starts_with("The native posts of instagram @garden.notes could not be read")
            })
            .unwrap_or_else(|| panic!("{said}"));
        assert!(line.contains("Reconnect the account"), "{line}");
        assert!(
            line.ends_with("Reconnect that account in Zernio, then pull again."),
            "{line}"
        );
    }
}

#[test]
fn a_list_zernio_fails_or_keeps_busy_costs_that_account_alone() {
    for status in [202, 403, 404, 424, 429, 500, 503] {
        let p = run(&instagram_answers(status, "{}"), &chosen());
        let text = note_text(&p);
        row(&text, &["youtube", "Pruning the pear", "| 30 | 2 |"]);
        assert!(
            text.contains("The native posts of instagram @garden.notes could not be read"),
            "{status}: {text}"
        );
    }
}

#[test]
fn a_list_that_failed_never_replaces_a_fuller_note() {
    let vault = tempfile::tempdir().unwrap();
    save(vault.path(), &run(&fake(), &chosen())).unwrap();
    let path = vault.path().join("feeds/zernio/2026-W51.md");
    let before = std::fs::read_to_string(&path).unwrap();
    let t = fake().on_v2(NATIVE, 401, RECONNECT);
    save(vault.path(), &run(&t, &chosen())).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn a_week_with_a_list_not_read_is_not_called_empty() {
    let t = fake()
        .on(POSTS, 200, r#"{"posts":[]}"#)
        .on_v2(NATIVE, 500, "{}");
    let text = note_text(&run(&t, &chosen()));
    assert!(
        text.contains("No posts this week in what was read."),
        "{text}"
    );
}

const LOGIN: &str = r#"{"error":"Reconnect the account","code":"reconnect_required"}"#;

#[test]
fn one_accounts_login_on_a_posts_numbers_costs_that_post_alone() {
    let post = |id: &str, platform: &str, account: &str| {
        format!(
            r#"{{"_id":"{id}","content":"On {platform}","status":"published",
                "scheduledFor":"2026-12-15T09:00:00.000Z","platforms":[{{"platform":"{platform}",
                "status":"published","accountId":"{account}"}}]}}"#
        )
    };
    let posts = format!(
        r#"{{"posts":[{},{}],"pagination":{{"pages":1}}}}"#,
        post("p1", "instagram", "acc_ig"),
        post("p2", "youtube", "acc_yt")
    );
    let t = fake()
        .on(POSTS, 200, &posts)
        .on_v2(NATIVE, 200, NONE_V2)
        .on("/analytics?postId=p1", 401, LOGIN)
        .on("/analytics?postId=p2", 200, P1_NUMBERS);
    let p = run(&t, &chosen());
    let text = note_text(&p);
    row(&text, &["On instagram", "| not read | not read |"]);
    row(&text, &["On youtube", "| 9 | 0 | 233 |"]);
    let line = text.lines().find(|l| l.contains("post p1: "));
    let line = line.unwrap_or_else(|| panic!("{text}"));
    assert!(line.contains("Zernio answered 401: "), "{line}");
    assert!(
        line.ends_with(". Reconnect @garden.notes in Zernio, then pull again."),
        "{line}"
    );
    let said = p.lines.join("\n");
    assert!(!said.contains("refused to give numbers"), "{said}");
    assert!(!text.contains("refused to give numbers"), "{text}");
}

#[test]
fn a_login_on_a_post_of_two_accounts_names_neither() {
    let text = note_text(&run(
        &fake().on("/analytics?postId=p1", 401, LOGIN),
        &chosen(),
    ));
    for platform in ["instagram", "youtube"] {
        let line = text
            .lines()
            .find(|l| l.contains(&format!("{platform} post p1: ")))
            .unwrap_or_else(|| panic!("{text}"));
        assert!(
            line.ends_with(". Reconnect one of its accounts in Zernio, then pull again."),
            "{line}"
        );
    }
    row(&text, &["instagram", "Frost", "| 30 | 2 |"]);
}

/// The lines `p` prints about posts whose numbers were not read; the note holds each too.
fn numbers_not_read(p: &Pulled) -> Vec<String> {
    let text = note_text(p);
    let said: Vec<String> = p
        .lines
        .iter()
        .filter(|l| l.starts_with("The numbers of "))
        .cloned()
        .collect();
    for line in &said {
        assert!(text.contains(&format!("\n{line}\n")), "{line:?}: {text}");
    }
    said
}

/// p2 and n1, both on Instagram alone, answering a 401 that is not the key's.
fn two_posts_to_reconnect() -> Fake {
    fake()
        .on("/analytics?postId=p2", 401, LOGIN)
        .on("/analytics?postId=n1", 401, LOGIN)
}

#[test]
fn two_posts_of_one_account_to_reconnect_are_said_in_one_line() {
    let said = numbers_not_read(&run(&two_posts_to_reconnect(), &chosen()));
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with(
            "The numbers of 2 post(s) of instagram @garden.notes could not be read in this pull. \
             Zernio answered 401: "
        ),
        "{said:?}"
    );
    assert!(
        said[0].ends_with(". Reconnect that account in Zernio, then pull again."),
        "{said:?}"
    );
}

#[test]
fn posts_on_several_accounts_are_counted_in_a_line_that_names_none() {
    // p1 on Instagram and YouTube; then on two Instagram accounts, the second not ticked, and a
    // body with no code.
    let unticked = POSTS_1
        .replace("youtube", "instagram")
        .replace("acc_yt", "acc_other");
    for (posts, body) in [
        (POSTS_1, LOGIN),
        (unticked.as_str(), r#"{"error":"Not signed in"}"#),
    ] {
        let t = fake()
            .on(POSTS, 200, posts)
            .on("/analytics?postId=p1", 401, body);
        let p = run(&t, &chosen());
        let said = numbers_not_read(&p);
        assert_eq!(said.len(), 1, "{:?}", p.lines);
        assert!(
            said[0].starts_with(
                "The numbers of 1 post(s) on several accounts could not be read in this pull. "
            ),
            "{said:?}"
        );
        assert!(
            said[0]
                .ends_with(". Reconnect one of each post's accounts in Zernio, then pull again."),
            "{said:?}"
        );
        assert!(!said[0].contains("garden"), "{said:?}");
        let text = note_text(&p);
        let line = text.lines().find(|l| l.contains("post p1: ")).unwrap();
        assert!(
            line.ends_with(". Reconnect one of its accounts in Zernio, then pull again."),
            "{line}"
        );
    }
}

#[test]
fn an_account_named_for_its_list_is_not_named_again_for_its_numbers() {
    // Its list failed for another reason: what to do is what the numbers say.
    for status in [401, 500] {
        let t = two_posts_to_reconnect().on_v2(NATIVE, status, "{}");
        let p = run(&t, &chosen());
        assert_eq!(numbers_not_read(&p), Vec::<String>::new());
        let named: Vec<&String> = p
            .lines
            .iter()
            .filter(|l| l.contains("instagram @garden.notes"))
            .collect();
        assert_eq!(named.len(), 1, "{:?}", p.lines);
        assert!(
            named[0].ends_with(". Reconnect that account in Zernio, then pull again."),
            "{status}: {named:?}"
        );
    }
}

/// A pull of the week of `day`, at `now`.
fn pulled(t: &Fake, day: jiff::civil::Date, now: &str) -> anyhow::Result<Pulled> {
    let key = Key::parse(&test_key()).unwrap();
    pull(&Ask {
        client: Client::new(t, API, &key, t),
        chosen: &chosen(),
        week: Week::of(day),
        now: now.parse().unwrap(),
        tz: &TimeZone::UTC,
        me: "me",
    })
}

#[test]
fn what_stops_every_account_stops_the_pull() {
    let refused = r#"{"error":{"code":"invalid_credentials","message":"Unknown key"}}"#;
    let quota = r#"{"error":{"details":{"quotaExhausted":true,"resetsAt":"2026-12-22"}}}"#;
    let at = |t: &Fake| pulled(t, date(2026, 12, 16), "2026-12-21T08:00:00Z");
    let e = at(&fake().on_v2(NATIVE, 401, refused)).unwrap_err();
    assert!(
        e.to_string()
            .contains("run brain feed zernio connect again"),
        "{e}"
    );
    let e = at(&fake().on_v2(NATIVE, 429, quota)).unwrap_err();
    assert!(e.to_string().contains("quota is used up"), "{e}");
    // No answer at all.
    let cursor = NATIVE_IG_2
        .replace("null,\"hasMore\"", "\"gone\",\"hasMore\"")
        .replace("\"hasMore\":false", "\"hasMore\":true");
    let e = at(&fake().on_v2(NATIVE, 200, &cursor)).unwrap_err();
    assert!(e.to_string().contains("could not be reached"), "{e}");
}

#[test]
fn native_posts_are_not_asked_for_on_the_path_that_ends() {
    let t = fake();
    run(&t, &chosen());
    let calls = t.calls.borrow();
    let native: Vec<&String> = calls
        .iter()
        .map(|(url, _, _)| url)
        .filter(|url| url.contains("external-posts"))
        .collect();
    assert_eq!(native.len(), 3, "{native:?}");
    for url in native {
        assert!(
            url.contains(".invalid/v2/external-posts?accountId="),
            "{url}"
        );
        assert!(url.contains("&includeZernioPosts=true&"), "{url}");
    }
}

#[test]
fn a_story_has_no_likes_or_saves() {
    let zeros = |id: &str| {
        format!(
            r#"{{"postId":"{id}","platformAnalytics":[{{"platform":"instagram","status":"published",
                "syncStatus":"synced","accountId":"acc_ig",
                "analytics":{{"likes":0,"comments":0,"saves":0,"views":80,"reach":70}}}}]}}"#
        )
    };
    let native = |kind: &str| {
        page(&format!(
            r#"{{"id":"s1","platform":"instagram","platformPostId":"ig5","content":"A day only",
                "publishedAt":"2026-12-17T10:00:00.000Z","mediaProductType":"{kind}"}}"#
        ))
    };
    let booked = |data: &str| {
        format!(
            r#"{{"posts":[{{"_id":"s2","content":"Booked for a day","status":"published",
                "scheduledFor":"2026-12-16T09:00:00.000Z","platforms":[{{"platform":"instagram",
                "status":"published","accountId":"acc_ig","platformSpecificData":{data}}}]}}],
                "pagination":{{"pages":1}}}}"#
        )
    };
    let got = |kind: &str, data: &str| {
        let t = fake()
            .on(POSTS, 200, &booked(data))
            .on_v2(NATIVE, 200, &native(kind))
            .on("/analytics?postId=s1", 200, &zeros("s1"))
            .on("/analytics?postId=s2", 200, &zeros("s2"));
        run(&t, &chosen())
    };
    let p = got("STORY", r#"{"contentType":"story"}"#);
    let text = note_text(&p);
    for of in ["A day only", "Booked for a day"] {
        let line = row(&text, &[of]);
        assert!(
            line.ends_with("| no data | 0 | 80 | 70 | no data |"),
            "{line}"
        );
    }
    assert_eq!(p.read, 6);
    // A reel and a feed post keep all five, zeros among them.
    assert_eq!(got("REELS", r#"{"shareToFeed":true}"#).read, 10);
    assert_eq!(got("FEED", "null").read, 10);
}

#[test]
fn a_key_the_cut_goes_through_costs_its_cell() {
    let key = format!("ghp_{}", "a1B2c3D4e5F6".repeat(3));
    for caption in [
        format!("Our new deploy key is {key}"),
        format!("Our new deploy key is {key} and more words after it"),
        "password: Kx9v[7Qz2]".into(),
    ] {
        let posts = POSTS_1.replace("Planting the | winter beds today", &caption);
        let p = run(&fake().on(POSTS, 200, &posts), &chosen());
        let text = note_text(&p);
        row(&text, &["instagram", OUT, "| 42 | 5 |"]);
        assert!(!text.contains("ghp_") && !text.contains("Kx9v"), "{text}");
        let said = p.lines.join("\n");
        assert!(said.contains("this pull's note: 2 text(s)"), "{said}");
    }
    // What nobody sees costs nothing.
    let long = format!("{} {key}", "Slow beds and patience ".repeat(4));
    let posts = POSTS_1.replace("Planting the | winter beds today", &long);
    let text = note_text(&run(&fake().on(POSTS, 200, &posts), &chosen()));
    assert!(text.contains("Slow beds") && !text.contains(OUT), "{text}");
}

#[test]
fn a_pending_entry_with_an_error_says_why() {
    let numbers = P1_NUMBERS
        .replace(r#""syncStatus":"synced""#, r#""syncStatus":"pending""#)
        .replace(
            r#""errorMessage":null"#,
            r#""errorMessage":"The login ran out""#,
        );
    let text = note_text(&run(
        &fake().on("/analytics?postId=p1", 200, &numbers),
        &chosen(),
    ));
    assert!(
        text.contains(
            "\nPending:\n\n- 2026-12-15 instagram post p1: Zernio says: The login ran out\n"
        ),
        "{text}"
    );
    row(&text, &["instagram", "Planting", "| pending | pending |"]);
}

#[test]
fn a_platforms_own_caption_is_the_one_shown() {
    let posts = |own: &str| {
        POSTS_1.replace(
            r#""accountId":"acc_ig","platformPostId":"ig1""#,
            &format!(r#""accountId":"acc_ig","platformPostId":"ig1","customContent":{own}"#),
        )
    };
    let text = |own: &str| note_text(&run(&fake().on(POSTS, 200, &posts(own)), &chosen()));
    let own = text(r#""Beds, for Instagram""#);
    row(&own, &["instagram", "| Beds, for Instagram | 42 |"]);
    row(
        &own,
        &["youtube", "| Planting the / winter beds today | 9 |"],
    );
    for none in ["null", r#""""#] {
        row(&text(none), &["instagram", "| Planting the / winter"]);
    }
}

#[test]
fn a_premiere_not_yet_aired_is_not_out_yet() {
    let video = |airs: &str| {
        page(&format!(
            r#"{{"id":"v1","platform":"youtube","platformPostId":"yt9","content":"The big reveal",
                "publishedAt":"2026-12-15T10:00:00.000Z","upcomingStartAt":{airs}}}"#
        ))
    };
    let numbers = N1_NUMBERS
        .replace("\"n1\"", "\"v1\"")
        .replace("instagram", "youtube")
        .replace("acc_ig", "acc_yt");
    let at = |airs: &str, day, now: &str| {
        let t = fake()
            .on_v2(NATIVE, 200, NONE_V2)
            .on_v2(NATIVE_YT, 200, &video(airs))
            .on("/analytics?postId=v1", 200, &numbers);
        note_text(&pulled(&t, day, now).unwrap())
    };
    let (upload, airing) = (date(2026, 12, 15), date(2026, 12, 23));
    let ahead = r#""2026-12-23T18:00:00.000Z""#;
    // Not in the week it was uploaded; in the one it airs, and not out yet.
    let text = at(ahead, upload, "2026-12-21T08:00:00Z");
    assert!(!text.contains("The big reveal"), "{text}");
    let text = at(ahead, airing, "2026-12-21T08:00:00Z");
    let line = row(&text, &["2026-12-23", "The big reveal"]);
    assert!(line.contains("| not out yet | not out yet |"), "{line}");
    // Once it aired, Zernio gives no such time and `publishedAt` is when it did.
    let text = at("null", upload, "2026-12-21T08:00:00Z");
    row(&text, &["2026-12-15", "The big reveal", "| 30 | 2 |"]);
}
