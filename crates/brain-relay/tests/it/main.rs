mod support;

use brain_log::{MEMBERSHIP, Ticket, WorkspaceId, request, ticket};
use serde_json::json;
use support::*;

const DAY: u64 = 86_400_000;

#[test]
fn a_workspace_is_created_with_a_ticket_for_that_id() {
    let w = W::new();
    let other = w.ticket_for(WorkspaceId([5; 16]), &w.a);
    let r = w.send(
        Call::new(&w.a, "PUT", "")
            .body(w.genesis.to_bytes())
            .ticket(&other),
    );
    assert_eq!((r.status, code(&r).as_str()), (401, "wrong-workspace"));
    assert_eq!(w.count("entries"), 0);
    let r = w.send(Call::new(&w.a, "PUT", "").body(w.genesis.to_bytes()));
    assert_eq!(r.status, 200);
    // the same genesis again is accepted; another is not
    assert_eq!(
        w.send(Call::new(&w.a, "PUT", "").body(w.genesis.to_bytes()))
            .status,
        200
    );
    assert_eq!(w.count("entries"), 1);
}

#[test]
fn a_genesis_whose_hash_is_not_the_path_is_refused() {
    let w = W::new();
    let other = hex(&[5u8; 16]);
    let t = w.ticket_for(WorkspaceId([5; 16]), &w.a);
    let r = w.send_to(
        &other,
        Call::new(&w.a, "PUT", "")
            .body(w.genesis.to_bytes())
            .ticket(&t),
    );
    assert_eq!((r.status, code(&r).as_str()), (400, "bad-genesis"));
    assert_eq!(w.count("entries") + w.count("meta"), 0);
}

#[test]
fn a_request_without_a_ticket_for_this_workspace_is_refused() {
    let w = W::started();
    let none = w.send(Call::new(&w.a, "GET", "/entries?after=0").ticket(""));
    assert_eq!((none.status, code(&none).as_str()), (401, "bad-ticket"));
    let other = w.ticket_for(WorkspaceId([5; 16]), &w.a);
    let r = w.send(Call::new(&w.a, "GET", "/entries?after=0").ticket(&other));
    assert_eq!((r.status, code(&r).as_str()), (401, "wrong-workspace"));
    let expired = ticket::sign(
        &w.ticket_key,
        &Ticket {
            workspace: w.ws,
            computer: pk(&w.a),
            max_bytes: 1 << 30,
            max_computers: 3,
            expires: w.now.get() / 1000 - 1,
        },
    );
    let r = w.send(Call::new(&w.a, "GET", "/entries?after=0").ticket(&expired));
    assert_eq!((r.status, code(&r).as_str()), (401, "ticket-expired"));
}

#[test]
fn an_unsigned_or_stranger_request_reads_nothing() {
    let w = W::started();
    let bare = w.send(Call::new(&w.a, "GET", "/entries?after=0").auth(""));
    assert_eq!(bare.status, 401);
    // signed by another key than the ticket names
    let path = format!("/v1/w/{}/entries?after=0", w.id_hex());
    let theirs = request::sign(&key(9), "GET", &path, b"", w.now.get());
    let r = w.send(Call::new(&w.a, "GET", "/entries?after=0").auth(&theirs));
    assert_eq!((r.status, code(&r).as_str()), (401, "bad-signature"));
    // a ticket and a signature of their own, but not listed
    let c = key(3);
    let r = w.get(&c, 0);
    assert_eq!((r.status, code(&r).as_str()), (403, "not-member"));
    assert!(entries_of(&w.get(&w.a, 0)).len() == 1);
}

#[test]
fn a_stale_request_is_told_apart_from_a_bad_one() {
    let w = W::started();
    let r = w.send(Call::new(&w.a, "GET", "/entries?after=0").skew(-10 * 60_000));
    assert_eq!((r.status, code(&r).as_str()), (401, "stale-request"));
    assert_eq!(w.get(&w.a, 0).status, 200);
}

