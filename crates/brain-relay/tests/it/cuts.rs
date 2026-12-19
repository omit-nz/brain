//! A team removal reaching every log, and what a socket is told.

use brain_relay::{Sql, acked, cut, pending, prove, take_report, visible};
use brain_wire::{Cut, Head, Id, Listed, Prove, Report, Right, Wire};

use crate::support::{FOLDER, Log, NOW, ORG, key, listed, public, write};

fn removed(until_seq: u64) -> Right {
    Right::Removed {
        until_seq,
        hash: [0; 32],
    }
}

/// The team object and one folder log. Key 1 owns both, 2 is a member of both and 3 is the kit.
struct Team {
    team: Log,
    folder: Log,
}

impl Team {
    fn new() -> Team {
        let team = Log::new(ORG);
        team.make(1, &[listed(2, Right::Read), listed(3, Right::Recover)]);
        let folder = Log::new(FOLDER);
        folder.make(1, &[listed(2, Right::Write), listed(3, Right::Recover)]);
        let all = Team { team, folder };
        all.deliver();
        all
    }

    /// What the shells do: every owed report and cut, taken and acknowledged.
    fn deliver(&self) {
        for from in [&self.folder, &self.team] {
            for (id, dest, body) in owed(from) {
                if dest == ORG {
                    let report = Report::from_bytes(&body).unwrap();
                    self.team.atomically(|db| take_report(db, &report)).unwrap();
                } else {
                    assert_eq!(dest, FOLDER);
                    let order = Cut::from_bytes(&body).unwrap();
                    self.folder.atomically(|db| cut(db, NOW, &order)).unwrap();
                }
                from.atomically(|db| acked(db, id)).unwrap();
            }
        }
    }

    /// A new list on the team log, by key 1, with one entry.
    fn team_write(&self, version: u64, others: &[Listed]) {
        let mut keys = vec![listed(1, Right::Admin), listed(3, Right::Recover)];
        keys.extend_from_slice(others);
        let entries = self.team.entries(1, 1, 1);
        let access = Some(write(version, 1, &keys));
        assert_eq!(self.team.commit(1, entries, access), 200);
    }

    /// Removes key 2 from the team, at the entry that says so.
    fn remove(&self) {
        self.team_write(1, &[listed(2, removed(2))]);
    }

    fn sees(&self, n: u8) -> Vec<(Id, u64)> {
        let heads = self
            .team
            .atomically(|db| visible(db, self.team.now, public(n)))
            .unwrap();
        heads.iter().map(|(log, head)| (*log, head.seq)).collect()
    }
}

fn owed(log: &Log) -> Vec<(u64, Id, Vec<u8>)> {
    log.atomically(|db: &dyn Sql| pending(db)).unwrap()
}

/// Key `n` writing to the folder.
fn writes(folder: &Log, n: u8) -> u16 {
    folder.commit(n, folder.entries(n, 1, 1), None)
}

#[test]
fn a_socket_is_told_only_of_logs_its_proven_keys_may_read() {
    let all = Team::new();
    assert_eq!(all.sees(2), [(ORG, 1), (FOLDER, 1)]);
    assert_eq!(all.sees(9), []);
    let challenge = [4; 32];
    let proof = Prove::sign(&key(2), challenge);
    assert_eq!(prove(challenge, &proof), Some(public(2)));
    assert_eq!(prove([5; 32], &proof), None);
    let forged = Prove {
        key: public(1),
        ..proof
    };
    assert_eq!(prove(challenge, &forged), None);
}

#[test]
fn a_recover_key_is_told_the_logs_that_list_it() {
    assert_eq!(Team::new().sees(3), [(ORG, 1), (FOLDER, 1)]);
}

#[test]
fn an_access_write_that_drops_a_key_stops_its_pushes() {
    let all = Team::new();
    let keys = [listed(1, Right::Admin)];
    assert_eq!(
        all.folder.commit(1, Vec::new(), Some(write(1, 1, &keys))),
        200
    );
    all.deliver();
    assert_eq!(all.sees(2), [(ORG, 1)]);
}

#[test]
fn an_expired_key_is_pushed_nothing() {
    let mut all = Team::new();
    let ending = Listed {
        not_after: Some(NOW + 10),
        ..listed(4, Right::Read)
    };
    let keys = [listed(1, Right::Admin), ending];
    assert_eq!(
        all.folder.commit(1, Vec::new(), Some(write(1, 1, &keys))),
        200
    );
    all.deliver();
    assert_eq!(all.sees(4), [(FOLDER, 1)]);
    all.team.now = NOW + 10;
    assert_eq!(all.sees(4), []);
}

#[test]
fn a_key_removed_from_a_folder_is_told_its_head_up_to_its_last_entry() {
    let all = Team::new();
    let keys = [listed(1, Right::Admin), listed(2, removed(1))];
    let entries = all.folder.entries(1, 1, 1);
    assert_eq!(all.folder.commit(1, entries, Some(write(1, 1, &keys))), 200);
    all.deliver();
    assert_eq!(all.sees(2), [(ORG, 1), (FOLDER, 1)]);
    assert_eq!(writes(&all.folder, 1), 200);
    all.deliver();
    assert_eq!(all.sees(2), [(ORG, 1), (FOLDER, 1)]);
}

#[test]
fn one_team_removal_cuts_every_log_that_lists_the_key() {
    let all = Team::new();
    all.remove();
    all.deliver();
    assert_eq!(writes(&all.folder, 2), 403);
    assert_eq!(writes(&all.team, 2), 403);
    assert_eq!(writes(&all.folder, 1), 200);
}

