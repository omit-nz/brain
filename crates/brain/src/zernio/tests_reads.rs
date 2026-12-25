//! How a pull reads what Zernio sends and what the note says of it: lists that are null, pages
//! that give no pages, which booked post hides which native one, a key in a platform's name, when
//! a post that went out after midnight is placed, and the lines and names the person reads. Every
//! value is invented, as in `tests`.

use jiff::Timestamp;
use jiff::civil::date;
use jiff::tz::{TimeZone, offset};

use super::Key;
use super::client::{Client, Error};
use super::note::Saved;
use super::pull::{Ask, Got, Origin, Pulled, UNREACHED, Week, posts_in, pull};
use super::tests::{
    ACCOUNTS, API, Fake, FakeSecrets, NATIVE_IG, NONE_V2, P1_NUMBERS, chosen, fake, note_text, run,
    save, test_key,
};
use super::tests_key::{connect_with, home};

const PAGE_1: &str = "/posts?limit=100&page=1&includeHidden=true";

/// `posts` as the whole booked list, one page.
fn booked(posts: &str) -> Fake {
    fake().on(
        PAGE_1,
        200,
        &format!(r#"{{"posts":[{posts}],"pagination":{{"pages":1}}}}"#),
    )
}

/// A pull of week 51 in `tz`, or why it stopped.
fn pull_in(t: &Fake, tz: &TimeZone) -> anyhow::Result<Pulled> {
    let key = Key::parse(&test_key()).unwrap();
    pull(&Ask {
        client: Client::new(t, API, &key, t),
        chosen: &chosen(),
        week: Week::of(date(2026, 12, 16)),
        now: "2026-12-21T08:00:00Z".parse::<Timestamp>().unwrap(),
        tz,
        me: "me",
    })
}

#[test]
fn a_post_whose_platforms_are_null_is_read_as_having_none() {
    let t = booked(
        r#"{"_id":"q0","content":"Nothing here","status":"published","scheduledFor":"2026-12-16T09:00:00.000Z","platforms":null},
           {"_id":"p2","content":"Seed swap this weekend","status":"published","scheduledFor":"2026-12-17T18:30:00.000Z",
            "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig"}]}"#,
    );
    let p = pull_in(&t, &TimeZone::UTC).unwrap();
    assert!(p.rows.iter().any(|r| r.post == "p2"), "{:?}", p.rows);
    assert!(p.rows.iter().all(|r| r.post != "q0"), "{:?}", p.rows);
}

#[test]
fn null_platform_analytics_are_no_data() {
    let t = fake().on(
        "/analytics?postId=p1",
        200,
        r#"{"postId":"p1","platformAnalytics":null}"#,
    );
    let p = run(&t, &chosen());
    let p1: Vec<&Got> = p
        .rows
        .iter()
        .filter(|r| r.post == "p1")
        .map(|r| &r.got)
        .collect();
    assert_eq!(p1, [&Got::NoData(None), &Got::NoData(None)], "{:?}", p.rows);
}

#[test]
fn a_pagination_that_gives_no_pages_is_refused() {
    let key = Key::parse(&test_key()).unwrap();
    for pagination in ["{}", r#"{"totalPages":3}"#] {
        let one = r#"{"_id":"p2","status":"published","scheduledFor":"2026-12-17T18:30:00.000Z","platforms":[]}"#;
        let body = format!(r#"{{"posts":[{one}],"pagination":{pagination}}}"#);
        let t = fake().on(PAGE_1, 200, &body);
        let got = Client::new(&t, API, &key, &t).posts();
        assert!(
            matches!(&got, Err(Error::Shape(why)) if why.contains("could not be followed")),
            "{pagination}: {got:?}"
        );
    }
    // No pagination at all on a short page is still the whole list.
    let t = fake().on(PAGE_1, 200, r#"{"posts":[]}"#);
    assert!(Client::new(&t, API, &key, &t).posts().is_ok());
}

/// The native list of acc_ig: one post, with `platform_post_id`, out on Wednesday.
fn native(platform_post_id: &str) -> String {
    format!(
        r#"{{"data":[{{"id":"n7","platform":"instagram","platformPostId":"{platform_post_id}",
            "content":"Out in the app","publishedAt":"2026-12-16T12:00:00.000Z"}}],
            "pagination":{{"nextCursor":null,"hasMore":false}}}}"#
    )
}

