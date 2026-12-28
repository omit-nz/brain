//! The person's yes to a wipe, and the wipe in progress.

use brain_sync::state::WipeRecord;
use brain_sync::{Intent, Origin};
use brain_wire::Id;

use crate::support::{LOG, OTHER, open};

#[test]
fn the_first_yes_is_the_one_kept() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    assert_eq!(state.consent(LOG).unwrap(), None);
    state.record_consent(LOG, 1_000).unwrap();
    state.record_consent(LOG, 2_000).unwrap();
    assert_eq!(state.consent(LOG).unwrap(), Some(1_000));
    assert_eq!(state.consent(OTHER).unwrap(), None);
}

#[test]
fn a_wipe_is_kept_until_its_receipt_is_taken() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    assert_eq!(state.wipe(LOG).unwrap(), None);
    state.start_wipe(LOG, 12).unwrap();
    let started = state.wipe(LOG).unwrap().unwrap();
    assert_eq!(
        (started.removal_seq, started.deleted, started.paths.len()),
        (12, 0, 0)
    );

    let record = WipeRecord {
        log: LOG,
        removal_seq: 12,
        deleted: 2,
        left: 1,
        waiting: 0,
        paths: vec!["a.md".into(), "b/c.md".into()],
    };
    state.save_wipe(&record).unwrap();
    // A second start of the same removal changes nothing.
    state.start_wipe(LOG, 12).unwrap();
    assert_eq!(state.wipe(LOG).unwrap().unwrap(), record);
    assert_eq!(state.wipes().unwrap(), std::slice::from_ref(&record));

    // Saving again replaces the paths, it does not add to them.
    let mut fewer = record.clone();
    fewer.paths = vec!["b/c.md".into()];
    state.save_wipe(&fewer).unwrap();
    assert_eq!(state.wipe(LOG).unwrap().unwrap().paths, ["b/c.md"]);

    state.finish_wipe(LOG, 12).unwrap();
    assert_eq!(state.wipe(LOG).unwrap(), None);
    assert!(state.wipes().unwrap().is_empty());
    // No path of the finished wipe is left to join the next one.
    state.start_wipe(LOG, 20).unwrap();
    assert!(state.wipe(LOG).unwrap().unwrap().paths.is_empty());
}

fn record(removal_seq: u64) -> WipeRecord {
    WipeRecord {
        log: LOG,
        removal_seq,
        deleted: 2,
        left: 1,
        waiting: 3,
        paths: vec!["a.md".into()],
    }
}

#[test]
fn a_finished_wipe_does_not_start_again_for_its_removal_or_an_older_one() {
    let dir = tempfile::tempdir().unwrap();
    {
        let state = open(dir.path());
        state.start_wipe(LOG, 12).unwrap();
        state.save_wipe(&record(12)).unwrap();
        state.finish_wipe(LOG, 12).unwrap();
    }
    let state = open(dir.path());
    for removal_seq in [12, 11] {
        assert!(state.start_wipe(LOG, removal_seq).is_err());
        assert_eq!(state.wipe(LOG).unwrap(), None);
    }
    // Forgetting the log, as a way back in does, is no way round it.
    state.forget_log(LOG).unwrap();
    assert!(state.start_wipe(LOG, 12).is_err());
    // A later removal is another wipe, and starts from nothing.
    state.start_wipe(LOG, 20).unwrap();
    let next = state.wipe(LOG).unwrap().unwrap();
    assert_eq!((next.removal_seq, next.deleted), (20, 0));
    assert_eq!((next.left, next.waiting), (0, 0));
    // Another log's wipe is its own.
    state.start_wipe(OTHER, 12).unwrap();
}

#[test]
fn a_running_wipe_does_not_become_another_removals() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.start_wipe(LOG, 12).unwrap();
    state.save_wipe(&record(12)).unwrap();
    for removal_seq in [11, 20] {
        assert!(state.start_wipe(LOG, removal_seq).is_err());
        assert!(state.save_wipe(&record(removal_seq)).is_err());
        assert!(state.finish_wipe(LOG, removal_seq).is_err());
    }
    assert_eq!(state.wipe(LOG).unwrap().unwrap(), record(12));
}

#[test]
fn a_wipe_that_never_started_or_has_finished_is_not_saved() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    assert!(state.save_wipe(&record(12)).is_err());
    assert_eq!(state.wipe(LOG).unwrap(), None);
    state.start_wipe(LOG, 12).unwrap();
    state.finish_wipe(LOG, 12).unwrap();
    assert!(state.save_wipe(&record(12)).is_err());
    assert_eq!(state.wipe(LOG).unwrap(), None);
}

#[test]
fn a_wipe_that_never_started_or_has_finished_does_not_finish() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    assert!(state.finish_wipe(LOG, 12).is_err());
    state.start_wipe(LOG, 12).unwrap();
    state.finish_wipe(LOG, 12).unwrap();
    assert!(state.finish_wipe(LOG, 12).is_err());
}

#[test]
fn a_file_is_dropped_and_counted_only_while_a_wipe_runs() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    let [gone, kept] = [1, 2].map(|n| Id([n; 16]));
    let rows = [gone, kept].map(|file| Intent {
        file,
        path: format!("{}.md", file.0[0]),
        version: 1,
        body_hash: [0; 32],
        replaces_hash: None,
        body: None,
        origin: Origin::Received,
    });
    state.intend(LOG, &rows).unwrap();
    let refused = |left: usize| {
        for deleted in [None, Some("1.md")] {
            assert!(state.wiped_file(LOG, gone, deleted).is_err());
        }
        assert!(state.wipe_counts(LOG, 1, 1).is_err());
        assert_eq!(state.files(LOG).unwrap().len(), left);
    };
    refused(2);

    state.start_wipe(LOG, 12).unwrap();
    state.wiped_file(LOG, gone, Some("1.md")).unwrap();
    state.wiped_file(LOG, kept, None).unwrap();
    state.wipe_counts(LOG, 1, 2).unwrap();
    let wipe = state.wipe(LOG).unwrap().unwrap();
    assert_eq!((wipe.deleted, wipe.left, wipe.waiting), (1, 1, 2));
    assert_eq!(wipe.paths, ["1.md"]);
    assert!(state.files(LOG).unwrap().is_empty());

    state.finish_wipe(LOG, 12).unwrap();
    state.intend(LOG, &rows[..1]).unwrap();
    refused(1);
}