#[test]
fn a_removed_computer_is_told_of_the_team_log_alone_up_to_its_removal() {
    let all = Team::new();
    all.remove();
    all.deliver();
    let hash = |log: &Log| {
        let head = log.atomically(|db| visible(db, NOW, public(2))).unwrap();
        assert_eq!(head.len(), 1);
        head[0]
    };
    let at_removal = hash(&all.team);
    assert_eq!(at_removal, (ORG, all.team.head.get()));
    // Nothing later is told, on the open socket or at the next proof.
    assert_eq!(writes(&all.team, 1), 200);
    assert_eq!(hash(&all.team), at_removal);
}

#[test]
fn a_cut_that_fails_is_retried_until_acknowledged() {
    let all = Team::new();
    all.remove();
    let first = owed(&all.team);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].1, FOLDER);
    // Neither sent nor acknowledged: it is still owed, from storage.
    assert_eq!(owed(&all.team), first);
    all.team.atomically(|db| acked(db, first[0].0)).unwrap();
    assert!(owed(&all.team).is_empty());
}

#[test]
fn a_stale_access_write_does_not_bring_a_cut_key_back() {
    let all = Team::new();
    all.remove();
    all.deliver();
    let stale = [listed(1, Right::Admin), listed(2, Right::Admin)];
    assert_eq!(
        all.folder.commit(1, Vec::new(), Some(write(1, 1, &stale))),
        200
    );
    assert_eq!(writes(&all.folder, 2), 403);
    let without = [listed(1, Right::Admin)];
    assert_eq!(
        all.folder
            .commit(1, Vec::new(), Some(write(2, 1, &without))),
        200
    );
    assert_eq!(writes(&all.folder, 2), 403);
    assert!(
        !all.folder
            .atomically(|db| brain_relay::is_admin(db, NOW, &public(2)))
            .unwrap()
    );
}

#[test]
fn a_log_reported_after_the_removal_is_cut_too() {
    let all = Team::new();
    let keys = [listed(1, Right::Admin)];
    assert_eq!(
        all.folder.commit(1, Vec::new(), Some(write(1, 1, &keys))),
        200
    );
    all.deliver();
    all.remove();
    all.deliver();
    let again = [listed(1, Right::Admin), listed(2, Right::Write)];
    assert_eq!(
        all.folder.commit(1, Vec::new(), Some(write(2, 1, &again))),
        200
    );
    all.deliver();
    all.deliver();
    assert_eq!(writes(&all.folder, 2), 403);
    assert!(owed(&all.team).is_empty());
}

#[test]
fn a_key_listed_again_on_the_team_log_is_uncut() {
    let all = Team::new();
    all.remove();
    all.deliver();
    all.team_write(2, &[listed(2, Right::Read)]);
    all.deliver();
    assert_eq!(writes(&all.folder, 2), 200);
    all.deliver();
    assert_eq!(all.sees(2), [(ORG, 3), (FOLDER, 2)]);
}

#[test]
fn a_late_cut_does_not_undo_a_restore() {
    let all = Team::new();
    all.remove();
    let late = owed(&all.team);
    all.team_write(2, &[listed(2, Right::Read)]);
    all.deliver();
    let order = Cut::from_bytes(&late[0].2).unwrap();
    all.folder.atomically(|db| cut(db, NOW, &order)).unwrap();
    assert_eq!(writes(&all.folder, 2), 200);
}

#[test]
fn a_recover_key_is_never_cut() {
    let all = Team::new();
    let keys = [listed(1, Right::Admin), listed(3, removed(2))];
    let entries = all.team.entries(1, 1, 1);
    assert_eq!(all.team.commit(1, entries, Some(write(1, 1, &keys))), 200);
    assert!(owed(&all.team).is_empty());
    let order = Cut {
        key: public(3),
        restore: false,
        version: 9,
    };
    all.folder.atomically(|db| cut(db, NOW, &order)).unwrap();
    all.deliver();
    assert_eq!(all.folder.count("removed"), 1);
    let told = all
        .folder
        .atomically(|db| brain_relay::handle::access::is_admin(db, NOW, &public(3)));
    assert!(!told.unwrap());
}

#[test]
fn a_removed_owner_makes_no_log() {
    let all = Team::new();
    all.team_write(1, &[listed(2, Right::Admin)]);
    let is_admin = |n| {
        all.team
            .atomically(|db| brain_relay::is_admin(db, NOW, &public(n)))
            .unwrap()
    };
    assert!(is_admin(2));
    all.team_write(2, &[listed(2, removed(3))]);
    assert!(!is_admin(2));
}

#[test]
fn a_late_older_report_never_lowers_a_head_or_restores_a_reader() {
    let all = Team::new();
    let keys = [listed(1, Right::Admin), listed(2, Right::Write)];
    let entries = all.folder.entries(1, 1, 1);
    assert_eq!(all.folder.commit(1, entries, None), 200);
    let old = owed(&all.folder);
    assert_eq!(
        all.folder
            .commit(1, Vec::new(), Some(write(1, 1, &keys[..1]))),
        200
    );
    all.deliver();
    let report = Report::from_bytes(&old[0].2).unwrap();
    all.team.atomically(|db| take_report(db, &report)).unwrap();
    assert_eq!(all.sees(2), [(ORG, 1)]);
    assert_eq!(all.sees(1), [(ORG, 1), (FOLDER, 2)]);
    let behind = Report {
        access_version: 9,
        head: Head::default(),
        ..report
    };
    all.team.atomically(|db| take_report(db, &behind)).unwrap();
    assert_eq!(all.sees(1), [(ORG, 1), (FOLDER, 2)]);
}
