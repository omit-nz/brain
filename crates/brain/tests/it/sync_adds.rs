//! What a stolen owner's computer added, as an owner looks through it and takes out what they pick,
//! against the relay's own logic run in process.

use std::sync::atomic::Ordering;

use brain_seal::{FolderOp, Held, Member, Role, TeamOp};
use brain_sync::State;
use brain_sync::adds::{self, Added};
use brain_sync::kit::{Change, change};
use brain_sync::recovery;
use brain_wire::{Id, Listed, Right};

use crate::sync_log::{Computer, ORG, PERSON, World, now_ms};
use crate::sync_recovery::typed;
use crate::sync_team::{
    BEA, Team3, access, add_of, by_hand_of, folder_by_hand_of, party, right_of, share, team, team3,
    teammate,
};

const DAN: [u8; 16] = [11; 16];

/// How long after everything else the stolen computer's own adds reach the relay.
const LATER_MS: i64 = 50_000;

/// A team whose owner's second computer was stolen and then added: another computer of the owner,
/// which added Dan, a new member, and a partner to one folder.
pub(crate) struct Stolen {
    pub(crate) t: Team3,
    /// The owner's, by the stolen one.
    pub(crate) own: Computer,
    /// Dan's, by `own`.
    pub(crate) dan: Computer,
    pub(crate) partner: Computer,
    pub(crate) log: Id,
    _dir: tempfile::TempDir,
}

pub(crate) fn stolen() -> Stolen {
    let t = team3();
    let w = &t.world;
    let (log, dir) = share(&t, &["Bea"]);
    w.relay.ahead_ms.store(LATER_MS, Ordering::SeqCst);
    let (own, dan, partner) = (teammate(w, 10), teammate(w, 11), teammate(w, 12));
    add_of(w, &w.second, PERSON, "owner", &own);
    add_of(w, &own, DAN, "Dan", &dan);
    grants(w, &w.second, log, &partner);
    w.relay.ahead_ms.store(0, Ordering::SeqCst);
    Stolen {
        t,
        own,
        dan,
        partner,
        log,
        _dir: dir,
    }
}

/// Grants `log` to a computer no team holds, as `by`.
fn grants(w: &World, by: &Computer, log: Id, partner: &Computer) {
    let device = partner.device();
    let grant = FolderOp::Grant {
        member: Member {
            device: device.id,
            computer: device.computer,
            identity: device.identity,
            wrap: device.wrap.clone(),
            access: device.access,
            right: Held::Write,
            not_after: None,
        },
    };
    folder_by_hand_of(w, by, log, grant, &[device.wrap], |keys, _| {
        keys.push(Listed {
            key: device.access,
            right: Right::Write,
            not_after: None,
        });
        keys.sort_by_key(|l| l.key);
    });
}

fn shape(found: &[Added]) -> Vec<(Id, usize, bool)> {
    let shape = |a: &Added| (a.device, a.depth, a.folder.is_some());
    found.iter().map(shape).collect()
}

#[test]
fn a_stolen_computer_shows_all_it_added_and_what_that_added_and_when() {
    let from = now_ms();
    let s = stolen();
    let w = &s.t.world;
    let found = adds::added_by(&party(w, &w.first), &[Id(w.second.id)]).unwrap();
    let wanted = [
        (Id(s.own.id), 0, false),
        (Id(s.dan.id), 1, false),
        (Id(s.partner.id), 0, true),
    ];
    assert_eq!(shape(&found), wanted);
    let [own, dan, partner] = &found[..] else {
        panic!("{found:?}");
    };
    assert_eq!(
        (own.name.as_str(), own.person.as_str()),
        ("computer 10", "owner")
    );
    assert!(own.owner && !own.gone && !own.here);
    assert_eq!(
        (dan.name.as_str(), dan.person.as_str()),
        ("computer 11", "Dan")
    );
    assert!(!dan.owner);
    assert_eq!(partner.name, "computer 12");
    assert_eq!(partner.folder, Some((s.log, "plans".into())));
    let later = from + LATER_MS as u64;
    for one in &found {
        let at = one.at_ms.unwrap();
        assert!(at >= later && at <= now_ms() + LATER_MS as u64, "{one:?}");
    }

    // What the first computer added is the rest of the team, and each is shown once.
    let all = adds::added_by(&party(w, &w.first), &[Id(w.first.id), Id(w.second.id)]).unwrap();
    let mut ids: Vec<_> = all.iter().map(|a| a.device).collect();
    ids.sort();
    ids.dedup();
    assert_eq!((ids.len(), all.len()), (7, 7), "{all:?}");
    let bea = all.iter().find(|a| a.device == Id(s.t.bea.id)).unwrap();
    assert!(bea.at_ms.unwrap() < later);
}

