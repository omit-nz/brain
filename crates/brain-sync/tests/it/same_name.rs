//! Two notes of one name, or of names a disk that ignores case takes for one.

use std::collections::HashSet;
use std::fs;

use brain_wire::Id;

use crate::pass::{Pass, moved, pass, put};
use crate::support::{FILE, FILE_2, LOG};

/// Each row has a file of its own.
fn one_file_each(p: &Pass) {
    let rows = p.state.files(LOG).unwrap();
    let paths: HashSet<_> = rows.iter().map(|row| &row.path).collect();
    assert_eq!(paths.len(), rows.len(), "{rows:?}");
}

/// Synced notes whose names differ only in case, which only a disk that tells case apart holds:
/// made by hand, since a pull itself never writes a second one.
#[cfg(target_os = "linux")]
fn beside(p: &Pass, notes: &[(Id, String, String)]) {
    use brain_sync::{Intent, Origin};

    let row = |(file, path, body): &(Id, String, String)| Intent {
        file: *file,
        path: path.clone(),
        version: 1,
        body_hash: crate::pass::sha(body),
        replaces_hash: None,
        body: Some(body.clone().into()),
        origin: Origin::Local,
    };
    let rows: Vec<_> = notes.iter().map(row).collect();
    let files: Vec<Id> = notes.iter().map(|(file, ..)| *file).collect();
    p.state.intend(LOG, &rows).unwrap();
    p.state.written(LOG, &files, None).unwrap();
    for (_, path, body) in notes {
        p.write(path, body);
    }
}

/// The person's rename makes `A.md` this note's name, and `a.md` is still the other's.
#[cfg(target_os = "linux")]
#[test]
fn a_note_renamed_beside_another_is_not_written_over_it() {
    let p = pass();
    p.arrive(vec![
        put(1, FILE, "c.md", "first\n"),
        put(2, FILE_2, "a.md", "second\n"),
    ]);
    fs::rename(p.folder.join("c.md"), p.folder.join("A.md")).unwrap();

    let got = p.arrive(vec![moved(3, FILE, "a.md")]);

    assert!(got.conflicts.is_empty(), "{:?}", got.conflicts);
    assert_eq!(p.read("a.md"), "second\n");
    assert_eq!(p.files().len(), 2, "{:?}", p.files());
    one_file_each(&p);
}

/// Which of two rows owned a name was the order of a map, so one pull moves many pairs: each has
/// an even chance of showing it, and all 64 together leave none of missing it.
#[cfg(target_os = "linux")]
#[test]
fn a_note_is_not_written_over_by_one_whose_name_differs_in_case() {
    let p = pass();
    let id = |n: u8, side: u8| Id([n + 1, side, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7]);
    let pairs = 0..64;
    let notes: Vec<_> = pairs
        .clone()
        .flat_map(|n| {
            [
                (id(n, 1), format!("a{n}.md"), format!("first {n}\n")),
                (id(n, 2), format!("A{n}.md"), format!("second {n}\n")),
            ]
        })
        .collect();
    beside(&p, &notes);

    let moves = pairs.map(|n| moved(2 + u64::from(n), id(n, 1), &format!("A{n}.md")));
    let got = p.arrive(moves.collect());

    assert!(got.conflicts.is_empty(), "{:?}", got.conflicts);
    one_file_each(&p);
    for row in p.state.files(LOG).unwrap() {
        let (_, _, body) = notes.iter().find(|(file, ..)| *file == row.file).unwrap();
        assert_eq!(p.read(&row.path), *body);
    }
    assert!(p.changes().is_empty());
}
