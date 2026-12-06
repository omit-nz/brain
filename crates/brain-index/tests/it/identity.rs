use std::collections::HashSet;

use brain_index::identity::{Held, Seen, Step, claim};
use brain_platform::fs::FileId;
use uuid::Uuid;

/// The SHA-256 of "a.md", worked out with `shasum -a 256`.
const A_MD_HASHED: &str = "sha256:fecccc97532467adbf93017b357c8b17e0c75527df76a143de5cfecc2613f615";

fn u(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn hash(b: u8) -> [u8; 32] {
    [b; 32]
}

fn file(n: u128) -> Option<FileId> {
    Some(FileId {
        volume: 7,
        file: n,
        birth_ns: 1_764_000_000_000_000_000 + n as i128,
    })
}

fn held(id: u128, path: &str, h: u8, f: Option<FileId>, here: bool) -> Held {
    Held {
        id: u(id),
        path: path.into(),
        path_hashed: false,
        file_hash: hash(h),
        file: f,
        here_last_pass: here,
        ids: Vec::new(),
    }
}

fn seen(path: &str, h: u8, f: Option<FileId>) -> Seen {
    Seen {
        path: path.into(),
        file_hash: hash(h),
        size: 100,
        file: f,
        frontmatter_id: None,
    }
}

fn carrying(mut s: Seen, id: Uuid) -> Seen {
    s.frontmatter_id = Some(id);
    s
}

/// `claim` with new ids 1001, 1002, ... in the order it asks for them.
fn run(held: &[Held], seen: &[Seen]) -> Vec<(Uuid, Step)> {
    let mut n = 1000;
    let claimed = claim(held, seen, &HashSet::new(), || {
        n += 1;
        u(n)
    });
    assert_eq!(
        claimed.iter().map(|c| c.seen).collect::<Vec<_>>(),
        (0..seen.len()).collect::<Vec<_>>(),
        "one claim per file, in order"
    );
    claimed.into_iter().map(|c| (c.id, c.step)).collect()
}

#[test]
fn the_same_path_and_bytes_keep_the_record() {
    let got = run(
        &[held(1, "a.md", 1, file(1), true)],
        &[seen("a.md", 1, file(1))],
    );
    assert_eq!(got, [(u(1), Step::SamePathSameHash)]);
}

#[test]
fn a_place_held_twice_goes_to_the_one_here() {
    let got = run(
        &[
            held(1, "a.md", 1, None, false),
            held(2, "a.md", 1, None, true),
        ],
        &[seen("a.md", 1, None)],
    );
    assert_eq!(got, [(u(2), Step::SamePathSameHash)]);
}

#[test]
fn a_frontmatter_id_follows_its_note() {
    let mut record = held(1, "a.md", 1, file(1), true);
    record.ids = vec![u(7)];
    let got = run(&[record], &[carrying(seen("b.md", 2, file(9)), u(7))]);
    assert_eq!(got, [(u(1), Step::FrontmatterId)]);
}

#[test]
fn a_pasted_id_does_not_take_a_place_held_here() {
    let got = run(
        &[
            held(1, "a.md", 1, file(1), true),
            held(2, "b.md", 2, file(2), true),
        ],
        &[carrying(seen("b.md", 3, file(2)), u(1))],
    );
    assert_eq!(got, [(u(2), Step::SamePath)]);
}

#[test]
fn a_renamed_note_keeps_its_record_by_its_bytes() {
    let got = run(
        &[held(1, "a.md", 1, file(1), true)],
        &[seen("b.md", 1, file(1))],
    );
    assert_eq!(got, [(u(1), Step::SameHashElsewhere)]);
}

#[test]
fn a_moved_and_edited_note_keeps_its_record_by_its_file() {
    let got = run(
        &[held(1, "a.md", 1, file(1), true)],
        &[seen("b/a.md", 2, file(1))],
    );
    assert_eq!(got, [(u(1), Step::SameFileElsewhere)]);
}

#[test]
fn an_edited_note_keeps_its_record_by_its_place() {
    let got = run(
        &[held(1, "a.md", 1, file(1), true)],
        &[seen("a.md", 2, file(1))],
    );
    assert_eq!(got, [(u(1), Step::SamePath)]);
}

#[test]
fn a_new_note_takes_its_own_id_when_free() {
    let got = run(
        &[held(1, "a.md", 1, file(1), true)],
        &[
            seen("a.md", 1, file(1)),
            carrying(seen("x.md", 3, file(3)), u(42)),
            carrying(seen("y.md", 4, file(4)), u(43)),
            carrying(seen("v.md", 7, file(7)), u(43)),
            seen("z.md", 5, file(5)),
            carrying(seen("w.md", 6, file(6)), u(1)),
        ],
    );
    assert_eq!(
        got,
        [
            (u(1), Step::SamePathSameHash),
            (u(42), Step::New),
            (u(43), Step::New),
            (u(1001), Step::New),
            (u(1002), Step::New),
            (u(1003), Step::New),
        ]
    );
}

#[test]
fn two_copies_of_a_moved_note_are_both_new() {
    let got = run(
        &[held(1, "a.md", 1, None, true)],
        &[seen("b.md", 1, None), seen("c.md", 1, None)],
    );
    assert_eq!(got, [(u(1001), Step::New), (u(1002), Step::New)]);
}

#[test]
fn a_swap_of_two_notes_keeps_both_records() {
    let got = run(
        &[
            held(1, "a.md", 1, file(1), true),
            held(2, "b.md", 2, file(2), true),
        ],
        &[seen("a.md", 2, file(2)), seen("b.md", 1, file(1))],
    );
    assert_eq!(
        got,
        [
            (u(2), Step::SameHashElsewhere),
            (u(1), Step::SameHashElsewhere)
        ]
    );
}

#[test]
fn a_rename_with_an_edit_across_a_copy_keeps_the_record_by_its_file() {
    let got = run(
        &[held(1, "x.md", 1, file(1), true)],
        &[seen("y.md", 2, file(1)), seen("x-copy.md", 1, file(2))],
    );
    assert_eq!(got, [(u(1), Step::SameFileElsewhere), (u(1001), Step::New)]);
    // With no file identity, as on FAT, exFAT or a network share, the bytes decide.
    let got = run(
        &[held(1, "x.md", 1, None, true)],
        &[seen("y.md", 2, None), seen("x-copy.md", 1, None)],
    );
    assert_eq!(got, [(u(1001), Step::New), (u(1), Step::SameHashElsewhere)]);
}

#[test]
fn an_editor_that_replaces_the_file_keeps_the_record() {
    let got = run(
        &[held(1, "n.md", 1, file(1), true)],
        &[seen("n.md", 2, file(2))],
    );
    assert_eq!(got, [(u(1), Step::SamePath)]);
}

#[test]
fn a_duplicated_then_edited_original_keeps_its_record() {
    let got = run(
        &[held(1, "n.md", 1, file(1), true)],
        &[seen("n.md", 2, file(1)), seen("n copy.md", 1, file(2))],
    );
    assert_eq!(got, [(u(1), Step::SamePath), (u(1001), Step::New)]);
}

#[test]
fn a_rotated_note_keeps_its_record() {
    let got = run(
        &[held(1, "today.md", 1, file(1), true)],
        &[
            seen("2026-12-01.md", 2, file(1)),
            seen("today.md", 3, file(2)),
        ],
    );
    assert_eq!(got, [(u(1), Step::SameFileElsewhere), (u(1001), Step::New)]);
}

#[test]
fn a_branch_switch_and_back_keeps_every_record() {
    let mut records = vec![held(1, "n.md", 1, file(1), true)];
    // A checkout rewrites the file: other bytes, a new file each time, then the first bytes again.
    for (h, f) in [(2, 2), (1, 3), (2, 4)] {
        let files = [seen("n.md", h, file(f))];
        let got = run(&records, &files);
        assert_eq!(got[0].0, u(1), "after hash {h}");
        records = vec![held(1, "n.md", h, file(f), true)];
    }
}

#[test]
fn blank_notes_do_not_trade_identities() {
    let mut blank = seen("c.md", 5, None);
    blank.size = 10;
    let got = run(
        &[
            held(1, "a.md", 5, None, false),
            held(2, "b.md", 5, None, false),
        ],
        std::slice::from_ref(&blank),
    );
    assert_eq!(got, [(u(1001), Step::New)]);
    // One record alone is not enough either: under 64 bytes, bytes never move a record.
    let got = run(&[held(1, "a.md", 5, None, false)], &[blank]);
    assert_eq!(got, [(u(1001), Step::New)]);
}

#[test]
fn a_duplicated_id_keeps_the_original_in_either_order() {
    let records = [held(1, "a.md", 1, file(1), true)];
    let original = carrying(seen("a.md", 2, file(1)), u(1));
    let copy = carrying(seen("copy.md", 2, file(2)), u(1));
    let got = run(&records, &[original.clone(), copy.clone()]);
    assert_eq!(got, [(u(1), Step::SamePath), (u(1001), Step::New)]);
    let got = run(&records, &[copy, original]);
    assert_eq!(got, [(u(1001), Step::New), (u(1), Step::SamePath)]);
}

#[test]
fn a_moved_and_rewritten_note_is_one_gone_and_one_new() {
    let got = run(
        &[held(1, "a.md", 1, file(1), true)],
        &[seen("b.md", 2, file(2))],
    );
    assert_eq!(got, [(u(1001), Step::New)]);
}

#[test]
fn a_new_file_at_a_gone_path_is_new() {
    let got = run(
        &[held(1, "a.md", 1, file(1), false)],
        &[seen("a.md", 2, file(2))],
    );
    assert_eq!(got, [(u(1001), Step::New)]);
}

#[test]
fn a_small_gone_note_put_back_returns_by_its_place_and_bytes() {
    let mut record = held(1, A_MD_HASHED, 9, None, false);
    record.path_hashed = true;
    let mut back = seen("a.md", 9, None);
    back.size = 20;
    assert_eq!(run(&[record], &[back]), [(u(1), Step::SamePathSameHash)]);
}

/// A new file carrying an id that a record outside `held` holds (another vault's, or one this
/// pass left alone) is a new record under a new id.
#[test]
fn a_new_note_never_takes_an_id_held_elsewhere() {
    let mut file = seen("a.md", 1, None);
    file.frontmatter_id = Some(u(7));
    let claimed = claim(&[], &[file], &HashSet::from([u(7)]), || u(1001));
    assert_eq!((claimed[0].id, claimed[0].step), (u(1001), Step::New));
}
