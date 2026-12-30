//! Whose word lets a folder in: folders made by an owner's computer the team later lets go, which
//! was an admin of them and could list any keys under any id.

use brain_seal::{Proposable, TeamOp};
use brain_sync::SyncError;
use brain_sync::team;

use crate::sync_log::Computer;
use crate::sync_team::*;

#[test]
fn an_owners_computer_nobody_has_confirmed_shares_nothing() {
    let t = team3();
    let w = &t.world;
    let new = teammate(w, 25);
    let added = Proposable::AddDevice {
        person: crate::sync_log::PERSON,
        name: "owner".into(),
        device: new.device(),
    };
    by_hand(w, TeamOp::Change(added), &[new.device()]);
    let dir = tempfile::tempdir().unwrap();
    let shared = team::share(&party(w, &new), dir.path(), "plans", &["Bea".into()]);
    assert_eq!(shared, Err(SyncError::Refused(403)));
}

#[test]
fn a_share_with_more_people_than_one_entry_lists_is_refused() {
    let t = team3();
    let w = &t.world;
    let many: Vec<Computer> = (100..199).map(|n| teammate(w, n)).collect();
    let names: Vec<String> = many.iter().map(|c| format!("n{}", c.id[0])).collect();
    add_many(w, &many, |c| (c.id, format!("n{}", c.id[0])));
    let dir = tempfile::tempdir().unwrap();
    let before = posts(&w.relay);
    // This computer and the kit take two of the hundred places.
    let shared = team::share(&party(w, &w.first), dir.path(), "plans", &names);
    assert_eq!(shared, Err(SyncError::Refused(400)));
    assert_eq!(posts(&w.relay), before);
    team::share(&party(w, &w.first), dir.path(), "plans", &names[1..]).unwrap();
}