#[test]
fn only_what_the_owner_picks_of_what_a_stolen_computer_added_is_taken_out() {
    let s = stolen();
    let w = &s.t.world;
    let kit = typed(w, &w.kit);
    let wanted = Change {
        remove: &[Id(w.second.id), Id(s.dan.id)],
        revoke: &[(s.log, Id(s.partner.id))],
        ..Change::default()
    };
    let epoch = access(w, s.log).epoch;
    let done = change(&party(w, &w.first), &[&kit], &wanted).unwrap();
    assert!(done.waiting.is_empty(), "{done:?}");
    let is_out = |log, computer| matches!(right_of(w, log, computer), Some(Right::Removed { .. }));
    assert!(is_out(ORG, &w.second) && is_out(ORG, &s.dan));
    assert!(is_out(s.log, &s.partner) && is_out(s.log, &w.second));
    assert_eq!(
        access(w, s.log).epoch,
        epoch + 1,
        "one new key for all of it"
    );
    // What was not picked stays, and is an owner's as before.
    assert_eq!(right_of(w, ORG, &s.own), Some(Right::Admin));
    assert_eq!(right_of(w, s.log, &s.own), Some(Right::Admin));
    assert_eq!(right_of(w, s.log, &s.t.bea), Some(Right::Write));

    // What a computer added is still found once it is gone itself, and says so where it is too.
    let found = adds::added_by(&party(w, &w.first), &[Id(w.second.id)]).unwrap();
    let gone: Vec<_> = found.iter().map(|a| (a.device, a.gone)).collect();
    let wanted = [
        (Id(s.own.id), false),
        (Id(s.dan.id), true),
        (Id(s.partner.id), true),
    ];
    assert_eq!(gone, wanted);
}

#[test]
fn an_owners_computer_that_is_not_kept_is_no_admin_anywhere() {
    let s = stolen();
    let w = &s.t.world;
    let kit = typed(w, &w.kit);
    let wanted = Change {
        remove: &[Id(w.second.id), Id(s.own.id)],
        ..Change::default()
    };
    change(&party(w, &w.first), &[&kit], &wanted).unwrap();
    for log in [ORG, s.log] {
        let keys = access(w, log).keys;
        let admins: Vec<_> = keys.iter().filter(|l| l.right == Right::Admin).collect();
        let mine = w.first.access.key.verifying_key().to_bytes();
        assert_eq!(admins.len(), 1);
        assert_eq!(admins[0].key, mine);
    }
}

#[test]
fn a_computer_taken_out_earlier_can_still_be_picked_to_see_what_it_added() {
    let s = stolen();
    let w = &s.t.world;
    let of = || recovery::owners_computers(&party(w, &w.first)).unwrap();
    let ids = |gone| -> Vec<Id> {
        let of = of();
        let of = of.iter().filter(|c| c.gone == gone);
        of.map(|c| c.id).collect()
    };
    assert_eq!(ids(true), []);
    let kit = typed(w, &w.kit);
    let remove = |ids: &[Id]| {
        let wanted = Change {
            remove: ids,
            ..Change::default()
        };
        change(&party(w, &w.first), &[&kit], &wanted).unwrap();
    };
    remove(&[Id(w.second.id)]);
    assert_eq!(ids(true), [Id(w.second.id)]);
    assert!(ids(false).contains(&Id(s.own.id)));
    let gone = of().into_iter().find(|c| c.gone).unwrap();
    assert_eq!((gone.name.as_str(), gone.owner), ("computer 2", true));
    // One that added nothing that is still there is not shown: Dan's added no one.
    remove(&[Id(s.dan.id)]);
    assert_eq!(ids(true), [Id(w.second.id)]);
}

