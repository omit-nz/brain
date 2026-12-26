//! What `pull` refuses before it reads a roster: a history the relay changed, and every answer
//! that is not a page. The roster cases run against a relay in `brain`'s tests.

use brain_seal::DeviceSeed;
use brain_sync::testing::FakeTransport;
use brain_sync::{Access, Keys, Offline, SyncError, pull};
use brain_wire::{
    Code, Entry, Head, Id, Page, Response, SIGNATURE_HEADER, SUITE, TICKET_HEADER, Wire,
    verify_request,
};

use crate::support::{LOG, open};

const ORG: Id = Id([9; 16]);

fn keys() -> Keys {
    Keys {
        seed: DeviceSeed::from_bytes(&[5; 32]),
        org: ORG,
        genesis: [0; 32],
        inviter: [0; 32],
        machine: [0; 32],
        relay: "https://relay.invalid".into(),
    }
}

fn access() -> Access {
    Access {
        key: DeviceSeed::from_bytes(&[5; 32]).access(ORG.0),
        ticket: "a ticket".into(),
    }
}

/// `n` entries of `LOG` that chain from the start, each with `tag` in its payload.
fn chain(n: u64, tag: u8) -> Vec<Entry> {
    let mut head = Head::default();
    (1..=n)
        .map(|seq| {
            let mut entry = Entry {
                suite: SUITE,
                org: ORG,
                log: LOG,
                seq,
                prev: head.hash,
                epoch: 1,
                author: access().key.verifying_key().to_bytes(),
                blobs: Vec::new(),
                payload: vec![tag],
                signature: [0; 64],
            };
            entry.sign(&access().key);
            head.extend(&entry).unwrap();
            entry
        })
        .collect()
}

fn head_of(entries: &[Entry]) -> Head {
    let last = entries.last().unwrap();
    Head {
        seq: last.seq,
        hash: last.hash(),
    }
}

fn page(entries: &[Entry], more: bool) -> Result<Response, Offline> {
    let page = Page {
        entries: entries.to_vec(),
        more,
    };
    Ok(Response {
        status: 200,
        body: page.to_bytes(),
    })
}

fn refusal(status: u16, code: Code) -> Result<Response, Offline> {
    Ok(Response {
        status,
        body: code.to_bytes(),
    })
}

fn answering(replies: Vec<Result<Response, Offline>>) -> FakeTransport {
    let transport = FakeTransport::default();
    *transport.replies.lock().unwrap() = replies;
    transport
}

fn paths(transport: &FakeTransport) -> Vec<String> {
    let sent = transport.sent.lock().unwrap();
    sent.iter().map(|r| r.path.clone()).collect()
}

fn entries_path(after: u64) -> String {
    format!("/v1/o/{}/l/{}/entries?after={after}", ORG.hex(), LOG.hex())
}

#[test]
fn an_older_head_or_a_changed_entry_at_a_seen_sequence_is_forked_and_writes_nothing() {
    let seen = chain(3, 1);
    let cases = [
        ("an older head", page(&seen[..2], false)),
        ("nothing at all", page(&[], false)),
        (
            "another entry at a seen sequence",
            page(&chain(4, 2), false),
        ),
    ];
    for (name, reply) in cases {
        let dir = tempfile::tempdir().unwrap();
        let state = open(dir.path());
        state.raise_high_water(LOG, head_of(&seen)).unwrap();
        let transport = answering(vec![reply]);

        let pulled = pull(&state, &transport, &access(), LOG, &keys());

        assert_eq!(pulled.unwrap_err(), SyncError::Forked, "{name}");
        assert_eq!(state.high_water(LOG).unwrap(), Some(head_of(&seen)));
        assert!(state.control(LOG).unwrap().is_empty());
    }
}

#[test]
fn a_reply_that_is_no_log_is_refused_and_forked_only_where_it_touches_what_was_seen() {
    let good = chain(3, 1);
    let mut other_log = good.clone();
    other_log[1].log = ORG;
    let cases = [
        ("a gap", vec![good[0].clone(), good[2].clone()]),
        ("a break", vec![good[0].clone(), chain(2, 2).remove(1)]),
        ("a start past one", good[1..].to_vec()),
        ("another log's entry", other_log),
    ];
    for (name, entries) in cases {
        let dir = tempfile::tempdir().unwrap();
        let state = open(dir.path());
        let transport = answering(vec![page(&entries, false)]);
        let pulled = pull(&state, &transport, &access(), LOG, &keys());
        assert_eq!(pulled.unwrap_err(), SyncError::Refused(400), "{name}");

        state.raise_high_water(LOG, head_of(&good[..2])).unwrap();
        state.set_cursor(LOG, 0).unwrap();
        let transport = answering(vec![page(&entries, false)]);
        let pulled = pull(&state, &transport, &access(), LOG, &keys());
        assert_eq!(pulled.unwrap_err(), SyncError::Forked, "{name}");
    }
}

