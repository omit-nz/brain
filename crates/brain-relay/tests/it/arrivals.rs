//! `GET /arrivals`: when each change of who is listed reached the relay, by the relay's clock.

use brain_relay::What;
use brain_wire::{Arrival, Arrivals, Method, Right, Wire};

use crate::cuts::Team;
use crate::support::{Log, NOW, body, listed, status, write};

const OWNER: u8 = 1;
const MEMBER: u8 = 2;
const KIT: u8 = 3;

fn asks(log: &Log, n: u8, after: u64) -> brain_relay::Then {
    let what = format!("/arrivals?after={after}");
    log.call(n, What::GetArrivals, Method::Get, &what, Vec::new())
}

fn arrivals(log: &Log, n: u8, after: u64) -> Arrivals {
    let then = asks(log, n, after);
    assert_eq!(status(&then), 200);
    Arrivals::from_bytes(&body(then)).unwrap()
}

#[test]
fn an_owner_and_the_kit_are_told_when_each_list_arrived() {
    let mut all = Team::new();
    let first = Arrival {
        first: 1,
        last: 1,
        at_ms: NOW,
    };
    assert_eq!(arrivals(&all.team, OWNER, 0).arrivals, [first]);

    all.team.now = NOW + 5000;
    // Entries with no list change nobody's right, and are not told.
    let entries = all.team.entries(OWNER, 1, 1);
    assert_eq!(all.team.commit(OWNER, entries, None), 200);
    let state: brain_wire::AccessState = {
        let then = all
            .team
            .call(OWNER, What::GetAccess, Method::Get, "/access", Vec::new());
        Wire::from_bytes(&body(then)).unwrap()
    };
    let mut keys = state.keys;
    keys.push(listed(8, Right::Read));
    let entries = all.team.entries(OWNER, 1, 2);
    let list = write(state.version, 1, &keys);
    assert_eq!(all.team.commit(OWNER, entries, Some(list)), 200);
    let second = Arrival {
        first: 3,
        last: 4,
        at_ms: NOW + 5000,
    };
    for n in [OWNER, KIT] {
        let told = arrivals(&all.team, n, 0);
        assert_eq!(told.arrivals, [first, second]);
        assert!(!told.more);
        assert_eq!(arrivals(&all.team, n, 1).arrivals, [second]);
    }
}

#[test]
fn a_member_a_stranger_and_the_kit_on_a_folder_are_not_told_what_arrived() {
    let all = Team::new();
    for n in [MEMBER, 9] {
        assert_eq!(status(&asks(&all.team, n, 0)), 403);
    }
    assert_eq!(arrivals(&all.folder, OWNER, 0).arrivals.len(), 1);
    assert_eq!(status(&asks(&all.folder, KIT, 0)), 403);
}

#[test]
fn many_arrivals_are_told_a_page_at_a_time() {
    let all = Team::new();
    let sql = "WITH RECURSIVE n(i) AS (SELECT 2 UNION ALL SELECT i + 1 FROM n WHERE i < 12000) \
               INSERT INTO arrivals SELECT i, i, 5 FROM n";
    all.team.conn.execute(sql, []).unwrap();
    let (mut after, mut pages, mut seen) = (0, 0, 0);
    loop {
        let told = arrivals(&all.team, OWNER, after);
        assert!(told.arrivals.iter().all(|a| a.first > after));
        seen += told.arrivals.len();
        after = told.arrivals.last().unwrap().last;
        pages += 1;
        if !told.more {
            break;
        }
    }
    assert_eq!((pages, seen), (2, 12000));
}