fn native_rows(t: &Fake) -> Vec<String> {
    let p = run(t, &["acc_ig".into(), "acc_yt".into(), "acc_other".into()]);
    p.rows
        .iter()
        .filter(|r| r.origin == Origin::Native)
        .map(|r| r.post.clone())
        .collect()
}

#[test]
fn an_empty_platform_post_id_hides_no_native_post() {
    let t = booked(
        r#"{"_id":"q1","content":"Booked","status":"published","scheduledFor":"2026-12-16T09:00:00.000Z",
            "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig","platformPostId":""}]}"#,
    )
    .on_v2("/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100", 200, &native(""));
    assert_eq!(native_rows(&t), ["n7"]);
}

#[test]
fn a_booked_post_hides_only_its_own_accounts_native_copy() {
    // Booked on acc_other with platform id ig7; acc_ig published its own ig7 natively.
    let t = booked(
        r#"{"_id":"q1","content":"Booked","status":"published","scheduledFor":"2026-12-16T09:00:00.000Z",
            "platforms":[{"platform":"instagram","status":"published","accountId":"acc_other","platformPostId":"ig7"}]}"#,
    )
    .on_v2("/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100", 200, &native("ig7"));
    assert_eq!(native_rows(&t), ["n7"]);
}

#[test]
fn a_key_in_a_platform_name_leaves_a_note_brain_can_update() {
    let key = test_key();
    let accounts = ACCOUNTS.replace(
        r#""_id":"acc_yt","platform":"youtube""#,
        &format!(r#""_id":"acc_yt","platform":"video {key}""#),
    );
    let vault = tempfile::tempdir().unwrap();
    let first = run(&fake().on("/accounts", 200, &accounts), &chosen());
    assert!(!note_text(&first).contains(&key));
    save(vault.path(), &first).unwrap();
    let counted =
        fake()
            .on("/accounts", 200, &accounts)
            .on("/analytics?postId=p2", 200, P1_NUMBERS);
    let again = run(&counted, &chosen());
    match save(vault.path(), &again).unwrap() {
        Saved::Written(o) => assert_eq!(o.updated.len(), 1, "{o:?}"),
        Saved::KeptFuller => panic!("kept as fuller"),
    }
}

#[test]
fn a_post_out_after_midnight_with_no_times_of_its_own_is_in_the_week_it_went_out() {
    // Booked for Sunday 23:50, out at Monday 00:10, and its platform gives no time: the next
    // week's, once, and its native copy is not a second row.
    let late = r#"{"_id":"q1","content":"Late","status":"published",
        "scheduledFor":"2026-12-13T23:50:00.000Z","publishedAt":"2026-12-14T00:10:00.000Z",
        "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig","platformPostId":"ig9"}]}"#;
    let native = NATIVE_IG.replace("2026-12-18T07:15:00.000Z", "2026-12-14T00:10:00.000Z");
    let t = booked(late)
        .on("/analytics?postId=q1", 200, P1_NUMBERS)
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
    let rows: Vec<_> = p
        .rows
        .iter()
        .filter(|r| r.post == "q1" || r.post == "n1")
        .map(|r| (r.post.as_str(), r.origin, r.at.to_string()))
        .collect();
    assert_eq!(
        rows,
        [("q1", Origin::Booked, "2026-12-14T00:10:00Z".to_string())],
        "{:?}",
        p.rows
    );
}

#[test]
fn a_reset_time_of_null_is_an_unknown_time() {
    let quota = r#"{"details":{"quotaExhausted":true,"resetsAt":null}}"#;
    let p = run(&Fake::default().on("/accounts", 429, quota), &chosen());
    assert_eq!(
        p.lines,
        ["Zernio's quota is used up; try again after an unknown time."]
    );
}

