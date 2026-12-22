//! Two notes of one name, or of names a disk that ignores case takes for one.

use std::collections::HashSet;
use std::fs;

use brain_seal::Act;
use brain_sync::{Applied, Intent, Origin};
use brain_wire::Id;

use crate::pass::{Pass, applied, deleted, moved, pass, put, sha};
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
    let row = |(file, path, body): &(Id, String, String)| Intent {
        file: *file,
        path: path.clone(),
        version: 1,
        body_hash: sha(body),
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

const FILE_3: Id = Id([5; 16]);

/// Sends what a pass finds here, and records it as `push` does. The log goes on after `seq`.
fn send(p: &Pass, seq: u64) -> Vec<Applied> {
    let mut sent = Vec::new();
    for local in p.changes() {
        let (file, path) = (local.file.0, local.path.clone());
        let base = local.base;
        let act = match (&local.body, base) {
            (Some(_), base) => Act::Put {
                file,
                base,
                blob: [0; 32],
                path,
            },
            (None, Some(base)) if local.moved => Act::Move { file, base, path },
            (None, base) => Act::Delete {
                file,
                base: base.unwrap(),
            },
        };
        let body = local.body.map(|body| String::from_utf8(body).unwrap());
        let held = p.state.file(LOG, local.file).unwrap();
        let version = seq + 1;
        if matches!(act, Act::Delete { .. }) {
            p.state.forget_file(LOG, local.file).unwrap();
        } else {
            let text = body
                .clone()
                .or_else(|| Some(String::from_utf8(held.as_ref()?.body.clone()?).unwrap()));
            let text = text.unwrap();
            let row = Intent {
                file: local.file,
                path: local.path,
                version,
                body_hash: sha(&text),
                replaces_hash: Some(sha(&text)),
                body: Some(text.into()),
                origin: held.map_or(Origin::Local, |row| row.origin),
            };
            p.state.intend(LOG, &[row]).unwrap();
            p.state.written(LOG, &[local.file], None).unwrap();
        }
        sent.push(applied(version, act, body.as_deref()));
    }
    sent
}

/// Every note by its name.
fn notes(p: &Pass) -> Vec<(String, String)> {
    let read = |name: String| (name.clone(), p.read(&name));
    p.files().into_iter().map(read).collect()
}

fn named(notes: &[(&str, &str)]) -> Vec<(String, String)> {
    let own = |(name, body): &(&str, &str)| (name.to_string(), body.to_string());
    notes.iter().map(own).collect()
}

fn mv(p: &Pass, from: &str, to: &str) {
    fs::rename(p.folder.join(from), p.folder.join(to)).unwrap();
}

/// Edited here while off; a teammate renamed it and made another note of its old name. The edit
/// is a new note, which the log has not named, so it is the later one.
#[test]
fn an_unsent_note_gives_its_name_to_the_one_the_log_named() {
    let (off, on) = (pass(), pass());
    for p in [&off, &on] {
        p.arrive(vec![put(1, FILE, "a.md", "one\n")]);
    }
    off.write("a.md", "one\nOFF\n");
    let theirs = vec![moved(2, FILE, "b.md"), put(3, FILE_2, "a.md", "ON\n")];
    on.arrive(theirs.clone());

    off.arrive(theirs);
    let sent = send(&off, 3);

    assert_eq!(sent.len(), 1, "{sent:?}");
    on.arrive(sent.clone());
    off.arrive(sent);
    let all = named(&[
        ("a (2).md", "one\nOFF\n"),
        ("a.md", "ON\n"),
        ("b.md", "one\n"),
    ]);
    assert_eq!((notes(&off), notes(&on)), (all.clone(), all));
    assert!(off.changes().is_empty() && on.changes().is_empty());
}

/// The rename is not sent yet, so the arriving note was named first.
#[test]
fn a_note_renamed_here_gives_its_name_to_one_that_arrives_new() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "one\n")]);
    mv(&p, "a.md", "b.md");
    let got = p.arrive(vec![put(2, FILE_2, "b.md", "theirs\n")]);
    assert!(got.conflicts.is_empty());
    let all = named(&[("b (2).md", "one\n"), ("b.md", "theirs\n")]);
    assert_eq!(notes(&p), all);
    let sent = send(&p, 2);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(matches!(&sent[0].change.act, Act::Move { path, .. } if path == "b (2).md"));
}

