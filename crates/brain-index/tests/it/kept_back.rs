//! What `Index::kept_back` lists of each filter, for the person: judged as the doors that answer a
//! model judge, and what brain could not judge apart from what a filter matched.

use brain_index::{Index, Query, Scope, Unjudged};

use super::{Fixture, today};

const OPEN: &str = "suppliers/open.md";
const HELD: &str = "suppliers/held.md";

/// What a model's search answers for the word every note here holds.
fn answered(f: &Fixture) -> Vec<String> {
    let idx = f.index();
    idx.as_model().unwrap();
    let q = Query {
        text: "quokka",
        limit: 20,
        kinds: None,
        scope: Scope::Mine,
        rerank: false,
        include_rooms: false,
        today: today(),
    };
    let hits = idx.search(&q, None, None).unwrap().hits;
    let mut found: Vec<String> = hits.into_iter().map(|h| h.path).collect();
    found.sort();
    found
}

/// The paths listed for the one filter there is.
fn no_ai(f: &Fixture, idx: &Index) -> Vec<String> {
    let kept = idx.kept_back(&f.vault()).unwrap();
    let names: Vec<&str> = kept.by_filter.iter().map(|(f, _)| f.name).collect();
    assert_eq!(names, ["no-ai"]);
    kept.by_filter.into_iter().next().unwrap().1
}

