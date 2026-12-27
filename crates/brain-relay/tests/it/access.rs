//! Who is answered: a signed request by a listed key, once.

use brain_relay::{Route, What, handle};
use brain_wire::{AccessState, Code, Listed, Method, Right, SIGNATURE_HEADER, Wire};

use crate::support::{FOLDER, Log, NOW, ORG, body, listed, public, status};

fn ask(log: &Log, n: u8) -> u16 {
    status(&log.call(n, What::GetAccess, Method::Get, "/access", Vec::new()))
}

#[test]
fn an_admin_reads_the_access_list_as_it_stands() {
    let log = Log::new(FOLDER);
    let mut keys = vec![listed(1, Right::Admin), listed(2, Right::Read)];
    log.seed(&keys);
    let then = log.call(1, What::GetAccess, Method::Get, "/access", Vec::new());
    keys.sort_by_key(|listed| listed.key);
    let state = AccessState {
        version: 1,
        epoch: 1,
        keys,
    };
    assert_eq!(AccessState::from_bytes(&body(then)).unwrap(), state);
}

#[test]
fn the_access_list_is_read_by_an_admin_alone() {
    let log = Log::new(FOLDER);
    log.seed(&[
        listed(1, Right::Admin),
        listed(2, Right::Write),
        listed(3, Right::Read),
    ]);
    for n in [2, 3, 9] {
        let then = log.call(n, What::GetAccess, Method::Get, "/access", Vec::new());
        assert_eq!(status(&then), 403);
        assert_eq!(Code::from_bytes(&body(then)).unwrap(), Code::Unlisted);
    }
    assert_eq!(log.count("nonces"), 0);
}

#[test]
fn every_route_refuses_the_unsigned_and_the_unlisted() {
    let log = Log::new(ORG);
    log.seed(&[listed(1, Right::Admin)]);
    for (what, method, tail) in [
        (What::PostEntries, Method::Post, "/entries"),
        (What::GetEntries, Method::Get, "/entries?after=0"),
        (What::GetAccess, Method::Get, "/access"),
        (What::PostBlobs, Method::Post, "/b"),
        (What::GetBlobs, Method::Post, "/b/get"),
        (What::PostRemoved, Method::Post, "/removed"),
        (What::GetRemoved, Method::Get, "/removed"),
        (What::Socket, Method::Get, "/socket"),
        (What::GetJoinList, Method::Get, "/join"),
        (What::PostJoin, Method::Post, "/join"),
        (What::PostRecovery, Method::Post, "/recovery"),
        (What::GetRecovery, Method::Get, "/recovery"),
        (What::GetJoin(1), Method::Get, "/join/1"),
        (What::PostChallenge(1), Method::Post, "/join/1/challenge"),
        (What::PostReveal(1), Method::Post, "/join/1/reveal"),
        (What::PostWelcome(1), Method::Post, "/join/1/welcome"),
        (What::PostDone(1), Method::Post, "/join/1/done"),
        (What::PostRefuse(1), Method::Post, "/join/1/refuse"),
        (What::HoldJoin(1), Method::Post, "/join/1/hold"),
    ] {
        let mut req = log.request(9, method, tail, Vec::new());
        let then = log.serve(what, &req).unwrap();
        assert_eq!(status(&then), 403, "{tail}");
        assert_eq!(Code::from_bytes(&body(then)).unwrap(), Code::Unlisted);
        req.headers.retain(|(name, _)| name != SIGNATURE_HEADER);
        assert_eq!(status(&log.serve(what, &req).unwrap()), 401, "{tail}");
    }
    assert_eq!(log.count("nonces"), 0);
}

#[test]
fn joining_and_recovery_are_refused_to_an_admin_until_they_are_written() {
    let log = Log::new(ORG);
    log.seed(&[listed(1, Right::Admin)]);
    for (what, method, tail) in [
        (What::PostJoin, Method::Post, "/join"),
        (What::GetJoinList, Method::Get, "/join"),
        (What::PostRecovery, Method::Post, "/recovery"),
        (What::GetRecovery, Method::Get, "/recovery"),
        (What::GetJoin(1), Method::Get, "/join/1"),
        (What::PostChallenge(1), Method::Post, "/join/1/challenge"),
        (What::PostReveal(1), Method::Post, "/join/1/reveal"),
        (What::PostWelcome(1), Method::Post, "/join/1/welcome"),
        (What::PostDone(1), Method::Post, "/join/1/done"),
        (What::PostRefuse(1), Method::Post, "/join/1/refuse"),
        (What::HoldJoin(1), Method::Post, "/join/1/hold"),
    ] {
        let then = log.call(1, what, method, tail, Vec::new());
        assert_eq!(status(&then), 403, "{tail}");
    }
}

#[test]
fn a_refused_request_leaves_no_table() {
    let log = Log::new(FOLDER);
    assert_eq!(ask(&log, 1), 403);
    let mut unsigned = log.request(1, Method::Get, "/access", Vec::new());
    unsigned.headers.clear();
    assert_eq!(status(&log.serve(What::GetAccess, &unsigned).unwrap()), 401);
    let key = public(1);
    let admin = log.atomically(|db| brain_relay::is_admin(db, NOW, &key));
    assert!(!admin.unwrap());
    assert_eq!(log.count("sqlite_master"), 0);
}