/// What the log says gives the same names whether it is read an entry at a time or at once.
#[test]
fn a_pull_of_many_changes_names_the_notes_as_many_pulls_do() {
    let first = || {
        vec![
            put(1, FILE, "a.md", "one\n"),
            put(2, FILE_2, "c.md", "two\n"),
        ]
    };
    let logs = [
        // The name is freed by a note whose last change comes after.
        vec![
            moved(3, FILE, "b.md"),
            moved(4, FILE_2, "a.md"),
            put(5, FILE, "b.md", "one more\n"),
        ],
        // Freed, taken, and the freed one deleted at last.
        vec![
            moved(3, FILE, "b.md"),
            put(4, FILE_3, "a.md", "three\n"),
            deleted(5, FILE),
        ],
        // The two swap their names.
        vec![
            moved(3, FILE, "t.md"),
            moved(4, FILE_2, "a.md"),
            moved(5, FILE, "c.md"),
        ],
    ];
    for log in logs {
        let (each, once) = (pass(), pass());
        each.arrive(first());
        once.arrive(first());
        for change in log.clone() {
            each.arrive(vec![change]);
        }
        let got = once.arrive(log.clone());
        assert!(got.conflicts.is_empty(), "{log:?}");
        assert_eq!(notes(&once), notes(&each), "{log:?}");
        assert!(!once.files().iter().any(|f| f.contains("(2)")), "{log:?}");
        assert!(once.changes().is_empty(), "{log:?}");
        one_file_each(&once);
    }
}

/// What is at the name cannot be read, so its delete waits, and so does the note that takes it.
#[test]
fn a_name_that_cannot_be_freed_yet_is_taken_once_it_is() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "one\n")]);
    fs::remove_file(p.folder.join("a.md")).unwrap();
    fs::create_dir(p.folder.join("a.md")).unwrap();
    let theirs = || vec![deleted(2, FILE), put(3, FILE_2, "a.md", "two\n")];
    p.arrive(theirs());
    assert_eq!(p.state.cursor(LOG).unwrap(), 1);
    fs::remove_dir(p.folder.join("a.md")).unwrap();
    p.arrive(theirs());
    assert_eq!(p.state.cursor(LOG).unwrap(), 3);
    assert_eq!(notes(&p), named(&[("a.md", "two\n")]));
}

/// A freed name is sent as freed before another note is sent under it.
#[test]
fn a_name_is_given_up_in_the_log_before_it_is_taken() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "one\n")]);
    fs::remove_file(p.folder.join("a.md")).unwrap();
    p.write("A.md", "new\n");
    let found = p.changes();
    let order: Vec<_> = found.iter().map(|c| (c.path.as_str(), c.base)).collect();
    assert_eq!(order, [("a.md", Some(1)), ("A.md", None)]);
}

/// A disk that tells case apart lets the person make one; no other computer may hold both.
#[cfg(target_os = "linux")]
#[test]
fn a_new_or_renamed_note_is_never_sent_under_a_name_another_has_in_another_case() {
    let p = pass();
    p.arrive(vec![
        put(1, FILE, "a.md", "one\n"),
        put(2, FILE_2, "c.md", "two\n"),
    ]);
    mv(&p, "c.md", "A.md");
    p.write("\u{e1}.md", "x\n");
    p.write("\u{c1}.md", "y\n");
    let sent = send(&p, 2);
    assert_eq!(sent.len(), 3, "{sent:?}");
    assert_eq!(
        p.files(),
        ["A (2).md", "a.md", "\u{c1}.md", "\u{e1} (2).md"]
    );
    assert!(p.changes().is_empty());
}

