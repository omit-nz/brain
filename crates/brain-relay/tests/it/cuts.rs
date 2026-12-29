//! A team removal reaching every log, and what a socket is told.

use std::cell::Cell;

use brain_relay::sql::{Row, Value};
use brain_relay::{Sql, What, acked, cut, pending, prove, take_report, visible};
use brain_wire::{Cut, Head, Id, KeyAt, Listed, Method, Page, Prove, Report, Right, Want, Wire};

use crate::receipts::{post, receipts};
use crate::support::{FOLDER, Log, NOW, ORG, body, key, listed, public, status, write};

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

    /// What the shells do: every owed report and cut, taken and acknowledged, and what those
    /// make owed, until nothing is.
    fn deliver(&self) {
        for _ in 0..4 {
            let mut rest = true;
            for from in [&self.folder, &self.team] {
                for (id, dest, body) in owed(from) {
                    rest = false;
                    if dest == ORG {
                        let report = Report::from_bytes(&body).unwrap();
                        self.team.atomically(|db| take_report(db, &report)).unwrap();
                    } else {
                        assert_eq!(dest, FOLDER);
                        let order = Cut::from_bytes(&body).unwrap();
                        self.folder
                            .atomically(|db| cut(db, self.folder.now, &order))
                            .unwrap();
                    }
                    from.atomically(|db| acked(db, id)).unwrap();
                }
            }
            if rest {
                return;
            }
        }
        panic!("the two logs never stop owing each other");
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
        self.team_write(1, &[listed(2, self.team.removed(2))]);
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

/// The cuts and uncuts of key `n` that `team` owes, each with the log it goes to.
fn owed_cuts(team: &Log, n: u8) -> Vec<(Id, Cut)> {
    let cuts = owed(team).into_iter().map(|(_, dest, body)| {
        let order = Cut::from_bytes(&body).unwrap();
        (dest, order)
    });
    cuts.filter(|(_, order)| order.key == public(n)).collect()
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
    let keys = [listed(1, Right::Admin), listed(2, all.folder.removed(1))];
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
    all.team_write(1, &[listed(2, Right::Write)]);
    assert_eq!(writes(&all.team, 2), 200);
    all.team_write(2, &[listed(2, all.team.removed(4))]);
    // Not before the folder has taken it.
    assert_eq!(writes(&all.folder, 2), 200);
    assert_eq!(reads(&all.folder, 2), Ok(2));
    all.deliver();
    assert_eq!(writes(&all.folder, 2), 403);
    assert_eq!(writes(&all.team, 2), 403);
    assert_eq!(writes(&all.folder, 1), 200);
}

#[test]
fn a_removed_computer_learns_of_its_removal_on_an_open_socket() {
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
    // The folder's storage fails at each write a delivery makes, so nothing is acknowledged.
    let order = Cut::from_bytes(&first[0].2).unwrap();
    let take = || all.folder.atomically(|db| cut(db, NOW, &order));
    let before = all.folder.rows();
    let mut failures = 0;
    loop {
        all.folder.writes_left.set(failures);
        let taken = take();
        all.folder.writes_left.set(u32::MAX);
        if taken.is_ok() {
            break;
        }
        assert_eq!(all.folder.rows(), before, "nothing of a failed cut is kept");
        assert_eq!(owed(&all.team), first);
        failures += 1;
    }
    assert!(failures > 1, "{failures} writes failed");
    assert_eq!(all.folder.count("removed"), 1);
    // Taken whole: the team is owed a report of the folder as the cut left it.
    let reports = owed(&all.folder);
    assert_eq!(reports.len(), 1);
    let report = Report::from_bytes(&reports[0].2).unwrap();
    let two = report.readers.iter().find(|r| r.key == public(2));
    assert_eq!(two.unwrap().right, all.folder.removed(1));
    assert_eq!(writes(&all.folder, 2), 403);
    // The reply was lost, so it is sent again, and changes nothing the second time.
    let rows = all.folder.rows();
    take().unwrap();
    assert_eq!(all.folder.rows(), rows);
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
    let is_admin = |db: &dyn Sql| brain_relay::is_admin(db, NOW, &public(2));
    assert!(!all.folder.atomically(is_admin).unwrap());
    let without = [listed(1, Right::Admin)];
    assert_eq!(
        all.folder
            .commit(1, Vec::new(), Some(write(2, 1, &without))),
        200
    );
    assert_eq!(writes(&all.folder, 2), 403);
}

#[test]
fn a_folder_made_after_a_removal_is_open_to_the_computer_until_it_takes_the_cut() {
    let all = Team::new();
    all.remove();
    all.deliver();
    let later = Log::new(Id([7; 16]));
    later.make(1, &[listed(2, Right::Write)]);
    assert_eq!(writes(&later, 2), 200);
    assert_eq!(reads(&later, 2), Ok(2));
    let report = Report::from_bytes(&owed(&later)[0].2).unwrap();
    for _ in 0..3 {
        all.team.atomically(|db| take_report(db, &report)).unwrap();
        assert_eq!(owed_cuts(&all.team, 2).len(), 1);
    }
    let (dest, order) = owed_cuts(&all.team, 2).remove(0);
    assert_eq!(dest, later.id);
    later.atomically(|db| cut(db, NOW, &order)).unwrap();
    assert_eq!(writes(&later, 2), 403);
    // It was never a member here, so nothing of the folder stays readable.
    assert_eq!(reads(&later, 2), Ok(0));
}

/// A list from a computer that has not heard of the removal reaches the folder before the cut does,
/// where the folder had dropped the key and where it had removed it.
#[test]
fn a_key_first_listed_while_its_cut_is_on_the_way_keeps_nothing() {
    for removed in [false, true] {
        let all = Team::new();
        let write_list = |version, others: &[Listed]| {
            let keys = [&[listed(1, Right::Admin)], others].concat();
            let access = Some(write(version, 1, &keys));
            assert_eq!(all.folder.commit(1, Vec::new(), access), 200);
        };
        let gone = listed(2, all.folder.removed(1));
        write_list(
            1,
            if removed {
                std::slice::from_ref(&gone)
            } else {
                &[]
            },
        );
        all.deliver();
        all.remove();
        write_list(2, &[listed(2, Right::Write)]);
        assert_eq!(writes(&all.folder, 2), 200);
        all.deliver();
        assert_eq!(writes(&all.folder, 2), 403);
        assert_eq!(reads(&all.folder, 2), Ok(0));
        // What it is refused as removed for, an owner sees as a removal.
        let marks = receipts(&all.folder, 1);
        let at = |marks: &[KeyAt]| marks.iter().any(|m| (m.key, m.until_seq) == (public(2), 0));
        assert!(at(&marks.first_refused) && at(&marks.removed));
        // A member again, it has what the folder gives it.
        all.team_write(2, &[listed(2, Right::Read)]);
        all.deliver();
        assert_eq!(writes(&all.folder, 2), 200);
    }
}

/// The cut is there first, for a key the folder did not list, and then a list from a computer that
/// has not heard of the removal.
#[test]
fn a_key_listed_after_its_cut_is_seen_by_an_owner_as_removed() {
    let all = Team::new();
    let write_list = |version, others: &[Listed]| {
        let keys = [&[listed(1, Right::Admin)], others].concat();
        let access = Some(write(version, 1, &keys));
        assert_eq!(all.folder.commit(1, Vec::new(), access), 200);
    };
    let marked = || {
        let marks = receipts(&all.folder, 1).removed;
        marks.iter().any(|m| (m.key, m.until_seq) == (public(2), 0))
    };
    write_list(1, &[]);
    all.deliver();
    all.remove();
    all.deliver();
    assert!(!marked(), "it was never listed since");
    write_list(2, &[listed(2, Right::Write)]);
    assert_eq!(writes(&all.folder, 2), 403);
    assert!(marked());
}

/// Where `marks` say key `n` ends, lowest first.
fn removals(marks: &[KeyAt], n: u8) -> Vec<u64> {
    let of_key = marks.iter().filter(|m| m.key == public(n));
    let mut ends: Vec<_> = of_key.map(|m| m.until_seq).collect();
    ends.sort();
    ends
}

/// It is refused at 0, below what its new row says, and an owner sees both.
#[test]
fn an_ending_or_recovery_key_a_folder_removes_is_seen_by_an_owner_as_it_is_refused() {
    let ending = Listed {
        not_after: Some(NOW + 10),
        ..listed(2, Right::Read)
    };
    for before in [ending, listed(2, Right::Recover)] {
        let all = Team::new();
        let write_list = |version, second| {
            let access = Some(write(version, 1, &[listed(1, Right::Admin), second]));
            assert_eq!(all.folder.commit(1, Vec::new(), access), 200);
        };
        write_list(1, before);
        all.deliver();
        all.remove();
        all.deliver();
        write_list(2, listed(2, all.folder.removed(1)));
        assert_eq!(writes(&all.folder, 2), 403);
        let marks = receipts(&all.folder, 1);
        assert_eq!(removals(&marks.removed, 2), [0, 1]);
        let refused = marks.first_refused.iter().map(|m| (m.key, m.until_seq));
        assert_eq!(refused.collect::<Vec<_>>(), [(public(2), 0)]);
    }
}

/// Its row had ended before the removal, so it read nothing there when it left.
#[test]
fn a_key_whose_row_had_ended_when_it_was_removed_keeps_nothing() {
    let all = Team::new();
    let write_list = |version, second| {
        let access = Some(write(version, 1, &[listed(1, Right::Admin), second]));
        assert_eq!(all.folder.commit(1, Vec::new(), access), 200);
    };
    let ended = Listed {
        not_after: Some(NOW),
        ..listed(2, Right::Read)
    };
    write_list(1, ended);
    assert_eq!(reads(&all.folder, 2), Err(403));
    all.deliver();
    all.remove();
    write_list(2, listed(2, Right::Read));
    all.deliver();
    assert_eq!(reads(&all.folder, 2), Ok(0));
}

#[test]
fn a_key_whose_row_had_not_ended_when_it_was_removed_reads_up_to_there() {
    let all = Team::new();
    let dated = Listed {
        not_after: Some(NOW + 10),
        ..listed(2, Right::Read)
    };
    let access = Some(write(1, 1, &[listed(1, Right::Admin), dated]));
    assert_eq!(all.folder.commit(1, Vec::new(), access), 200);
    all.deliver();
    all.remove();
    all.deliver();
    assert_eq!(reads(&all.folder, 2), Ok(1));
}

/// The team first hears of the folder after it removed one of its writers. The writer then reads
/// nothing there, and what it wrote while it was a member stays for the others.
#[test]
fn what_a_removed_computer_wrote_stays_readable_to_the_others() {
    let all = Team::new();
    let folder = Log::new(Id([7; 16]));
    folder.make(1, &[listed(2, Right::Write), listed(4, Right::Read)]);
    assert_eq!(folder.commit(2, folder.entries(2, 1, 3), None), 200);
    let report = Report::from_bytes(&owed(&folder)[0].2).unwrap();
    all.remove();
    all.deliver();
    all.team.atomically(|db| take_report(db, &report)).unwrap();
    let (_, order) = owed_cuts(&all.team, 2).remove(0);
    folder.atomically(|db| cut(db, NOW, &order)).unwrap();
    assert_eq!(reads(&folder, 2), Ok(0));
    for n in [1, 4] {
        assert_eq!(reads(&folder, n), Ok(4));
    }
    assert_eq!(writes(&folder, 1), 200);
}

#[test]
fn a_folder_that_lists_a_removed_key_later_gives_it_nothing() {
    let all = Team::new();
    let keys = [listed(1, Right::Admin)];
    assert_eq!(
        all.folder.commit(1, Vec::new(), Some(write(1, 1, &keys))),
        200
    );
    all.deliver();
    all.remove();
    all.deliver();
    let entries = all.folder.entries(1, 1, 5);
    assert_eq!(all.folder.commit(1, entries, None), 200);
    let again = [listed(1, Right::Admin), listed(2, Right::Write)];
    assert_eq!(
        all.folder.commit(1, Vec::new(), Some(write(2, 1, &again))),
        200
    );
    // Before anything more is delivered, and after.
    for _ in 0..2 {
        assert_eq!(reads(&all.folder, 2), Ok(0));
        assert_eq!(writes(&all.folder, 2), 403);
        all.deliver();
    }
}

#[test]
fn a_key_the_team_list_drops_is_cut_like_one_it_lists_as_removed() {
    let all = Team::new();
    all.team_write(1, &[]);
    all.deliver();
    assert_eq!(writes(&all.folder, 2), 403);
    // Listed again, it is uncut.
    all.team_write(2, &[listed(2, Right::Read)]);
    all.deliver();
    assert_eq!(writes(&all.folder, 2), 200);
}

#[test]
fn a_key_listed_again_on_the_team_log_is_uncut() {
    let all = Team::new();
    all.remove();
    all.deliver();
    all.team_write(2, &[listed(2, Right::Read)]);
    all.deliver();
    // Told at once, with no write to the folder first.
    assert_eq!(all.sees(2), [(ORG, 3), (FOLDER, 1)]);
    assert_eq!(writes(&all.folder, 2), 200);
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
fn a_folder_that_lists_a_key_to_recover_is_not_changed_by_its_cut() {
    let all = Team::new();
    // A cut that reaches a log listing it as the recovery key takes nothing from it there.
    let order = Cut {
        key: public(3),
        restore: false,
        version: 9,
        held: true,
    };
    all.folder.atomically(|db| cut(db, NOW, &order)).unwrap();
    assert_eq!(all.folder.count("removed"), 0);
    let read = all.folder.call(
        3,
        What::GetEntries,
        Method::Get,
        "/entries?after=0",
        Vec::new(),
    );
    assert_eq!(status(&read), 403);
    let report = Report::from_bytes(&owed(&all.folder)[0].2).unwrap();
    assert!(report.readers.contains(&listed(3, Right::Recover)));
}

/// The team lists it to recover with, not as a member back with what it could write.
#[test]
fn a_removed_key_listed_to_recover_is_not_uncut() {
    let all = Team::new();
    all.remove();
    all.deliver();
    all.team_write(2, &[listed(2, Right::Recover)]);
    all.deliver();
    assert_eq!(writes(&all.folder, 2), 403);
}

#[test]
fn a_folder_is_not_left_with_a_cut_key_as_its_only_admin() {
    let all = Team::new();
    all.remove();
    all.deliver();
    let theirs = write(1, 1, &[listed(2, Right::Admin)]);
    assert_eq!(all.folder.commit(1, Vec::new(), Some(theirs)), 400);
    let ended = Listed {
        not_after: Some(NOW),
        ..listed(4, Right::Admin)
    };
    let neither = write(1, 1, &[listed(2, Right::Admin), ended]);
    assert_eq!(all.folder.commit(1, Vec::new(), Some(neither)), 400);
    // On the team log the same list takes the key back, so it has an admin.
    let entries = all.team.entries(1, 1, 1);
    let back = write(2, 1, &[listed(2, Right::Admin)]);
    assert_eq!(all.team.commit(1, entries, Some(back)), 200);
}

/// Once the end passed nobody could change the list any more.
#[test]
fn a_folder_keeps_an_admin_whose_row_has_no_end() {
    let ending = Listed {
        not_after: Some(NOW + 10),
        ..listed(1, Right::Admin)
    };
    let folder = Log::new(FOLDER);
    let first = folder.entries(1, 1, 1);
    let access = Some(write(0, 1, std::slice::from_ref(&ending)));
    assert_eq!(folder.commit(1, first, access), 400);
    folder.make(1, &[]);
    let access = Some(write(1, 1, std::slice::from_ref(&ending)));
    assert_eq!(folder.commit(1, Vec::new(), access), 400);
    let access = Some(write(1, 1, &[ending, listed(2, Right::Admin)]));
    assert_eq!(folder.commit(1, Vec::new(), access), 200);
}

/// Nor would it list a recovery key once that one's end passed.
#[test]
fn a_recovery_key_is_listed_with_no_end() {
    let kit = |not_after| Listed {
        not_after,
        ..listed(3, Right::Recover)
    };
    let folder = Log::new(FOLDER);
    folder.make(1, &[]);
    let list = |kit| Some(write(1, 1, &[listed(1, Right::Admin), kit]));
    let ending = list(kit(Some(NOW + 10)));
    assert_eq!(folder.commit(1, Vec::new(), ending), 400);
    assert_eq!(folder.commit(1, Vec::new(), list(kit(None))), 200);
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
    all.team_write(2, &[listed(2, all.team.removed(3))]);
    assert!(!is_admin(2));
    // So the shell's question before a folder's first commit answers no.
    let mut folder = Log::new(Id([8; 16]));
    folder.team_admin = is_admin(2);
    let mine = Some(write(0, 1, &[listed(2, Right::Admin)]));
    assert_eq!(folder.commit(2, folder.entries(2, 1, 1), mine), 403);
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

/// Key `n` reading the folder: the last entry it is sent, or the refusal.
fn reads(folder: &Log, n: u8) -> Result<u64, u16> {
    let then = folder.call(
        n,
        What::GetEntries,
        Method::Get,
        "/entries?after=0",
        Vec::new(),
    );
    match status(&then) {
        200 => Ok(Page::from_bytes(&body(then))
            .unwrap()
            .entries
            .last()
            .map_or(0, |e| e.seq)),
        refused => Err(refused),
    }
}

#[test]
fn a_member_is_told_nothing_of_a_folder_it_was_not_granted() {
    let all = Team::new();
    all.team_write(1, &[listed(2, Right::Read), listed(4, Right::Read)]);
    all.deliver();
    assert_eq!(all.sees(4), [(ORG, 2)]);
}

#[test]
fn a_late_cut_gives_nothing_to_a_key_the_folder_dropped() {
    let all = Team::new();
    let keys = [listed(1, Right::Admin)];
    assert_eq!(
        all.folder.commit(1, Vec::new(), Some(write(1, 1, &keys))),
        200
    );
    // The cut reaches the folder after its own drop.
    all.remove();
    assert_eq!(writes(&all.folder, 1), 200);
    all.deliver();
    assert_eq!(reads(&all.folder, 2), Err(403));
    assert_eq!(all.folder.count("removed"), 0);
}

#[test]
fn an_ended_key_that_was_cut_reads_nothing_once_its_folder_drops_it() {
    let mut all = Team::new();
    let ending = Listed {
        not_after: Some(NOW + 10),
        ..listed(2, Right::Write)
    };
    let keys = [listed(1, Right::Admin), ending];
    assert_eq!(
        all.folder.commit(1, Vec::new(), Some(write(1, 1, &keys))),
        200
    );
    all.remove();
    all.deliver();
    // A later list that keeps it leaves it what it had, until its end.
    let kept = Some(write(2, 1, &keys));
    assert_eq!(all.folder.commit(1, Vec::new(), kept), 200);
    assert_eq!(reads(&all.folder, 2), Ok(1));
    all.folder.now = NOW + 10;
    assert_eq!(reads(&all.folder, 2), Err(403));
    let without = Some(write(3, 1, &keys[..1]));
    assert_eq!(all.folder.commit(1, Vec::new(), without), 200);
    assert_eq!(reads(&all.folder, 2), Err(403));
}

#[test]
fn a_dropped_key_keeps_the_lower_of_its_cut_and_its_removal() {
    let all = Team::new();
    let entries = all.folder.entries(1, 1, 4);
    assert_eq!(all.folder.commit(1, entries, None), 200);
    all.remove();
    all.deliver();
    assert_eq!(reads(&all.folder, 2), Ok(5));
    let lower = [listed(1, Right::Admin), listed(2, all.folder.removed(2))];
    let access = Some(write(1, 1, &lower));
    assert_eq!(all.folder.commit(1, Vec::new(), access), 200);
    assert_eq!(reads(&all.folder, 2), Ok(2));
    let access = Some(write(2, 1, &lower[..1]));
    assert_eq!(all.folder.commit(1, Vec::new(), access), 200);
    assert_eq!(reads(&all.folder, 2), Ok(2));
}

#[test]
fn a_cut_key_listed_again_reads_no_further_than_its_last_row_let_it() {
    /// What key 2 reads after each of `lists`, one after the other, on a folder cut at entry 5.
    fn read_after(lists: impl Fn(&Team) -> Vec<Listed>) -> (Team, Vec<Result<u64, u16>>) {
        let all = Team::new();
        let entries = all.folder.entries(1, 1, 4);
        assert_eq!(all.folder.commit(1, entries, None), 200);
        all.remove();
        all.deliver();
        let read = lists(&all).into_iter().zip(1..).map(|(two, version)| {
            let access = Some(write(version, 1, &[listed(1, Right::Admin), two]));
            assert_eq!(all.folder.commit(1, Vec::new(), access), 200);
            reads(&all.folder, 2)
        });
        let read = read.collect();
        (all, read)
    }
    let again = || listed(2, Right::Write);
    let ending = || Listed {
        not_after: Some(NOW + 10),
        ..again()
    };
    // An end counts once its row goes, and not while it stands.
    let (_, read) = read_after(|_| vec![ending(), ending(), again()]);
    assert_eq!(read, [Ok(5), Ok(5), Ok(0)]);
    let (_, read) = read_after(|all| vec![ending(), listed(2, all.folder.removed(5))]);
    assert_eq!(read, [Ok(5), Ok(0)]);

    let (all, read) = read_after(|all| vec![listed(2, all.folder.removed(2)), again()]);
    assert_eq!(read, [Ok(2), Ok(2)]);
    // The team's own word still gives it all back.
    all.team_write(2, &[listed(2, Right::Read)]);
    all.deliver();
    assert_eq!(reads(&all.folder, 2), Ok(5));
}

#[test]
fn a_removed_key_the_team_lists_to_recover_is_told_only_where_it_is_to_recover() {
    let all = Team::new();
    let second = Log::new(Id([7; 16]));
    second.make(1, &[listed(2, Right::Recover)]);
    let report = Report::from_bytes(&owed(&second)[0].2).unwrap();
    all.team.atomically(|db| take_report(db, &report)).unwrap();
    all.remove();
    all.team_write(2, &[listed(2, Right::Recover)]);
    assert_eq!(all.sees(2), [(ORG, 3), (second.id, 1)]);
    // Nor once the folder has taken its cut and lists the key as removed.
    let owes = owed(&all.team);
    let (_, _, order) = owes.iter().find(|(_, dest, _)| *dest == FOLDER).unwrap();
    let order = Cut::from_bytes(order).unwrap();
    all.folder.atomically(|db| cut(db, NOW, &order)).unwrap();
    let report = Report::from_bytes(&owed(&all.folder)[0].2).unwrap();
    all.team.atomically(|db| take_report(db, &report)).unwrap();
    assert_eq!(all.sees(2), [(ORG, 3), (second.id, 1)]);
}

/// Counts how often an entry is read by its number, as it is to be hashed.
struct Counts<'a> {
    inner: &'a dyn Sql,
    read: Cell<usize>,
}

impl Sql for Counts<'_> {
    fn exec(&self, sql: &str, args: &[Value]) -> brain_relay::sql::Result<Vec<Row>> {
        let hashed = sql == "SELECT bytes FROM entries WHERE seq = ?";
        self.read.set(self.read.get() + usize::from(hashed));
        self.inner.exec(sql, args)
    }
}

#[test]
fn a_report_hashes_the_entry_many_keys_end_at_once() {
    let folder = Log::new(FOLDER);
    let others: Vec<_> = (2..5).map(|n| listed(n, Right::Write)).collect();
    folder.make(1, &others);
    let reads = (2..5).map(|n| {
        let order = Cut {
            key: public(n),
            restore: false,
            version: n.into(),
            held: true,
        };
        let counted = |inner: &dyn Sql| {
            let db = Counts {
                inner,
                read: Cell::new(0),
            };
            cut(&db, NOW, &order).map(|_| db.read.get())
        };
        folder.atomically(counted).unwrap()
    });
    let reads: Vec<_> = reads.collect();
    assert!(reads[0] > 0);
    assert_eq!(reads, [reads[0]; 3]);
}

#[test]
fn the_team_log_owes_itself_no_cut() {
    let team = Log::new(ORG);
    let gone = team.removed(1);
    team.make(1, &[listed(2, gone)]);
    assert!(owed(&team).is_empty());
}

#[test]
fn a_dropped_key_keeps_its_cut_when_its_removal_was_later() {
    let all = Team::new();
    all.remove();
    all.deliver();
    let later = [listed(1, Right::Admin), listed(2, all.folder.removed(5))];
    let entries = all.folder.entries(1, 1, 4);
    let access = Some(write(1, 1, &later));
    assert_eq!(all.folder.commit(1, entries, access), 200);
    let access = Some(write(2, 1, &later[..1]));
    assert_eq!(all.folder.commit(1, Vec::new(), access), 200);
    assert_eq!(reads(&all.folder, 2), Ok(1));
}

#[test]
fn a_cut_key_listed_to_recover_reads_nothing_once_its_folder_drops_it() {
    let all = Team::new();
    all.remove();
    all.deliver();
    let keys = [listed(1, Right::Admin), listed(2, Right::Recover)];
    let access = Some(write(1, 1, &keys));
    assert_eq!(all.folder.commit(1, Vec::new(), access), 200);
    assert_eq!(reads(&all.folder, 2), Err(403));
    let access = Some(write(2, 1, &keys[..1]));
    assert_eq!(all.folder.commit(1, Vec::new(), access), 200);
    assert_eq!(reads(&all.folder, 2), Err(403));
}

/// Has `team` take the first report of a log made later, which it returns.
fn first_report(team: &Log, others: &[Listed]) -> Id {
    let later = Log::new(Id([7; 16]));
    later.make(1, others);
    let report = Report::from_bytes(&owed(&later)[0].2).unwrap();
    team.atomically(|db| take_report(db, &report)).unwrap();
    later.id
}

#[test]
fn a_folder_made_after_a_restore_is_owed_no_cut() {
    let all = Team::new();
    all.remove();
    all.team_write(2, &[listed(2, Right::Read)]);
    all.deliver();
    first_report(&all.team, &[listed(2, Right::Write)]);
    assert!(owed_cuts(&all.team, 2).is_empty());
}

#[test]
fn a_folder_made_after_a_removal_is_owed_it_before_it_lists_the_key() {
    let all = Team::new();
    all.remove();
    all.deliver();
    let later = first_report(&all.team, &[]);
    // The kit is no member either, so the folder is owed its cut too.
    for n in [2, 3] {
        let owes = owed_cuts(&all.team, n);
        assert_eq!(owes.len(), 1);
        assert_eq!((owes[0].0, owes[0].1.restore), (later, false));
    }
}

/// Being listed to recover takes a member out of the team, as a removal does.
#[test]
fn a_member_listed_to_recover_is_cut_and_told_only_where_it_recovers() {
    let all = Team::new();
    assert_eq!(all.sees(2), [(ORG, 1), (FOLDER, 1)]);
    all.team_write(1, &[listed(2, Right::Recover)]);
    // Told so before the folder has taken the cut.
    assert_eq!(all.sees(2), [(ORG, 2)]);
    all.deliver();
    assert_eq!(writes(&all.folder, 2), 403);
    assert_eq!(writes(&all.folder, 1), 200);
    assert_eq!(reads(&all.folder, 2), Ok(1));
    all.team_write(2, &[listed(2, all.team.removed(3))]);
    all.deliver();
    assert_eq!(writes(&all.folder, 2), 403);
    // It read nothing of the team log while it was to recover, and the removal gives none back.
    assert_eq!(all.sees(2), [(ORG, 0)]);
    // A member again, it has its folder again.
    all.team_write(3, &[listed(2, Right::Read)]);
    all.deliver();
    assert_eq!(writes(&all.folder, 2), 200);
}

/// The team log says of itself what a folder says: it is refused at 0, below what its row says.
#[test]
fn a_recovery_key_the_team_removes_is_seen_by_an_owner_as_it_is_refused() {
    let all = Team::new();
    all.team_write(1, &[listed(2, Right::Recover)]);
    all.team_write(2, &[listed(2, all.team.removed(3))]);
    assert_eq!(writes(&all.team, 2), 403);
    let marks = receipts(&all.team, 1);
    assert_eq!(removals(&marks.first_refused, 2), [0]);
    assert_eq!(removals(&marks.removed, 2), [0, 3]);
}

#[test]
fn a_kit_a_folder_lists_as_a_writer_writes_nothing_and_is_not_told_of_it() {
    let all = Team::new();
    all.team_write(1, &[listed(2, Right::Read)]);
    let keys = [listed(1, Right::Admin), listed(3, Right::Write)];
    let access = Some(write(1, 1, &keys));
    assert_eq!(all.folder.commit(1, Vec::new(), access), 200);
    all.deliver();
    assert_eq!(writes(&all.folder, 3), 403);
    assert_eq!(all.sees(3), [(ORG, 2)]);
}

/// A key the team never listed is told what a folder lets it read; one it dropped is not.
#[test]
fn a_kit_the_team_drops_is_told_of_no_folder() {
    let all = Team::new();
    assert_eq!(all.sees(3), [(ORG, 1), (FOLDER, 1)]);
    let keys = [listed(1, Right::Admin), listed(2, Right::Read)];
    let access = Some(write(1, 1, &keys));
    assert_eq!(all.team.commit(1, Vec::new(), access), 200);
    assert_eq!(all.sees(3), []);
}

/// No client writes an end on the team list, and a folder would not hear of one that passes.
#[test]
fn the_team_list_takes_no_end_date() {
    let all = Team::new();
    let ending = |n, right| Listed {
        not_after: Some(NOW + 10),
        ..listed(n, right)
    };
    for row in [ending(2, Right::Read), ending(2, all.team.removed(1))] {
        let keys = [listed(1, Right::Admin), listed(3, Right::Recover), row];
        let access = Some(write(1, 1, &keys));
        assert_eq!(all.team.commit(1, Vec::new(), access), 400);
    }
    let keys = [listed(1, Right::Admin), ending(2, Right::Write)];
    let access = Some(write(1, 1, &keys));
    assert_eq!(all.folder.commit(1, Vec::new(), access), 200);
}

/// An object an older build wrote may hold an end on the team list.
#[test]
fn a_member_whose_team_row_has_ended_is_told_nothing() {
    let mut all = Team::new();
    all.team.end(2, NOW + 10);
    assert_eq!(all.sees(2), [(ORG, 1), (FOLDER, 1)]);
    all.team.now = NOW + 10;
    assert_eq!(all.sees(2), []);
}

#[test]
fn a_cut_never_raises_what_a_folder_removal_left() {
    let all = Team::new();
    let gone = [listed(1, Right::Admin), listed(2, all.folder.removed(1))];
    assert_eq!(
        all.folder.commit(1, Vec::new(), Some(write(1, 1, &gone))),
        200
    );
    assert_eq!(writes(&all.folder, 1), 200);
    all.remove();
    all.deliver();
    let stale = [listed(1, Right::Admin), listed(2, Right::Write)];
    assert_eq!(
        all.folder.commit(1, Vec::new(), Some(write(2, 1, &stale))),
        200
    );
    assert_eq!(reads(&all.folder, 2), Ok(1));
}

#[test]
fn an_uncut_reaches_a_log_that_dropped_the_key_from_its_report() {
    let all = Team::new();
    let keys = [listed(1, Right::Admin)];
    assert_eq!(
        all.folder.commit(1, Vec::new(), Some(write(1, 1, &keys))),
        200
    );
    all.remove();
    // The drop reaches the team before the cut reaches the folder.
    let report = Report::from_bytes(&owed(&all.folder)[0].2).unwrap();
    all.team.atomically(|db| take_report(db, &report)).unwrap();
    all.deliver();
    all.team_write(2, &[listed(2, Right::Read)]);
    all.deliver();
    let again = [listed(1, Right::Admin), listed(2, Right::Write)];
    assert_eq!(
        all.folder.commit(1, Vec::new(), Some(write(2, 1, &again))),
        200
    );
    assert_eq!(writes(&all.folder, 2), 200);
}

#[test]
fn a_cut_key_is_told_nothing_of_a_folder() {
    let all = Team::new();
    all.remove();
    // Before the folder has taken its cut.
    assert_eq!(all.sees(2), [(ORG, 2)]);
}

#[test]
fn a_removed_computer_that_missed_the_push_is_told_on_reconnect() {
    let all = Team::new();
    all.remove();
    all.deliver();
    assert_eq!(writes(&all.team, 1), 200);
    // A stale write that leaves it out altogether does not hide its removal.
    all.team_write(2, &[]);
    assert_eq!(all.sees(2), [(ORG, 2)]);
}

#[test]
fn a_cut_log_stops_a_removed_key_at_its_head_and_so_does_every_other() {
    let all = Team::new();
    let second = Log::new(Id([7; 16]));
    second.make(1, &[listed(2, Right::Read)]);
    for (id, _, body) in owed(&second) {
        let report = Report::from_bytes(&body).unwrap();
        all.team.atomically(|db| take_report(db, &report)).unwrap();
        second.atomically(|db| acked(db, id)).unwrap();
    }
    all.remove();
    let owes = owed_cuts(&all.team, 2);
    assert_eq!(owes.len(), 2);
    for folder in [&all.folder, &second] {
        let (_, order) = owes.iter().find(|(dest, _)| *dest == folder.id).unwrap();
        folder.atomically(|db| cut(db, NOW, order)).unwrap();
        assert_eq!(writes(folder, 1), 200);
        assert_eq!(reads(folder, 2), Ok(1));
        let want = Want { hashes: Vec::new() }.to_bytes();
        let then = folder.call(2, What::GetBlobs, Method::Post, "/b/get", want);
        assert_eq!(status(&then), 403);
    }
}

#[test]
fn a_folder_owes_one_report_however_often_it_is_written() {
    let all = Team::new();
    for _ in 0..3 {
        assert_eq!(writes(&all.folder, 1), 200);
    }
    let reports = owed(&all.folder);
    assert_eq!(reports.len(), 1);
    assert_eq!(Report::from_bytes(&reports[0].2).unwrap().head.seq, 4);
}

#[test]
fn an_unacknowledged_cut_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("relay.db");
    let mut all = Team::new();
    all.remove();
    let before = owed(&all.team);
    all.team
        .conn
        .backup("main", &path, None::<fn(rusqlite::backup::Progress)>)
        .expect("the storage is copied to disk");
    all.team.conn = rusqlite::Connection::open(&path).unwrap();
    assert_eq!(owed(&all.team), before);
    assert_eq!(before.len(), 1);
}

