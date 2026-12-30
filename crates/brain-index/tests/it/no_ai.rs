//! A note tagged `no-ai` is in nothing an index answers a model with: a door says a model is asking
//! with `as_model` or `as_caller`, and the tag holds by the row, or by the file where the row
//! cannot speak for it.

use std::fs;

use brain_index::db::{self, Durability};
use brain_index::{Index, Query, Scope};

use super::store::cut;
use super::{Fixture, now, today};

const OPEN: &str = "notes/open.md";
const HELD: &str = "notes/held.md";

fn paths(idx: &Index, word: &str, scope: Scope) -> Vec<String> {
    let q = Query {
        text: word,
        limit: 10,
        kinds: None,
        scope,
        rerank: false,
        include_rooms: false,
        today: today(),
    };
    let mut found: Vec<String> = idx
        .search(&q, None, None)
        .unwrap()
        .hits
        .into_iter()
        .map(|h| h.path)
        .collect();
    found.sort();
    found
}

fn found(idx: &Index) -> Vec<String> {
    paths(idx, "quokka", Scope::Mine)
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

/// What holds a note back from a model is a filter, kept by name with the note, so what one named
/// filter keeps back is a plain query. A name this brain does not know holds as well.
#[test]
fn a_note_is_kept_back_because_a_named_filter_matched_it() {
    let (f, idx) = tagged_and_not();
    let kept_by = |conn: rusqlite::Connection, filter: &str| -> Vec<String> {
        let mut st = conn
            .prepare("SELECT n.path FROM notes n, json_each(n.filters) f WHERE f.value = ?1")
            .unwrap();
        let rows = st.query_map([filter], |r| r.get(0)).unwrap();
        rows.collect::<Result<_, _>>().unwrap()
    };
    assert_eq!(kept_by(f.sql(), "no-ai"), [HELD]);
    // The record keeps the names too, for a note the index no longer holds.
    assert_eq!(kept_by(f.store(), "no-ai"), [HELD]);
    idx.as_model().unwrap();
    assert_eq!(found(&idx), [OPEN]);
    // A filter of another brain's, which this one cannot judge.
    f.sql()
        .execute(
            "UPDATE notes SET filters = '[\"another\"]' WHERE path = ?1",
            [OPEN],
        )
        .unwrap();
    assert_eq!(found(&idx), Vec::<String>::new());
    // Nor a list that cannot be read, while a list that says none matched lets the note by.
    for (filters, shown) in [("garbled", vec![]), ("[]", vec![OPEN])] {
        f.sql()
            .execute(
                "UPDATE notes SET filters = ?1 WHERE path = ?2",
                [filters, OPEN],
            )
            .unwrap();
        assert_eq!(found(&idx), shown, "{filters}");
    }
}

#[test]
fn a_no_ai_note_is_hidden_from_a_model_and_read_by_the_person() {
    let (_f, idx) = tagged_and_not();
    assert_eq!(found(&idx), [HELD, OPEN], "the person reads every note");
    assert!(idx.lookup(HELD).unwrap().is_some());
    for as_caller in [false, true] {
        if as_caller {
            idx.as_caller(None).unwrap();
        } else {
            idx.as_model().unwrap();
        }
        assert_eq!(found(&idx), [OPEN], "{as_caller}");
        assert!(idx.lookup(HELD).unwrap().is_none(), "{as_caller}");
        assert_eq!(idx.note_count().unwrap(), 1, "{as_caller}");
    }
}

#[cfg(debug_assertions)]
#[test]
fn the_tag_holds_with_floors_on() {
    let (_f, idx) = tagged_and_not();
    let idx = idx.with_floors(true).unwrap();
    idx.as_caller(None).unwrap();
    assert_eq!(found(&idx), [OPEN]);
}

#[test]
fn a_note_tagged_no_ai_is_shared_with_no_one() {
    let (f, _) = tagged_and_not();
    f.share(Some(""));
    let idx = f.index();
    assert_eq!(paths(&idx, "quokka", Scope::SharedOnly), [OPEN]);
    assert_eq!(idx.shared_count("").unwrap(), 1);
}

/// It leaves sharing as a note made private does: no record says it was shown shared, and what was
/// traced of it while it was is owed a purge.
#[test]
fn a_note_tagged_since_it_was_shared_leaves_sharing_and_owes_the_purge() {
    let f = Fixture::new();
    f.put("suppliers/later.md", "quokka later\n");
    f.put("suppliers/open.md", "quokka open\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share(Some("suppliers"));
    f.pass(&mut idx);
    let listed = |sql: &str| -> Vec<String> {
        let store = f.store();
        let mut st = store.prepare(sql).unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let shown = "SELECT path FROM notes WHERE shown_under IS NOT NULL ORDER BY path";
    let owed = "SELECT path FROM notes WHERE purge_owed_at IS NOT NULL ORDER BY path";
    assert_eq!(listed(shown), ["suppliers/later.md", "suppliers/open.md"]);
    f.put("suppliers/later.md", "quokka later #no-ai\n");
    f.put("suppliers/new.md", "quokka new #no-ai\n");
    f.pass(&mut idx);
    assert_eq!(listed(shown), ["suppliers/open.md"]);
    assert_eq!(listed(owed), ["suppliers/later.md"]);
    // A pass that reads nothing again still takes the tagged row for private.
    f.pass(&mut idx);
    assert_eq!(listed(shown), ["suppliers/open.md"]);
}

#[test]
fn a_note_read_before_the_tag_was_applied_is_marked_by_the_next_pass() {
    let (f, mut idx) = tagged_and_not();
    // As the release before left it: read under its rules, nothing marked.
    let before = (brain_note::RULES - 1).to_string();
    f.sql()
        .execute_batch(&format!(
            "UPDATE notes SET filters = '[]'; UPDATE meta SET value = '{before}' WHERE key = 'rules'"
        ))
        .unwrap();
    f.store()
        .execute("UPDATE notes SET filters = '[]'", [])
        .unwrap();
    f.pass(&mut idx);
    assert_eq!(
        f.count("SELECT count(*) FROM notes WHERE filters != '[]'"),
        1
    );
    let kept: i64 = f
        .store()
        .query_row(
            "SELECT count(*) FROM notes WHERE filters != '[]'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(kept, 1);
}

#[test]
fn a_door_takes_the_rows_word_only_for_bytes_read_under_these_rules() {
    let (f, idx) = tagged_and_not();
    // A row of these bytes that says nothing of a tag stands, and the file is not read again.
    f.sql()
        .execute("UPDATE notes SET filters = '[]'", [])
        .unwrap();
    idx.as_model().unwrap();
    assert_eq!(found(&idx), [HELD, OPEN]);
    // One an older release's rules made does not.
    let before = (brain_note::RULES - 1).to_string();
    f.sql()
        .execute("UPDATE meta SET value = ?1 WHERE key = 'rules'", [before])
        .unwrap();
    idx.as_model().unwrap();
    assert_eq!(found(&idx), [OPEN]);
}

#[test]
fn a_tag_written_after_the_last_pass_keeps_the_note_back_before_the_next() {
    let (f, mut idx) = tagged_and_not();
    idx.as_model().unwrap();
    f.put(OPEN, "quokka open, now #no-ai\n");
    assert!(found(&idx).is_empty());
    assert!(idx.lookup(OPEN).unwrap().is_none());
    // A change with no tag leaves the note found by its last row.
    f.put(OPEN, "quokka open, and changed\n");
    assert_eq!(found(&idx), [OPEN]);
    f.put(OPEN, "quokka open, now #no-ai\n");
    f.pass(&mut idx);
    assert!(found(&idx).is_empty());
}

#[test]
fn an_untagged_note_taken_away_since_the_last_pass_is_held_back_from_a_model() {
    let (f, idx) = tagged_and_not();
    fs::remove_file(f.vault.path().join(OPEN)).unwrap();
    assert_eq!(found(&idx), [HELD, OPEN]);
    idx.as_model().unwrap();
    assert!(found(&idx).is_empty());
}

/// What the note said by the time it was replaced is not known.
#[cfg(unix)]
#[test]
fn a_note_replaced_by_a_folder_or_a_link_is_held_back_from_a_model() {
    for link in [false, true] {
        let (f, idx) = tagged_and_not();
        f.put("notes/other.md", "words\n");
        let at = f.vault.path().join(OPEN);
        fs::remove_file(&at).unwrap();
        if link {
            std::os::unix::fs::symlink(f.vault.path().join("notes/other.md"), &at).unwrap();
        } else {
            fs::create_dir(&at).unwrap();
        }
        idx.as_model().unwrap();
        assert!(found(&idx).is_empty(), "{link}");
    }
}

#[test]
fn an_index_from_before_the_tag_holds_every_note_back_until_a_pass_reads_it() {
    let f = Fixture::new();
    let before = &db::INDEX_MIGRATIONS.first(4);
    let conn = db::open(&f.db(), before, Durability::Normal).unwrap();
    for (n, path) in [HELD, OPEN].into_iter().enumerate() {
        conn.execute(
            "INSERT INTO notes(note, path, hash, size, mtime_ns, title, tags, kind, place,
                               disclosure, text_hash)
             VALUES (?1, ?2, x'00', 1, 1, 't', '[]', 'knowledge', 'kept', 'private', x'00')",
            rusqlite::params![format!("n{n}"), path],
        )
        .unwrap();
    }
    drop(conn);
    let idx = f.index();
    assert_eq!(idx.note_count().unwrap(), 2);
    idx.as_model().unwrap();
    assert_eq!(idx.note_count().unwrap(), 0);
}

/// Deleted notes are named for a week. A tagged one is named to the person alone, whether it was
/// tagged when first read or since.
#[test]
fn a_deleted_tagged_note_is_told_to_no_model() {
    let due = "---\nowner: riley\nconfirmed: 2026-01-01\nreview: 2026-01-02\n---\n";
    let f = Fixture::new();
    for rel in [OPEN, HELD, "notes/late.md"] {
        f.put(rel, &format!("{due}words of {rel}\n"));
    }
    f.put(HELD, &format!("{due}words #no-ai\n"));
    let mut idx = f.index();
    f.pass(&mut idx);
    f.put("notes/late.md", &format!("{due}other words #no-ai\n"));
    f.pass(&mut idx);
    for rel in [OPEN, HELD, "notes/late.md"] {
        fs::remove_file(f.vault.path().join(rel)).unwrap();
    }
    f.pass(&mut idx);
    f.pass(&mut idx);
    let told = |idx: &Index| -> Vec<String> {
        let mut told: Vec<String> = idx
            .lost_told(now())
            .unwrap()
            .into_iter()
            .map(|l| l.path)
            .collect();
        told.sort();
        told
    };
    assert_eq!(told(&idx), [HELD, "notes/late.md", OPEN]);
    idx.as_model().unwrap();
    assert_eq!(told(&idx), [OPEN]);
}

const GONE: &str = "---\nowner: riley\n---\nwords\n";

/// The paths of the lost notes `idx` tells of.
fn lost(idx: &Index) -> Vec<String> {
    let told = idx.lost_told(now()).unwrap();
    told.into_iter().map(|l| l.path).collect()
}

/// A file the pass sees and does not read may have come to be tagged, so what was read of it
/// before says nothing: once its record is gone it is named to the person alone, however the file
/// left the path it was read at.
#[test]
fn a_gone_note_the_pass_could_not_read_last_is_named_to_no_model() {
    let tagged = "---\nowner: riley\n---\nwords #no-ai\n";
    let large = format!("{tagged}{}", "words\n".repeat(400_000)).into_bytes();
    let utf16: Vec<u8> = tagged.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let utf16 = [vec![0xff, 0xfe], utf16].concat();
    for (name, bytes) in [("too large", large), ("not UTF-8", utf16)] {
        // What happens to the file once its bytes are these, with a pass between or none.
        // `replaced` is a save by way of another file, which the path then names.
        for (renamed, seen_first, replaced) in [
            (true, true, false),
            (false, true, false),
            (true, false, false),
            (false, true, true),
        ] {
            let case =
                format!("{name}, renamed {renamed}, seen first {seen_first}, replaced {replaced}");
            let f = Fixture::new();
            f.put(HELD, GONE);
            let mut idx = f.index();
            f.pass(&mut idx);
            let at = f.vault.path().join(HELD);
            if replaced {
                let other = f.vault.path().join("notes/held.tmp");
                fs::write(&other, &bytes).unwrap();
                fs::rename(&other, &at).unwrap();
            } else {
                // Written into the file that is there, so a rename of it is the same file.
                fs::write(&at, &bytes).unwrap();
            }
            if seen_first {
                f.pass(&mut idx);
            }
            if renamed {
                fs::rename(&at, f.vault.path().join("notes/renamed.md")).unwrap();
            } else {
                fs::remove_file(&at).unwrap();
            }
            f.pass(&mut idx);
            f.pass(&mut idx);
            assert_eq!(lost(&idx), [HELD], "{case}");
            idx.as_model().unwrap();
            assert_eq!(lost(&idx), Vec::<String>::new(), "{case}");
        }
    }
}

/// A verdict lost to a pass that could not read a note comes back with the next that can, though
/// the file's size and time are as they were: gone after that, it is named to a model again.
#[cfg(unix)]
#[test]
fn a_note_read_again_after_a_pass_could_not_is_judged_again() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.put(HELD, GONE);
    let mut idx = f.index();
    f.pass(&mut idx);
    let folder = f.vault.path().join("notes");
    let mode = |bits| fs::set_permissions(&folder, fs::Permissions::from_mode(bits)).unwrap();
    mode(0o000);
    // Root lists any folder, so there this says nothing.
    let shut = fs::read_dir(&folder).is_err();
    if shut {
        f.pass(&mut idx);
    }
    mode(0o755);
    if !shut {
        return;
    }
    f.pass(&mut idx);
    fs::remove_file(f.vault.path().join(HELD)).unwrap();
    f.pass(&mut idx);
    f.pass(&mut idx);
    idx.as_model().unwrap();
    assert_eq!(lost(&idx), [HELD]);
}

/// A pass cut between its record's write and the row's leaves the record judged and the row not:
/// the next takes the row down and reads the note again, though its size and time are as they were.
#[test]
fn a_verdict_the_record_took_and_the_row_did_not_is_mended() {
    let (f, idx) = tagged_and_not();
    drop(idx);
    // As a pass that could not read the note leaves both.
    for conn in [f.sql(), f.store()] {
        conn.execute("UPDATE notes SET filters = NULL WHERE path = ?1", [OPEN])
            .unwrap();
    }
    cut(&f, ("BRAIN_TEST_ABORT_AFTER_NOTES", "1"));
    let kept = |conn: rusqlite::Connection| -> Option<String> {
        conn.query_row("SELECT filters FROM notes WHERE path = ?1", [OPEN], |r| {
            r.get(0)
        })
        .unwrap()
    };
    assert_eq!(kept(f.store()).as_deref(), Some("[]"), "the record took it");
    assert_eq!(kept(f.sql()), None, "the row did not");
    let mut idx = f.index();
    f.pass(&mut idx);
    idx.as_model().unwrap();
    assert_eq!(found(&idx), [OPEN]);
}

/// The record loses its verdict before the row does, each in its own database's write: a pass cut
/// between the two has said nothing to the row, and the next clears the row's verdict.
#[cfg(unix)]
#[test]
fn a_row_loses_its_verdict_in_a_write_after_the_records() {
    use std::os::unix::fs::PermissionsExt;
    let (f, idx) = tagged_and_not();
    drop(idx);
    let at = f.vault.path().join(OPEN);
    let mode = |bits| fs::set_permissions(&at, fs::Permissions::from_mode(bits)).unwrap();
    f.put(OPEN, "quokka open, and changed\n");
    mode(0o000);
    // Root opens any file, so there this says nothing.
    if fs::File::open(&at).is_ok() {
        return;
    }
    cut(&f, ("BRAIN_TEST_ABORT_AT", "store-committed"));
    mode(0o644);
    let kept = |conn: rusqlite::Connection| -> Option<String> {
        conn.query_row("SELECT filters FROM notes WHERE path = ?1", [OPEN], |r| {
            r.get(0)
        })
        .unwrap()
    };
    assert_eq!(kept(f.store()), None, "the record lost it");
    assert_eq!(
        kept(f.sql()).as_deref(),
        Some("[]"),
        "the row is not yet written"
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    idx.as_model().unwrap();
    assert_eq!(found(&idx), [OPEN]);
}

/// The cut pass's note is still unreadable at the next: its row stays for the person, holding no
/// verdict, so no model is given it.
#[cfg(unix)]
#[test]
fn a_cut_pass_keeps_the_row_of_a_note_still_unreadable() {
    use std::os::unix::fs::PermissionsExt;
    let (f, idx) = tagged_and_not();
    drop(idx);
    let at = f.vault.path().join(OPEN);
    let mode = |bits| fs::set_permissions(&at, fs::Permissions::from_mode(bits)).unwrap();
    f.put(OPEN, "quokka open, and changed\n");
    mode(0o000);
    // Root opens any file, so there this says nothing.
    if fs::File::open(&at).is_ok() {
        return;
    }
    cut(&f, ("BRAIN_TEST_ABORT_AT", "store-committed"));
    let mut idx = f.index();
    f.pass(&mut idx);
    assert_eq!(found(&idx), [HELD, OPEN], "the person finds it");
    assert_eq!(idx.all_going_by(OPEN).unwrap(), [OPEN]);
    let row: Option<String> = f
        .sql()
        .query_row("SELECT filters FROM notes WHERE path = ?1", [OPEN], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(row, None, "the row holds no verdict");
    idx.as_model().unwrap();
    assert_eq!(found(&idx), Vec::<String>::new());
}

#[cfg(unix)]
#[test]
fn a_cut_pass_keeps_the_name_of_a_note_that_left_search_unread() {
    let f = Fixture::new();
    f.put("suppliers/newer/rate.md", "quokka\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    drop(idx);
    let folder = f.vault.path().join("suppliers/newer");
    fs::remove_dir_all(&folder).unwrap();
    std::os::unix::fs::symlink(f.vault.path().join("nowhere"), &folder).unwrap();
    cut(&f, ("BRAIN_TEST_ABORT_AT", "store-committed"));
    let mut idx = f.index();
    f.pass(&mut idx);
    assert!(found(&idx).is_empty());
    assert_eq!(
        idx.all_going_by("rate").unwrap(),
        ["suppliers/newer/rate.md"]
    );
}

/// A vault whose path another took is at none, so no file is looked for, and least of all under
/// the folder brain happens to run in.
#[test]
fn a_vault_at_no_path_is_looked_for_in_no_working_directory() {
    // A name that is also a file's where the tests run: this crate's own.
    const SAME: &str = "CONTEXT.md";
    assert!(std::path::Path::new(SAME).is_file());
    let f = Fixture::new();
    f.put(SAME, "quokka\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    f.store()
        .execute("UPDATE vaults SET path = ''", [])
        .unwrap();
    idx.as_model().unwrap();
    assert_eq!(found(&idx), Vec::<String>::new());
}

/// An old correction's label is brain's only on a correction, so a note a person titled that way
/// goes by its whole title alone.
#[test]
fn a_title_that_only_looks_labelled_is_not_gone_by_without_its_label() {
    let f = Fixture::new();
    f.put(
        "suppliers/theirs.md",
        "---\ntitle: 'Correction: Rate'\n---\nwords\n",
    );
    f.put(
        "suppliers/brains.md",
        "---\ntitle: 'Correction: Rate'\ncorrects: suppliers/old.md\n---\nwords\n",
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    assert_eq!(idx.all_going_by("Rate").unwrap(), ["suppliers/brains.md"]);
    let mut whole = idx.all_going_by("Correction: Rate").unwrap();
    whole.sort();
    assert_eq!(whole, ["suppliers/brains.md", "suppliers/theirs.md"]);
}

/// A folder that moved is still the vault before a pass says so, and a model's rows are judged by
/// the files where they are now.
#[test]
fn a_model_is_answered_from_the_folder_the_vault_moved_to() {
    let (f, idx) = tagged_and_not();
    let elsewhere = tempfile::tempdir().unwrap();
    let moved = elsewhere.path().join("vault");
    fs::rename(f.vault.path(), &moved).unwrap();
    idx.check(&moved).unwrap();
    idx.as_model().unwrap();
    assert_eq!(found(&idx), [OPEN]);
    fs::write(moved.join(OPEN), "quokka open, now #no-ai\n").unwrap();
    assert_eq!(found(&idx), Vec::<String>::new());
    // Moved back before any pass, and asked of there again.
    fs::write(moved.join(OPEN), "quokka open\n").unwrap();
    fs::rename(&moved, f.vault.path()).unwrap();
    idx.check(f.vault.path()).unwrap();
    assert_eq!(found(&idx), [OPEN]);
}

/// With no vault to look in, no row can be told from its file, so none is given to a model.
#[test]
fn an_index_that_names_no_vault_holds_every_note_back_from_a_model() {
    let (f, idx) = tagged_and_not();
    f.sql()
        .execute("DELETE FROM meta WHERE key = 'vault'", [])
        .unwrap();
    idx.as_model().unwrap();
    assert_eq!(found(&idx), Vec::<String>::new());
}

/// Held back without being read where reading would not end, or would not tell.
#[cfg(unix)]
#[test]
fn what_cannot_be_read_as_a_note_is_held_back_unread() {
    use brain_index::file_held;
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let pipe = at("pipe.md");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    symlink(&pipe, at("to-pipe.md")).unwrap();
    symlink("/dev/zero", at("to-zero.md")).unwrap();
    symlink(at("nowhere.md"), at("to-nothing.md")).unwrap();
    symlink(at("loop.md"), at("loop.md")).unwrap();
    fs::write(at("plain.md"), "words\n").unwrap();
    fs::write(at("tagged.md"), "words #no-ai\n").unwrap();
    fs::write(at("large.md"), "words\n".repeat(400_000)).unwrap();
    fs::write(at("bytes.md"), [0xff, 0xfe, b'a', 0]).unwrap();
    symlink(at("plain.md"), at("to-plain.md")).unwrap();
    fs::create_dir(at("folder")).unwrap();
    symlink(at("folder"), at("to-folder.md")).unwrap();
    // A file that cannot be opened; root opens any, so there it says nothing.
    fs::write(at("locked.md"), "words\n").unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o000);
    fs::set_permissions(at("locked.md"), mode).unwrap();
    for (name, held) in [
        ("locked.md", fs::File::open(at("locked.md")).is_err()),
        ("to-nothing.md", true),
        ("loop.md", true),
        ("pipe.md", true),
        ("to-pipe.md", true),
        ("to-zero.md", true),
        ("large.md", true),
        ("bytes.md", true),
        ("tagged.md", true),
        ("plain.md", false),
        ("to-plain.md", false),
        ("folder", false),
        ("to-folder.md", true),
        ("missing.md", false),
    ] {
        let (tx, rx) = std::sync::mpsc::channel();
        let path = at(name);
        std::thread::spawn(move || tx.send(file_held(&path)));
        let told = rx.recv_timeout(std::time::Duration::from_secs(5));
        assert_eq!(told, Ok(held), "{name}");
    }
}

/// A folder of the note's path that is a link now leads brain to a file it did not read, so the row
/// is in doubt though the file it reaches has its size and time.
#[cfg(unix)]
#[test]
fn a_note_behind_a_linked_folder_is_held_back_from_a_model() {
    let (f, idx) = tagged_and_not();
    let elsewhere = tempfile::tempdir().unwrap();
    let moved = elsewhere.path().join("notes");
    fs::rename(f.vault.path().join("notes"), &moved).unwrap();
    std::os::unix::fs::symlink(&moved, f.vault.path().join("notes")).unwrap();
    idx.as_model().unwrap();
    assert_eq!(found(&idx), Vec::<String>::new());
}

/// Two notes of a shared folder read by a pass, then `before`, one of them shut and a pass over
/// that. None where the file opens all the same, as it does for root.
#[cfg(unix)]
fn one_shut(before: impl Fn(&Fixture)) -> Option<(Fixture, Index, impl Fn(u32))> {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.put("suppliers/open.md", "quokka open\n");
    f.put("suppliers/shut.md", "quokka shut\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share(Some("suppliers"));
    f.pass(&mut idx);
    let at = f.vault.path().join("suppliers/shut.md");
    let mode = move |bits| fs::set_permissions(&at, fs::Permissions::from_mode(bits)).unwrap();
    before(&f);
    mode(0o000);
    if fs::File::open(f.vault.path().join("suppliers/shut.md")).is_ok() {
        return None;
    }
    f.pass(&mut idx);
    Some((f, idx, mode))
}

/// A file written since it was read, which a pass cannot read, may have come to be tagged, so its
/// row, which stays for the person, is one brain cannot judge: no model is given it and it is
/// shared with no one.
#[cfg(unix)]
#[test]
fn a_note_a_pass_could_not_read_is_held_from_a_model_and_shared_with_no_one() {
    let change = |f: &Fixture| f.put("suppliers/shut.md", "quokka shut, and changed\n");
    let Some((f, mut idx, mode)) = one_shut(change) else {
        return;
    };
    let shared = |idx: &Index| paths(idx, "quokka", Scope::SharedOnly);
    assert_eq!(found(&idx), ["suppliers/open.md", "suppliers/shut.md"]);
    assert_eq!(shared(&idx), ["suppliers/open.md"]);
    assert_eq!(idx.shared_count("suppliers").unwrap(), 1);
    let model = f.index();
    model.as_model().unwrap();
    assert_eq!(found(&model), ["suppliers/open.md"]);
    // Read again, it is judged again.
    mode(0o644);
    f.pass(&mut idx);
    let model = f.index();
    model.as_model().unwrap();
    assert_eq!(found(&model), ["suppliers/open.md", "suppliers/shut.md"]);
}

/// The one row a pass could not read says so itself, so the index is made under these rules and
/// the rest are judged by their rows, not read again at every question.
#[cfg(unix)]
#[test]
fn a_note_a_pass_could_not_read_leaves_the_index_made_under_these_rules() {
    let older = (brain_note::RULES - 1).to_string();
    let age = |f: &Fixture| {
        f.sql()
            .execute("UPDATE meta SET value = ?1 WHERE key = 'rules'", [&older])
            .unwrap();
    };
    let Some((f, _idx, mode)) = one_shut(age) else {
        return;
    };
    // Open again with no pass since: its row still holds it.
    mode(0o644);
    let model = f.index();
    model.as_model().unwrap();
    assert_eq!(found(&model), ["suppliers/open.md"]);
    let rules: String = f
        .sql()
        .query_row("SELECT value FROM meta WHERE key = 'rules'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(rules, brain_note::RULES.to_string());
}

/// A note left out of the answer corrects nothing in it, and joins no note to another.
#[test]
fn a_note_left_out_of_a_resolve_joins_no_history() {
    let f = Fixture::new();
    f.put("suppliers/first.md", "---\ntitle: Twin\n---\nwords\n");
    f.put(
        "suppliers/between.md",
        "---\ntitle: Between\ncorrects: suppliers/first.md\n---\nwords\n",
    );
    f.put(
        "suppliers/last.md",
        "---\ntitle: Twin\ncorrects: suppliers/between.md\n---\nwords\n",
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    assert_eq!(
        idx.resolve_without("Twin", today(), &[]).unwrap().path,
        "suppliers/last.md"
    );
    let without = ["suppliers/between.md".to_string()];
    let miss = idx
        .resolve_without("Twin", today(), &without)
        .map(|noted| noted.path)
        .unwrap_err();
    let same = miss.downcast_ref::<brain_index::Unresolved>().unwrap();
    let mut same: Vec<&str> = same.same.iter().map(|n| n.path.as_str()).collect();
    same.sort();
    assert_eq!(same, ["suppliers/first.md", "suppliers/last.md"]);
}

/// A hit says what `shared_notes` holds: a tagged note is private whatever folder is shared.
#[test]
fn a_hit_on_a_tagged_note_says_it_is_private_in_a_shared_folder() {
    let (f, _) = tagged_and_not();
    f.share(Some("notes"));
    let idx = f.index();
    let q = Query {
        text: "quokka",
        limit: 10,
        kinds: None,
        scope: Scope::Mine,
        rerank: false,
        include_rooms: false,
        today: today(),
    };
    let mut said: Vec<(String, &str)> = idx
        .search(&q, None, None)
        .unwrap()
        .hits
        .into_iter()
        .map(|h| (h.path, h.disclosure.as_str()))
        .collect();
    said.sort();
    assert_eq!(said, [(HELD.into(), "private"), (OPEN.into(), "shared")]);
}

/// The index keeps the name of a note that left search unread only while its file is there and
/// cannot be read, and only for the vault it was read in.
#[test]
fn a_name_kept_for_an_unread_note_goes_once_it_is_read_or_gone() {
    let f = Fixture::new();
    let file = f.vault.path().join(OPEN);
    let mut idx = f.index();
    let kept = |f: &Fixture| -> bool {
        let holding = f.sql().query_row(
            "SELECT count(*) FROM meta WHERE instr(value, 'Marigold') > 0",
            [],
            |r| r.get::<_, i64>(0),
        );
        holding.unwrap() > 0
    };
    let unread = |f: &Fixture, idx: &mut Index| {
        f.put(OPEN, "# Marigold\n\nquokka\n");
        f.pass(idx);
        assert!(!kept(f), "a note that is read has its row");
        fs::write(&file, [0xff, 0xfe]).unwrap();
        f.pass(idx);
        assert!(kept(f));
        // The pass after finds no row to take the name from, and keeps it all the same.
        f.pass(idx);
        assert!(kept(f));
    };
    unread(&f, &mut idx);
    f.put(OPEN, "quokka read again\n");
    f.pass(&mut idx);
    assert!(!kept(&f), "read again");
    unread(&f, &mut idx);
    fs::remove_file(&file).unwrap();
    f.pass(&mut idx);
    assert!(!kept(&f), "gone");
    unread(&f, &mut idx);
    let other = Fixture::new();
    // A file of the same path there, which cannot be read either.
    other.put(OPEN, "");
    fs::write(other.vault.path().join(OPEN), [0xff, 0xfe]).unwrap();
    let other_vault = brain_note::Vault::open(other.vault.path()).unwrap();
    idx.reindex(&other_vault, now()).unwrap();
    assert!(!kept(&f), "another vault");
}

/// A note the last pass could not judge keeps its name too when it then leaves search.
#[test]
fn a_note_with_no_verdict_keeps_its_name_when_it_leaves_search() {
    let f = Fixture::new();
    f.put(OPEN, "# Marigold\n\nquokka\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    // As a pass that could not read the note leaves both.
    for conn in [f.sql(), f.store()] {
        conn.execute("UPDATE notes SET filters = NULL WHERE path = ?1", [OPEN])
            .unwrap();
    }
    fs::write(f.vault.path().join(OPEN), [0xff, 0xfe]).unwrap();
    f.pass(&mut idx);
    idx.as_model().unwrap();
    assert_eq!(idx.all_going_by("Marigold").unwrap(), [OPEN]);
}

/// A pass that changes nothing of the names kept for unread notes does not write them again.
#[test]
fn a_pass_that_changes_no_kept_name_writes_none() {
    let f = Fixture::new();
    f.put(OPEN, "# Marigold\n\nquokka\n");
    let mut idx = f.index();
    let refuse = "CREATE TRIGGER unread_written BEFORE INSERT ON meta WHEN NEW.key = 'unread'
                  BEGIN SELECT RAISE(ABORT, 'unread written'); END;
                  CREATE TRIGGER unread_changed BEFORE UPDATE ON meta WHEN NEW.key = 'unread'
                  BEGIN SELECT RAISE(ABORT, 'unread written'); END;
                  CREATE TRIGGER unread_dropped BEFORE DELETE ON meta WHEN OLD.key = 'unread'
                  BEGIN SELECT RAISE(ABORT, 'unread written'); END";
    let vault = f.vault();
    // With none to keep, none is written.
    f.pass(&mut idx);
    f.sql().execute_batch(refuse).unwrap();
    idx.reindex(&vault, now()).unwrap();
    // With one kept, the same list is left as it is.
    f.sql()
        .execute_batch(
            "DROP TRIGGER unread_written; DROP TRIGGER unread_changed; DROP TRIGGER unread_dropped",
        )
        .unwrap();
    fs::write(f.vault.path().join(OPEN), [0xff, 0xfe]).unwrap();
    f.pass(&mut idx);
    f.sql().execute_batch(refuse).unwrap();
    idx.reindex(&vault, now()).unwrap();
}

/// The files of the kept names are looked at once a pass, at its end.
#[test]
fn a_pass_with_no_missed_row_to_drop_leaves_the_kept_names_to_its_end() {
    let f = Fixture::new();
    f.put(OPEN, "# Marigold\n\nquokka\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    fs::write(f.vault.path().join(OPEN), [0xff, 0xfe]).unwrap();
    f.pass(&mut idx);
    drop(idx);
    fs::remove_file(f.vault.path().join(OPEN)).unwrap();
    cut(&f, ("BRAIN_TEST_ABORT_AT", "store-committed"));
    let names: String = f
        .sql()
        .query_row("SELECT value FROM meta WHERE key = 'unread'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert!(names.contains(OPEN), "{names}");
}

/// What a newer brain held back is not shown as shared again by this one's read of it.
#[test]
fn a_read_of_a_note_a_newer_brain_held_shows_it_shared_no_more() {
    for list in ["[\"another\"]", "nonsense"] {
        let f = Fixture::new();
        f.put(OPEN, "quokka\n");
        let mut idx = f.index();
        f.pass(&mut idx);
        f.share(Some(""));
        f.pass(&mut idx);
        let newer = format!("UPDATE notes SET filters = '{list}'");
        f.store().execute(&newer, []).unwrap();
        f.sql()
            .execute_batch(&format!(
                "{newer}; UPDATE meta SET value = '0' WHERE key = 'rules'"
            ))
            .unwrap();
        // The pass that reads it again, the next, which finds it unchanged, and one into an
        // index built anew, which has only the record to take the list from.
        for pass in ["read", "unchanged", "built anew"] {
            if pass == "built anew" {
                drop(idx);
                fs::remove_file(f.db()).unwrap();
                idx = f.index();
            }
            f.pass(&mut idx);
            let none = Vec::<String>::new();
            assert_eq!(
                super::sharing::shared(&idx, "quokka"),
                none,
                "{list}: {pass}"
            );
            let row: String = f
                .sql()
                .query_row("SELECT filters FROM notes", [], |r| r.get(0))
                .unwrap();
            let (kept, shown, owed): (String, Option<String>, bool) = f
                .store()
                .query_row(
                    "SELECT filters, shown_under, purge_owed_at IS NOT NULL FROM notes",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
            assert_eq!(
                (row.as_str(), kept.as_str(), shown, owed),
                (list, list, None, true),
                "{list}: {pass}"
            );
        }
    }
}

/// A list that is no text, as damage leaves one, cannot be read: it holds its note and stops no
/// pass.
#[test]
fn a_list_that_is_no_text_holds_its_note_and_stops_no_pass() {
    let f = Fixture::new();
    f.put(OPEN, "quokka\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let damaged = "UPDATE notes SET filters = x'00'";
    f.store().execute(damaged, []).unwrap();
    f.sql().execute(damaged, []).unwrap();
    fs::write(f.vault.path().join(OPEN), [0xff, 0xfe]).unwrap();
    f.pass(&mut idx);
    let vault = brain_note::Vault::open(f.vault.path()).unwrap();
    let held: Vec<String> = (idx.kept_back(&vault).unwrap().unjudged.into_iter())
        .map(|(path, _)| path)
        .collect();
    assert_eq!(held, [OPEN]);
}