#[test]
fn an_admin_signature_is_not_a_ticket() {
    let w = W::started();
    let path = format!("/v1/w/{}/revoke/{}", w.id_hex(), hex(&pk(&w.a).0));
    // a computer's own signature does not revoke
    let own = request::sign(&w.a, "POST", &path, b"", w.now.get());
    let r = w.send(Call::new(&w.a, "POST", &format!("/revoke/{}", hex(&pk(&w.a).0))).auth(&own));
    assert_eq!(r.status, 401);
    // an admin signature from some other key does not either
    let r = w.admin_with(&key(9), "POST", &format!("/revoke/{}", hex(&pk(&w.a).0)));
    assert_eq!((r.status, code(&r).as_str()), (401, "bad-signature"));
    // and an admin signature is no computer's request
    let admin = request::sign_admin(
        &w.ticket_key,
        "GET",
        &format!("/v1/w/{}/entries?after=0", w.id_hex()),
        b"",
        w.now.get(),
    );
    let t = w.ticket_for(w.ws, &w.ticket_key);
    let r = w.send(
        Call::new(&w.ticket_key, "GET", "/entries?after=0")
            .auth(&admin)
            .ticket(&t),
    );
    assert_eq!(r.status, 401);
    assert_eq!(w.get(&w.a, 0).status, 200);
}

#[test]
fn a_revoked_computer_is_refused_with_a_live_ticket() {
    let w = W::started();
    let b = key(2);
    assert_eq!(w.add(&w.a, &b).status, 200);
    assert_eq!(w.get(&b, 0).status, 200);
    let r = w.admin("POST", &format!("/revoke/{}", hex(&pk(&b).0)));
    assert_eq!(r.status, 200);
    let r = w.get(&b, 0);
    assert_eq!((r.status, code(&r).as_str()), (403, "revoked"));
    assert_eq!(w.get(&w.a, 0).status, 200);
}

#[test]
fn an_entry_must_extend_its_authors_log() {
    let w = W::started();
    let skipped = w.entry_at(&w.a, 3, [1; 32], brain_log::NOTE, 0, vec![1], w.now.get());
    let r = w.post(&w.a, &[skipped]);
    assert_eq!((r.status, code(&r).as_str()), (409, "author-head"));
    // the body carries the head the relay holds, which is the genesis
    assert_eq!(rest(&r), w.genesis.to_bytes());
    let wrong_prev = w.entry_at(&w.a, 2, [1; 32], brain_log::NOTE, 0, vec![1], w.now.get());
    assert_eq!(w.post(&w.a, &[wrong_prev]).status, 409);
    assert_eq!(w.count("entries"), 1);
    let good = w.note(&w.a, 10);
    assert_eq!(w.post(&w.a, &[good]).status, 200);
}

#[test]
fn an_identical_resend_is_accepted() {
    let w = W::started();
    let e = w.note(&w.a, 10);
    assert_eq!(w.post(&w.a, std::slice::from_ref(&e)).status, 200);
    assert_eq!(w.post(&w.a, std::slice::from_ref(&e)).status, 200);
    assert_eq!(w.count("entries"), 2);
    // a different entry at the same place is not the same entry
    let other = w.entry_at(
        &w.a,
        e.seq,
        e.prev,
        brain_log::NOTE,
        0,
        vec![2; 10],
        w.now.get(),
    );
    let r = w.post(&w.a, &[other]);
    assert_eq!((r.status, code(&r).as_str()), (409, "author-head"));
}

#[test]
fn a_batch_with_one_bad_entry_stores_none() {
    let w = W::started();
    let good = w.note(&w.a, 10);
    let bad = w.entry_at(&w.a, 9, [3; 32], brain_log::NOTE, 0, vec![], w.now.get());
    let r = w.post(&w.a, &[good.clone(), bad]);
    assert_eq!(r.status, 409);
    assert_eq!(w.count("entries"), 1);
    assert_eq!(w.count("parts"), 1);
    assert_eq!(w.post(&w.a, &[good]).status, 200);
    assert_eq!(w.count("entries"), 2);
}