/// Two new notes, or one renamed onto the other's name, still both there after each death.
#[test]
fn a_note_that_stepped_aside_before_a_death_is_sent_once() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "one\n")]);
    p.write("a.md", "mine\n");
    // The copy is recorded, and its file renamed, and no more.
    p.arrive(vec![moved(2, FILE, "b.md")]);
    mv(&p, "a.md", "a (2).md");
    p.arrive(vec![put(3, FILE_2, "a.md", "theirs\n")]);
    let sent = send(&p, 3);
    assert_eq!(sent.len(), 1, "{sent:?}");
    let all = named(&[
        ("a (2).md", "mine\n"),
        ("a.md", "theirs\n"),
        ("b.md", "one\n"),
    ]);
    assert_eq!(notes(&p), all);
}

/// Computers that write, rename and delete notes of a few names, and sync when they please. Once
/// all is sent and read, each holds the same notes, and so does one that reads the log at once, and a
/// text that no one wrote over or deleted is still there.
#[test]
fn computers_in_any_order_end_with_the_same_notes() {
    for run in 0u64..12 {
        let mut seed = run.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut pick = |most: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) as usize % most
        };
        let all = [pass(), pass(), pass()];
        let mut log: Vec<Applied> = Vec::new();
        let mut told = Vec::new();
        // Each text no one wrote over or deleted where they saw it.
        let mut kept = HashSet::new();
        let sync = |p: &Pass, log: &mut Vec<Applied>| {
            let cursor = p.state.cursor(LOG).unwrap();
            let new: Vec<_> = log.iter().filter(|a| a.seq > cursor).cloned().collect();
            if !new.is_empty() {
                p.arrive(new);
            }
            let head = log.last().map_or(1, |a| a.seq);
            log.extend(send(p, head));
        };
        for step in 0..40 {
            let on = pick(3);
            let (p, names) = (&all[on], ["a.md", "b.md", "A.md", "c.md"]);
            let to = names[pick(names.len())];
            let held = p.files();
            let from = (!held.is_empty()).then(|| held[pick(held.len())].clone());
            let text = format!("{run} {step}\n");
            match (pick(8), from) {
                (0 | 1, _) if !p.folder.join(to).exists() => {
                    p.write(to, &text);
                    kept.insert(text);
                    told.push(format!("{on}: new {to} {step}"));
                }
                (2, Some(from)) => {
                    kept.remove(&p.read(&from));
                    p.write(&from, &text);
                    kept.insert(text);
                    told.push(format!("{on}: edit {from} {step}"));
                }
                (3 | 4, Some(from)) if !p.folder.join(to).exists() => {
                    mv(p, &from, to);
                    told.push(format!("{on}: {from} to {to}"));
                }
                (5, Some(from)) if pick(2) == 0 && held.len() > 1 => {
                    kept.remove(&p.read(&from));
                    fs::remove_file(p.folder.join(&from)).unwrap();
                    told.push(format!("{on}: delete {from}"));
                }
                (6 | 7, _) => {
                    sync(p, &mut log);
                    told.push(format!("{on}: sync, {:?}", p.files()));
                }
                _ => {}
            }
        }
        for _ in 0..3 {
            for p in &all {
                sync(p, &mut log);
            }
        }
        let sent = log.len();
        let new = pass();
        sync(&new, &mut log);
        let shown = || {
            let entries: Vec<_> = log.iter().map(|a| (a.seq, &a.change.act)).collect();
            format!("run {run}\n{}\n{entries:#?}", told.join("\n"))
        };
        for p in all.iter().chain([&new]) {
            assert_eq!(notes(p), notes(&all[0]), "{}", shown());
            assert!(p.changes().is_empty(), "{}", shown());
        }
        assert_eq!(log.len(), sent, "{}", shown());
        let texts: Vec<_> = notes(&new).into_iter().map(|(_, text)| text).collect();
        let once: HashSet<_> = texts.iter().cloned().collect();
        let lost: Vec<_> = kept.difference(&once).collect();
        assert!(lost.is_empty(), "{lost:?} {}", shown());
    }
}
