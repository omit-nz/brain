//! Zernio's lists as brain reads them: hidden posts, pages that never end, a cursor given twice, a
//! full page with no word of more, and an answer too large to read. Every value is invented, as
//! in `tests`.

use super::Key;
use super::client::{Answer, Client, Error};
use super::tests::{API, BASE2, Fake, chosen, fake, run, test_key};

/// A post of the week on Instagram, as one item of a booked list.
fn booked(id: &str) -> String {
    format!(
        r#"{{"_id":"{id}","content":"Post {id}","status":"published","scheduledFor":"2026-12-16T09:00:00.000Z",
            "platforms":[{{"platform":"instagram","status":"published","accountId":"acc_ig"}}]}}"#
    )
}

#[test]
fn a_post_hidden_in_zernio_is_still_read() {
    // Zernio leaves hidden posts out of the plain list; a hidden post is still live on its
    // platform.
    let plain = r#"{"posts":[],"pagination":{"pages":1}}"#;
    let all = format!(
        r#"{{"posts":[{}],"pagination":{{"pages":1}}}}"#,
        booked("p1")
    );
    let t = fake().on("/posts?limit=100&page=1", 200, plain).on(
        "/posts?limit=100&page=1&includeHidden=true",
        200,
        &all,
    );
    let p = run(&t, &chosen());
    assert!(p.rows.iter().any(|r| r.post == "p1"), "{:?}", p.rows);
}

fn client_says(t: &Fake, call: impl Fn(&Client) -> Result<usize, Error>) -> Result<usize, Error> {
    let key = Key::parse(&test_key()).unwrap();
    call(&Client::new(t, API, &key, t))
}

#[test]
fn a_list_that_never_ends_is_not_taken_as_whole() {
    // Every page says there are a thousand.
    let mut t = Fake::default();
    for page in 1..=210 {
        let body = format!(
            r#"{{"posts":[{}],"pagination":{{"page":{page},"pages":1000}}}}"#,
            booked(&format!("m{page}"))
        );
        t = t.on(
            &format!("/posts?limit=100&page={page}&includeHidden=true"),
            200,
            &body,
        );
    }
    let e = client_says(&t, |c| count(c.posts())).unwrap_err();
    assert!(e.to_string().contains("did not end"), "{e}");

    // A cursor that always leads to another.
    let mut t = Fake::default();
    for n in 0..210 {
        let after = if n == 0 {
            String::new()
        } else {
            format!("&cursor=c{n}")
        };
        let body = format!(
            r#"{{"data":[],"pagination":{{"nextCursor":"c{}","hasMore":true}}}}"#,
            n + 1
        );
        t = t.at(
            &format!("{BASE2}/accounts/acc_ig/external-posts?limit=100{after}"),
            vec![(200, body)],
        );
    }
    let e = client_says(&t, |c| count(c.external_posts("acc_ig"))).unwrap_err();
    assert!(e.to_string().contains("did not end"), "{e}");
}

#[test]
fn a_repeated_cursor_stops() {
    let first = r#"{"data":[],"pagination":{"nextCursor":"c1","hasMore":true}}"#;
    let again = r#"{"data":[],"pagination":{"nextCursor":"c1","hasMore":true}}"#;
    let t = Fake::default()
        .on_v2("/accounts/acc_ig/external-posts?limit=100", 200, first)
        .on_v2(
            "/accounts/acc_ig/external-posts?limit=100&cursor=c1",
            200,
            again,
        );
    let e = client_says(&t, |c| count(c.external_posts("acc_ig"))).unwrap_err();
    assert!(e.to_string().contains("did not end"), "{e}");
    assert!(t.calls.borrow().len() <= 3, "{:?}", t.calls.borrow());
}

/// The number of items a list call gave, or its error.
fn count<T>(got: Result<Answer<Vec<T>>, Error>) -> Result<usize, Error> {
    got.map(|a| match a {
        Answer::Ready(items) => items.len(),
        _ => 0,
    })
}