/// One untagged note and one tagged `no-ai`, read by a pass.
fn tagged_and_not() -> (Fixture, Index) {
    let f = Fixture::new();
    f.put(OPEN, "quokka open\n");
    f.put(HELD, "quokka held #no-ai\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    (f, idx)
}

#[test]
fn a_filter_lists_the_notes_it_keeps_back_and_a_model_is_answered_the_rest() {
    let (f, idx) = tagged_and_not();
    assert_eq!(no_ai(&f, &idx), [HELD]);
    assert_eq!(idx.kept_back(&f.vault()).unwrap().unjudged, []);
    assert_eq!(answered(&f), [OPEN]);
    // Listing changes nothing this index answers: the person still reads every note.
    assert!(idx.lookup(HELD).unwrap().is_some());
}

#[test]
fn a_file_changed_since_the_last_pass_is_judged_as_it_is_now() {
    let (f, mut idx) = tagged_and_not();
    f.put(OPEN, "quokka open, now #no-ai\n");
    f.put("suppliers/new.md", "quokka new #no-ai\n");
    f.put("suppliers/new-open.md", "quokka new and open\n");
    assert_eq!(no_ai(&f, &idx), [HELD, "suppliers/new.md", OPEN]);
    // Search keeps a tagged row back until a pass reads the file again, so it is still listed.
    f.put(HELD, "quokka held, tag taken out\n");
    assert_eq!(no_ai(&f, &idx), [HELD, "suppliers/new.md", OPEN]);
    assert_eq!(answered(&f), [""; 0]);
    f.pass(&mut idx);
    assert_eq!(no_ai(&f, &idx), ["suppliers/new.md", OPEN]);
    assert_eq!(answered(&f), [HELD, "suppliers/new-open.md"]);
    // A file that is gone holds nothing to keep back, though its row is there until the next pass.
    std::fs::remove_file(f.vault.path().join(OPEN)).unwrap();
    assert_eq!(no_ai(&f, &idx), ["suppliers/new.md"]);
    assert_eq!(idx.kept_back(&f.vault()).unwrap().unjudged, []);
}

/// What brain could not judge, as path and why.
fn unjudged(f: &Fixture, idx: &Index) -> Vec<(String, Unjudged)> {
    idx.kept_back(&f.vault()).unwrap().unjudged
}

#[test]
fn what_brain_could_not_judge_is_listed_apart_and_never_as_no_ai() {
    let f = Fixture::new();
    for name in ["garbled", "none", "other", "both", "open"] {
        f.put(&format!("retainers/{name}.md"), "quokka\n");
    }
    let large = "quokka\n".repeat(400_000);
    f.put("retainers/large.md", &large);
    std::fs::write(f.vault.path().join("retainers/bytes.md"), b"quokka \xff\n").unwrap();
    let mut idx = f.index();
    f.pass(&mut idx);
    for (name, filters) in [
        ("garbled", Some("[\"no-ai\"")),
        ("none", None),
        ("other", Some("[\"another\"]")),
        ("both", Some("[\"another\",\"no-ai\"]")),
    ] {
        let path = format!("retainers/{name}.md");
        let rows = f.sql().execute(
            "UPDATE notes SET filters = ?1 WHERE path = ?2",
            rusqlite::params![filters, path],
        );
        assert_eq!(rows.unwrap(), 1, "{name}");
    }
    assert_eq!(no_ai(&f, &idx), ["retainers/both.md"]);
    let listed: Vec<(String, Unjudged)> = [
        ("retainers/bytes.md", Unjudged::NotUtf8),
        ("retainers/garbled.md", Unjudged::BadList),
        ("retainers/large.md", Unjudged::TooLarge),
        ("retainers/none.md", Unjudged::NoVerdict),
        ("retainers/other.md", Unjudged::UnknownFilter),
    ]
    .map(|(path, why)| (path.to_string(), why))
    .into();
    assert_eq!(unjudged(&f, &idx), listed);
    assert_eq!(answered(&f), ["retainers/open.md"]);
}

/// A folder that cannot be listed, a file that cannot be read and a link are each named, so
/// nothing under them goes missing unsaid.
#[cfg(unix)]
#[test]
fn what_brain_cannot_open_is_named() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.put("retainers/open.md", "quokka\n");
    f.put("retainers/locked.md", "quokka\n");
    f.put("retainers/shut/note.md", "quokka\n");
    f.put("retainers/later/note.md", "quokka\n");
    f.put("retainers/swapped.md", "quokka\n");
    let at = |rel: &str| f.vault.path().join(rel);
    let mode = |rel: &str, bits| {
        std::fs::set_permissions(at(rel), std::fs::Permissions::from_mode(bits)).unwrap()
    };
    mode("retainers/locked.md", 0o000);
    mode("retainers/shut", 0o000);
    // Root reads anything, so there this says nothing.
    if std::fs::File::open(at("retainers/locked.md")).is_ok() {
        return;
    }
    let mut idx = f.index();
    f.pass(&mut idx);
    // Since the pass: a folder shut, and a note's path taken by a link to another.
    mode("retainers/later", 0o000);
    std::fs::remove_file(at("retainers/swapped.md")).unwrap();
    std::os::unix::fs::symlink(at("retainers/open.md"), at("retainers/swapped.md")).unwrap();
    let listed = unjudged(&f, &idx);
    let found = answered(&f);
    mode("retainers/shut", 0o755);
    mode("retainers/later", 0o755);
    let expected: Vec<(String, Unjudged)> = [
        ("retainers/later", Unjudged::Unreadable),
        ("retainers/locked.md", Unjudged::Unreadable),
        ("retainers/shut", Unjudged::Unreadable),
        ("retainers/swapped.md", Unjudged::Link),
    ]
    .map(|(path, why)| (path.to_string(), why))
    .into();
    assert_eq!(listed, expected);
    assert_eq!(found, ["retainers/open.md"]);
}

/// A link is listed where it is named as a note or leads to a folder. Any other was never a note.
#[cfg(unix)]
#[test]
fn a_link_is_listed_only_where_it_could_be_a_note_or_hold_one() {
    let f = Fixture::new();
    f.put("retainers/open.md", "quokka\n");
    f.put("retainers/inner/note.md", "quokka\n");
    f.put("attachments/logo.png", "png\n");
    let at = |rel: &str| f.vault.path().join(rel);
    for (to, link) in [
        ("retainers/inner", "retainers/folder"),
        ("retainers/open.md", "retainers/link.md"),
        ("retainers/gone", "retainers/lost.md"),
        ("attachments/logo.png", "attachments/picture.png"),
        ("retainers/gone", "attachments/nowhere"),
        ("attachments/logo.png/under", "attachments/through"),
    ] {
        std::os::unix::fs::symlink(at(to), at(link)).unwrap();
    }
    let mut idx = f.index();
    f.pass(&mut idx);
    let expected: Vec<(String, Unjudged)> = ["folder", "link.md", "lost.md"]
        .map(|name| (format!("retainers/{name}"), Unjudged::Link))
        .into();
    assert_eq!(unjudged(&f, &idx), expected);
}

