//! Answers from Zernio that are odd but possible: a status that contradicts the numbers, 429s
//! that do not end, a failed post, an error message or a malformed field that holds the key.
//! Every reply is invented, as in `tests`.

use super::Key;
use super::client::{Client, Error};
use super::pull::{Got, Origin};
use super::tests::{API, BASE, Fake, POSTS_1, chosen, fake, note_text, run, test_key};

#[test]
fn status_pending_with_zeroed_numbers_renders_pending() {
    let zeroed = r#"{"platformAnalytics":[
      {"platform":"instagram","status":"published","syncStatus":"pending","accountId":"acc_ig",
       "analytics":{"likes":0,"comments":0,"views":0,"reach":0,"saves":0}}]}"#;
    let p = run(&fake().on("/analytics?postId=p1", 200, zeroed), &chosen());
    let ig = p
        .rows
        .iter()
        .find(|r| r.post == "p1" && r.platform == "instagram")
        .unwrap();
    assert_eq!(ig.got, Got::Pending(None), "{:?}", p.rows);
    let text = note_text(&p);
    let line = text
        .lines()
        .find(|l| l.contains("| instagram | booked") && l.contains("Planting"))
        .unwrap();
    assert!(
        line.ends_with("| pending | pending | pending | pending | pending |"),
        "{line}"
    );
    assert!(!line.contains("| 0 |"), "{line}");
}

#[test]
fn busy_twice_stops_asking_for_numbers() {
    let busy = r#"{"error":"Rate limit exceeded.","details":{"retryAfterSeconds":1}}"#;
    let t = fake().at(
        &format!("{BASE}/analytics?postId=p1"),
        vec![(429, busy.into()), (429, busy.into())],
    );
    let p = run(&t, &chosen());
    let calls = t.calls.borrow();
    let second_busy = calls
        .iter()
        .rposition(|c| c.0.ends_with("/analytics?postId=p1"))
        .unwrap();
    let after: Vec<&str> = calls[second_busy + 1..]
        .iter()
        .map(|c| c.0.as_str())
        .collect();
    assert_eq!(
        after,
        Vec::<&str>::new(),
        "asked again after Zernio was busy twice"
    );
    assert!(p.rows.iter().all(|r| r.got == Got::NotRead), "{:?}", p.rows);
    assert!(
        p.lines
            .iter()
            .any(|l| l.contains("Zernio is busy; try again later")),
        "{:?}",
        p.lines
    );
    assert!(note_text(&p).contains("Zernio is busy; try again later"));
}

#[test]
fn failed_booked_post_shows_failed() {
    let failed = POSTS_1.replace(
        r#"{"platform":"instagram","status":"published","accountId":"acc_ig"}]},"#,
        r#"{"platform":"instagram","status":"failed","accountId":"acc_ig"}]},"#,
    );
    assert_ne!(failed, POSTS_1, "nothing to plant on");
    let t = fake().on("/posts?limit=100&page=1&includeHidden=true", 200, &failed);
    let p = run(&t, &chosen());
    let seed = p.rows.iter().find(|r| r.post == "p2").unwrap();
    assert_eq!(seed.got, Got::PostFailed, "{:?}", p.rows);
    assert!(
        !t.asked("/analytics?postId=p2"),
        "numbers asked for a post that never went out"
    );
    let text = note_text(&p);
    let line = text.lines().find(|l| l.contains("Seed swap")).unwrap();
    assert!(
        line.ends_with("| failed | failed | failed | failed | failed |"),
        "{line}"
    );
}

#[test]
fn error_message_is_redacted_and_shown_short() {
    let k = test_key();
    let long = "x".repeat(300);
    let body = serde_json::json!({"platformAnalytics": [{
        "platform": "instagram", "status": "published", "syncStatus": "unavailable",
        "accountId": "acc_ig",
        "errorMessage": format!("token {k} expired {long}")
    }]})
    .to_string();
    let p = run(&fake().on("/analytics?postId=p1", 200, &body), &chosen());
    let ig = p
        .rows
        .iter()
        .find(|r| r.post == "p1" && r.platform == "instagram")
        .unwrap();
    let Got::NoData(Some(why)) = &ig.got else {
        panic!("{:?}", ig.got)
    };
    assert!(!why.contains(&k), "{why}");
    // On one line as the note writes it, square brackets as round ones, the mark too.
    assert!(why.starts_with("token (key) expired"), "{why}");
    assert!(why.chars().count() <= 100, "{} chars", why.chars().count());
    let text = note_text(&p);
    // The note writes square brackets as round ones, the redaction mark too.
    assert!(text.contains("Zernio says: token (key) expired"), "{text}");
    assert!(!text.contains(&k));
}

#[test]
fn shape_error_is_redacted_where_built() {
    let k = test_key();
    let body = serde_json::json!({"accounts": [
        {"_id": "acc_ig", "platform": "instagram", "followersCount": k}
    ]})
    .to_string();
    let t = Fake::default().on("/accounts", 200, &body);
    let key = Key::parse(&k).unwrap();
    let e = Client::new(&t, API, &key, &t).accounts().unwrap_err();
    let Error::Shape(why) = &e else {
        panic!("{e:?}")
    };
    assert!(why.contains("invalid type"), "{why}");
    assert!(!why.contains(&k), "the key is in the error as built: {why}");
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
    assert_eq!(ig.got, Got::Pending(None), "{:?}", p.rows);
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
        &fake().on(
            "/posts?limit=100&page=1&includeHidden=true",
            200,
            &unmatched,
        ),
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
