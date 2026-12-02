use brain_log::*;
use ed25519_dalek::SigningKey;

fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32])
}

fn pk(k: &SigningKey) -> Key {
    Key(k.verifying_key().to_bytes())
}

fn entry(author: &SigningKey, ws: WorkspaceId, seq: u64, prev: [u8; 32], clock: u64) -> Entry {
    let mut e = Entry {
        version: 1,
        workspace: ws,
        author: pk(author),
        seq,
        prev,
        clock,
        epoch: 0,
        kind: NOTE,
        nonce: [0; 24],
        payload: b"sealed".to_vec(),
        signature: [0; 64],
    };
    e.sign(author);
    e
}

fn in_epoch(author: &SigningKey, ws: WorkspaceId, seq: u64, epoch: u32) -> Entry {
    let mut e = entry(author, ws, seq, [0; 32], 9);
    e.epoch = epoch;
    e.sign(author);
    e
}

fn genesis(first: &SigningKey, recovery: &SigningKey) -> (Entry, WorkspaceId, Members) {
    let m = Membership {
        op: Op::Genesis {
            computer: pk(first),
            recovery: pk(recovery),
        },
        prev_membership: [0; 32],
        sealed: Vec::new(),
    };
    let mut e = Entry {
        version: 1,
        workspace: WorkspaceId([0; 16]),
        author: pk(first),
        seq: 1,
        prev: [0; 32],
        clock: 1,
        epoch: 0,
        kind: MEMBERSHIP,
        nonce: [0; 24],
        payload: m.to_bytes(),
        signature: [0; 64],
    };
    e.sign(first);
    let (ws, members) = Members::from_genesis(&e).unwrap();
    // The workspace id is the genesis hash, so the entry names it only after it is known.
    (e, ws, members)
}

fn add(
    by: &SigningKey,
    ws: WorkspaceId,
    who: &SigningKey,
    members: &Members,
    seq: u64,
    prev: [u8; 32],
) -> Entry {
    let m = Membership {
        op: Op::Add { computer: pk(who) },
        prev_membership: members.head(),
        sealed: Vec::new(),
    };
    let mut e = Entry {
        version: 1,
        workspace: ws,
        author: pk(by),
        seq,
        prev,
        clock: 2,
        epoch: members.epoch(),
        kind: MEMBERSHIP,
        nonce: [0; 24],
        payload: m.to_bytes(),
        signature: [0; 64],
    };
    e.sign(by);
    e
}

fn remove(
    by: &SigningKey,
    ws: WorkspaceId,
    who: &SigningKey,
    last_seq: u64,
    members: &Members,
    seq: u64,
    prev: [u8; 32],
) -> Entry {
    let m = Membership {
        op: Op::Remove {
            author: pk(who),
            last_seq,
        },
        prev_membership: members.head(),
        sealed: Vec::new(),
    };
    let mut e = Entry {
        version: 1,
        workspace: ws,
        author: pk(by),
        seq,
        prev,
        clock: 3,
        epoch: members.epoch() + 1,
        kind: MEMBERSHIP,
        nonce: [0; 24],
        payload: m.to_bytes(),
        signature: [0; 64],
    };
    e.sign(by);
    e
}

#[test]
fn a_changed_byte_fails_verification() {
    let a = key(1);
    let mut e = entry(&a, WorkspaceId([9; 16]), 1, [0; 32], 5);
    assert!(e.verify().is_ok());
    e.payload[0] ^= 1;
    assert_eq!(e.verify(), Err(Refused::BadSignature));
    let mut e = entry(&a, WorkspaceId([9; 16]), 1, [0; 32], 5);
    e.clock += 1;
    assert_eq!(e.verify(), Err(Refused::BadSignature));
}

#[test]
fn an_entry_survives_its_own_bytes() {
    let e = entry(&key(1), WorkspaceId([9; 16]), 3, [4; 32], 5);
    assert_eq!(Entry::from_bytes(&e.to_bytes()).unwrap(), e);
    assert!(Entry::from_bytes(&e.to_bytes()[..10]).is_err());
}

#[test]
fn an_unknown_kind_or_version_verifies_and_is_kept() {
    let a = key(1);
    let mut e = entry(&a, WorkspaceId([9; 16]), 1, [0; 32], 5);
    e.kind = 77;
    e.version = 9;
    e.sign(&a);
    assert!(e.verify().is_ok());
    assert_eq!(Entry::from_bytes(&e.to_bytes()).unwrap().kind, 77);
}

#[test]
fn an_entry_must_extend_its_authors_log() {
    let a = key(1);
    let ws = WorkspaceId([9; 16]);
    let first = entry(&a, ws, 1, [0; 32], 5);
    let mut heads = Heads::default();
    heads.extend(&first).unwrap();
    let skipped = entry(&a, ws, 3, first.hash(), 6);
    assert_eq!(heads.extend(&skipped), Err(Refused::BadChain));
    let wrong_prev = entry(&a, ws, 2, [7; 32], 6);
    assert_eq!(heads.extend(&wrong_prev), Err(Refused::BadChain));
    let next = entry(&a, ws, 2, first.hash(), 6);
    assert_eq!(heads.extend(&next), Ok(()));
    // a second first entry is not a first entry
    assert_eq!(heads.extend(&first), Err(Refused::BadChain));
}

