//! The message store of joining: who may write which step, in what order, and for how long.

use brain_relay::What;
use brain_relay::join::{MESSAGE_CAP, MOST_OPEN};
use brain_wire::{
    Code, JoinChallenge, JoinDone, JoinOpened, JoinRequest, JoinReveal, JoinState, JoinWelcome,
    Joins, Method, Right, Wire,
};

use crate::support::{FOLDER, Log, ORG, body, listed, public, status};

const ADMIN: u8 = 1;
const MEMBER: u8 = 2;
const JOINER: u8 = 7;
const STRANGER: u8 = 8;
const OTHER_ADMIN: u8 = 3;
const MINUTE: u64 = 60_000;

fn team() -> Log {
    let log = Log::new(ORG);
    log.seed(&[
        listed(ADMIN, Right::Admin),
        listed(MEMBER, Right::Write),
        listed(OTHER_ADMIN, Right::Admin),
    ]);
    log
}

fn request() -> Vec<u8> {
    JoinRequest {
        commitment: [3; 32],
        reply: vec![4; 1216],
    }
    .to_bytes()
}

/// A sealed message that makes its body `len` bytes: a u32 length, then the bytes.
fn sealed(len: usize) -> Vec<u8> {
    JoinReveal {
        sealed: vec![5; len - 4],
    }
    .to_bytes()
}

fn post(log: &Log, key: u8, what: What, tail: &str, body: Vec<u8>) -> u16 {
    status(&log.call(key, what, Method::Post, tail, body))
}

fn open(log: &Log, key: u8) -> u64 {
    let then = log.call(key, What::PostJoin, Method::Post, "/join", request());
    assert_eq!(status(&then), 200);
    JoinOpened::from_bytes(&body(then)).unwrap().n
}

fn poll(log: &Log, key: u8, n: u64) -> Result<JoinState, u16> {
    let tail = format!("/join/{n}");
    let then = log.call(key, What::GetJoin(n), Method::Get, &tail, Vec::new());
    match status(&then) {
        200 => Ok(JoinState::from_bytes(&body(then)).unwrap()),
        other => Err(other),
    }
}

fn list(log: &Log) -> Vec<JoinState> {
    let then = log.call(ADMIN, What::GetJoinList, Method::Get, "/join", Vec::new());
    assert_eq!(status(&then), 200);
    Joins::from_bytes(&body(then)).unwrap().open
}

fn challenge(log: &Log, key: u8, n: u64) -> u16 {
    let body = JoinChallenge {
        sealed: vec![6; 40],
    }
    .to_bytes();
    post(
        log,
        key,
        What::PostChallenge(n),
        &format!("/join/{n}/challenge"),
        body,
    )
}

fn reveal(log: &Log, key: u8, n: u64) -> u16 {
    let body = JoinReveal {
        sealed: vec![7; 40],
    }
    .to_bytes();
    post(
        log,
        key,
        What::PostReveal(n),
        &format!("/join/{n}/reveal"),
        body,
    )
}

fn welcome(log: &Log, key: u8, n: u64) -> u16 {
    let body = JoinWelcome {
        sealed: vec![8; 40],
    }
    .to_bytes();
    post(
        log,
        key,
        What::PostWelcome(n),
        &format!("/join/{n}/welcome"),
        body,
    )
}

fn done(log: &Log, key: u8, n: u64) -> u16 {
    let body = JoinDone { proof: vec![9; 40] }.to_bytes();
    post(
        log,
        key,
        What::PostDone(n),
        &format!("/join/{n}/done"),
        body,
    )
}

fn refuse(log: &Log, key: u8, n: u64) -> u16 {
    post(
        log,
        key,
        What::PostRefuse(n),
        &format!("/join/{n}/refuse"),
        Vec::new(),
    )
}

fn hold(log: &Log, key: u8, n: u64) -> u16 {
    post(
        log,
        key,
        What::HoldJoin(n),
        &format!("/join/{n}/hold"),
        Vec::new(),
    )
}

