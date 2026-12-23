//! Reading entries and blobs, and who may open the socket.

use brain_relay::testing::MemoryBlobs;
use brain_relay::{Then, What};
use brain_wire::{Blobs, Listed, Method, Page, Right, Want, Wire};

use crate::support::{FOLDER, Log, ORG, body, listed, status, write};

fn page(log: &Log, n: u8, after: u64) -> Page {
    let tail = format!("/entries?after={after}");
    let then = log.call(n, What::GetEntries, Method::Get, &tail, Vec::new());
    Page::from_bytes(&body(then)).unwrap()
}

fn seqs(page: &Page) -> Vec<u64> {
    page.entries.iter().map(|e| e.seq).collect()
}

/// Puts `bytes` as `n` and returns the status, filing what was taken as R2 would.
fn upload(log: &Log, r2: &mut MemoryBlobs, n: u8, blobs: Vec<Vec<u8>>) -> u16 {
    let body = Blobs { blobs }.to_bytes();
    match log.call(n, What::PostBlobs, Method::Post, "/b", body) {
        Then::PutBlobs(put) => {
            for blob in &put {
                r2.put(blob).unwrap();
            }
            let hashes: Vec<_> = put.iter().map(|blob| blob.sha256()).collect();
            log.atomically(|db| brain_relay::record_blobs(db, &hashes))
                .unwrap();
            200
        }
        then => status(&then),
    }
}

fn fetch(log: &Log, n: u8, hashes: Vec<[u8; 32]>) -> Then {
    let body = Want { hashes }.to_bytes();
    log.call(n, What::GetBlobs, Method::Post, "/b/get", body)
}

#[test]
fn entries_come_in_pages() {
    let log = Log::new(FOLDER);
    log.make(1, &[listed(2, Right::Read)]);
    for _ in 0..4 {
        let entry = log.entry(1, 1, log.head.get(), &vec![0; 500_000]);
        assert_eq!(log.commit(1, vec![entry], None), 200);
    }
    let first = page(&log, 2, 0);
    assert_eq!(seqs(&first), [1, 2, 3, 4, 5]);
    assert!(!first.more);
    let entry = log.entry(1, 1, log.head.get(), &vec![0; 500_000]);
    assert_eq!(log.commit(1, vec![entry], None), 200);
    let first = page(&log, 2, 0);
    assert!(first.more);
    let last = first.entries.last().unwrap().seq;
    let rest = page(&log, 2, last);
    assert_eq!(rest.entries.first().unwrap().seq, last + 1);
    assert!(!rest.more);
    assert!(page(&log, 2, u64::MAX).entries.is_empty());
}

#[test]
fn a_removed_key_reads_up_to_its_last_entry_and_no_further() {
    let log = Log::new(FOLDER);
    log.make(1, &[listed(2, Right::Read)]);
    let keys = [listed(1, Right::Admin), listed(2, log.removed(2))];
    let entries = log.entries(1, 1, 1);
    assert_eq!(log.commit(1, entries, Some(write(1, 1, &keys))), 200);
    assert_eq!(log.commit(1, log.entries(1, 1, 1), None), 200);
    let seen = page(&log, 2, 0);
    assert_eq!(seqs(&seen), [1, 2]);
    assert!(!seen.more);
    assert!(page(&log, 2, 2).entries.is_empty());
}

#[test]
fn a_recover_key_reads_only_the_team_log() {
    let team = Log::new(ORG);
    team.make(1, &[listed(3, Right::Recover)]);
    assert_eq!(seqs(&page(&team, 3, 0)), [1]);
    for (what, tail) in [(What::GetAccess, "/access"), (What::GetRemoved, "/removed")] {
        let then = team.call(3, what, Method::Get, tail, Vec::new());
        assert_eq!(status(&then), 403);
    }
    let log = Log::new(FOLDER);
    log.make(1, &[listed(3, Right::Recover)]);
    let mut r2 = MemoryBlobs::default();
    for (what, method, tail) in [
        (What::GetEntries, Method::Get, "/entries?after=0"),
        (What::GetAccess, Method::Get, "/access"),
        (What::GetRemoved, Method::Get, "/removed"),
    ] {
        assert_eq!(status(&log.call(3, what, method, tail, Vec::new())), 403);
    }
    assert_eq!(upload(&log, &mut r2, 3, vec![b"x".to_vec()]), 403);
    assert_eq!(status(&fetch(&log, 3, Vec::new())), 403);
}

#[test]
fn a_blob_is_read_only_through_a_log_that_holds_it() {
    let log = Log::new(FOLDER);
    log.make(1, &[listed(2, Right::Read)]);
    let mut r2 = MemoryBlobs::default();
    assert_eq!(upload(&log, &mut r2, 1, vec![b"sealed".to_vec()]), 200);
    let blob = brain_relay::Blob::new(ORG, b"sealed".to_vec());
    let hash = blob.sha256();
    let Then::GetBlobs(keys) = fetch(&log, 2, vec![hash, [9; 32], hash]) else {
        panic!("no keys");
    };
    assert_eq!(keys, [blob.key()]);
    assert_eq!(r2.get(&keys[0]), Some(&b"sealed"[..]));
    let other = Log::new(ORG);
    other.make(1, &[]);
    assert_eq!(fetch(&other, 1, vec![hash]), Then::GetBlobs(Vec::new()));
}

