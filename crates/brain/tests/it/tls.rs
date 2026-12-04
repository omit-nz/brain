//! The first key share in a ClientHello is the one a server that takes it agrees on, so the
//! post-quantum hybrid has to lead, or recorded traffic is only as safe as X25519. These read what
//! brain's reqwest clients send; the model download shells out to curl and is not covered.

use std::io::Read;
use std::net::TcpListener;
use std::thread::JoinHandle;

use super::usage::{counted, send};

const X25519MLKEM768: u16 = 0x11EC;

/// A local port that answers nothing and returns the group of the first key share it is sent.
fn first_key_share() -> (String, JoinHandle<u16>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("https://{}", listener.local_addr().unwrap());
    let group = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut head = [0; 5];
        stream.read_exact(&mut head).unwrap();
        let mut hello = vec![0; usize::from(u16::from_be_bytes([head[3], head[4]]))];
        stream.read_exact(&mut hello).unwrap();
        key_share_group(&hello)
    });
    (url, group)
}

/// RFC 8446 4.1.2: type and length, version, random, then the session id, cipher suites and
/// compression methods, each behind its length, then the extensions.
fn key_share_group(hello: &[u8]) -> u16 {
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
    while number(at, 2) != KEY_SHARE {
        at += 4 + number(at + 2, 2);
    }
    // The extension's type and length, then the list's length.
    u16::try_from(number(at + 6, 2)).unwrap()
}

#[test]
fn a_usage_send_offers_the_post_quantum_hybrid_first() {
    let h = counted(&["2026-11-24"]);
    let (url, group) = first_key_share();
    h.usage(&format!("send = true\nendpoint = \"{url}/v1/day\""));
    send(&h);
    assert_eq!(group.join().unwrap(), X25519MLKEM768);
}

/// The client `brain update` lists releases with, pointed away from GitHub.
#[test]
fn a_release_listing_offers_the_post_quantum_hybrid_first() {
    let (url, group) = first_key_share();
    let listed = self_update::backends::github::ReleaseList::configure()
        .repo_owner("omit-nz")
        .repo_name("brain")
        .api_base_url(url)
        .build()
        .unwrap()
        .fetch();
    assert!(listed.is_err());
    assert_eq!(group.join().unwrap(), X25519MLKEM768);
}