#[test]
fn a_member_who_was_an_owner_can_be_picked_for_what_they_added() {
    let s = stolen();
    let w = &s.t.world;
    let role = |role| TeamOp::Change(brain_seal::Proposable::SetRole { person: BEA, role });
    by_hand_of(w, &w.first, role(Role::Owner), &[]);
    let eve = teammate(w, 13);
    add_of(w, &s.t.bea, [13; 16], "Eve", &eve);
    let kit = typed(w, &w.kit);
    let wanted = Change {
        demote: &[Id(BEA)],
        ..Change::default()
    };
    change(&party(w, &w.first), &[&kit], &wanted).unwrap();
    let of = recovery::owners_computers(&party(w, &w.first)).unwrap();
    let bea: Vec<_> = of.iter().filter(|c| c.person == Id(BEA)).collect();
    assert_eq!(bea.len(), 1, "her other computer added no one");
    assert!(!bea[0].owner && !bea[0].gone);
    assert_eq!(team(w).computers().len(), 8);
}

#[test]
fn the_kit_alone_reads_what_a_stolen_computer_added_to_the_team() {
    let s = stolen();
    let w = &s.t.world;
    let kit = typed(w, &w.kit);
    let dir = tempfile::tempdir().unwrap();
    let state = State::open(&dir.path().join("sync.db")).unwrap();
    let found = adds::added_by_kit(&w.relay, &state, &kit, &[Id(w.second.id)]).unwrap();
    let wanted = [(Id(s.own.id), 0, false), (Id(s.dan.id), 1, false)];
    assert_eq!(
        shape(&found),
        wanted,
        "a kit reads no folder before its release"
    );
    assert!(found.iter().all(|a| a.at_ms.is_some()));
}

#[test]
fn an_add_sent_without_a_list_has_the_time_of_the_list_that_let_it_in() {
    let s = stolen();
    let w = &s.t.world;
    {
        let logs = w.relay.logs.lock().unwrap();
        let drop = "DELETE FROM arrivals WHERE first = 10";
        assert_eq!(logs[&ORG].execute(drop, []).unwrap(), 1);
        let next = "UPDATE arrivals SET at_ms = 77 WHERE first = 11";
        assert_eq!(logs[&ORG].execute(next, []).unwrap(), 1);
    }
    let found = adds::added_by(&party(w, &w.first), &[Id(w.second.id)]).unwrap();
    assert_eq!(found[0].device, Id(s.own.id));
    assert_eq!(found[0].at_ms, Some(77));
}

#[test]
fn a_partner_let_in_again_is_under_whoever_did_it_last() {
    let s = stolen();
    let w = &s.t.world;
    let kit = typed(w, &w.kit);
    let other = teammate(w, 14);
    grants(w, &w.first, s.log, &other);
    let by = |by: &Computer| -> Vec<Id> {
        let found = adds::added_by(&party(w, &w.first), &[Id(by.id)]).unwrap();
        let partners = found.iter().filter(|a| a.folder.is_some() && a.depth == 0);
        partners.map(|a| a.device).collect()
    };
    assert_eq!(by(&w.second), [Id(s.partner.id)]);
    assert_eq!(by(&w.first), [Id(other.id)]);
    let wanted = Change {
        revoke: &[(s.log, Id(other.id))],
        ..Change::default()
    };
    change(&party(w, &w.first), &[&kit], &wanted).unwrap();
    // A computer of the team is not taken out of a folder this way.
    let wanted = Change {
        revoke: &[(s.log, Id(s.t.bea.id))],
        ..Change::default()
    };
    let refused = change(&party(w, &w.first), &[&kit], &wanted).unwrap_err();
    assert_eq!(refused, brain_sync::SyncError::Refused(400));
}