#[test]
fn a_native_list_that_fails_names_its_account_without_the_key() {
    let key = test_key();
    let accounts = ACCOUNTS.replace("@garden.notes", &format!("@garden{key}"));
    let t = fake().on("/accounts", 200, &accounts).on_v2(
        "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
        500,
        "{}",
    );
    let p = pull_in(&t, &TimeZone::UTC).unwrap();
    for said in [p.lines.join("\n"), note_text(&p)] {
        assert!(
            said.contains("The native posts of instagram @garden(key) could not be read"),
            "{said}"
        );
        assert!(!said.contains(&key), "{said}");
    }
}

#[test]
fn the_note_is_dated_by_the_weeks_monday() {
    let text = note_text(&run(&fake(), &chosen()));
    assert!(text.contains("\ndate: 2026-12-14\n"), "{text}");
}

#[test]
fn the_lists_under_the_table_give_the_day_in_the_persons_time_zone() {
    // p2 went out at 18:30 on the 17th, which is the 18th thirteen hours ahead.
    let ahead = TimeZone::fixed(offset(13));
    let t = fake().on("/analytics?postId=p2", 500, "{}");
    let text = note_text(&pull_in(&t, &ahead).unwrap());
    assert!(
        text.contains("\n- 2026-12-18 instagram post p2: "),
        "{text}"
    );
    // p1 went out at 09:00 on the 15th, which is the 14th ten hours behind.
    let behind = TimeZone::fixed(offset(-10));
    let gone = r#"{"postId":"p1","platformAnalytics":[{"platform":"instagram","status":"published",
        "syncStatus":"unavailable","accountId":"acc_ig","errorMessage":"Gone","analytics":null}]}"#;
    let t = fake().on("/analytics?postId=p1", 200, gone);
    let text = note_text(&pull_in(&t, &behind).unwrap());
    assert!(
        text.contains("\n- 2026-12-14 instagram post p1: Zernio says: Gone"),
        "{text}"
    );
}

#[test]
fn rows_at_one_moment_go_by_platform_and_account() {
    let t = booked(
        r#"{"_id":"q1","content":"Both","status":"published","scheduledFor":"2026-12-16T09:00:00.000Z",
            "platforms":[{"platform":"youtube","status":"published","accountId":"acc_yt"},
                         {"platform":"instagram","status":"published","accountId":"acc_other"},
                         {"platform":"instagram","status":"published","accountId":"acc_ig"}]}"#,
    )
    .on("/analytics?postId=q1", 200, P1_NUMBERS)
    // A YouTube name that sorts before both Instagram ones: the platform comes first.
    .on(
        "/accounts",
        200,
        &ACCOUNTS.replace(
            r#""displayName":"Garden Notes Video""#,
            r#""username":"@a.video","displayName":"Garden Notes Video""#,
        ),
    );
    let p = run(&t, &["acc_ig".into(), "acc_yt".into(), "acc_other".into()]);
    let order: Vec<(&str, &str)> = p
        .rows
        .iter()
        .filter(|r| r.post == "q1")
        .map(|r| (r.platform.as_str(), r.account.as_str()))
        .collect();
    assert_eq!(
        order,
        [
            ("instagram", "@garden.notes"),
            ("instagram", "@side.project"),
            ("youtube", "@a.video")
        ]
    );
}

#[test]
fn a_blank_display_name_is_no_name() {
    let accounts = ACCOUNTS.replace(
        r#""displayName":"Garden Notes Video""#,
        r#""displayName":"  ""#,
    );
    let (_dir, dirs) = home();
    let t = fake().on("/accounts", 200, &accounts);
    let (_, said) = connect_with(
        &dirs,
        &t,
        &FakeSecrets::default(),
        &format!("{}\nall\n", test_key()),
    );
    assert!(
        said.contains("2. youtube: acc_yt, followers: no data"),
        "{said}"
    );
    let text = note_text(&run(&t, &chosen()));
    assert!(
        text.contains("- youtube acc_yt, followers no data"),
        "{text}"
    );
}