#[test]
fn a_computer_cut_by_its_team_reports_and_is_recorded_as_one_the_folder_removed() {
    let all = Team::new();
    all.remove();
    all.deliver();
    assert_eq!(writes(&all.folder, 2), 403);
    assert_eq!(post(&all.folder, 2, b"sealed".to_vec()), 200);
    let held = receipts(&all.folder, 1);
    for marks in [&held.removed, &held.first_refused] {
        let marks: Vec<_> = marks.iter().map(|m| (m.key, m.until_seq)).collect();
        assert_eq!(marks, [(public(2), 1)]);
    }
    assert_eq!(held.receipts.len(), 1);
}

#[test]
fn a_recovery_key_dropped_after_a_removal_reads_nothing() {
    let all = Team::new();
    let entries = all.folder.entries(1, 1, 1);
    assert_eq!(all.folder.commit(1, entries, None), 200);
    let order = Cut {
        key: public(3),
        restore: false,
        version: 9,
        held: true,
    };
    all.folder.atomically(|db| cut(db, NOW, &order)).unwrap();
    let keys = [listed(1, Right::Admin), listed(2, Right::Write)];
    let without = Some(write(1, 1, &keys));
    assert_eq!(all.folder.commit(1, Vec::new(), without), 200);
    assert_eq!(reads(&all.folder, 3), Err(403));
}

/// A list past its most leaves out who was removed longest ago.
#[test]
fn a_removed_key_a_list_leaves_out_stays_shut_out() {
    let all = Team::new();
    all.remove();
    all.deliver();
    all.team_write(2, &[]);
    all.deliver();
    let seen = reads(&all.team, 2);
    assert_eq!(writes(&all.team, 2), 403);
    assert_eq!(writes(&all.folder, 2), 403);
    assert_eq!(
        seen,
        Ok(2),
        "it still reads up to its removal, and so learns of it"
    );

    let folder = Team::new().folder;
    let with = |version, others: &[Listed]| {
        let keys = [&[listed(1, Right::Admin)], others].concat();
        assert_eq!(
            folder.commit(1, Vec::new(), Some(write(version, 1, &keys))),
            200
        );
    };
    with(1, &[listed(2, folder.removed(1))]);
    with(2, &[]);
    assert_eq!(writes(&folder, 2), 403);
    assert_eq!(reads(&folder, 2), Err(403));
}