#[test]
fn a_fast_clock_is_refused() {
    let w = W::started();
    let e = w.entry_at(
        &w.a,
        2,
        w.genesis.hash(),
        brain_log::NOTE,
        0,
        vec![1],
        w.now.get() + 10 * 60_000,
    );
    let r = w.post(&w.a, &[e]);
    assert_eq!((r.status, code(&r).as_str()), (422, "clock-ahead"));
    let ok = w.entry_at(
        &w.a,
        2,
        w.genesis.hash(),
        brain_log::NOTE,
        0,
        vec![1],
        w.now.get() + 4 * 60_000,
    );
    assert_eq!(w.post(&w.a, &[ok]).status, 200);
}

#[test]
fn a_stale_epoch_is_refused() {
    let w = W::started();
    let b = key(2);
    assert_eq!(w.add(&w.a, &b).status, 200);
    assert_eq!(w.remove(&w.a, &b, 0).status, 200);
    let old = w.entry(&w.a, brain_log::NOTE, 0, vec![1]);
    let r = w.post(&w.a, &[old]);
    assert_eq!((r.status, code(&r).as_str()), (412, "stale-epoch"));
}

#[test]
fn a_forked_membership_is_refused() {
    let w = W::started();
    let (b, c) = (key(2), key(3));
    let (head, epoch) = {
        let m = w.members.borrow();
        (m.head(), m.epoch())
    };
    let add = |new: &ed25519_dalek::SigningKey, seq: u64, prev: [u8; 32]| {
        let rec = brain_log::Membership {
            op: brain_log::Op::Add { computer: pk(new) },
            prev_membership: head,
            sealed: vec![],
        };
        w.entry_at(
            &w.a,
            seq,
            prev,
            MEMBERSHIP,
            epoch,
            rec.to_bytes(),
            w.now.get(),
        )
    };
    let first = add(&b, 2, w.genesis.hash());
    assert_eq!(w.post(&w.a, std::slice::from_ref(&first)).status, 200);
    // a second Add that names the same head, from the same computer, now in order
    let second = add(&c, 3, first.hash());
    // even where the computer limit would also refuse it, the fork is what the sender is told
    w.max_computers.set(2);
    let r = w.post(&w.a, &[second]);
    assert_eq!((r.status, code(&r).as_str()), (409, "membership-head"));
}

#[test]
fn a_membership_entry_in_the_wrong_epoch_is_refused() {
    let w = W::started();
    let (b, c) = (key(2), key(3));
    let m = w.members.borrow().clone();
    let add = brain_log::Membership {
        op: brain_log::Op::Add { computer: pk(&b) },
        prev_membership: m.head(),
        sealed: vec![],
    };
    let late = w.entry_at(
        &w.a,
        2,
        w.genesis.hash(),
        MEMBERSHIP,
        4,
        add.to_bytes(),
        w.now.get(),
    );
    let r = w.post(&w.a, &[late]);
    assert_eq!((r.status, code(&r).as_str()), (412, "stale-epoch"));
    assert_eq!(w.add(&w.a, &b).status, 200);
    // a removal starts the next epoch: written in the current one, it is refused
    let rm = brain_log::Membership {
        op: brain_log::Op::Remove {
            author: pk(&b),
            last_seq: 0,
        },
        prev_membership: w.members.borrow().head(),
        sealed: vec![],
    };
    let (seq, prev) = (w.head_seq(&w.a) + 1, w.chain_hash(&w.a));
    let same = w.entry_at(&w.a, seq, prev, MEMBERSHIP, 0, rm.to_bytes(), w.now.get());
    assert_eq!(w.post(&w.a, &[same]).status, 412);
    let _ = c;
}

#[test]
fn a_removed_computer_gets_nothing() {
    let w = W::started();
    let b = key(2);
    assert_eq!(w.add(&w.a, &b).status, 200);
    assert_eq!(w.get(&b, 0).status, 200);
    assert_eq!(w.remove(&w.a, &b, 0).status, 200);
    let r = w.get(&b, 0);
    assert_eq!((r.status, code(&r).as_str()), (401, "removed"));
    let r = w.post(&b, &[w.note(&b, 3)]);
    assert_eq!(r.status, 401);
}