#[test]
fn a_line_break_in_a_name_or_platform_adds_no_line_to_the_list() {
    // acc_ig is offered and its name has a break; acc_yt's platform has one, so it is not
    // offered and is named on the line of those not read.
    let accounts = ACCOUNTS
        .replace(
            r#""displayName":"Garden Notes""#,
            r#""displayName":"Garden\n3. instagram: @not.an.account""#,
        )
        .replace(
            r#""platform":"youtube","profileId""#,
            r#""platform":"youtube\r\n4. x","profileId""#,
        );
    let (_dir, dirs) = home();
    let t = fake().on("/accounts", 200, &accounts);
    let (_, said) = connect_with(
        &dirs,
        &t,
        &FakeSecrets::default(),
        &format!("{}\nall\n", test_key()),
    );
    let numbered: Vec<&str> = said
        .lines()
        .filter(|l| {
            l.split_once(". ")
                .is_some_and(|(n, _)| n.parse::<u32>().is_ok())
        })
        .collect();
    assert_eq!(numbered.len(), 2, "{said}");
}

#[test]
fn a_booked_posts_id_hides_only_its_own_accounts_native_post() {
    // Booked q1 has no platform id; acc_ig's native list holds a post whose id is q1.
    let native = r#"{"data":[{"id":"q1","platform":"instagram","content":"Out in the app",
        "publishedAt":"2026-12-16T12:00:00.000Z"}],"pagination":{"nextCursor":null,"hasMore":false}}"#;
    let on = |account: &str| {
        booked(&format!(
            r#"{{"_id":"q1","content":"Booked","status":"published","scheduledFor":"2026-12-16T09:00:00.000Z",
                "platforms":[{{"platform":"instagram","status":"published","accountId":"{account}"}}]}}"#
        ))
        .on_v2("/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100", 200, native)
    };
    assert_eq!(native_rows(&on("acc_ig")), Vec::<String>::new());
    assert_eq!(native_rows(&on("acc_other")), ["q1"]);
}

#[test]
fn a_post_that_did_not_go_out_is_placed_by_its_slot() {
    // Failed, booked for Wednesday of week 51, with a publishedAt in week 52 and no times on its
    // platform: one row, in the slot's week.
    let t = booked(
        r#"{"_id":"q1","content":"Did not go","status":"failed",
            "scheduledFor":"2026-12-16T09:00:00.000Z","publishedAt":"2026-12-22T09:00:00.000Z",
            "platforms":[{"platform":"instagram","status":"failed","accountId":"acc_ig"}]}"#,
    );
    let p = run(&t, &chosen());
    let rows: Vec<_> = p
        .rows
        .iter()
        .filter(|r| r.post == "q1")
        .map(|r| (r.at.to_string(), &r.got))
        .collect();
    assert_eq!(
        rows,
        [("2026-12-16T09:00:00Z".to_string(), &Got::PostFailed)],
        "{:?}",
        p.rows
    );
}

#[test]
fn a_username_of_spaces_or_with_a_space_before_its_at_is_read_trimmed() {
    let account = |username: &str| -> super::types::Account {
        serde_json::from_value(serde_json::json!({
            "_id": "acc_ig", "platform": "instagram",
            "username": username, "displayName": "Garden Notes"
        }))
        .unwrap()
    };
    assert_eq!(account("   ").name(), "Garden Notes");
    assert_eq!(account(" @name").name(), "@name");
    assert_eq!(account("@ name ").name(), "@name");
    assert_eq!(account(" @ ").name(), "Garden Notes");
    assert_eq!(account("@ @name").name(), "@name");
}

#[test]
fn an_empty_post_id_hides_no_native_post() {
    // A booked post with no id, and a native post that names no platform id: neither is an id.
    let t = booked(
        r#"{"_id":"","content":"Booked","status":"published","scheduledFor":"2026-12-16T09:00:00.000Z",
            "platforms":[{"platform":"instagram","status":"published","accountId":"acc_ig"}]}"#,
    )
    .on_v2("/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100", 200, &native(""));
    assert_eq!(native_rows(&t), ["n7"]);
}