#[test]
fn a_full_page_with_no_word_of_more_is_refused() {
    let both =
        |body: &str| Fake::default().on("/posts?limit=100&page=1&includeHidden=true", 200, body);
    let hundred: Vec<String> = (0..100).map(|n| booked(&format!("m{n}"))).collect();
    let full = format!(r#"{{"posts":[{}]}}"#, hundred.join(","));
    let short = format!(r#"{{"posts":[{}]}}"#, hundred[..99].join(","));
    let got = client_says(&both(&full), |c| count(c.posts()));
    assert!(matches!(got, Err(Error::Shape(_))), "{got:?}");
    assert_eq!(
        client_says(&both(&short), |c| count(c.posts())).unwrap(),
        99
    );

    let natives: Vec<String> = (0..100)
        .map(|n| {
            format!(
                r#"{{"id":"x{n}","platform":"instagram","platformPostId":"i{n}","content":"x",
                    "publishedAt":"2026-12-16T09:00:00.000Z"}}"#
            )
        })
        .collect();
    let native = |items: &[String]| {
        Fake::default().on_v2(
            "/accounts/acc_ig/external-posts?limit=100",
            200,
            &format!(r#"{{"data":[{}]}}"#, items.join(",")),
        )
    };
    let got = client_says(&native(&natives), |c| count(c.external_posts("acc_ig")));
    assert!(matches!(got, Err(Error::Shape(_))), "{got:?}");
    let few = client_says(&native(&natives[..3]), |c| {
        count(c.external_posts("acc_ig"))
    });
    assert_eq!(few.unwrap(), 3);
    // A full page whose pagination says nothing is refused as well.
    let t = Fake::default().on_v2(
        "/accounts/acc_ig/external-posts?limit=100",
        200,
        &format!(r#"{{"data":[{}],"pagination":{{}}}}"#, natives.join(",")),
    );
    let got = client_says(&t, |c| count(c.external_posts("acc_ig")));
    assert!(matches!(got, Err(Error::Shape(_))), "{got:?}");
}

#[test]
fn an_answer_too_large_is_not_read() {
    use std::io::Read;
    let most = super::client::BODY_MOST;
    let e = super::client::body_of(std::io::repeat(b'a').take(most as u64 + 1)).unwrap_err();
    assert!(e.contains("too large"), "{e}");
    let fits = super::client::body_of(std::io::repeat(b'a').take(1000)).unwrap();
    assert_eq!(fits.len(), 1000);
}

/// Why a pull against `t` stopped.
pub(super) fn stopped(t: &Fake) -> String {
    let key = Key::parse(&test_key()).unwrap();
    super::pull::pull(&super::pull::Ask {
        client: Client::new(t, API, &key, t),
        chosen: &chosen(),
        week: super::pull::Week::of(jiff::civil::date(2026, 12, 16)),
        now: "2026-12-21T08:00:00Z".parse().unwrap(),
        tz: &jiff::tz::TimeZone::UTC,
        me: "me",
    })
    .unwrap_err()
    .to_string()
}

const POSTS_PATH: &str = "/posts?limit=100&page=1&includeHidden=true";

#[test]
fn a_refused_key_says_to_connect_again() {
    let refused = r#"{"error":"Invalid API key"}"#;
    for t in [
        fake().on("/accounts", 401, refused),
        fake().on(POSTS_PATH, 401, refused),
    ] {
        let e = stopped(&t);
        assert!(e.contains("run brain feed zernio connect again"), "{e}");
    }
    // A 403 is a right the key lacks, not a key refused.
    for t in [
        fake().on("/accounts", 403, refused),
        fake().on(POSTS_PATH, 403, refused),
    ] {
        let e = stopped(&t);
        assert!(e.contains("the key may lack a right brain needs"), "{e}");
        assert!(!e.contains("connect again"), "{e}");
    }
}

#[test]
fn an_account_to_reconnect_is_not_called_a_refused_key() {
    let reconnect = r#"{"error":{"code":"reconnect_required","message":"Reconnect the account"}}"#;
    let t = fake().on_v2("/accounts/acc_ig/external-posts?limit=100", 401, reconnect);
    let e = stopped(&t);
    assert!(e.contains("Reconnect the account"), "{e}");
    assert!(
        e.contains("that account may need reconnecting in Zernio (instagram @garden.notes)"),
        "{e}"
    );
    assert!(!e.contains("brain feed zernio connect"), "{e}");
    // A 403 there is the platform refusing: Zernio's words alone.
    let refused = r#"{"error":"The platform refused"}"#;
    let t = fake().on_v2("/accounts/acc_ig/external-posts?limit=100", 403, refused);
    let e = stopped(&t);
    assert!(e.contains("The platform refused"), "{e}");
    assert!(!e.contains("brain feed zernio connect"), "{e}");
}

/// A transport whose answer came back and could not be read.
struct Unreadable;

impl super::client::Transport for Unreadable {
    fn get(&self, _: &str, _: &str) -> Result<super::client::Reply, super::client::Fault> {
        Err(super::client::Fault::Unread(
            "it was too large to read (over 16 MB)".into(),
        ))
    }
}

#[test]
fn an_answer_that_cannot_be_read_is_not_called_unreachable() {
    let key = Key::parse(&test_key()).unwrap();
    let pace = Fake::default();
    let e = Client::new(&Unreadable, API, &key, &pace)
        .accounts()
        .unwrap_err();
    let said = e.to_string();
    assert!(said.contains("could not be read"), "{said}");
    assert!(!said.contains("could not be reached"), "{said}");
    assert_eq!(said.matches("Zernio's answer").count(), 1, "{said}");
}

#[test]
fn a_status_decides_when_the_body_is_not_text() {
    // A body that is not text is read as text with U+FFFD in it, so its status still counts.
    let lossy = super::client::body_of(&[b'o', b'k', 0xff][..]).unwrap();
    assert_eq!(lossy, "ok\u{fffd}");
    // Through the real client, from a server on this computer: a 429 whose body is not text.
    use std::io::{Read, Write};
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = server.local_addr().unwrap();
    let serve = std::thread::spawn(move || {
        let (mut c, _) = server.accept().unwrap();
        let mut asked = [0u8; 4096];
        let _ = c.read(&mut asked).unwrap();
        c.write_all(b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 3\r\nRetry-After: 7\r\nConnection: close\r\n\r\n\xff\xfe\xfd")
            .unwrap();
    });
    let http = super::client::Http::new().unwrap();
    let reply = super::client::Transport::get(&http, &format!("http://{at}/accounts"), "k")
        .unwrap_or_else(|f| panic!("{f:?}"));
    serve.join().unwrap();
    assert_eq!(reply.status, 429);
    assert_eq!(reply.retry_after, Some(7));
}

#[test]
fn native_pages_brain_cannot_follow_are_refused() {
    for pagination in [
        r#"{"nextCursor":null,"hasMore":true}"#,
        r#"{"nextCursor":"c2"}"#,
        r#""next""#,
        r#"{}"#,
        r#"{"has_more":true,"next_cursor":"c2"}"#,
    ] {
        let t = Fake::default().on_v2(
            "/accounts/acc_ig/external-posts?limit=100",
            200,
            &format!(r#"{{"data":[],"pagination":{pagination}}}"#),
        );
        let got = client_says(&t, |c| count(c.external_posts("acc_ig")));
        assert!(matches!(got, Err(Error::Shape(_))), "{pagination}: {got:?}");
    }
}
