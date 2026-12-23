//! What a removed computer reports, and the relay's own record of each removal (Task 14).

use brain_relay::What;
use brain_wire::{MOST_RECEIPT_BYTES, Method, ReceiptBody, Receipts, Right, Wire};

use crate::support::{FOLDER, Log, NOW, body, listed, public, status, write};

fn post(log: &Log, n: u8, sealed: Vec<u8>) -> u16 {
    let receipt = ReceiptBody { sealed }.to_bytes();
    status(&log.call(n, What::PostRemoved, Method::Post, "/removed", receipt))
}

fn receipts(log: &Log, n: u8) -> Receipts {
    let then = log.call(n, What::GetRemoved, Method::Get, "/removed", Vec::new());
    Receipts::from_bytes(&body(then)).unwrap()
}

/// A log made by key 1 with key 2 a writer and key 3 removed after its first entry.
fn removed_three() -> Log {
    let log = Log::new(FOLDER);
    log.make(1, &[listed(2, Right::Write), listed(3, log.removed(1))]);
    log
}

#[test]
fn the_receipt_is_kept_unread_and_a_second_one_replaces_it() {
    let mut log = removed_three();
    assert_eq!(post(&log, 3, b"sealed once".to_vec()), 200);
    log.now = NOW + 5;
    assert_eq!(post(&log, 3, b"sealed twice".to_vec()), 200);
    let held = receipts(&log, 1);
    let sealed: Vec<_> = held
        .receipts
        .iter()
        .map(|(at, r)| (*at, &r.sealed[..]))
        .collect();
    assert_eq!(sealed, [(NOW + 5, &b"sealed twice"[..])]);
    let size = "SELECT (SELECT bytes FROM size) - (SELECT sum(length(bytes)) FROM entries) \
                - 100 * (SELECT count(*) FROM removed)";
    let counted: i64 = log.conn.query_row(size, [], |r| r.get(0)).unwrap();
    assert_eq!(counted, 12, "one receipt is counted, not both");
}

#[test]
fn a_forged_or_oversized_receipt_is_refused() {
    let log = removed_three();
    // Only a key the log lists as removed reports, so another key cannot speak for it.
    assert_eq!(post(&log, 2, b"forged".to_vec()), 403);
    assert_eq!(post(&log, 9, b"forged".to_vec()), 403);
    assert_eq!(post(&log, 3, vec![0; MOST_RECEIPT_BYTES + 1]), 413);
    assert_eq!(post(&log, 3, vec![0; MOST_RECEIPT_BYTES]), 200);
    assert_eq!(receipts(&log, 1).receipts.len(), 1);
}

#[test]
fn every_removal_has_the_relays_time() {
    let log = removed_three();
    let held = receipts(&log, 1);
    let removed: Vec<_> = held
        .removed
        .iter()
        .map(|r| (r.key, r.until_seq, r.at_ms))
        .collect();
    assert_eq!(removed, [(public(3), 1, NOW)]);
    assert!(held.first_refused.is_empty());
}

#[test]
fn the_first_refused_request_after_removal_is_recorded_once() {
    let mut log = removed_three();
    // What a removed key may still do is no refusal.
    let tail = "/entries?after=0";
    assert_eq!(
        status(&log.call(3, What::GetEntries, Method::Get, tail, Vec::new())),
        200
    );
    assert!(receipts(&log, 1).first_refused.is_empty());

    log.now = NOW + 7;
    assert_eq!(log.commit(3, log.entries(3, 1, 1), None), 403);
    log.now = NOW + 9;
    let get = log.call(3, What::GetAccess, Method::Get, "/access", Vec::new());
    assert_eq!(status(&get), 403);
    let first: Vec<_> = receipts(&log, 1)
        .first_refused
        .iter()
        .map(|r| (r.key, r.until_seq, r.at_ms))
        .collect();
    assert_eq!(first, [(public(3), 1, NOW + 7)]);

    // A later access write that keeps the key removed keeps the record as it was.
    let keys = [listed(1, Right::Admin), listed(3, log.removed(1))];
    assert_eq!(log.commit(1, Vec::new(), Some(write(1, 1, &keys))), 200);
    assert_eq!(receipts(&log, 1).first_refused.len(), 1);
    assert_eq!(receipts(&log, 1).first_refused[0].at_ms, NOW + 7);
}

#[test]
fn a_key_granted_and_removed_again_has_its_own_first_refusal() {
    let mut log = removed_three();
    assert_eq!(log.commit(3, log.entries(3, 1, 1), None), 403);
    let back = [listed(1, Right::Admin), listed(3, Right::Write)];
    assert_eq!(
        log.commit(1, log.entries(1, 1, 1), Some(write(1, 1, &back))),
        200
    );
    assert_eq!(log.commit(3, log.entries(3, 1, 1), None), 200);
    let gone = [listed(1, Right::Admin), listed(3, log.removed(3))];
    assert_eq!(log.commit(1, Vec::new(), Some(write(2, 1, &gone))), 200);
    log.now = NOW + 3;
    assert_eq!(log.commit(3, log.entries(3, 1, 1), None), 403);
    let held = receipts(&log, 1);
    let first: Vec<_> = held
        .first_refused
        .iter()
        .map(|r| (r.until_seq, r.at_ms))
        .collect();
    assert_eq!(first, [(1, NOW), (3, NOW + 3)]);
    let removed: Vec<_> = held.removed.iter().map(|r| r.until_seq).collect();
    assert_eq!(removed, [1, 3]);
}

#[test]
fn an_unlisted_or_listed_refusal_records_nothing() {
    let log = removed_three();
    assert_eq!(log.commit(9, log.entries(9, 1, 1), None), 403);
    let get = log.call(2, What::GetAccess, Method::Get, "/access", Vec::new());
    assert_eq!(status(&get), 403);
    assert_eq!(log.count("refused"), 0);
}