#[test]
fn a_relay_whose_pages_never_move_on_is_left() {
    let dir = tempfile::tempdir().unwrap();
    let good = chain(2, 1);
    let cases = [
        vec![page(&good, true), page(&good, true)],
        vec![page(&[], true)],
    ];
    for replies in cases {
        let transport = answering(replies);
        let state = open(dir.path());
        let pulled = pull(&state, &transport, &access(), LOG, &keys());
        assert_eq!(pulled.unwrap_err(), SyncError::Refused(400));
    }
}

#[test]
fn pages_are_read_from_where_the_last_one_ended() {
    let good = chain(3, 1);
    let dir = tempfile::tempdir().unwrap();
    let transport = answering(vec![page(&good[..2], true), Err(Offline)]);

    let pulled = pull(&open(dir.path()), &transport, &access(), LOG, &keys());

    assert_eq!(pulled.unwrap_err(), SyncError::Offline);
    assert_eq!(paths(&transport), [entries_path(0), entries_path(2)]);
}

#[test]
fn a_pull_reads_the_high_water_entry_again() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    let seen = chain(3, 1);
    state.raise_high_water(LOG, head_of(&seen)).unwrap();
    state.set_cursor(LOG, 3).unwrap();
    let transport = answering(vec![Err(Offline)]);

    let pulled = pull(&state, &transport, &access(), LOG, &keys());

    assert_eq!(pulled.unwrap_err(), SyncError::Offline);
    assert_eq!(paths(&transport), [entries_path(2)]);
}

#[test]
fn each_answer_that_is_no_page_has_its_own_error() {
    let cases = [
        (Err(Offline), SyncError::Offline),
        (refusal(503, Code::Bad), SyncError::Offline),
        (refusal(401, Code::Clock), SyncError::ClockWrong),
        (refusal(401, Code::Ticket), SyncError::TicketExpired),
        (refusal(401, Code::Bad), SyncError::Refused(401)),
        (refusal(403, Code::Unlisted), SyncError::Refused(403)),
        (refusal(429, Code::Rate), SyncError::Refused(429)),
    ];
    for (reply, error) in cases {
        let dir = tempfile::tempdir().unwrap();
        let transport = answering(vec![reply]);

        let pulled = pull(&open(dir.path()), &transport, &access(), LOG, &keys());

        assert_eq!(pulled.unwrap_err(), error);
    }
}

#[test]
fn the_same_refusal_five_times_stops() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.set_folder(LOG, dir.path()).unwrap();
    let transport = answering((0..5).map(|_| refusal(403, Code::Unlisted)).collect());

    for _ in 0..7 {
        let pulled = pull(&state, &transport, &access(), LOG, &keys());
        assert_eq!(pulled.unwrap_err(), SyncError::Refused(403));
    }

    assert_eq!(state.stopped(LOG).unwrap(), Some(5));
    assert_eq!(paths(&transport).len(), 5, "a stopped log sends nothing");
}

#[test]
fn a_refusal_that_passes_never_stops_the_log() {
    for status in [404, 429] {
        let dir = tempfile::tempdir().unwrap();
        let state = open(dir.path());
        state.set_folder(LOG, dir.path()).unwrap();
        let transport = answering((0..6).map(|_| refusal(status, Code::Unlisted)).collect());

        for _ in 0..6 {
            let pulled = pull(&state, &transport, &access(), LOG, &keys());
            assert_eq!(pulled.unwrap_err(), SyncError::Refused(status));
        }

        assert_eq!(state.stopped(LOG).unwrap(), None, "{status}");
        assert_eq!(paths(&transport).len(), 6);
    }
}

#[test]
fn a_request_is_signed_and_carries_the_ticket() {
    let dir = tempfile::tempdir().unwrap();
    let transport = answering(vec![Err(Offline)]);

    let _ = pull(&open(dir.path()), &transport, &access(), LOG, &keys());

    let sent = transport.sent.lock().unwrap();
    let header = |name: &str| {
        let found = sent[0].headers.iter().find(|(n, _)| n == name);
        found.map(|(_, value)| value.clone())
    };
    assert_eq!(header(TICKET_HEADER).as_deref(), Some("a ticket"));
    let time = header(SIGNATURE_HEADER).unwrap();
    let time: u64 = time.split('.').nth(1).unwrap().parse().unwrap();
    let (key, _) = verify_request(&sent[0], time).unwrap();
    assert_eq!(key, access().key.verifying_key().to_bytes());
}

#[test]
fn a_sync_db_that_fails_is_not_an_unreachable_relay() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.set_folder(LOG, dir.path()).unwrap();
    let other = rusqlite::Connection::open(dir.path().join("sync.db")).unwrap();
    other.execute("DROP TABLE refusals", []).unwrap();

    let pulled = pull(&state, &answering(vec![]), &access(), LOG, &keys());

    let SyncError::Store(said) = pulled.unwrap_err() else {
        panic!("not a store error");
    };
    assert!(said.contains("refusals"), "{said}");
}

#[test]
fn an_empty_log_holds_nothing_back() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    let transport = answering(vec![page(&[], false)]);

    let pulled = pull(&state, &transport, &access(), LOG, &keys()).unwrap();

    assert!(!pulled.held);
    assert_eq!(pulled.cursor, 0);
    assert!(pulled.applied.is_empty());
    assert_eq!(state.high_water(LOG).unwrap(), None);
}
