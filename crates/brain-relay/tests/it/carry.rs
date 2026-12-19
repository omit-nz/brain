//! Blob bytes move in the front Worker, and only as the object approved them.

use std::cell::RefCell;
use std::convert::Infallible;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use brain_relay::carry::{approval, fetch, store};
use brain_relay::{Blob, Then, What};
use brain_wire::{Blobs, Got, Method, Refused, Response, Right, Stored, Want, Wire};

use crate::support::{FOLDER, Log, ORG, listed};

#[derive(Debug)]
struct Failed;

impl From<Refused> for Failed {
    fn from(_: Refused) -> Failed {
        Failed
    }
}

impl From<Infallible> for Failed {
    fn from(never: Infallible) -> Failed {
        match never {}
    }
}

/// Runs a future that waits on nothing.
fn now<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(out) => out,
        Poll::Pending => panic!("the steps handed in are ready at once"),
    }
}

/// What the object answers a signed blob request with, as the front Worker is told it.
fn asked(log: &Log, n: u8, what: What, tail: &str, body: &[u8]) -> Result<Stored, u16> {
    match log.call(n, what, Method::Post, tail, body.to_vec()) {
        Then::Reply(Response { status, .. }) => Err(status),
        then => Ok(approval(&then).unwrap()),
    }
}

/// `POST /b` by key `n`, with a put that succeeds or not: the reply, and what was done in order.
fn post(log: &Log, n: u8, blobs: &[&[u8]], puts: bool) -> (Option<u16>, Vec<String>) {
    let body = Blobs {
        blobs: blobs.iter().map(|b| b.to_vec()).collect(),
    }
    .to_bytes();
    let done = RefCell::new(Vec::new());
    let ask = async |body: &[u8]| {
        done.borrow_mut().push("ask".to_string());
        Ok::<_, Failed>(asked(log, n, What::PostBlobs, "/b", body))
    };
    let put = async |blobs: &[Blob]| {
        for blob in blobs {
            let text = String::from_utf8_lossy(blob.bytes()).into_owned();
            done.borrow_mut().push(format!("put {text}"));
        }
        if puts { Ok(()) } else { Err(Failed) }
    };
    let record = async |stored: &Stored| {
        done.borrow_mut()
            .push(format!("record {}", stored.hashes.len()));
        log.atomically(|db| brain_relay::record_blobs(db, &stored.hashes))
            .unwrap();
        Ok(())
    };
    let status = match now(store(ORG, body, ask, put, record)) {
        Ok(Ok(_)) => Some(200),
        Ok(Err(status)) => Some(status),
        Err(Failed) => None,
    };
    (status, done.into_inner())
}

fn held(log: &Log) -> i64 {
    log.count("blobs")
}

fn log() -> Log {
    let log = Log::new(FOLDER);
    log.make(1, &[listed(2, Right::Read)]);
    log
}

#[test]
fn no_byte_is_stored_before_the_object_approves() {
    let log = log();
    // A reader, an unlisted key and a request past the limits are stored nothing of.
    for (n, blobs, status) in [
        (2, vec![b"a".as_slice()], 403),
        (9, vec![b"a".as_slice()], 403),
        (1, vec![b"a".as_slice(); 501], 413),
    ] {
        assert_eq!(
            post(&log, n, &blobs, true),
            (Some(status), vec!["ask".to_string()])
        );
    }
    assert_eq!(held(&log), 0);
}

#[test]
fn approved_blobs_are_each_put_once_then_recorded() {
    let log = log();
    let (status, done) = post(&log, 1, &[b"a", b"b", b"a"], true);
    assert_eq!(status, Some(200));
    assert_eq!(done, ["ask", "put a", "put b", "record 2"]);
    assert_eq!(held(&log), 2);
}

#[test]
fn a_blob_is_recorded_only_after_its_put_succeeded() {
    let log = log();
    let (status, done) = post(&log, 1, &[b"a"], false);
    assert_eq!(status, None);
    assert_eq!(done, ["ask", "put a"]);
    assert_eq!(held(&log), 0);
}

#[test]
fn a_blob_the_object_did_not_name_is_not_put() {
    let body = Blobs {
        blobs: vec![b"named".to_vec(), b"other".to_vec()],
    }
    .to_bytes();
    let named = Stored {
        hashes: vec![Blob::new(ORG, b"named".to_vec()).sha256()],
    };
    let put = RefCell::new(Vec::new());
    let out = now(store(
        ORG,
        body,
        async |_: &[u8]| Ok::<_, Failed>(Ok::<_, u16>(named.clone())),
        async |blobs: &[Blob]| {
            put.borrow_mut()
                .extend(blobs.iter().map(|b| b.bytes().to_vec()));
            Ok(())
        },
        async |_: &Stored| Ok(()),
    ));
    assert!(out.is_ok());
    assert_eq!(put.into_inner(), [b"named".to_vec()]);
}

/// `POST /b/get` by key `n` for `hashes`, over a bucket holding `bytes`: the reply and the keys
/// read.
fn get(log: &Log, n: u8, hashes: Vec<[u8; 32]>, bytes: &[u8]) -> (Result<Got, u16>, Vec<String>) {
    let body = Want { hashes }.to_bytes();
    let read = RefCell::new(Vec::new());
    let out = now(fetch(
        ORG,
        &body,
        async |body: &[u8]| Ok::<_, Failed>(asked(log, n, What::GetBlobs, "/b/get", body)),
        async |keys: Vec<String>| {
            read.borrow_mut().extend(keys.clone());
            Ok(keys.into_iter().map(|key| (key, bytes.to_vec())).collect())
        },
    ));
    (out.unwrap(), read.into_inner())
}

#[test]
fn no_byte_is_read_before_the_object_approves_and_only_held_blobs_are() {
    let log = log();
    let blob = Blob::new(ORG, b"held".to_vec());
    assert_eq!(post(&log, 1, &[b"held"], true).0, Some(200));
    let hashes = vec![blob.sha256(), [9; 32]];
    assert_eq!(
        get(&log, 9, hashes.clone(), b"held"),
        (Err(403), Vec::new())
    );
    let (got, read) = get(&log, 2, hashes, b"held");
    assert_eq!(read, [blob.key()]);
    let got = got.unwrap();
    assert_eq!(got.blobs, [b"held".to_vec()]);
    assert_eq!(got.omitted, [[9; 32]]);
}

#[test]
fn a_key_cut_after_the_approval_finishes_that_request() {
    let log = log();
    let body = Blobs {
        blobs: vec![b"last".to_vec()],
    }
    .to_bytes();
    let puts = RefCell::new(0);
    let out = now(store(
        ORG,
        body,
        async |body: &[u8]| {
            let approved = asked(&log, 1, What::PostBlobs, "/b", body);
            // Removed before the bytes move.
            log.conn.execute("DELETE FROM access", []).unwrap();
            Ok::<_, Failed>(approved)
        },
        async |blobs: &[Blob]| {
            *puts.borrow_mut() += blobs.len();
            Ok(())
        },
        async |stored: &Stored| {
            log.atomically(|db| brain_relay::record_blobs(db, &stored.hashes))
                .unwrap();
            Ok(())
        },
    ));
    assert!(matches!(out, Ok(Ok(_))));
    assert_eq!((puts.into_inner(), held(&log)), (1, 1));
    assert_eq!(post(&log, 1, &[b"next"], true).0, Some(403));
}