#[test]
fn the_workspace_id_is_the_genesis_hash() {
    let (e, ws, _) = genesis(&key(1), &key(2));
    assert_eq!(ws.0, e.hash()[..16]);
}

#[test]
fn a_computer_not_listed_is_refused() {
    let (_, ws, members) = genesis(&key(1), &key(2));
    let stranger = entry(&key(5), ws, 1, [0; 32], 5);
    assert_eq!(members.check(&stranger), Err(Refused::NotMember));
    let listed = entry(&key(1), ws, 2, [0; 32], 5);
    assert_eq!(members.check(&listed), Ok(()));
}

#[test]
fn a_removed_computers_later_entry_is_refused() {
    let (g, ws, mut members) = genesis(&key(1), &key(2));
    let a = add(&key(1), ws, &key(3), &members, 2, g.hash());
    members.apply(&a).unwrap();
    // computer 3 wrote up to sequence 4, then was removed
    let r = remove(&key(1), ws, &key(3), 4, &members, 3, a.hash());
    members.apply(&r).unwrap();
    let late = in_epoch(&key(3), ws, 5, members.epoch());
    assert_eq!(members.check(&late), Err(Refused::Removed));
    let before = in_epoch(&key(3), ws, 4, members.epoch() - 1);
    // its entry up to the last accepted sequence is still read, under the epoch it was written in
    assert_eq!(members.check(&before), Ok(()));
}

#[test]
fn a_key_is_listed_once_and_a_removed_key_never_returns() {
    let (g, ws, mut members) = genesis(&key(1), &key(2));
    let a = add(&key(1), ws, &key(3), &members, 2, g.hash());
    members.apply(&a).unwrap();
    // adding a listed computer again is refused, as is adding the first one or the recovery key
    let again = add(&key(1), ws, &key(3), &members, 3, a.hash());
    assert_eq!(members.apply(&again), Err(Refused::BadChain));
    let first = add(&key(1), ws, &key(1), &members, 3, a.hash());
    assert_eq!(members.apply(&first), Err(Refused::BadChain));
    let recovery = add(&key(1), ws, &key(2), &members, 3, a.hash());
    assert_eq!(members.apply(&recovery), Err(Refused::BadChain));
    // a removed computer stays removed: its key is not listed again with its old sequence free
    let r = remove(&key(1), ws, &key(3), 4, &members, 3, a.hash());
    members.apply(&r).unwrap();
    let back = add(&key(1), ws, &key(3), &members, 4, r.hash());
    assert_eq!(members.apply(&back), Err(Refused::BadChain));
    assert_eq!(
        members.check(&in_epoch(&key(3), ws, 5, members.epoch())),
        Err(Refused::Removed)
    );
}

#[test]
fn a_removal_names_the_last_sequence_the_relay_holds() {
    let (g, ws, mut members) = genesis(&key(1), &key(2));
    let a = add(&key(1), ws, &key(3), &members, 2, g.hash());
    members.apply(&a).unwrap();
    let r = remove(&key(1), ws, &key(3), 4, &members, 3, a.hash());
    assert_eq!(members.check_removal(&r, 6), Err(Refused::StaleRemoval));
    assert_eq!(members.check_removal(&r, 4), Ok(()));
}

#[test]
fn no_computer_removes_the_recovery_key_and_only_it_replaces_nothing() {
    let (g, ws, mut members) = genesis(&key(1), &key(2));
    let r = remove(&key(1), ws, &key(2), 0, &members, 2, g.hash());
    assert_eq!(members.apply(&r), Err(Refused::BadChain));
    // the recovery key may remove any computer
    let a = add(&key(1), ws, &key(3), &members, 2, g.hash());
    members.apply(&a).unwrap();
    let r = remove(&key(2), ws, &key(3), 1, &members, 1, [0; 32]);
    assert_eq!(members.apply(&r), Ok(()));
}

#[test]
fn a_membership_entry_not_on_the_head_is_refused() {
    let (g, ws, mut members) = genesis(&key(1), &key(2));
    let first = add(&key(1), ws, &key(3), &members, 2, g.hash());
    let second = add(&key(1), ws, &key(4), &members, 2, g.hash());
    members.apply(&first).unwrap();
    assert_eq!(members.apply(&second), Err(Refused::MembershipHead));
}

#[test]
fn an_old_epoch_is_refused() {
    let (g, ws, mut members) = genesis(&key(1), &key(2));
    let a = add(&key(1), ws, &key(3), &members, 2, g.hash());
    members.apply(&a).unwrap();
    let r = remove(&key(1), ws, &key(3), 1, &members, 3, a.hash());
    members.apply(&r).unwrap();
    let old = entry(&key(1), ws, 4, [0; 32], 7);
    assert_eq!(old.epoch, 0);
    assert_eq!(members.check(&old), Err(Refused::StaleEpoch));
}