#[test]
fn a_removal_naming_a_stale_head_is_refused() {
    let w = W::started();
    let b = key(2);
    assert_eq!(w.add(&w.a, &b).status, 200);
    let note = w.note(&b, 5);
    assert_eq!(w.post(&b, std::slice::from_ref(&note)).status, 200);
    let r = w.remove(&w.a, &b, 0);
    assert_eq!((r.status, code(&r).as_str()), (409, "author-head"));
    assert_eq!(rest(&r), note.to_bytes());
    assert_eq!(w.members.borrow().epoch(), 0);
}

#[test]
fn the_tickets_limits_are_enforced() {
    let w = W::started();
    w.max_computers.set(2);
    let (b, c, d) = (key(2), key(3), key(4));
    assert_eq!(w.add(&w.a, &b).status, 200);
    let r = w.add(&w.a, &c);
    assert_eq!(
        (r.status, text(&r).as_str()),
        (413, "over-limit\ncomputers")
    );
    // the recovery proof is not refused for computers: it adds itself
    let (head, epoch) = {
        let m = w.members.borrow();
        (m.head(), m.epoch())
    };
    let rec = brain_log::Membership {
        op: brain_log::Op::Add { computer: pk(&d) },
        prev_membership: head,
        sealed: vec![],
    };
    let e = w.entry(&w.recovery, MEMBERSHIP, epoch, rec.to_bytes());
    let r = w.send(
        Call::new(&d, "POST", "/entries")
            .body(W::body_of(&[e]))
            .recovery(&w.recovery),
    );
    assert_eq!(r.status, 200, "{}", text(&r));
}

#[test]
fn a_full_workspace_refuses_and_names_the_limit() {
    let w = W::started();
    w.max_bytes.set(w.genesis.to_bytes().len() as u64 + 2_000);
    let small = w.note(&w.a, 500);
    assert_eq!(w.post(&w.a, &[small]).status, 200);
    let big = w.note(&w.a, 5_000);
    let r = w.post(&w.a, &[big]);
    assert_eq!((r.status, text(&r).as_str()), (413, "over-limit\nbytes"));
    assert_eq!(w.count("entries"), 2);
}

#[test]
fn a_large_entry_round_trips_in_parts() {
    let w = W::started();
    let big = w.note(&w.a, 3 << 20);
    assert_eq!(w.post(&w.a, std::slice::from_ref(&big)).status, 200);
    assert!(
        w.count("parts") >= 4,
        "the genesis is one row and the entry three"
    );
    let got = entries_of(&w.get(&w.a, 0));
    assert_eq!(got.len(), 2);
    assert_eq!(got[1], big);
}

#[test]
fn a_cut_page_says_more() {
    let w = W::started();
    let (one, two) = (w.note(&w.a, 3 << 20), w.note(&w.a, 3 << 20));
    assert_eq!(w.post(&w.a, &[one]).status, 200);
    assert_eq!(w.post(&w.a, &[two]).status, 200);
    let page = w.get(&w.a, 0);
    assert_eq!(val(&page)["more"], json!(true));
    let seen = val(&page)["entries"].as_array().unwrap().len();
    assert_eq!(seen, 2, "the genesis and the first, not the second");
    let last = val(&page)["entries"][seen - 1]["receipt"].as_i64().unwrap();
    let rest = w.get(&w.a, last);
    assert_eq!(val(&rest)["more"], json!(false));
    assert_eq!(entries_of(&rest).len(), 1);
    assert_eq!(val(&rest)["entries"][0]["received_at"], json!(w.now.get()));
}

#[test]
fn one_entry_over_a_page_is_still_returned() {
    let w = W::started();
    let huge = w.note(&w.a, 5 << 20);
    assert_eq!(w.post(&w.a, std::slice::from_ref(&huge)).status, 200);
    let page = w.get(&w.a, 1);
    assert_eq!(entries_of(&page), vec![huge]);
    assert_eq!(val(&page)["more"], json!(false));
}