#[test]
fn a_reset_time_that_is_empty_or_spaces_is_an_unknown_time() {
    for at in [r#""""#, r#""   ""#] {
        let quota = format!(r#"{{"details":{{"quotaExhausted":true,"resetsAt":{at}}}}}"#);
        let p = run(&Fake::default().on("/accounts", 429, &quota), &chosen());
        assert_eq!(
            p.lines,
            ["Zernio's quota is used up; try again after an unknown time."],
            "{at}"
        );
    }
}

#[test]
fn two_posts_with_an_empty_id_are_both_shown() {
    let post = |content: &str, at: &str| {
        format!(
            r#"{{"_id":"","content":"{content}","status":"published","scheduledFor":"{at}",
            "platforms":[{{"platform":"instagram","status":"published","accountId":"acc_ig"}}]}}"#
        )
    };
    let two_booked = format!(
        "{},{}",
        post("First", "2026-12-16T09:00:00.000Z"),
        post("Second", "2026-12-17T09:00:00.000Z")
    );
    let t = booked(&two_booked);
    let p = run(&t, &chosen());
    let booked_rows = p.rows.iter().filter(|r| r.origin == Origin::Booked).count();
    assert_eq!(booked_rows, 2, "{:?}", p.rows);
    assert_eq!(
        posts_in(p.rows.iter().filter(|r| r.origin == Origin::Booked)),
        2
    );
    asks_no_numbers_for_an_empty_id(&t, &p);

    let native = |content: &str, at: &str| {
        format!(r#"{{"id":"","platform":"instagram","content":"{content}","publishedAt":"{at}"}}"#)
    };
    let two_native = format!(
        r#"{{"data":[{},{}],"pagination":{{"nextCursor":null,"hasMore":false}}}}"#,
        native("Out in the app", "2026-12-16T12:00:00.000Z"),
        native("Out again", "2026-12-18T12:00:00.000Z")
    );
    let t = booked("").on_v2(
        "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
        200,
        &two_native,
    );
    let p = run(&t, &["acc_ig".into(), "acc_yt".into(), "acc_other".into()]);
    let native_rows = p.rows.iter().filter(|r| r.origin == Origin::Native).count();
    assert_eq!(native_rows, 2, "{:?}", p.rows);
    assert_eq!(
        posts_in(p.rows.iter().filter(|r| r.origin == Origin::Native)),
        2
    );
    asks_no_numbers_for_an_empty_id(&t, &p);
}

/// An empty id names no post: Zernio is never asked for its numbers, and its rows are no data.
fn asks_no_numbers_for_an_empty_id(t: &Fake, p: &Pulled) {
    let asked: Vec<String> = t.calls.borrow().iter().map(|c| c.0.clone()).collect();
    assert!(
        !asked.iter().any(|url| url.ends_with("/analytics?postId=")),
        "{asked:?}"
    );
    for r in p.rows.iter().filter(|r| r.post.is_empty()) {
        assert!(matches!(r.got, Got::NoData(None)), "{r:?}");
    }
}

/// Text of Zernio's own as long as a body, with a line break in it.
fn long_text() -> String {
    format!("{}\n{}", "x".repeat(5_000), "y".repeat(5_000))
}

/// `text`, which says `long_text()`, holds it only cut, on one short line.
fn bounded_in(text: &str, what: &str) {
    let start: String = text.chars().take(300).collect();
    assert!(
        text.contains("xxxx"),
        "{what}: Zernio's text is not said: {start}"
    );
    assert!(
        !text.contains("yyyy"),
        "{what}: the text past its line break is said: {start}"
    );
    for line in text.lines() {
        let n = line.chars().count();
        assert!(n <= 500, "{what}: a line of {n} characters");
    }
}