#[test]
fn a_slow_reader_accepts_what_the_relay_accepted() {
    // against the relay's own receipt time, never the reader's clock
    assert!(!clock_ahead(1_000_000 + 299_000, 1_000_000));
    assert!(clock_ahead(1_000_000 + 301_000, 1_000_000));
    assert_eq!(next_clock(100, 500), 501);
    assert_eq!(next_clock(900, 500), 900);
}

#[test]
fn a_stale_or_altered_request_is_refused() {
    let k = key(1);
    let h = request::sign(&k, "POST", "/v1/w/x/entries", b"body", 1_000_000);
    assert_eq!(
        request::verify(&h, "POST", "/v1/w/x/entries", b"body", 1_100_000),
        Ok(pk(&k))
    );
    assert_eq!(
        request::verify(&h, "POST", "/v1/w/x/entries", b"body", 1_400_000),
        Err(Refused::StaleRequest)
    );
    // a wrong clock is told apart from a wrong signature, for every kind of signature
    let admin = request::sign_admin(&k, "GET", "/p", b"", 1_000_000);
    assert_eq!(
        request::verify_admin(&admin, "GET", "/p", b"", 1_400_000, &k.verifying_key()),
        Err(Refused::StaleRequest)
    );
    let proof = request::sign_recovery(&k, "GET", "/p", b"", 1_000_000);
    assert_eq!(
        request::verify_recovery(&proof, "GET", "/p", b"", 1_400_000, &pk(&k)),
        Err(Refused::StaleRequest)
    );
    assert_eq!(
        request::verify(&h, "POST", "/v1/w/x/entries", b"other", 1_100_000),
        Err(Refused::BadSignature)
    );
    assert_eq!(
        request::verify(&h, "GET", "/v1/w/x/entries", b"body", 1_100_000),
        Err(Refused::BadSignature)
    );
    assert_eq!(
        request::verify(&h, "POST", "/v1/w/y/entries", b"body", 1_100_000),
        Err(Refused::BadSignature)
    );
}

#[test]
fn an_admin_signature_is_not_a_request_and_not_a_ticket() {
    let k = key(1);
    let (m, p) = ("POST", "/v1/w/x/release");
    let admin = request::sign_admin(&k, m, p, b"", 1_000_000);
    assert!(request::verify_admin(&admin, m, p, b"", 1_000_000, &k.verifying_key()).is_ok());
    // the same key signing as a computer, or as the recovery key, is not an admin signature
    let as_computer = request::sign(&k, m, p, b"", 1_000_000);
    let as_recovery = request::sign_recovery(&k, m, p, b"", 1_000_000);
    assert!(request::verify_admin(&as_computer, m, p, b"", 1_000_000, &k.verifying_key()).is_err());
    assert!(request::verify_admin(&as_recovery, m, p, b"", 1_000_000, &k.verifying_key()).is_err());
    // and an admin signature is not a computer's request or a recovery proof
    assert!(request::verify(&admin, m, p, b"", 1_000_000).is_err());
    assert!(request::verify_recovery(&as_computer, m, p, b"", 1_000_000, &pk(&k)).is_err());
    assert!(request::verify_recovery(&as_recovery, m, p, b"", 1_000_000, &pk(&k)).is_ok());
    // a ticket's text is no admin signature
    let t = Ticket {
        workspace: WorkspaceId([1; 16]),
        computer: pk(&key(2)),
        max_bytes: 10,
        max_computers: 3,
        expires: 100,
    };
    assert!(
        request::verify_admin(
            &ticket::sign(&k, &t),
            m,
            p,
            b"",
            1_000_000,
            &k.verifying_key()
        )
        .is_err()
    );
}

#[test]
fn a_ticket_signed_by_another_key_or_expired_is_refused() {
    let t = Ticket {
        workspace: WorkspaceId([1; 16]),
        computer: pk(&key(2)),
        max_bytes: 10,
        max_computers: 3,
        expires: 100,
    };
    let s = ticket::sign(&key(1), &t);
    assert_eq!(
        ticket::verify(&s, &key(1).verifying_key(), 50),
        Ok(t.clone())
    );
    assert_eq!(
        ticket::verify(&s, &key(9).verifying_key(), 50),
        Err(Refused::BadTicket)
    );
    assert_eq!(
        ticket::verify(&s, &key(1).verifying_key(), 101),
        Err(Refused::TicketExpired)
    );
    let mut broken = s.clone();
    broken.push('x');
    assert!(ticket::verify(&broken, &key(1).verifying_key(), 50).is_err());
}

#[test]
fn receipts_that_fall_while_sequences_rise_are_refused() {
    let mut r = Receipts::default();
    assert_eq!(r.accept(&Key([1; 32]), 1, 10), Ok(()));
    assert_eq!(r.accept(&Key([1; 32]), 2, 11), Ok(()));
    assert_eq!(r.accept(&Key([1; 32]), 3, 9), Err(Refused::BadChain));
    assert_eq!(r.accept(&Key([2; 32]), 1, 5), Ok(()));
}
