//! The rows of synced files: the intent, the mark that it is written, the merge base, and the
//! marks of what brain's own hook or capture wrote.

use std::path::Path;

use brain_sync::state::{FileRow, Intent, Origin};
use brain_wire::{Head, Id};
use rusqlite::Connection;

use crate::support::{FILE, FILE_2, LOG, OTHER, at, open};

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

/// The head the relay last showed, which a cursor does not pass.
fn seen(seq: u64) -> Head {
    Head { seq, hash: [1; 32] }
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
            behind: false,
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
    state.raise_high_water(LOG, seen(7)).unwrap();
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
fn a_written_row_does_not_go_back_to_unwritten_at_its_own_version() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    let mut first = intent(FILE, "a.md", 3);
    first.replaces_hash = Some([8; 32]);
    state.intend(LOG, &[first]).unwrap();
    state.written(LOG, &[FILE], None).unwrap();
    let landed = state.file(LOG, FILE).unwrap().unwrap();

    let mut again = intent(FILE, "a.md", 3);
    again.replaces_hash = Some([9; 32]);
    again.body = None;
    state.intend(LOG, &[again]).unwrap();
    assert_eq!(state.file(LOG, FILE).unwrap().unwrap(), landed);
}

#[test]
fn a_written_row_does_not_go_to_other_text_of_its_version_or_to_an_older_one() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.intend(LOG, &[intent(FILE, "a.md", 3)]).unwrap();
    state.written(LOG, &[FILE], None).unwrap();
    let landed = state.file(LOG, FILE).unwrap().unwrap();

    let mut other_text = intent(FILE, "a.md", 3);
    other_text.body_hash = [6; 32];
    let other_path = intent(FILE, "b.md", 3);
    let older = intent(FILE, "a.md", 2);
    for refused in [other_text, other_path, older] {
        // The batch is all or none, so the good row beside it is not recorded either.
        let batch = [intent(FILE_2, "c.md", 4), refused];
        assert!(state.intend(LOG, &batch).is_err(), "{:?}", batch[1]);
        assert_eq!(state.files(LOG).unwrap(), std::slice::from_ref(&landed));
    }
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

fn holds(file: &Path, text: &[u8]) -> bool {
    std::fs::read(file)
        .unwrap_or_default()
        .windows(text.len())
        .any(|w| w == text)
}

#[test]
fn a_cleared_merge_base_leaves_no_text_in_the_file_or_the_wal() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    let mut row = intent(FILE, "a.md", 3);
    row.body = Some(b"PLAINTEXT-MARKER-OF-A-NOTE".to_vec());
    state.intend(LOG, &[row]).unwrap();
    let (db, wal) = (dir.path().join("sync.db"), dir.path().join("sync.db-wal"));
    assert!(
        holds(&wal, b"PLAINTEXT-MARKER-OF-A-NOTE"),
        "the marker is written"
    );
    state.clear_merge_base(LOG, FILE).unwrap();
    state.forget_wal().unwrap();
    assert_eq!(std::fs::metadata(&wal).unwrap().len(), 0);
    assert!(!holds(&db, b"PLAINTEXT-MARKER-OF-A-NOTE"));
    assert!(!holds(&wal, b"PLAINTEXT-MARKER-OF-A-NOTE"));
}

#[test]
fn forgetting_a_log_drops_its_file_rows_and_no_other_logs() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.intend(LOG, &[intent(FILE, "a.md", 3)]).unwrap();
    state.intend(OTHER, &[intent(FILE, "a.md", 3)]).unwrap();
    state.forget_log(LOG).unwrap();
    assert!(state.files(LOG).unwrap().is_empty());
    assert_eq!(state.files(OTHER).unwrap().len(), 1);
}

#[test]
fn the_cursor_waits_for_the_file_and_a_pass_of_control_entries_moves_it_alone() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.raise_high_water(LOG, seen(4)).unwrap();
    // Control entries only: no file, so the cursor moves by `written` with none.
    state.written(LOG, &[], Some(2)).unwrap();
    assert_eq!(state.cursor(LOG).unwrap(), 2);
    state.intend(LOG, &[intent(FILE, "a.md", 3)]).unwrap();
    assert!(state.set_cursor(LOG, 3).is_err());
    assert!(state.written(LOG, &[], Some(4)).is_err());
    assert_eq!(state.cursor(LOG).unwrap(), 2);
    state.written(LOG, &[FILE], Some(3)).unwrap();
    assert_eq!(state.cursor(LOG).unwrap(), 3);
}

#[test]
fn every_id_in_a_row_is_32_lowercase_hex() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.intend(LOG, &[intent(FILE, "a.md", 3)]).unwrap();
    state
        .set_folder(LOG, at(Path::new("/notes"), "shared"))
        .unwrap();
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
    state.forget_agent_write("n/a.md", [1; 32]).unwrap();
    assert!(!state.is_agent_write("n/a.md", [1; 32]).unwrap());
    assert!(state.is_agent_write("n/b.md", [1; 32]).unwrap());
}

/// The hook marks a second write of a path while the pass that pushed the first is still going;
/// that pass forgets the version it pushed, and the second write is still an agent's.
#[test]
fn a_pass_forgets_the_version_it_pushed_and_not_a_later_write() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    state.record_agent_write("n/a.md", [1; 32]).unwrap();
    state.record_agent_write("n/a.md", [2; 32]).unwrap();
    state.forget_agent_write("n/a.md", [1; 32]).unwrap();
    assert!(state.is_agent_write("n/a.md", [2; 32]).unwrap());
    state.forget_agent_write("n/a.md", [2; 32]).unwrap();
    assert!(!state.is_agent_write("n/a.md", [2; 32]).unwrap());
}

#[test]
fn an_unwritten_row_takes_a_new_intent_of_its_own_or_an_older_version() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    let mut crashed = intent(FILE, "a.md", 3);
    crashed.replaces_hash = Some([8; 32]);
    state.intend(LOG, &[crashed]).unwrap();

    // The pass died before the write was marked: the next pass reads the disk again and intends
    // again, and the row must take that, not refuse it and hold the cursor.
    for (version, replaces) in [(3, [9; 32]), (2, [7; 32])] {
        let mut again = intent(FILE, "a.md", version);
        again.replaces_hash = Some(replaces);
        state.intend(LOG, &[again]).unwrap();
        let row = state.file(LOG, FILE).unwrap().unwrap();
        assert_eq!(
            (row.version, row.replaces_hash, row.written),
            (version, Some(replaces), false)
        );
    }
}

#[test]
fn unsettling_a_written_row_makes_its_text_what_the_file_held() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    let mut first = intent(FILE, "a.md", 3);
    first.replaces_hash = Some([8; 32]);
    state.intend(LOG, &[first]).unwrap();
    state.written(LOG, &[FILE], None).unwrap();

    state.unsettle(LOG, FILE).unwrap();
    let row = state.file(LOG, FILE).unwrap().unwrap();
    assert_eq!((row.replaces_hash, row.written), (Some([9; 32]), false));
}

#[test]
fn unsettling_an_unwritten_row_keeps_what_it_says_the_file_held() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    let mut first = intent(FILE, "a.md", 3);
    first.replaces_hash = Some([8; 32]);
    state.intend(LOG, &[first]).unwrap();

    state.unsettle(LOG, FILE).unwrap();
    let row = state.file(LOG, FILE).unwrap().unwrap();
    assert_eq!((row.replaces_hash, row.written), (Some([8; 32]), false));
}

#[test]
fn unsettling_a_file_with_no_row_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let state = open(dir.path());
    assert!(state.unsettle(LOG, FILE).is_err());
}