#[test]
fn a_request_over_the_limit_is_refused_unread() {
    let w = W::started();
    let r = w.send(Call::new(&w.a, "POST", "/entries").body(vec![0; 9 << 20]));
    assert_eq!((r.status, text(&r).as_str()), (413, "over-limit\nrequest"));
}

#[test]
fn a_join_post_to_no_workspace_stores_nothing() {
    let w = W::new();
    let r = w.send(Call::new(&key(3), "POST", "/join").body(b"commitment".to_vec()));
    assert_eq!((r.status, code(&r).as_str()), (404, "unknown-workspace"));
    for t in ["entries", "parts", "meta", "revoked", "joins"] {
        assert_eq!(w.count(t), 0, "{t}");
    }
}

#[test]
fn a_join_cannot_reveal_before_the_challenge() {
    let w = W::started();
    let c = key(3);
    let n = w.commit(&c);
    let reveal = Call::new(&c, "POST", &format!("/join/{n}/reveal")).body(b"keys".to_vec());
    let r = w.send(reveal);
    assert_eq!((r.status, code(&r).as_str()), (409, "no-challenge"));
    let r = w.send(Call::new(&w.a, "POST", &format!("/join/{n}/challenge")).body(b"mine".to_vec()));
    assert_eq!(r.status, 200);
    let r = w.send(Call::new(&c, "POST", &format!("/join/{n}/reveal")).body(b"keys".to_vec()));
    assert_eq!(r.status, 200);
    // the approver reads what was revealed; the committer reads its own request
    let seen = w.send(Call::new(&w.a, "GET", &format!("/join/{n}")));
    assert_eq!(val(&seen)["reveal"], json!(base64_of(b"keys")));
    assert_eq!(
        w.send(Call::new(&c, "GET", &format!("/join/{n}"))).status,
        200
    );
    assert_eq!(
        w.send(Call::new(&key(4), "GET", &format!("/join/{n}")))
            .status,
        403
    );
}

