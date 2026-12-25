//! Zernio's lists as brain reads them: hidden posts, pages that never end, a cursor given twice, a
//! full page with no word of more, and an answer too large to read. Every value is invented, as
//! in `tests`.

use super::Key;
use super::client::{Answer, Client, Error, Fault};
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
            &format!(
                "{BASE2}/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100{after}"
            ),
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
        .on_v2(
            "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
            200,
            first,
        )
        .on_v2(
            "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100&cursor=c1",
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
            "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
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
        "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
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
    assert!(
        matches!(&e, Fault::Unread(why) if why.contains("too large")),
        "{e:?}"
    );
    let fits = super::client::body_of(std::io::repeat(b'a').take(1000)).unwrap();
    assert_eq!(fits.len(), 1000);
}

/// A body that gives `first` and then fails, as one broken off or stalled to the time limit.
struct BreaksOff(&'static [u8]);

impl std::io::Read for BreaksOff {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.0.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "operation timed out",
            ));
        }
        let n = self.0.len().min(buf.len());
        buf[..n].copy_from_slice(&self.0[..n]);
        self.0 = &self.0[n..];
        Ok(n)
    }
}

#[test]
fn a_body_that_breaks_off_is_zernio_not_reached() {
    let e = super::client::body_of(BreaksOff(br#"{"accounts":["#)).unwrap_err();
    assert!(matches!(e, Fault::Unreached(_)), "{e:?}");
    // Through the real client, from a server on this computer that promises more than it sends.
    use std::io::{Read, Write};
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = server.local_addr().unwrap();
    let serve = std::thread::spawn(move || {
        let (mut c, _) = server.accept().unwrap();
        let mut asked = [0u8; 4096];
        let _ = c.read(&mut asked).unwrap();
        c.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n{\"accounts\":[",
        )
        .unwrap();
    });
    let http = super::client::Http::new().unwrap();
    let got = super::client::Transport::get(&http, &format!("http://{at}/accounts"), "k");
    serve.join().unwrap();
    assert!(matches!(got, Err(Fault::Unreached(_))), "{:?}", got.err());
}

/// `Fake`, but the body of `post`'s numbers is too large to read.
struct TooLargeFor<'a>(&'a Fake, &'static str);

impl super::client::Transport for TooLargeFor<'_> {
    fn get(&self, url: &str, key: &str) -> Result<super::client::Reply, Fault> {
        if url.ends_with(&format!("/analytics?postId={}", self.1)) {
            self.0
                .calls
                .borrow_mut()
                .push((url.to_string(), key.to_string(), 0));
            return Err(Fault::Unread(
                "it was too large to read (over 16 MB)".into(),
            ));
        }
        super::client::Transport::get(self.0, url, key)
    }
}

#[test]
fn an_answer_too_large_does_not_stop_the_numbers() {
    let t = fake();
    let key = Key::parse(&test_key()).unwrap();
    let p = super::pull::pull(&super::pull::Ask {
        client: Client::new(&TooLargeFor(&t, "p1"), API, &key, &t),
        chosen: &chosen(),
        week: super::pull::Week::of(jiff::civil::date(2026, 12, 16)),
        now: "2026-12-21T08:00:00Z".parse::<jiff::Timestamp>().unwrap(),
        tz: &jiff::tz::TimeZone::UTC,
        me: "me",
    })
    .unwrap();
    assert!(t.asked("/analytics?postId=p1"));
    assert!(t.asked("/analytics?postId=n1"), "the numbers stopped at p1");
    assert!(
        !p.lines.iter().any(|l| l.contains("could not be reached")),
        "{:?}",
        p.lines
    );
}

/// No run of 6 or more characters of `key` is in `text`.
fn holds_no_part_of(text: &str, key: &str) {
    let key: Vec<char> = key.chars().collect();
    for part in key.windows(6) {
        let part: String = part.iter().collect();
        assert!(!text.contains(&part), "{part} is in: {text}");
    }
}

#[test]
fn the_key_is_taken_out_before_zernios_text_is_cut() {
    let k = test_key();
    let at_the_cut = format!("{}{k}", "x".repeat(290));
    // A refused answer's body.
    let t = Fake::default().on("/accounts", 500, &at_the_cut);
    let got = client_says(&t, |c| count(c.accounts()));
    holds_no_part_of(&got.unwrap_err().to_string(), &k);
    // A quota's reset time.
    let quota = serde_json::json!({"details": {"quotaExhausted": true, "resetsAt": at_the_cut}});
    let t = Fake::default().on("/accounts", 429, &quota.to_string());
    let key = Key::parse(&k).unwrap();
    match Client::new(&t, API, &key, &t).accounts() {
        Ok(Answer::Quota(at)) => holds_no_part_of(&at, &k),
        other => panic!("{other:?}"),
    }
    // A value of the wrong type, which serde quotes after words of its own: as many fewer
    // characters before the key, so it still meets the cut.
    let wrong = |value: &str| {
        let t = Fake::default().on(
            "/accounts",
            200,
            &serde_json::json!({ "accounts": value }).to_string(),
        );
        client_says(&t, |c| count(c.accounts()))
            .unwrap_err()
            .to_string()
    };
    let before = wrong("MARK").find("MARK").unwrap() - "Zernio's answer could not be read: ".len();
    let said = wrong(&format!("{}{k}", "x".repeat(290 - before)));
    holds_no_part_of(&said, &k);
}

#[test]
fn a_reset_time_that_is_not_a_string_and_a_refused_body_are_one_short_line() {
    // A line break early, inside the cut, and one past it.
    let long = format!("x\nx{}\n{}", "x".repeat(5_000), "y".repeat(5_000));
    let one_short_line = |text: &str| {
        assert!(!text.contains('\n'), "a line break in: {}", &text[..200]);
        assert!(
            text.chars().count() <= 400,
            "{} characters",
            text.chars().count()
        );
    };
    let quota = serde_json::json!({"details": {"quotaExhausted": true, "resetsAt": {"at": long}}});
    let t = Fake::default().on("/accounts", 429, &quota.to_string());
    let key = Key::parse(&test_key()).unwrap();
    match Client::new(&t, API, &key, &t).accounts() {
        Ok(Answer::Quota(at)) => one_short_line(&at),
        other => panic!("{other:?}"),
    }
    let t = Fake::default().on("/accounts", 500, &long);
    let got = client_says(&t, |c| count(c.accounts()));
    one_short_line(&got.unwrap_err().to_string());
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
    let said = |status: u16, body: &str| {
        let t = fake().on_v2(
            "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
            status,
            body,
        );
        let lines = run(&t, &chosen()).lines;
        let line = lines.iter().find(|l| l.contains("could not be read"));
        line.unwrap_or_else(|| panic!("{lines:?}")).clone()
    };
    let reconnect = r#"{"error":{"code":"reconnect_required","message":"Reconnect the account"}}"#;
    let line = said(401, reconnect);
    assert!(line.contains("instagram @garden.notes"), "{line}");
    assert!(line.contains("Reconnect that account in Zernio"), "{line}");
    assert!(!line.contains("brain feed zernio connect"), "{line}");
    // A 403 there is the platform refusing, or a right the key lacks: Zernio's words say which.
    let line = said(403, r#"{"error":"The platform refused"}"#);
    assert!(line.contains("The platform refused"), "{line}");
    assert!(line.contains("what your key may read"), "{line}");
    assert!(!line.contains("brain feed zernio connect"), "{line}");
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
            "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
            200,
            &format!(r#"{{"data":[],"pagination":{pagination}}}"#),
        );
        let got = client_says(&t, |c| count(c.external_posts("acc_ig")));
        assert!(matches!(got, Err(Error::Shape(_))), "{pagination}: {got:?}");
    }
}