#[test]
fn a_reader_stores_no_blob_and_a_removed_key_stores_and_reads_none() {
    let log = Log::new(FOLDER);
    log.make(1, &[listed(2, Right::Read), listed(3, log.removed(1))]);
    let mut r2 = MemoryBlobs::default();
    assert_eq!(upload(&log, &mut r2, 2, vec![b"x".to_vec()]), 403);
    assert_eq!(upload(&log, &mut r2, 3, vec![b"x".to_vec()]), 403);
    assert_eq!(status(&fetch(&log, 3, Vec::new())), 403);
    assert!(r2.objects.is_empty());
}

#[test]
fn too_many_blobs_or_bytes_are_413() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    let mut r2 = MemoryBlobs::default();
    assert_eq!(upload(&log, &mut r2, 1, vec![vec![1]; 500]), 200);
    assert_eq!(upload(&log, &mut r2, 1, vec![vec![1]; 501]), 413);
    assert_eq!(upload(&log, &mut r2, 1, vec![vec![0; 2_097_152]]), 200);
    let over = vec![vec![0; 1_048_576], vec![0; 1_048_577]];
    assert_eq!(upload(&log, &mut r2, 1, over), 413);
    assert_eq!(status(&fetch(&log, 1, vec![[0; 32]; 500])), 200);
    assert_eq!(status(&fetch(&log, 1, vec![[0; 32]; 501])), 413);
    // A body past what any taken request could be is not decoded.
    let junk = vec![0xff; 2_097_152 + 4 + 2000 + 1];
    for (what, tail) in [(What::PostBlobs, "/b"), (What::GetBlobs, "/b/get")] {
        let then = log.call(1, what, Method::Post, tail, junk.clone());
        assert_eq!(status(&then), 413, "{tail}");
    }
}

#[test]
fn only_an_admin_reads_receipts_and_only_a_removed_key_posts_one() {
    let log = Log::new(FOLDER);
    let others = [listed(2, Right::Write), listed(3, log.removed(1))];
    log.make(1, &others);
    let get = |n| status(&log.call(n, What::GetRemoved, Method::Get, "/removed", Vec::new()));
    let post = |n| status(&log.call(n, What::PostRemoved, Method::Post, "/removed", Vec::new()));
    assert_eq!((get(2), get(3)), (403, 403));
    assert_eq!((post(1), post(2)), (403, 403));
    // Taken: the owner reads, and the removed key's empty body is no receipt.
    assert_eq!((get(1), post(3)), (200, 400));
}

#[test]
fn any_listed_key_opens_the_socket_and_no_other() {
    let log = Log::new(ORG);
    let expired = Listed {
        not_after: Some(1),
        ..listed(5, Right::Read)
    };
    log.make(
        1,
        &[
            listed(2, Right::Read),
            listed(3, Right::Recover),
            listed(4, log.removed(1)),
            expired,
        ],
    );
    let open = |n| log.call(n, What::Socket, Method::Get, "/socket", Vec::new());
    for n in [1, 2, 3, 4] {
        assert_eq!(open(n), Then::Socket, "{n}");
    }
    for n in [5, 9] {
        assert_eq!(status(&open(n)), 403, "{n}");
    }
}

#[test]
fn a_page_holds_a_thousand_entries_at_most() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    assert_eq!(log.commit(1, log.entries(1, 1, 999), None), 200);
    let all = page(&log, 1, 0);
    assert_eq!((all.entries.len(), all.more), (1000, false));
    assert_eq!(log.commit(1, log.entries(1, 1, 1), None), 200);
    let first = page(&log, 1, 0);
    assert_eq!((first.entries.len(), first.more), (1000, true));
    assert_eq!(seqs(&page(&log, 1, 1000)), [1001]);
}

#[test]
fn a_blob_count_past_the_limit_is_refused_before_any_blob_is_decoded() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    // Only the count: decoding would find the body cut short and call it malformed.
    let body = 501u32.to_be_bytes().to_vec();
    let then = log.call(1, What::PostBlobs, Method::Post, "/b", body);
    assert_eq!(status(&then), 413);
}

#[test]
fn a_blob_sent_twice_is_stored_once() {
    let log = Log::new(FOLDER);
    log.make(1, &[]);
    let blobs = Blobs {
        blobs: vec![b"x".to_vec(), b"y".to_vec(), b"x".to_vec()],
    };
    let then = log.call(1, What::PostBlobs, Method::Post, "/b", blobs.to_bytes());
    let Then::PutBlobs(put) = then else {
        panic!("{then:?}");
    };
    let bytes: Vec<_> = put.iter().map(|blob| blob.bytes()).collect();
    assert_eq!(bytes, [b"x", b"y"]);
}