#[test]
fn a_join_passes_through_every_step_and_the_relay_keeps_each_message() {
    let log = team();
    let n = open(&log, JOINER);
    let state = poll(&log, JOINER, n).unwrap();
    assert_eq!((state.n, state.key), (n, public(JOINER)));
    assert_eq!(state.request.to_bytes(), request());
    assert_eq!(state.expires_ms, log.now + 30 * MINUTE);
    assert!(state.challenged.is_none() && !state.refused);

    assert_eq!(challenge(&log, ADMIN, n), 200);
    let challenged = poll(&log, JOINER, n).unwrap();
    let by = challenged.challenged.unwrap();
    assert_eq!((by.by, by.at_ms), (public(ADMIN), log.now));
    assert_eq!(by.challenge.sealed, vec![6; 40]);
    assert_eq!(challenged.expires_ms, log.now + 10 * MINUTE);

    assert_eq!(reveal(&log, JOINER, n), 200);
    assert_eq!(welcome(&log, ADMIN, n), 200);
    assert_eq!(done(&log, JOINER, n), 200);
    let [state] = list(&log).try_into().unwrap();
    assert_eq!(state.reveal.unwrap().sealed, vec![7; 40]);
    assert_eq!(state.welcome.unwrap().sealed, vec![8; 40]);
    assert_eq!(state.done.unwrap().proof, vec![9; 40]);
}

#[test]
fn a_step_out_of_order_or_twice_is_refused() {
    let log = team();
    let n = open(&log, JOINER);
    assert_eq!(reveal(&log, JOINER, n), 409);
    assert_eq!(welcome(&log, ADMIN, n), 409);
    assert_eq!(done(&log, JOINER, n), 409);
    assert_eq!(hold(&log, ADMIN, n), 409);
    assert_eq!(challenge(&log, ADMIN, n), 200);
    assert_eq!(challenge(&log, ADMIN, n), 409);
    assert_eq!(welcome(&log, ADMIN, n), 409);
    assert_eq!(reveal(&log, JOINER, n), 200);
    assert_eq!(reveal(&log, JOINER, n), 409);
    assert_eq!(done(&log, JOINER, n), 409);
    assert_eq!(welcome(&log, ADMIN, n), 200);
    assert_eq!(welcome(&log, ADMIN, n), 409);
    assert_eq!(done(&log, JOINER, n), 200);
    assert_eq!(done(&log, JOINER, n), 409);
}

#[test]
fn another_ticket_holder_reads_no_join_request() {
    let log = team();
    let n = open(&log, JOINER);
    challenge(&log, ADMIN, n);
    for key in [STRANGER, MEMBER, ADMIN] {
        assert_eq!(poll(&log, key, n), Err(403));
        assert_eq!(reveal(&log, key, n), 403);
        assert_eq!(done(&log, key, n), 403);
    }
    // A number that was never given reads the same as another's.
    assert_eq!(poll(&log, STRANGER, n + 1), Err(403));
    for key in [JOINER, MEMBER, STRANGER] {
        let then = log.call(key, What::GetJoinList, Method::Get, "/join", Vec::new());
        assert_eq!(status(&then), 403);
        assert_eq!(Code::from_bytes(&body(then)).unwrap(), Code::Unlisted);
        assert_eq!(challenge(&log, key, n), 403);
        assert_eq!(welcome(&log, key, n), 403);
        assert_eq!(refuse(&log, key, n), 403);
        assert_eq!(hold(&log, key, n), 403);
    }
}

#[test]
fn the_sixth_open_request_is_refused() {
    let mut log = team();
    for key in 0..MOST_OPEN as u8 {
        open(&log, 10 + key);
    }
    let then = log.call(JOINER, What::PostJoin, Method::Post, "/join", request());
    assert_eq!(status(&then), 429);
    assert_eq!(log.count("joins"), MOST_OPEN as i64);
    // One that was refused, and then ones that ran out, free their places.
    assert_eq!(refuse(&log, ADMIN, 1), 200);
    open(&log, JOINER);
    log.now += 30 * MINUTE;
    open(&log, STRANGER);
}