#[test]
fn a_long_reset_time_with_a_line_break_is_one_short_line() {
    let quota = serde_json::json!({"details": {"quotaExhausted": true, "resetsAt": long_text()}})
        .to_string();
    let p = run(&Fake::default().on("/accounts", 429, &quota), &chosen());
    bounded_in(&p.lines.join("\n"), "pull's line");

    let mid = run(&fake().on("/analytics?postId=p1", 429, &quota), &chosen());
    bounded_in(&note_text(&mid), "the note");
    bounded_in(&mid.lines.join("\n"), "pull's lines");

    let (_dir, dirs) = home();
    let s = FakeSecrets::default();
    let t = Fake::default().on("/accounts", 429, &quota);
    let (r, said) = connect_with(&dirs, &t, &s, &format!("{}\nall\n", test_key()));
    bounded_in(&format!("{:#}", r.unwrap_err()), "connect's refusal");
    assert!(!said.contains("yyyy"), "{said}");
}

#[test]
fn a_long_value_of_the_wrong_type_is_one_short_line() {
    let accounts = serde_json::json!({"accounts": long_text()}).to_string();
    let t = Fake::default().on("/accounts", 200, &accounts);
    let Err(e) = pull_in(&t, &TimeZone::UTC) else {
        panic!("the pull went on");
    };
    bounded_in(&format!("{e:#}"), "pull's line");

    let numbers = serde_json::json!({"postId": "p1", "platformAnalytics": long_text()}).to_string();
    let p = run(&fake().on("/analytics?postId=p1", 200, &numbers), &chosen());
    bounded_in(&note_text(&p), "the note");

    let (_dir, dirs) = home();
    let s = FakeSecrets::default();
    let t = Fake::default().on("/accounts", 200, &accounts);
    let (r, _) = connect_with(&dirs, &t, &s, &format!("{}\nall\n", test_key()));
    bounded_in(&format!("{:#}", r.unwrap_err()), "connect's refusal");
}

#[test]
fn the_first_post_zernio_cannot_be_reached_for_ends_the_numbers() {
    let post = |n: u32| {
        format!(
            r#"{{"_id":"p{n}","content":"Post {n}","status":"published","scheduledFor":"2026-12-{d}T09:00:00.000Z",
            "platforms":[{{"platform":"instagram","status":"published","accountId":"acc_ig"}}]}}"#,
            d = 13 + n
        )
    };
    let numbers = |n: u32| {
        format!(
            r#"{{"postId":"p{n}","status":"published","syncStatus":"synced","platformAnalytics":[
            {{"platform":"instagram","status":"published","syncStatus":"synced","accountId":"acc_ig",
            "analytics":{{"likes":{}}}}}]}}"#,
            10 + n
        )
    };
    let posts: Vec<String> = (1..=5).map(post).collect();
    // The third post has no answer: the stand-in fails to connect.
    let mut t = booked(&posts.join(",")).on_v2(
        "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
        200,
        NONE_V2,
    );
    for n in [1, 2, 4, 5] {
        t = t.on(&format!("/analytics?postId=p{n}"), 200, &numbers(n));
    }
    let p = run(&t, &chosen());

    let asked: Vec<String> = t.calls.borrow().iter().map(|c| c.0.clone()).collect();
    let third = asked
        .iter()
        .position(|u| u.ends_with("/analytics?postId=p3"))
        .expect("the third post was not asked for");
    assert!(
        !asked[third + 1..].iter().any(|u| u.contains("/analytics?")),
        "asked again after Zernio could not be reached: {asked:?}"
    );
    let got: Vec<(&str, bool)> = p
        .rows
        .iter()
        .map(|r| (r.post.as_str(), matches!(r.got, Got::Numbers(_))))
        .collect();
    assert_eq!(
        got,
        [
            ("p1", true),
            ("p2", true),
            ("p3", false),
            ("p4", false),
            ("p5", false)
        ]
    );
    assert!(
        p.rows[2..].iter().all(|r| r.got == Got::NotRead),
        "{:?}",
        p.rows
    );
    let note = note_text(&p);
    assert!(note.contains("| 11 |") && note.contains("| 12 |"), "{note}");
    assert_eq!(note.matches(UNREACHED).count(), 1, "{note}");
    assert_eq!(
        p.lines.iter().filter(|l| *l == UNREACHED).count(),
        1,
        "{:?}",
        p.lines
    );
}

