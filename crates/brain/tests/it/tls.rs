//! The first key share in a ClientHello is the one a server that takes it agrees on, so the
//! post-quantum hybrid has to lead, or recorded traffic is only as safe as X25519. These read what
//! brain's reqwest clients send; the model download shells out to curl and is not covered.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::Duration;

use super::Home;
use super::usage::counted;

const X25519MLKEM768: u16 = 0x11EC;

/// The variables reqwest takes a proxy from, and REQUEST_METHOD, which makes it ignore them all.
const PROXIES: [&str; 7] = [
    "REQUEST_METHOD",
    "HTTPS_PROXY",
    "https_proxy",
    "ALL_PROXY",
    "all_proxy",
    "NO_PROXY",
    "no_proxy",
];

/// A local port that answers nothing past `greet` and sends back the group of the first key share
/// it is then sent.
fn first_key_share(
    greet: impl FnOnce(&mut TcpStream) + Send + 'static,
) -> (String, mpsc::Receiver<Option<u16>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let (sent, group) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        greet(&mut stream);
        let mut head = [0; 5];
        stream.read_exact(&mut head).unwrap();
        let mut hello = vec![0; usize::from(u16::from_be_bytes([head[3], head[4]]))];
        stream.read_exact(&mut hello).unwrap();
        sent.send(key_share_group(&hello)).unwrap();
    });
    (address, group)
}

/// RFC 8446 4.1.2: type and length, version, random, then the session id, cipher suites and
/// compression methods, each behind its length, then the extensions. None: no key share, as a
/// TLS 1.2 hello has none.
fn key_share_group(hello: &[u8]) -> Option<u16> {
    const KEY_SHARE: usize = 51;
    let number = |at: usize, width: usize| {
        hello[at..at + width]
            .iter()
            .fold(0, |n, b| n << 8 | usize::from(*b))
    };
    let mut at = 4 + 2 + 32;
    for width in [1, 2, 1] {
        at += width + number(at, width);
    }
    at += 2;
    while at < hello.len() {
        if number(at, 2) == KEY_SHARE {
            // The extension's type and length, then the list's length.
            return u16::try_from(number(at + 6, 2)).ok();
        }
        at += 4 + number(at + 2, 2);
    }
    None
}

/// `brain` with no proxy but what the test names.
fn unproxied(h: &Home, args: &[&str]) -> std::process::Command {
    let mut c = h.command();
    for name in PROXIES {
        c.env_remove(name);
    }
    c.args(args);
    c
}

fn assert_hybrid(group: mpsc::Receiver<Option<u16>>, ran: std::process::Output) {
    let group = group
        .recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|e| panic!("no ClientHello reached the port ({e}): {ran:?}"));
    assert_eq!(group, Some(X25519MLKEM768));
}

#[test]
fn a_usage_send_offers_the_post_quantum_hybrid_first() {
    let h = counted(&["2026-11-24"]);
    let (address, group) = first_key_share(|_| {});
    h.usage(&format!(
        "send = true\nendpoint = \"https://{address}/v1/day\""
    ));
    let ran = unproxied(&h, &["--now", "2026-11-25T01:00:00Z", "usage", "send"])
        .output()
        .unwrap();
    assert_hybrid(group, ran);
}

/// The listing goes to GitHub, so the port stands in as the proxy on the way there.
#[test]
fn a_release_listing_offers_the_post_quantum_hybrid_first() {
    let h = Home::new();
    let (address, group) = first_key_share(|stream| {
        let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
        let connect = lines.next().unwrap().unwrap();
        assert!(
            connect.starts_with("CONNECT api.github.com:443 "),
            "{connect}"
        );
        while !lines.next().unwrap().unwrap().is_empty() {}
        stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
    });
    let ran = unproxied(&h, &["update", "--check"])
        .env("HTTPS_PROXY", format!("http://{address}"))
        .output()
        .unwrap();
    assert_hybrid(group, ran);
}