#[test]
fn a_request_that_ran_out_takes_nothing_more() {
    let mut log = team();
    let n = open(&log, JOINER);
    log.now += 30 * MINUTE;
    assert_eq!(poll(&log, JOINER, n), Err(410));
    assert_eq!(challenge(&log, ADMIN, n), 410);
    assert!(list(&log).is_empty());

    let n = open(&log, JOINER);
    assert_eq!(challenge(&log, ADMIN, n), 200);
    log.now += 10 * MINUTE;
    assert_eq!(reveal(&log, JOINER, n), 410);
    assert_eq!(welcome(&log, ADMIN, n), 410);
    assert_eq!(done(&log, JOINER, n), 410);
    assert_eq!(hold(&log, ADMIN, n), 410);
}

#[test]
fn a_finished_request_stays_listed_for_the_approver_and_is_pruned_a_day_on() {
    let mut log = team();
    let n = open(&log, JOINER);
    challenge(&log, ADMIN, n);
    reveal(&log, JOINER, n);
    welcome(&log, ADMIN, n);
    done(&log, JOINER, n);
    log.now += 11 * MINUTE;
    assert_eq!(list(&log).len(), 1);
    log.now += 24 * 60 * MINUTE;
    let next = open(&log, STRANGER);
    assert_eq!(next, n + 1, "a number is not given twice");
    assert_eq!(log.count("joins"), 1);
}

#[test]
fn a_finished_request_is_read_by_its_joiner_alone_past_its_end() {
    let mut log = team();
    let n = revealed(&log);
    welcome(&log, ADMIN, n);
    done(&log, JOINER, n);
    log.now += 11 * MINUTE;
    let state = poll(&log, JOINER, n).unwrap();
    assert_eq!(state.done.unwrap().proof, vec![9; 40]);
    for key in [STRANGER, MEMBER, ADMIN] {
        assert_eq!(poll(&log, key, n), Err(403));
    }
    // Only the read is left to it.
    assert_eq!(done(&log, JOINER, n), 410);
}

#[test]
fn a_held_request_stays_open_for_a_day() {
    let mut log = team();
    let n = open(&log, JOINER);
    challenge(&log, ADMIN, n);
    reveal(&log, JOINER, n);
    assert_eq!(hold(&log, ADMIN, n), 200);
    log.now += 23 * 60 * MINUTE;
    assert_eq!(
        poll(&log, JOINER, n).unwrap().expires_ms,
        log.now + 60 * MINUTE
    );
    assert_eq!(hold(&log, ADMIN, n), 200);
    assert_eq!(welcome(&log, ADMIN, n), 200);
    // Only the wait for a second owner is held: a welcomed request is past it.
    assert_eq!(hold(&log, ADMIN, n), 409);
}

#[test]
fn a_refused_request_says_so_to_its_joiner_and_takes_nothing_more() {
    let log = team();
    let n = open(&log, JOINER);
    challenge(&log, ADMIN, n);
    assert_eq!(refuse(&log, ADMIN, n), 200);
    assert!(poll(&log, JOINER, n).unwrap().refused);
    assert_eq!(reveal(&log, JOINER, n), 410);
    assert_eq!(welcome(&log, ADMIN, n), 410);
    assert!(list(&log).is_empty());
    assert_eq!(refuse(&log, ADMIN, n + 1), 404);
}

#[test]
fn a_reveal_and_a_challenge_fit_the_message_cap_and_one_byte_more_does_not() {
    let log = team();
    let n = open(&log, JOINER);
    let tail = format!("/join/{n}/challenge");
    let over = post(
        &log,
        ADMIN,
        What::PostChallenge(n),
        &tail,
        sealed(MESSAGE_CAP + 1),
    );
    assert_eq!(over, 413);
    let fits = post(
        &log,
        ADMIN,
        What::PostChallenge(n),
        &tail,
        sealed(MESSAGE_CAP),
    );
    assert_eq!(fits, 200);
    let tail = format!("/join/{n}/reveal");
    let fits = post(
        &log,
        JOINER,
        What::PostReveal(n),
        &tail,
        sealed(MESSAGE_CAP),
    );
    assert_eq!(fits, 200);
}

#[test]
fn a_message_of_the_wrong_shape_is_refused_and_writes_nothing() {
    let log = team();
    let short = JoinRequest {
        commitment: [3; 32],
        reply: vec![4; 1215],
    };
    for body in [Vec::new(), vec![1, 2, 3], short.to_bytes()] {
        assert_eq!(post(&log, JOINER, What::PostJoin, "/join", body), 400);
    }
    assert_eq!(log.count("joins"), 0);
    assert_eq!(log.count("nonces"), 0);
}