/// A link brain cannot follow to its end may lead to a folder, so it is listed.
#[cfg(unix)]
#[test]
fn a_link_that_cannot_be_looked_through_is_listed() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.put("retainers/open.md", "quokka\n");
    f.put("_archive/shut/inner/note.md", "quokka\n");
    f.put("attachments/logo.png", "png\n");
    let at = |rel: &str| f.vault.path().join(rel);
    for (to, link) in [
        ("_archive/shut/inner", "attachments/peek"),
        ("attachments/round", "attachments/about"),
        ("attachments/about", "attachments/round"),
    ] {
        std::os::unix::fs::symlink(at(to), at(link)).unwrap();
    }
    let mut idx = f.index();
    f.pass(&mut idx);
    let mode = |bits| {
        std::fs::set_permissions(at("_archive/shut"), std::fs::Permissions::from_mode(bits))
            .unwrap()
    };
    mode(0o000);
    // Root looks through any folder, so there this says nothing.
    if std::fs::metadata(at("_archive/shut/inner")).is_ok() {
        mode(0o755);
        return;
    }
    let listed = unjudged(&f, &idx);
    mode(0o755);
    let expected: Vec<(String, Unjudged)> = ["about", "peek", "round"]
        .map(|name| (format!("attachments/{name}"), Unjudged::Link))
        .into();
    assert_eq!(listed, expected);
}

/// A pass that cannot read a note drops its verdict and keeps its row, which a model's search then
/// leaves out though the file opens again: it is listed as that, under no filter, until a pass
/// reads it.
#[cfg(unix)]
#[test]
fn a_note_whose_verdict_a_pass_dropped_is_listed_until_one_reads_it() {
    use std::os::unix::fs::PermissionsExt;
    let (f, mut idx) = tagged_and_not();
    let at = f.vault.path().join(OPEN);
    let mode = |bits| std::fs::set_permissions(&at, std::fs::Permissions::from_mode(bits)).unwrap();
    f.put(OPEN, "quokka open, and changed\n");
    mode(0o000);
    // Root reads anything, so there this says nothing.
    if std::fs::File::open(&at).is_ok() {
        return;
    }
    f.pass(&mut idx);
    mode(0o644);
    assert_eq!(
        unjudged(&f, &idx),
        [(OPEN.to_string(), Unjudged::NoVerdict)]
    );
    assert_eq!(no_ai(&f, &idx), [HELD]);
    assert_eq!(answered(&f), [""; 0]);
    f.pass(&mut idx);
    assert_eq!(unjudged(&f, &idx), []);
    assert_eq!(answered(&f), [OPEN]);
}

/// The words brain refuses to list in; an empty listing would read as nothing kept back.
fn refused(f: &Fixture, idx: &Index, vault: &std::path::Path) -> String {
    let vault = brain_note::Vault::open(vault).unwrap();
    match idx.kept_back(&vault) {
        Ok(_) => panic!("listed {}", f.vault.path().display()),
        Err(e) => format!("{e:#}"),
    }
}

#[test]
fn a_vault_no_pass_has_read_where_it_is_now_is_not_listed() {
    let f = Fixture::new();
    f.put(HELD, "quokka held #no-ai\n");
    let mut idx = f.index();
    let unread = refused(&f, &idx, f.vault.path());
    assert!(unread.contains("has not read your notes yet"), "{unread}");
    f.pass(&mut idx);
    let elsewhere = tempfile::tempdir().unwrap();
    let moved = elsewhere.path().join("vault");
    std::fs::rename(f.vault.path(), &moved).unwrap();
    idx.check(&moved).unwrap();
    let said = refused(&f, &idx, &moved);
    assert!(said.contains("has not read it there"), "{said}");
    std::fs::rename(&moved, f.vault.path()).unwrap();
    assert_eq!(no_ai(&f, &idx), [HELD]);
}