#[test]
fn every_name_a_metric_comes_under_is_read() {
    // Which of likes, comments, views, reach and saves each name is read as.
    let table = [
        ("likes", 0),
        ("likeCount", 0),
        ("like_count", 0),
        ("comments", 1),
        ("commentCount", 1),
        ("comment_count", 1),
        ("comments_count", 1),
        ("views", 2),
        ("viewCount", 2),
        ("view_count", 2),
        ("videoViews", 2),
        ("plays", 2),
        ("reach", 3),
        ("saves", 4),
        ("saved", 4),
    ];
    for (name, which) in table {
        let analytics = serde_json::json!({ name: 7 });
        let n = super::types::Numbers::from(analytics.as_object().unwrap());
        let mut want = [None; 5];
        want[which] = Some(7.0);
        assert_eq!(
            [n.likes, n.comments, n.views, n.reach, n.saves],
            want,
            "{name}"
        );
    }
}

#[test]
fn long_names_and_ids_of_zernios_give_short_lines_and_the_numbers_are_still_read() {
    let long = |c: char| c.to_string().repeat(10_000);
    let short_lines = |text: &str, what: &str| {
        for line in text.lines() {
            let n = line.chars().count();
            assert!(n <= 400, "{what}: a line of {n} characters");
        }
    };
    // An account whose name, and one on another platform whose name and platform, are as long as
    // a body, a post id as long, and a ticked account Zernio no longer shows, its id as long.
    let accounts = serde_json::json!({"accounts": [
        {"_id": "acc_ig", "platform": "instagram", "username": long('n'), "followersCount": 3},
        {"_id": "acc_yt", "platform": "youtube", "displayName": "Garden Notes Video"},
        {"_id": "acc_li", "platform": long('p'), "username": long('o')},
    ]})
    .to_string();
    let id = long('i');
    let post =
        serde_json::json!({"posts": [{"_id": id, "content": "Long id", "status": "published",
        "scheduledFor": "2026-12-16T09:00:00.000Z",
        "platforms": [
            {"platform": "instagram", "status": "published", "accountId": "acc_ig"},
            {"platform": "youtube", "status": "published", "accountId": "acc_yt"}]}],
        "pagination": {"pages": 1}})
        .to_string();
    // Instagram's numbers are read; YouTube's say why there are none, which lists the post's id.
    let numbers = serde_json::json!({"postId": id, "platformAnalytics": [
        {"platform": "instagram", "status": "published", "syncStatus": "synced",
         "accountId": "acc_ig", "analytics": {"likes": 21}},
        {"platform": "youtube", "status": "published", "syncStatus": "unavailable",
         "accountId": "acc_yt", "errorMessage": "Deleted."}]})
    .to_string();
    let t = fake()
        .on("/accounts", 200, &accounts)
        .on(PAGE_1, 200, &post)
        .on(&format!("/analytics?postId={id}"), 200, &numbers)
        .on_v2(
            "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
            200,
            NONE_V2,
        );

    let (_dir, dirs) = home();
    let s = FakeSecrets::default();
    let (r, said) = connect_with(&dirs, &t, &s, &format!("{}\n1\n", test_key()));
    r.unwrap();
    short_lines(&said, "the list connect prints");
    assert!(said.contains("nnn") && said.contains("ooo"), "{said}");

    // The account on another platform is ticked too, as a choice made before can hold it: the
    // note lists it.
    let mut ticked = chosen();
    ticked.push("acc_li".into());
    ticked.push(long('m'));
    let p = run(&t, &ticked);
    short_lines(&p.lines.join("\n"), "pull's lines");
    assert!(p.lines.iter().any(|l| l.contains("mmm")), "{:?}", p.lines);
    let note = note_text(&p);
    short_lines(&note, "the note");
    for part in ["iii", "nnn", "ppp", "ooo"] {
        assert!(note.contains(part), "{part}: {note}");
    }
    let ig = p.rows.iter().find(|r| r.platform == "instagram").unwrap();
    assert!(
        matches!(&ig.got, Got::Numbers(n) if n.likes == Some(21.0)),
        "{:?}",
        p.rows
    );
    assert_eq!(ig.post, id, "the id itself is cut");
}

