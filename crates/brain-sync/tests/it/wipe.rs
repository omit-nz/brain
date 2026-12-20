//! The person's yes to a wipe, and the wipe in progress.

use brain_sync::state::WipeRecord;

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

    state.finish_wipe(LOG).unwrap();
    assert_eq!(state.wipe(LOG).unwrap(), None);
    assert!(state.wipes().unwrap().is_empty());
    // No path of the finished wipe is left to join the next one.
    state.start_wipe(LOG, 20).unwrap();
    assert!(state.wipe(LOG).unwrap().unwrap().paths.is_empty());
}