#[test]
fn a_signature_for_another_path_or_time_is_refused() {
    let mut log = Log::new(FOLDER);
    log.seed(&[listed(1, Right::Admin)]);
    let mut moved = log.request(1, Method::Get, "/access?", Vec::new());
    moved.path.pop();
    let mut other = log.request(1, Method::Get, "/access", Vec::new());
    other.headers = log.request(2, Method::Get, "/b", Vec::new()).headers;
    log.now = NOW + 61_000;
    let late = log.request(1, Method::Get, "/access", Vec::new());
    log.now = NOW;
    for (req, code) in [(moved, Code::Bad), (other, Code::Bad), (late, Code::Clock)] {
        let then = log.serve(What::GetAccess, &req).unwrap();
        assert_eq!(status(&then), 401);
        assert_eq!(Code::from_bytes(&body(then)).unwrap(), code);
    }
}

#[test]
fn a_request_is_judged_only_as_what_its_path_names() {
    let log = Log::new(FOLDER);
    log.seed(&[listed(1, Right::Admin)]);
    let req = log.request(1, Method::Get, "/access", Vec::new());
    assert_eq!(status(&log.serve(What::GetRecovery, &req).unwrap()), 404);
    let named = brain_relay::route(&req).unwrap();
    let elsewhere = brain_wire::Id([8; 16]);
    for (route, code) in [
        (
            Route {
                org: elsewhere,
                ..named
            },
            404,
        ),
        (
            Route {
                log: elsewhere,
                ..named
            },
            404,
        ),
        (named, 200),
    ] {
        let then = log.atomically(|db| handle(db, NOW, &route, &req, true));
        assert_eq!(status(&then.unwrap()), code, "{route:?}");
    }
}

#[test]
fn an_object_answers_only_for_the_log_it_holds() {
    let mut log = Log::new(FOLDER);
    log.make(1, &[]);
    let before = log.rows();
    log.id = ORG;
    assert_eq!(ask(&log, 1), 404);
    let first = log.entries(1, 1, 1);
    let list = brain_wire::AccessWrite {
        replaces: 1,
        epoch: 1,
        keys: vec![listed(1, Right::Admin)],
    };
    assert_eq!(log.commit(1, first, Some(list)), 404);
    assert_eq!(log.rows(), before);
    log.id = FOLDER;
    assert_eq!(ask(&log, 1), 200);
    let other = [brain_wire::Id([8; 16]).hex()];
    log.conn.execute("UPDATE log SET org = ?1", other).unwrap();
    assert_eq!(ask(&log, 1), 404);
}

#[test]
fn an_unsigned_request_does_not_bring_an_older_object_up_to_date() {
    let log = Log::new(FOLDER);
    log.seed(&[listed(1, Right::Admin)]);
    log.conn.execute("DROP TABLE joins", []).unwrap();
    let before = log.count("sqlite_master");
    let mut unsigned = log.request(1, Method::Get, "/access", Vec::new());
    unsigned.headers.clear();
    assert_eq!(status(&log.serve(What::GetAccess, &unsigned).unwrap()), 401);
    assert_eq!(log.count("sqlite_master"), before);
}

#[test]
fn a_recover_or_removed_key_is_no_admin() {
    let log = Log::new(FOLDER);
    let removed = Right::Removed {
        until_seq: 0,
        hash: [0; 32],
    };
    log.seed(&[listed(2, Right::Recover), listed(3, removed)]);
    assert_eq!((ask(&log, 2), ask(&log, 3)), (403, 403));
}

#[test]
fn a_log_that_was_never_made_answers_no_one() {
    assert_eq!(ask(&Log::new(FOLDER), 1), 403);
}

#[test]
fn an_expired_key_is_refused_at_once() {
    let mut log = Log::new(FOLDER);
    log.seed(&[Listed {
        not_after: Some(NOW + 10),
        ..listed(1, Right::Admin)
    }]);
    assert_eq!(ask(&log, 1), 200);
    log.now = NOW + 10;
    assert_eq!(ask(&log, 1), 403);
    let key = public(1);
    let admin = log.atomically(|db| brain_relay::is_admin(db, NOW + 10, &key));
    assert!(!admin.unwrap());
}

#[test]
fn a_replayed_nonce_is_refused_and_old_ones_are_cleared() {
    let mut log = Log::new(FOLDER);
    log.seed(&[listed(1, Right::Admin)]);
    let req = log.request(1, Method::Get, "/access", Vec::new());
    assert_eq!(status(&log.serve(What::GetAccess, &req).unwrap()), 200);
    assert_eq!(status(&log.serve(What::GetAccess, &req).unwrap()), 401);
    assert_eq!(ask(&log, 1), 200);
    assert_eq!(log.count("nonces"), 2);
    // Signed a window ahead, it is still remembered twice the window later.
    log.now = NOW + 60_000;
    let ahead = log.request(1, Method::Get, "/access", Vec::new());
    log.now = NOW;
    assert_eq!(status(&log.serve(What::GetAccess, &ahead).unwrap()), 200);
    log.now = NOW + 120_000;
    let again = log.serve(What::GetAccess, &ahead).unwrap();
    assert_eq!(status(&again), 401);
    // For the nonce: its time is still taken.
    assert_eq!(Code::from_bytes(&body(again)).unwrap(), Code::Bad);
    // Past that, it is cleared.
    log.now = NOW + 120_001;
    assert_eq!(ask(&log, 1), 200);
    assert_eq!(log.count("nonces"), 1);
}

#[test]
fn only_an_admin_is_asked_to_start_a_log() {
    let log = Log::new(FOLDER);
    let is_admin = |n: u8| {
        let key = public(n);
        log.atomically(|db| brain_relay::is_admin(db, NOW, &key))
            .unwrap()
    };
    assert!(!is_admin(1));
    log.seed(&[listed(1, Right::Admin), listed(2, Right::Write)]);
    assert!(is_admin(1));
    assert!(!is_admin(2));
}