/// No run of 6 or more characters of `key` is in `text`.
fn holds_no_part_of(text: &str, key: &str, what: &str) {
    let key: Vec<char> = key.chars().collect();
    for part in key.windows(6) {
        let part: String = part.iter().collect();
        assert!(!text.contains(&part), "{what}: {part} is in it");
    }
}

#[test]
fn a_key_at_the_cut_of_a_name_or_id_leaves_no_part_of_itself() {
    let k = test_key();
    // 87 characters and then the key: the key runs across the cut at 100.
    let at_the_cut = |c: char| format!("{}{k}", c.to_string().repeat(87));
    let accounts = serde_json::json!({"accounts": [
        {"_id": "acc_ig", "platform": "instagram", "username": at_the_cut('n')},
        {"_id": "acc_yt", "platform": "youtube", "displayName": "Garden Notes Video"},
        {"_id": "acc_li", "platform": at_the_cut('p'), "username": at_the_cut('o')},
    ]})
    .to_string();
    let id = at_the_cut('i');
    let post =
        serde_json::json!({"posts": [{"_id": id, "content": "At the cut", "status": "published",
        "scheduledFor": "2026-12-16T09:00:00.000Z",
        "platforms": [
            {"platform": "instagram", "status": "published", "accountId": "acc_ig"},
            {"platform": "youtube", "status": "published", "accountId": "acc_yt"}]}],
        "pagination": {"pages": 1}})
        .to_string();
    // YouTube says why there are no numbers, which lists the post's id.
    let numbers = serde_json::json!({"postId": id, "platformAnalytics": [
        {"platform": "instagram", "status": "published", "syncStatus": "synced",
         "accountId": "acc_ig", "analytics": {"likes": 21}},
        {"platform": "youtube", "status": "published", "syncStatus": "unavailable",
         "accountId": "acc_yt", "errorMessage": "Deleted."}]})
    .to_string();
    let t = fake()
        .on("/accounts", 200, &accounts)
        .on(PAGE_1, 200, &post)
        .on(&format!("/analytics?postId={id}"), 200, &numbers)
        .on_v2(
            "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
            200,
            NONE_V2,
        );

    let (_dir, dirs) = home();
    let s = FakeSecrets::default();
    let (r, said) = connect_with(&dirs, &t, &s, &format!("{k}\n1\n"));
    r.unwrap();
    for part in ["nnn", "ppp", "ooo"] {
        assert!(said.contains(part), "{part}: {said}");
    }
    holds_no_part_of(&said, &k, "the list connect prints");

    let mut ticked = chosen();
    ticked.push("acc_li".into());
    ticked.push(at_the_cut('m'));
    let p = run(&t, &ticked);
    assert!(p.lines.iter().any(|l| l.contains("mmm")), "{:?}", p.lines);
    holds_no_part_of(&p.lines.join("\n"), &k, "pull's lines");
    let note = note_text(&p);
    for part in ["iii", "nnn", "ppp", "ooo"] {
        assert!(note.contains(part), "{part}: {note}");
    }
    holds_no_part_of(&note, &k, "the note");
}

#[test]
fn a_native_list_that_fails_names_a_long_account_on_one_short_line() {
    let accounts = ACCOUNTS.replace("@garden.notes", &"n".repeat(10_000));
    let t = fake().on("/accounts", 200, &accounts).on_v2(
        "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
        500,
        "{}",
    );
    let p = pull_in(&t, &TimeZone::UTC).unwrap();
    let said = p.lines.iter().find(|l| l.contains("could not be read"));
    let said = said.unwrap_or_else(|| panic!("{:?}", p.lines));
    assert!(!said.contains('\n'), "a line break in it");
    let n = said.chars().count();
    assert!(n <= 500, "a line of {n} characters");
    assert!(
        said.contains("instagram @nnnn"),
        "{}",
        &said[..300.min(said.len())]
    );
}