#[test]
fn a_join_on_a_log_with_no_team_leaves_no_table() {
    let log = Log::new(ORG);
    let then = log.call(JOINER, What::PostJoin, Method::Post, "/join", request());
    assert_eq!(status(&then), 403);
    assert_eq!(log.count("sqlite_master"), 0);
}

/// A partner joins on its folder log with Task 17; until then only the team log takes a join.
#[test]
fn a_folder_log_takes_no_join() {
    let log = Log::new(FOLDER);
    log.seed(&[listed(ADMIN, Right::Admin)]);
    let then = log.call(JOINER, What::PostJoin, Method::Post, "/join", request());
    assert_eq!(status(&then), 404);
}

#[test]
fn a_join_request_sent_twice_is_taken_once() {
    let log = team();
    let req = log.request(JOINER, Method::Post, "/join", request());
    assert_eq!(status(&log.serve(What::PostJoin, &req).unwrap()), 200);
    assert_eq!(status(&log.serve(What::PostJoin, &req).unwrap()), 401);
    assert_eq!(log.count("joins"), 1);
}

/// A request that the joiner has revealed to, ready for a welcome or a hold.
fn revealed(log: &Log) -> u64 {
    let n = open(log, JOINER);
    assert_eq!(challenge(log, ADMIN, n), 200);
    assert_eq!(reveal(log, JOINER, n), 200);
    n
}

#[test]
fn only_the_admin_that_challenged_welcomes_or_holds() {
    let log = team();
    let n = revealed(&log);
    assert_eq!(welcome(&log, OTHER_ADMIN, n), 403);
    assert_eq!(hold(&log, OTHER_ADMIN, n), 403);
    assert_eq!(welcome(&log, ADMIN, n), 200);
    // Any Admin may still end a request.
    assert_eq!(refuse(&log, OTHER_ADMIN, n), 200);
}

#[test]
fn a_late_welcome_leaves_the_joiner_time_to_say_done() {
    let mut log = team();
    let n = revealed(&log);
    log.now += 9 * MINUTE;
    assert_eq!(welcome(&log, ADMIN, n), 200);
    log.now += 9 * MINUTE;
    assert_eq!(done(&log, JOINER, n), 200);

    let n = revealed(&log);
    assert_eq!(hold(&log, ADMIN, n), 200);
    log.now += 24 * 60 * MINUTE - 1;
    assert_eq!(welcome(&log, ADMIN, n), 200);
    log.now += 9 * MINUTE;
    assert_eq!(done(&log, JOINER, n), 200);
}

#[test]
fn holding_again_does_not_keep_a_request_for_ever() {
    let mut log = team();
    let n = open(&log, JOINER);
    challenge(&log, ADMIN, n);
    assert_eq!(hold(&log, ADMIN, n), 409, "nothing is revealed yet");
    reveal(&log, JOINER, n);
    let ends = log.now + 24 * 60 * MINUTE;
    assert_eq!(hold(&log, ADMIN, n), 200);
    log.now += 23 * 60 * MINUTE;
    assert_eq!(hold(&log, ADMIN, n), 200);
    assert_eq!(poll(&log, JOINER, n).unwrap().expires_ms, ends);
}

#[test]
fn a_finished_or_ended_request_cannot_be_refused() {
    let mut log = team();
    let n = revealed(&log);
    welcome(&log, ADMIN, n);
    done(&log, JOINER, n);
    assert_eq!(refuse(&log, ADMIN, n), 409);
    assert_eq!(list(&log).len(), 1);

    let n = open(&log, STRANGER);
    log.now += 30 * MINUTE;
    assert_eq!(refuse(&log, ADMIN, n), 410);
}

#[test]
fn a_refused_request_reads_as_refused_after_its_time_and_is_not_listed() {
    let mut log = team();
    let n = open(&log, JOINER);
    refuse(&log, ADMIN, n);
    open(&log, STRANGER);
    log.now += 31 * MINUTE;
    assert!(poll(&log, JOINER, n).unwrap().refused);
    assert!(list(&log).is_empty(), "nor is one that ran out");
}

