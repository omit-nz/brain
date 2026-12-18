//! The rows of synced files: the intent, the mark that it is written, the merge base, and the
//! marks of what brain's own hook or capture wrote.

use std::path::Path;

use brain_sync::state::{FileRow, Intent, Origin};
use brain_wire::Id;
use rusqlite::Connection;

use crate::support::{FILE, FILE_2, LOG, OTHER, open};

fn intent(file: Id, path: &str, version: u64) -> Intent {
    Intent {
        file,
        path: path.into(),
        version,
        body_hash: [9; 32],
        replaces_hash: None,
        body: Some(b"text".to_vec()),
        origin: Origin::Received,
    }
}

#[test]
fn an_intent_is_unwritten_until_it_is_marked() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    let mut replaces = intent(FILE_2, "b.md", 4);
    replaces.replaces_hash = Some([8; 32]);
    replaces.origin = Origin::Local;
    replaces.body = None;
    state
        .intend(LOG, &[intent(FILE, "a.md", 3), replaces])
        .unwrap();

    let a = state.file(LOG, FILE).unwrap().unwrap();
    assert_eq!(
        a,
        FileRow {
            log: LOG,
            file: FILE,
            path: "a.md".into(),
            version: 3,
            body_hash: [9; 32],
            replaces_hash: None,
            body: Some(b"text".to_vec()),
            origin: Origin::Received,
            written: false,
        }
    );
    let b = state.file(LOG, FILE_2).unwrap().unwrap();
    assert_eq!(b.replaces_hash, Some([8; 32]));
    assert_eq!(b.origin, Origin::Local);
    assert_eq!(b.body, None);
    assert!(!b.written);

    state.written(LOG, &[FILE], None).unwrap();
    assert!(state.file(LOG, FILE).unwrap().unwrap().written);
    assert!(!state.file(LOG, FILE_2).unwrap().unwrap().written);
    assert_eq!(state.files(LOG).unwrap().len(), 2);
    assert!(state.files(OTHER).unwrap().is_empty());
}

#[test]
fn a_batch_moves_the_cursor_only_when_it_is_told_to() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.intend(LOG, &[intent(FILE, "a.md", 3)]).unwrap();
    state.written(LOG, &[FILE], None).unwrap();
    assert_eq!(state.cursor(LOG).unwrap(), 0);
    state.intend(LOG, &[intent(FILE, "a.md", 7)]).unwrap();
    state.written(LOG, &[FILE], Some(7)).unwrap();
    assert_eq!(state.cursor(LOG).unwrap(), 7);
}

#[test]
fn a_new_intent_over_a_row_replaces_it_and_leaves_it_unwritten() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.intend(LOG, &[intent(FILE, "a.md", 3)]).unwrap();
    state.written(LOG, &[FILE], None).unwrap();
    let mut newer = intent(FILE, "a.md", 4);
    newer.body_hash = [6; 32];
    newer.replaces_hash = Some([9; 32]);
    state.intend(LOG, &[newer]).unwrap();
    let row = state.file(LOG, FILE).unwrap().unwrap();
    assert_eq!(
        (row.version, row.body_hash, row.written),
        (4, [6; 32], false)
    );
    assert_eq!(row.replaces_hash, Some([9; 32]));
}

#[test]
fn a_batch_with_a_row_it_cannot_take_records_none_of_it() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    let err = state.intend(LOG, &[intent(FILE, "a.md", 3), intent(FILE_2, "", 4)]);
    assert!(err.is_err());
    assert!(state.files(LOG).unwrap().is_empty());
}

#[test]
fn marking_a_file_with_no_row_marks_nothing_and_moves_no_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.intend(LOG, &[intent(FILE, "a.md", 3)]).unwrap();
    assert!(state.written(LOG, &[FILE, FILE_2], Some(9)).is_err());
    assert!(!state.file(LOG, FILE).unwrap().unwrap().written);
    assert_eq!(state.cursor(LOG).unwrap(), 0);
}

#[test]
fn a_version_no_row_can_hold_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    assert!(
        state
            .intend(LOG, &[intent(FILE, "a.md", u64::MAX)])
            .is_err()
    );
}

#[test]
fn forgetting_a_file_and_clearing_its_merge_base_are_different() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state
        .intend(LOG, &[intent(FILE, "a.md", 3), intent(FILE_2, "b.md", 3)])
        .unwrap();
    state.clear_merge_base(LOG, FILE).unwrap();
    let row = state.file(LOG, FILE).unwrap().unwrap();
    assert_eq!((row.body, row.path.as_str()), (None, "a.md"));
    state.forget_file(LOG, FILE_2).unwrap();
    assert_eq!(state.file(LOG, FILE_2).unwrap(), None);
}

#[test]
fn a_cleared_merge_base_leaves_the_wal_too() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.intend(LOG, &[intent(FILE, "a.md", 3)]).unwrap();
    state.clear_merge_base(LOG, FILE).unwrap();
    let wal = dir.path().join("sync.db-wal");
    assert!(std::fs::metadata(&wal).unwrap().len() > 0);
    state.forget_wal().unwrap();
    assert_eq!(std::fs::metadata(&wal).unwrap().len(), 0);
}

#[test]
fn every_id_in_a_row_is_32_lowercase_hex() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.intend(LOG, &[intent(FILE, "a.md", 3)]).unwrap();
    state.set_folder(LOG, Path::new("/notes/shared")).unwrap();
    let conn = Connection::open(dir.path().join("sync.db")).unwrap();
    for sql in [
        "SELECT log FROM files",
        "SELECT file FROM files",
        "SELECT log FROM folders",
    ] {
        let text: String = conn.query_row(sql, [], |r| r.get(0)).unwrap();
        assert_eq!(text.len(), 32, "{sql}");
        assert!(
            text.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
    }
}

#[test]
fn an_agent_write_is_known_by_its_path_and_its_hash() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.record_agent_write("n/a.md", [1; 32]).unwrap();
    assert!(state.is_agent_write("n/a.md", [1; 32]).unwrap());
    assert!(!state.is_agent_write("n/a.md", [2; 32]).unwrap());
    assert!(!state.is_agent_write("n/b.md", [1; 32]).unwrap());
}

#[test]
fn a_path_has_one_mark_and_a_later_write_replaces_it() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.record_agent_write("n/a.md", [1; 32]).unwrap();
    state.record_agent_write("n/a.md", [2; 32]).unwrap();
    assert!(!state.is_agent_write("n/a.md", [1; 32]).unwrap());
    assert!(state.is_agent_write("n/a.md", [2; 32]).unwrap());
}

#[test]
fn a_mark_is_gone_once_the_pass_that_pushed_it_forgets_it() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.record_agent_write("n/a.md", [1; 32]).unwrap();
    state.record_agent_write("n/b.md", [1; 32]).unwrap();
    state.forget_agent_write("n/a.md").unwrap();
    assert!(!state.is_agent_write("n/a.md", [1; 32]).unwrap());
    assert!(state.is_agent_write("n/b.md", [1; 32]).unwrap());
}