fn base64_of(b: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

#[test]
fn only_a_member_challenges() {
    let w = W::started();
    let (c, d) = (key(3), key(4));
    let n = w.commit(&c);
    let r = w.send(Call::new(&d, "POST", &format!("/join/{n}/challenge")).body(b"x".to_vec()));
    assert_eq!((r.status, code(&r).as_str()), (403, "not-member"));
    let r = w.send(Call::new(&c, "POST", &format!("/join/{n}/challenge")).body(b"x".to_vec()));
    assert_eq!(r.status, 403, "a computer cannot answer its own request");
}

#[test]
fn a_second_challenge_is_refused() {
    let w = W::started();
    let b = key(2);
    assert_eq!(w.add(&w.a, &b).status, 200);
    let n = w.commit(&key(3));
    let ch = |who: &ed25519_dalek::SigningKey| {
        w.send(Call::new(who, "POST", &format!("/join/{n}/challenge")).body(b"x".to_vec()))
    };
    assert_eq!(ch(&w.a).status, 200);
    let r = ch(&b);
    assert_eq!((r.status, code(&r).as_str()), (409, "already-challenged"));
}

#[test]
fn a_finished_message_comes_only_from_the_added_computer() {
    let w = W::started();
    let (c, d) = (key(3), key(4));
    let n = w.commit(&c);
    let done = |who: &ed25519_dalek::SigningKey| {
        w.send(Call::new(who, "POST", &format!("/join/{n}/done")).body(b"finished".to_vec()))
    };
    assert_eq!(done(&c).status, 409, "nothing was revealed yet");
    w.send(Call::new(&w.a, "POST", &format!("/join/{n}/challenge")).body(b"x".to_vec()));
    w.send(Call::new(&c, "POST", &format!("/join/{n}/reveal")).body(b"keys".to_vec()));
    assert_eq!(done(&d).status, 403);
    assert_eq!(done(&w.a).status, 403);
    assert_eq!(done(&c).status, 200);
    assert_eq!(done(&c).status, 409);
    let seen = w.send(Call::new(&w.a, "GET", &format!("/join/{n}")));
    assert_eq!(val(&seen)["done"], json!(base64_of(b"finished")));
}

#[test]
fn a_refused_join_cannot_be_reopened() {
    let w = W::started();
    let c = key(3);
    let n = w.commit(&c);
    let r = w.send(Call::new(&c, "DELETE", &format!("/join/{n}")));
    assert_eq!(r.status, 403, "only a member refuses");
    assert_eq!(
        w.send(Call::new(&w.a, "DELETE", &format!("/join/{n}")))
            .status,
        200
    );
    let r = w.send(Call::new(&w.a, "POST", &format!("/join/{n}/challenge")).body(b"x".to_vec()));
    assert_eq!((r.status, code(&r).as_str()), (410, "refused"));
    let r = w.send(Call::new(&c, "POST", &format!("/join/{n}/reveal")).body(b"k".to_vec()));
    assert_eq!(r.status, 410);
    let list = w.send(Call::new(&w.a, "GET", "/join"));
    assert_eq!(val(&list)["joins"], json!([]));
    let mine = w.send(Call::new(&c, "GET", &format!("/join/{n}")));
    assert_eq!(val(&mine)["refused"], json!(true));
}

#[test]
fn a_sixth_join_request_is_refused() {
    let w = W::started();
    for i in 0..5 {
        w.commit(&key(10 + i));
    }
    let r = w.send(Call::new(&key(20), "POST", "/join").body(b"c".to_vec()));
    assert_eq!((r.status, code(&r).as_str()), (429, "too-many-joins"));
    // a refused one no longer counts
    w.send(Call::new(&w.a, "DELETE", "/join/1"));
    assert_eq!(
        w.send(Call::new(&key(20), "POST", "/join").body(b"c".to_vec()))
            .status,
        200
    );
}

#[test]
fn a_join_request_expires() {
    let w = W::started();
    let c = key(3);
    let n = w.commit(&c);
    w.now.set(w.now.get() + 1_801_000);
    let r = w.send(Call::new(&w.a, "POST", &format!("/join/{n}/challenge")).body(b"x".to_vec()));
    assert_eq!((r.status, code(&r).as_str()), (410, "expired"));
    assert_eq!(
        val(&w.send(Call::new(&w.a, "GET", "/join")))["joins"],
        json!([])
    );
    // an answered one has ten minutes
    let m = w.commit(&c);
    w.send(Call::new(&w.a, "POST", &format!("/join/{m}/challenge")).body(b"x".to_vec()));
    w.now.set(w.now.get() + 601_000);
    let r = w.send(Call::new(&c, "POST", &format!("/join/{m}/reveal")).body(b"k".to_vec()));
    assert_eq!((r.status, code(&r).as_str()), (410, "expired"));
}

#[test]
fn an_unlisted_computer_with_the_recovery_proof_reads_and_adds_itself() {
    let w = W::started();
    let c = key(3);
    assert_eq!(w.get(&c, 0).status, 403);
    let r = w.send(Call::new(&c, "GET", "/entries?after=0").recovery(&w.recovery));
    assert_eq!(r.status, 200);
    assert_eq!(entries_of(&r).len(), 1);
    let (head, epoch) = {
        let m = w.members.borrow();
        (m.head(), m.epoch())
    };
    let rec = brain_log::Membership {
        op: brain_log::Op::Add { computer: pk(&c) },
        prev_membership: head,
        sealed: vec![],
    };
    let e = w.entry(&w.recovery, MEMBERSHIP, epoch, rec.to_bytes());
    let r = w.send(
        Call::new(&c, "POST", "/entries")
            .body(W::body_of(&[e]))
            .recovery(&w.recovery),
    );
    assert_eq!(r.status, 200, "{}", text(&r));
    assert_eq!(w.get(&c, 0).status, 200, "listed now, no proof needed");
    // a proof signed by someone else is no proof
    let r = w.send(Call::new(&key(4), "GET", "/entries?after=0").recovery(&key(9)));
    assert_eq!(r.status, 401);
}

#[test]
fn delete_without_the_recovery_proof_is_refused() {
    let w = W::started();
    let r = w.send(Call::new(&w.a, "DELETE", ""));
    assert_eq!((r.status, code(&r).as_str()), (403, "recovery-needed"));
    assert_eq!(w.get(&w.a, 0).status, 200);
}

#[test]
fn only_the_recovery_key_deletes() {
    let w = W::started();
    let r = w.send(Call::new(&w.a, "DELETE", "").recovery(&w.a));
    assert_eq!(r.status, 401, "a computer's key is not the recovery key");
    assert_eq!(w.get(&w.a, 0).status, 200);
    // a stranger with only the code deletes too: the proof is what counts
    let r = w.send(Call::new(&key(3), "DELETE", "").recovery(&w.recovery));
    assert_eq!(r.status, 200);
    assert_eq!(w.get(&w.a, 0).status, 410);
}

#[test]
fn delete_removes_every_row() {
    let w = W::started();
    let b = key(2);
    w.add(&w.a, &b);
    w.post(&w.a, &[w.note(&w.a, 1 << 20)]);
    w.commit(&key(3));
    w.admin("POST", &format!("/revoke/{}", hex(&pk(&b).0)));
    w.admin("POST", "/release");
    assert_eq!(
        w.send(Call::new(&w.a, "DELETE", "").recovery(&w.recovery))
            .status,
        200
    );
    for t in ["entries", "parts", "revoked", "joins"] {
        assert_eq!(w.count(t), 0, "{t}");
    }
    // the id and its tombstone stay, and nothing else
    assert_eq!(w.count("meta"), 2);
}

#[test]
fn a_deleted_id_is_never_created_again() {
    let w = W::started();
    w.send(Call::new(&w.a, "DELETE", "").recovery(&w.recovery));
    let r = w.send(Call::new(&w.a, "PUT", "").body(w.genesis.to_bytes()));
    assert_eq!((r.status, code(&r).as_str()), (410, "deleted"));
    assert_eq!(w.count("entries"), 0);
}

#[test]
fn the_state_route_says_deleted() {
    let w = W::started();
    assert_eq!(val(&w.admin("GET", "/state")), json!({"state": "live"}));
    w.send(Call::new(&w.a, "DELETE", "").recovery(&w.recovery));
    let r = w.admin("GET", "/state");
    assert_eq!((r.status, val(&r)), (200, json!({"state": "deleted"})));
}

#[test]
fn a_release_takes_seven_days() {
    let w = W::started();
    let r = w.admin("POST", "/release");
    let at = val(&r)["release"].as_u64().unwrap();
    assert_eq!(at, w.now.get() + 7 * DAY);
    assert_eq!(val(&w.admin("GET", "/state"))["state"], json!("release"));
    w.now.set(w.now.get() + 6 * DAY);
    assert_eq!(w.get(&w.a, 0).status, 200);
    // asking again does not move the day
    assert_eq!(
        val(&w.admin("POST", "/release"))["release"]
            .as_u64()
            .unwrap(),
        at
    );
    w.now.set(at + 1);
    let r = w.get(&w.a, 0);
    assert_eq!((r.status, code(&r).as_str()), (410, "deleted"));
    assert_eq!(w.count("entries"), 0);
    assert_eq!(val(&w.admin("GET", "/state"))["state"], json!("deleted"));
}

#[test]
fn a_release_is_told_with_every_fetch() {
    let w = W::started();
    assert_eq!(val(&w.get(&w.a, 0))["release"], json!(null));
    let at = val(&w.admin("POST", "/release"))["release"]
        .as_u64()
        .unwrap();
    for after in [0, 1] {
        assert_eq!(val(&w.get(&w.a, after))["release"], json!(at));
    }
}

#[test]
fn a_computer_or_the_recovery_proof_cancels_a_release() {
    let w = W::started();
    w.admin("POST", "/release");
    assert_eq!(w.send(Call::new(&w.a, "DELETE", "/release")).status, 200);
    assert_eq!(val(&w.get(&w.a, 0))["release"], json!(null));
    w.admin("POST", "/release");
    let r = w.send(Call::new(&key(3), "DELETE", "/release").recovery(&w.recovery));
    assert_eq!(r.status, 200);
    assert_eq!(val(&w.get(&w.a, 0))["release"], json!(null));
    w.admin("POST", "/release");
    assert_eq!(w.admin("DELETE", "/release").status, 200);
    assert_eq!(val(&w.admin("GET", "/state"))["state"], json!("live"));
}

#[test]
fn a_stranger_cannot_cancel_a_release() {
    let w = W::started();
    w.admin("POST", "/release");
    let r = w.send(Call::new(&key(3), "DELETE", "/release"));
    assert_eq!((r.status, code(&r).as_str()), (403, "not-member"));
    let r = w.admin_with(&key(9), "DELETE", "/release");
    assert_eq!(r.status, 401);
    assert_eq!(val(&w.admin("GET", "/state"))["state"], json!("release"));
}

#[test]
fn a_wrong_workspace_entry_is_refused() {
    let w = W::started();
    let mut e = w.entry_at(
        &w.a,
        2,
        w.genesis.hash(),
        brain_log::NOTE,
        0,
        vec![1],
        w.now.get(),
    );
    e.workspace = WorkspaceId([8; 16]);
    e.sign(&w.a);
    let r = w.post(&w.a, &[e]);
    assert_eq!((r.status, code(&r).as_str()), (400, "wrong-workspace"));
    // and another computer's entry is not this computer's to send
    let b = key(2);
    let theirs = w.entry_at(&b, 1, [0; 32], brain_log::NOTE, 0, vec![1], w.now.get());
    let r = w.post(&w.a, &[theirs]);
    assert_eq!((r.status, code(&r).as_str()), (403, "not-yours"));
}

fn tree_of(lock: &toml::Table, root: &str) -> std::collections::BTreeSet<String> {
    let packages = lock["package"].as_array().unwrap();
    let mut seen = std::collections::BTreeSet::new();
    let mut todo = vec![root.to_string()];
    while let Some(name) = todo.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        for p in packages
            .iter()
            .filter(|p| p["name"].as_str() == Some(&name))
        {
            for d in p
                .get("dependencies")
                .and_then(|d| d.as_array())
                .into_iter()
                .flatten()
            {
                // an entry is `name` or `name version`
                todo.push(d.as_str().unwrap().split(' ').next().unwrap().to_string());
            }
        }
    }
    seen
}

#[test]
fn the_relay_never_links_a_decryptor() {
    let lock =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock")).unwrap();
    let lock: toml::Table = lock.parse().unwrap();
    let tree = tree_of(&lock, "brain-relay");
    assert!(tree.contains("brain-log") && tree.contains("worker"));
    for banned in [
        "chacha20poly1305",
        "chacha20",
        "aes-gcm",
        "aes",
        "x25519-dalek",
        "hkdf",
        "brain-sync",
    ] {
        assert!(!tree.contains(banned), "{banned} is in the relay's tree");
    }
}

#[test]
fn a_rate_limit_key_is_a_network_not_an_address() {
    assert_eq!(brain_relay::limit_key("203.0.113.9"), "203.0.113.9");
    assert_eq!(brain_relay::limit_key("::ffff:203.0.113.9"), "203.0.113.9");
    assert_eq!(
        brain_relay::limit_key("2001:db8:1:2:aaaa:bbbb:cccc:dddd"),
        brain_relay::limit_key("2001:db8:1:2::1")
    );
    assert_ne!(
        brain_relay::limit_key("2001:db8:1:2::1"),
        brain_relay::limit_key("2001:db8:1:3::1")
    );
}