#[test]
fn a_listed_key_opens_no_join_and_a_read_takes_no_body() {
    let log = team();
    for key in [ADMIN, MEMBER] {
        assert_eq!(post(&log, key, What::PostJoin, "/join", request()), 403);
    }
    let then = log.call(ADMIN, What::GetJoinList, Method::Get, "/join", vec![1]);
    assert_eq!(status(&then), 400);
    let n = open(&log, JOINER);
    let then = log.call(
        JOINER,
        What::GetJoin(n),
        Method::Get,
        &format!("/join/{n}"),
        vec![1],
    );
    assert_eq!(status(&then), 400);
}

#[test]
fn an_unsigned_or_old_join_step_is_refused() {
    let mut log = team();
    let n = open(&log, JOINER);
    for (what, method, tail) in [
        (What::PostJoin, Method::Post, "/join".to_owned()),
        (What::GetJoin(n), Method::Get, format!("/join/{n}")),
        (
            What::PostReveal(n),
            Method::Post,
            format!("/join/{n}/reveal"),
        ),
        (What::PostDone(n), Method::Post, format!("/join/{n}/done")),
    ] {
        let mut unsigned = log.request(JOINER, method, &tail, request());
        unsigned.headers.clear();
        assert_eq!(status(&log.serve(what, &unsigned).unwrap()), 401, "{tail}");
        let old = log.request(JOINER, method, &tail, request());
        log.now += 2 * MINUTE;
        assert_eq!(status(&log.serve(what, &old).unwrap()), 401, "{tail}");
    }
}

#[test]
fn an_admin_whose_time_has_ended_moves_no_join() {
    let log = Log::new(ORG);
    let mut ended = listed(ADMIN, Right::Admin);
    ended.not_after = Some(log.now);
    log.seed(&[ended, listed(OTHER_ADMIN, Right::Admin)]);
    let n = open(&log, JOINER);
    assert_eq!(challenge(&log, ADMIN, n), 403);
    assert_eq!(refuse(&log, ADMIN, n), 403);
}

#[test]
fn a_step_sent_twice_is_taken_once() {
    let log = team();
    let n = open(&log, JOINER);
    let body = JoinChallenge {
        sealed: vec![6; 40],
    }
    .to_bytes();
    let tail = format!("/join/{n}/challenge");
    let req = log.request(ADMIN, Method::Post, &tail, body);
    assert_eq!(
        status(&log.serve(What::PostChallenge(n), &req).unwrap()),
        200
    );
    assert_eq!(
        status(&log.serve(What::PostChallenge(n), &req).unwrap()),
        401
    );
}

#[test]
fn a_finished_request_takes_no_place_among_the_open_ones() {
    let log = team();
    let n = open(&log, JOINER);
    assert_eq!(challenge(&log, ADMIN, n), 200);
    assert_eq!(reveal(&log, JOINER, n), 200);
    assert_eq!(welcome(&log, ADMIN, n), 200);
    assert_eq!(done(&log, JOINER, n), 200);

    for key in 20..20 + u8::try_from(MOST_OPEN).unwrap() {
        open(&log, key);
    }
}

#[test]
fn a_finished_request_a_day_past_its_end_is_not_listed_even_before_it_is_pruned() {
    let mut log = team();
    let n = open(&log, JOINER);
    assert_eq!(challenge(&log, ADMIN, n), 200);
    assert_eq!(reveal(&log, JOINER, n), 200);
    assert_eq!(welcome(&log, ADMIN, n), 200);
    assert_eq!(done(&log, JOINER, n), 200);

    log.now += 2 * 24 * 60 * MINUTE;

    assert!(list(&log).is_empty());
}

#[test]
fn a_number_past_the_largest_a_row_holds_names_no_request() {
    let log = team();
    let n = open(&log, JOINER);
    let largest = (1_u64 << 53) - 1;
    let sql = format!("UPDATE joins SET n = {largest} WHERE n = {n}");
    log.conn.execute(&sql, []).unwrap();
    assert!(poll(&log, JOINER, largest).is_ok());

    assert_eq!(poll(&log, JOINER, largest + 1), Err(403));
}