#[cfg(unix)]
#[test]
fn a_vault_folder_that_cannot_be_listed_is_not_listed() {
    use std::os::unix::fs::PermissionsExt;
    let (f, idx) = tagged_and_not();
    let mode = |bits| {
        std::fs::set_permissions(f.vault.path(), std::fs::Permissions::from_mode(bits)).unwrap()
    };
    mode(0o100);
    // Root lists any folder, so there this says nothing.
    if std::fs::read_dir(f.vault.path()).is_ok() {
        mode(0o755);
        return;
    }
    let said = idx.kept_back(&f.vault()).err().map(|e| format!("{e:#}"));
    mode(0o755);
    assert!(said.is_some_and(|said| said.contains("cannot list your notes folder")));
}

/// Has the index's row of `rel` name a filter no brain knows.
fn name_another_filter(f: &Fixture, rel: &str) {
    let rows = f.sql().execute(
        "UPDATE notes SET filters = '[\"another\"]' WHERE path = ?1",
        [rel],
    );
    assert_eq!(rows.unwrap(), 1, "{rel}");
}

/// A row the file at `path` never had, under its path spelled in another case.
fn row_spelled(f: &Fixture, path: &str, spelled: &str, filters: &str) {
    let conn = f.sql();
    conn.execute_batch("CREATE TEMP TABLE copied AS SELECT * FROM notes")
        .unwrap();
    conn.execute("DELETE FROM copied WHERE path != ?1", [path])
        .unwrap();
    conn.execute(
        "UPDATE copied SET id = NULL, note = ?1, path = ?2, filters = ?3",
        [uuid::Uuid::now_v7().to_string().as_str(), spelled, filters],
    )
    .unwrap();
    let rows = conn.execute("INSERT INTO notes SELECT * FROM copied", []);
    assert_eq!(rows.unwrap(), 1, "{spelled}");
}

#[test]
fn a_note_its_row_holds_is_listed_after_a_change_of_case() {
    let f = Fixture::new();
    f.put("suppliers/other.md", "quokka\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    name_another_filter(&f, "suppliers/other.md");
    let at = |name: &str| f.vault.path().join("suppliers").join(name);
    std::fs::rename(at("other.md"), at("Other.md")).unwrap();
    assert_eq!(
        unjudged(&f, &idx),
        [("suppliers/Other.md".to_owned(), Unjudged::UnknownFilter)]
    );
}

#[test]
fn a_note_goes_by_its_own_row_before_one_spelled_otherwise() {
    let f = Fixture::new();
    f.put("suppliers/other.md", "quokka\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    row_spelled(
        &f,
        "suppliers/other.md",
        "suppliers/OTHER.md",
        "[\"another\"]",
    );
    assert_eq!(unjudged(&f, &idx), []);
}

#[test]
fn of_rows_all_spelled_otherwise_one_that_holds_the_note_speaks_for_it() {
    let f = Fixture::new();
    f.put("suppliers/other.md", "quokka\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    row_spelled(
        &f,
        "suppliers/other.md",
        "suppliers/OTHER.md",
        "[\"another\"]",
    );
    let at = |name: &str| f.vault.path().join("suppliers").join(name);
    std::fs::rename(at("other.md"), at("Other.md")).unwrap();
    assert_eq!(
        unjudged(&f, &idx),
        [("suppliers/Other.md".to_owned(), Unjudged::UnknownFilter)]
    );
}

/// On a disk that tells case apart, a new file is not held by the row of one still beside it.
#[test]
fn a_file_borrows_no_row_whose_own_file_is_there() {
    let f = Fixture::new();
    f.put("suppliers/Rate.md", "quokka #no-ai\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    if f.vault.path().join("suppliers/rate.md").exists() {
        return;
    }
    f.put("suppliers/rate.md", "quokka\n");
    let kept = idx.kept_back(&f.vault()).unwrap();
    assert_eq!(kept.by_filter[0].1, ["suppliers/Rate.md"]);
}
