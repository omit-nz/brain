//! `/recovery`: a team won back with the kit alone, 72 hours after everyone was told.

use brain_relay::What;
use brain_relay::recovery::DELAY_MS;
use brain_wire::{Listed, Method, Owners, RecoveryAct, RecoveryState, Right, Wire};

use crate::cuts::Team;
use crate::owners::{owners, posts};
use crate::support::{Log, NOW, body, listed, public, status, write};

const OWNER: u8 = 1;
const MEMBER: u8 = 2;
const KIT: u8 = 3;
/// The computer a restore is made on, which no log lists yet.
const FRESH: u8 = 7;

fn starts(log: &Log, n: u8) -> u16 {
    let act = RecoveryAct::Started.to_bytes();
    status(&log.call(n, What::PostRecovery, Method::Post, "/recovery", act))
}

fn asks(log: &Log, n: u8) -> brain_relay::Then {
    log.call(n, What::GetRecovery, Method::Get, "/recovery", Vec::new())
}

fn waits(log: &Log, n: u8) -> RecoveryState {
    RecoveryState::from_bytes(&body(asks(log, n))).unwrap()
}

fn right(log: &Log, n: u8) -> Option<Right> {
    let listed: Vec<Listed> = log
        .atomically(|db| {
            let sql = "SELECT rights FROM access WHERE key = ?";
            let args = [brain_relay::sql::Value::Blob(public(n).to_vec())];
            let rows = db.exec(sql, &args)?;
            Ok(rows
                .iter()
                .map(|row| match &row[0] {
                    brain_relay::sql::Value::Blob(bytes) => Listed {
                        key: public(n),
                        right: Right::from_bytes(bytes).unwrap(),
                        not_after: None,
                    },
                    _ => panic!("a right is bytes"),
                })
                .collect())
        })
        .unwrap();
    listed.first().map(|l| l.right)
}

/// What the kit posts alone at the team's own time.
fn release(all: &Team, number: u64, admins: &[u8], recovery: u8) -> u16 {
    let body = Owners {
        at_ms: all.team.now,
        ..owners(number, admins, recovery)
    };
    posts(&all.team, KIT, KIT, body)
}

#[test]
fn a_recovery_starts_on_the_team_log_only() {
    let all = Team::new();
    assert_eq!(starts(&all.folder, KIT), 403);
    assert_eq!(status(&asks(&all.folder, OWNER)), 403);
    // The kit alone starts one.
    for n in [OWNER, MEMBER, 9] {
        assert_eq!(starts(&all.team, n), 403);
    }
    assert_eq!(waits(&all.team, MEMBER).release_ms, None);
    assert_eq!(starts(&all.team, KIT), 200);
    let junk = all
        .team
        .call(KIT, What::PostRecovery, Method::Post, "/recovery", vec![9]);
    assert_eq!(status(&junk), 400);
}

#[test]
fn everyone_listed_reads_that_a_recovery_waits() {
    let mut all = Team::new();
    assert_eq!(starts(&all.team, KIT), 200);
    all.team.now += 1000;
    // Started again it does not start over, or a wait could be drawn out or cut.
    assert_eq!(starts(&all.team, KIT), 200);
    for n in [OWNER, MEMBER, KIT] {
        let state = waits(&all.team, n);
        assert_eq!((state.release_ms, state.number), (Some(NOW + DELAY_MS), 0));
    }
    assert_eq!(status(&asks(&all.team, 9)), 403);
}

#[test]
fn release_before_72_hours_is_refused() {
    let mut all = Team::new();
    // Nor is one never started.
    assert_eq!(release(&all, 1, &[FRESH], KIT), 403);
    assert_eq!(starts(&all.team, KIT), 200);
    all.team.now += DELAY_MS - 1;
    assert_eq!(release(&all, 1, &[FRESH], KIT), 403);
    assert_eq!(right(&all.team, FRESH), None);
    all.team.now += 1;
    assert_eq!(release(&all, 1, &[FRESH], KIT), 200);
}

#[test]
fn a_released_kit_posts_owners_once() {
    let mut all = Team::new();
    assert_eq!(starts(&all.team, KIT), 200);
    all.team.now += DELAY_MS;
    all.folder.now = all.team.now;
    // It names a computer at least, and leaves the kit as it is.
    assert_eq!(release(&all, 1, &[], KIT), 400);
    assert_eq!(release(&all, 1, &[FRESH], 8), 403);
    assert_eq!(release(&all, 1, &[FRESH, OWNER], KIT), 200);
    assert_eq!(right(&all.team, FRESH), Some(Right::Admin));
    assert_eq!(right(&all.team, OWNER), Some(Right::Admin));
    assert_eq!(right(&all.team, KIT), Some(Right::Recover));
    all.deliver();
    assert_eq!(right(&all.folder, FRESH), Some(Right::Admin));
    let state = waits(&all.team, FRESH);
    assert_eq!((state.release_ms, state.number), (None, 1));
    // Another takes another start and another wait.
    assert_eq!(release(&all, 2, &[FRESH], KIT), 403);
    // The kit turned into no writer.
    let entries = all.team.entries(KIT, 1, 1);
    assert_eq!(all.team.commit(KIT, entries, None), 403);
}

#[test]
fn replacing_the_kit_ends_a_waiting_recovery() {
    let mut all = Team::new();
    assert_eq!(starts(&all.team, KIT), 200);
    // An owner's change that leaves the kit leaves the recovery too.
    assert_eq!(posts(&all.team, OWNER, KIT, owners(1, &[OWNER], KIT)), 200);
    assert!(waits(&all.team, OWNER).release_ms.is_some());
    assert_eq!(posts(&all.team, OWNER, KIT, owners(2, &[OWNER], 8)), 200);
    assert_eq!(waits(&all.team, OWNER).release_ms, None);
    all.team.now += DELAY_MS;
    assert_eq!(release(&all, 3, &[FRESH], KIT), 403);
    // The new one waits as long from a start of its own.
    let alone = |all: &Team| {
        let body = Owners {
            at_ms: all.team.now,
            ..owners(3, &[FRESH], 8)
        };
        posts(&all.team, 8, 8, body)
    };
    assert_eq!(starts(&all.team, 8), 200);
    assert_eq!(alone(&all), 403);
    all.team.now += DELAY_MS;
    assert_eq!(alone(&all), 200);
}

#[test]
fn a_commit_does_not_end_a_waiting_recovery() {
    let all = Team::new();
    assert_eq!(starts(&all.team, KIT), 200);
    let keys = [listed(OWNER, Right::Admin), listed(8, Right::Recover)];
    let access = write(1, 1, &keys);
    assert_eq!(all.team.commit(OWNER, Vec::new(), Some(access)), 200);
    assert!(waits(&all.team, OWNER).release_ms.is_some());
    assert_eq!(right(&all.team, KIT), Some(Right::Recover));
}
