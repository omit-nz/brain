use std::fs;

use brain_index::db::PlainTarget;
use brain_index::{Index, db};

use super::migrations::at_gate;
#[cfg(unix)]
use super::migrations::at_gates;
use super::{Fixture, ID_A};

const ID_B: &str = "0195f2e0-0000-7000-8000-00000000000b";

fn skipped_rows(f: &Fixture) -> Vec<(String, String)> {
    let c = f.sql();
    let mut st = c
        .prepare("SELECT path, why FROM skipped ORDER BY path")
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

/// Set once an open has answered read only, before it is tried again.
const READ_ONLY_GATE: &str = "BRAIN_TEST_READ_ONLY_OPEN_GATE";

/// What `open` gives while a handle that shares only reading holds `db`, as the rename another
/// opener is in the middle of does, let go once the open has answered read only.
#[cfg(windows)]
fn while_held<T: Send>(db: &std::path::Path, open: impl FnOnce() -> T + Send) -> T {
    while_held_seeing(db, open, || {})
}

/// `while_held`, doing `seen` while the open waits to try again.
#[cfg(windows)]
fn while_held_seeing<T: Send>(
    db: &std::path::Path,
    open: impl FnOnce() -> T + Send,
    seen: impl FnOnce(),
) -> T {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(db)
        .unwrap();
    at_gate(READ_ONLY_GATE, open, || {
        seen();
        drop(held);
    })
}

/// SQLite on Windows opens a file it cannot open for writing as read only and says nothing.
#[cfg(windows)]
#[test]
fn a_database_briefly_held_against_writing_is_not_opened_read_only() {
    const WRITE: &str = "UPDATE meta SET value = value WHERE key = 'schema_version'";
    let f = Fixture::new();
    let db = f.db();
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    fs::write(&db, "").unwrap();
    let (normal, steps) = (db::Durability::Normal, db::INDEX_MIGRATIONS);
    let made = while_held(&db, || db::open(&db, steps, normal)).unwrap();
    made.execute(WRITE, []).unwrap();
    drop(made);
    let existing = while_held(&db, || db::open_existing(&db, steps, normal)).unwrap();
    existing.unwrap().execute(WRITE, []).unwrap();
    let wait = std::time::Duration::from_secs(5);
    let current = while_held(&db, || db::open_current(&db, steps, normal, wait)).unwrap();
    current.execute(WRITE, []).unwrap();
    drop(current);
    let copy = while_held(&db, || db::open_copy(&db)).unwrap();
    copy.execute(WRITE, []).unwrap();
    drop(copy);
    let other = f.db().with_file_name("other.db");
    let other = db::open(&other, steps, normal).unwrap();
    let logs = ["-wal", "-shm"].map(|end| format!("{}{end}", db.display()));
    let mut logs_kept = false;
    let attach = || {
        db::attach(&other, &db, "held", steps).unwrap();
        other
    };
    let other = while_held_seeing(&db, attach, || {
        logs_kept = logs.iter().all(|log| std::path::Path::new(log).exists());
    });
    assert!(
        logs_kept,
        "letting go of the read only attach took its logs"
    );
    other
        .execute(&WRITE.replace("meta", "held.meta"), [])
        .unwrap();
    drop(other);
    // Last of the plain ones: a scrub keeps no log at its last close.
    let scrubbed = while_held(&db, || db::open_plain_for_scrub(&db)).unwrap();
    let PlainTarget::Open(scrubbed) = scrubbed else {
        panic!("not opened");
    };
    scrubbed.execute(WRITE, []).unwrap();
    let keyed = db.with_file_name("keyed.db");
    let key = [0x5a; 32];
    drop(db::open_keyed(&keyed, steps, &key).unwrap());
    let again = while_held(&keyed, || db::open_keyed(&keyed, steps, &key)).unwrap();
    again.execute(WRITE, []).unwrap();
}

/// A database made, then set to `mode`; `None` where the mode does not stop a write, as for root,
/// which writes whatever the mode says.
#[cfg(unix)]
fn with_mode(f: &Fixture, mode: u32) -> Option<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let db = f.db();
    drop(db::open(&db, db::INDEX_MIGRATIONS, db::Durability::Normal).unwrap());
    fs::set_permissions(&db, fs::Permissions::from_mode(mode)).unwrap();
    if fs::OpenOptions::new().write(true).open(&db).is_ok() {
        eprintln!("this user writes a file of mode {mode:o}, so it cannot stand for one held");
        return None;
    }
    Some(db)
}

#[cfg(unix)]
fn set_mode(of: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(of, fs::Permissions::from_mode(mode)).unwrap();
}

/// Whether this process holds the file at `path` open.
#[cfg(unix)]
fn held_open(path: &std::path::Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let file = fs::metadata(path).unwrap().ino();
    // `/dev/fd` lists this process's open files. On macOS only the file number matches.
    fs::read_dir("/dev/fd")
        .unwrap()
        .flatten()
        .any(|fd| fs::metadata(fd.path()).is_ok_and(|m| m.ino() == file))
}

/// What `open` gives of `db`, read only when it starts and made writable once it has seen that.
#[cfg(unix)]
fn once_writable<T: Send>(db: &std::path::Path, open: impl FnOnce() -> T + Send) -> T {
    at_gate(READ_ONLY_GATE, open, || set_mode(db, 0o600))
}

/// A database read only when it is opened, made writable a moment later, is opened writable.
#[cfg(unix)]
#[test]
fn a_database_that_turns_writable_is_opened_writable() {
    let f = Fixture::new();
    let Some(db) = with_mode(&f, 0o400) else {
        return;
    };
    let copy = once_writable(&db, || db::open_copy(&db)).unwrap();
    copy.execute(
        "UPDATE meta SET value = value WHERE key = 'schema_version'",
        [],
    )
    .unwrap();
}

/// A scrub waits for a database that is read only for a moment, as `open_copy` does, and holds
/// nothing while it waits: Windows renames or deletes no file that is held open.
#[cfg(unix)]
#[test]
fn a_scrub_waits_for_a_database_that_turns_writable() {
    let f = Fixture::new();
    let Some(db) = with_mode(&f, 0o400) else {
        return;
    };
    let seen = fs::File::open(&db).unwrap();
    assert!(held_open(&db), "this look misses an open file");
    drop(seen);
    let mut held = false;
    let opened = at_gate(
        READ_ONLY_GATE,
        || db::open_plain_for_scrub(&db),
        || {
            held = held_open(&db);
            set_mode(&db, 0o600);
        },
    )
    .unwrap();
    assert!(!held, "held open while it waited");
    let PlainTarget::Open(copy) = opened else {
        panic!("not opened");
    };
    copy.execute(
        "UPDATE meta SET value = value WHERE key = 'schema_version'",
        [],
    )
    .unwrap();
}

/// One that stays read only is still handed to the scrub, which may have nothing to take.
#[cfg(unix)]
#[test]
fn a_scrub_is_handed_a_database_that_stays_read_only() {
    let f = Fixture::new();
    let Some(db) = with_mode(&f, 0o400) else {
        return;
    };
    let opened = db::open_plain_for_scrub(&db).unwrap();
    assert!(matches!(opened, PlainTarget::Open(_)));
}

/// The names of what is attached to `conn`, its own database first.
fn attached(conn: &rusqlite::Connection) -> Vec<String> {
    let mut st = conn
        .prepare("SELECT name FROM pragma_database_list WHERE name <> 'temp' ORDER BY seq")
        .unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

/// A database refused for what a look after the `ATTACH` found is not left attached.
#[test]
fn an_attach_refused_once_attached_lets_the_database_go() {
    let f = Fixture::new();
    let behind = f.data.path().join("behind.db");
    rusqlite::Connection::open(&behind)
        .unwrap()
        .execute_batch("CREATE TABLE zorblat(x)")
        .unwrap();
    let conn = db::open_memory().unwrap();

    let e = db::attach(&conn, &behind, "held", db::INDEX_MIGRATIONS).unwrap_err();

    assert!(e.is::<brain_index::store::Updating>(), "{e:#}");
    assert_eq!(attached(&conn), ["main"]);
}

/// The one already attached under a name is not the refused call's to let go.
#[test]
fn an_attach_refused_for_its_name_leaves_the_database_that_has_it() {
    let f = Fixture::new();
    let db = f.db();
    drop(db::open(&db, db::INDEX_MIGRATIONS, db::Durability::Normal).unwrap());
    let conn = db::open_memory().unwrap();
    db::attach(&conn, &db, "held", db::INDEX_MIGRATIONS).unwrap();

    let e = db::attach(&conn, &db, "held", db::INDEX_MIGRATIONS).unwrap_err();

    assert!(format!("{e:#}").contains("already in use"), "{e:#}");
    assert_eq!(attached(&conn), ["main", "held"]);
}

/// Where `attach` stops: after its look at the file, then each time it is to ask again.
#[cfg(unix)]
const ATTACH_STOPS: [&str; 2] = ["BRAIN_TEST_OPEN_EXISTING_GATE", READ_ONLY_GATE];

/// SQLite refuses the `ATTACH` itself when there is a journal to roll back in a database it
/// cannot write, and that is asked again too.
#[cfg(unix)]
#[test]
fn an_attach_refused_as_read_only_is_asked_again() {
    let f = Fixture::new();
    let Some(db) = with_mode(&f, 0o400) else {
        return;
    };
    set_mode(&db, 0o600);
    let writer = rusqlite::Connection::open(&db).unwrap();
    writer
        .execute_batch(
            "PRAGMA journal_mode = DELETE; PRAGMA cache_size = 1;
             CREATE TABLE bulk(x); INSERT INTO bulk VALUES (zeroblob(100000));
             BEGIN; UPDATE bulk SET x = zeroblob(100001);",
        )
        .unwrap();
    // What a writer cut here leaves.
    let cut = db.with_file_name("cut.db");
    fs::copy(&db, &cut).unwrap();
    fs::copy(
        format!("{}-journal", db.display()),
        format!("{}-journal", cut.display()),
    )
    .unwrap();
    drop(writer);

    let conn = at_gates(
        &ATTACH_STOPS,
        || {
            let conn = db::open_memory().unwrap();
            db::attach(&conn, &cut, "cut", db::INDEX_MIGRATIONS).unwrap();
            conn
        },
        // Read only once `attach` has looked at it, which makes it owner-only, and writable
        // again once it has been refused.
        |stop| set_mode(&cut, if stop == 0 { 0o400 } else { 0o600 }),
    );
    let held: i64 = conn
        .query_row("SELECT length(x) FROM cut.bulk", [], |r| r.get(0))
        .unwrap();
    assert_eq!(held, 100_000, "the journal was not rolled back");
}

/// One that `ATTACH` itself opens read only is let go and asked again, its logs left there.
#[cfg(unix)]
#[test]
fn an_attach_that_opens_read_only_is_asked_again() {
    let f = Fixture::new();
    let Some(db) = with_mode(&f, 0o400) else {
        return;
    };
    let mut logs = false;
    let conn = at_gates(
        &ATTACH_STOPS,
        || {
            let conn = db::open_memory().unwrap();
            db::attach(&conn, &db, "held", db::INDEX_MIGRATIONS).unwrap();
            conn
        },
        |stop| {
            if stop == 0 {
                set_mode(&db, 0o400);
                return;
            }
            let beside = ["-wal", "-shm"]
                .map(|end| std::path::PathBuf::from(format!("{}{end}", db.display())));
            logs = beside.iter().all(|log| log.exists());
            // SQLite gave the emptied log the mode of the database, which a handle that holds
            // the database on Windows would not.
            for file in beside.iter().chain([&db]).filter(|file| file.exists()) {
                set_mode(file, 0o600);
            }
        },
    );
    assert!(logs, "letting it go took its logs");
    conn.execute(
        "UPDATE held.meta SET value = value WHERE key = 'schema_version'",
        [],
    )
    .unwrap();
}

#[cfg(unix)]
#[test]
fn a_note_with_no_id_is_indexed_whether_or_not_it_could_be_written() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.put("ro/a.md", "read only\n");
    f.put("b.md", "writable\n");
    let ro = f.vault.path().join("ro");
    fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).unwrap();
    let mut idx = f.index();
    let r = idx.reindex(&f.vault(), crate::now());
    fs::set_permissions(&ro, fs::Permissions::from_mode(0o755)).unwrap();
    let r = r.unwrap();
    assert!(r.skipped.is_empty(), "{:?}", r.skipped);
    assert_eq!(idx.note_count().unwrap(), 2);
    assert_eq!(f.count("SELECT count(*) FROM notes WHERE note IS NULL"), 0);
}

#[test]
fn a_fixed_file_leaves_the_skipped_list() {
    let f = Fixture::new();
    fs::write(f.vault.path().join("bin.md"), [0xff, 0xfe]).unwrap();
    let mut idx = f.index();
    f.pass(&mut idx);
    assert_eq!(skipped_rows(&f).len(), 1);
    f.put("bin.md", "now text\n");
    f.pass(&mut idx);
    assert_eq!(skipped_rows(&f), vec![]);
}

#[test]
fn an_embed_failure_row_survives_an_unrelated_reindex() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    f.put("b.md", "beta\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let c = f.sql();
    c.execute("UPDATE notes SET embedded = -1 WHERE path = 'a.md'", [])
        .unwrap();
    c.execute(
        "INSERT INTO skipped(path, why) VALUES ('a.md', 'embedding failed: x')",
        [],
    )
    .unwrap();
    f.put("b.md", "beta changed\n");
    f.pass(&mut idx);
    assert_eq!(
        skipped_rows(&f),
        vec![("a.md".into(), "embedding failed: x".into())]
    );
    let raw = f.read("a.md");
    f.put("a.md", &raw.replace("alpha", "alpha changed"));
    f.pass(&mut idx);
    assert_eq!(skipped_rows(&f), vec![]);
}

#[test]
fn racing_openers_share_one_migrated_index() {
    let f = Fixture::new();
    let db = f.db();
    let open = || db::open(&db, db::INDEX_MIGRATIONS, db::Durability::Normal);
    std::thread::scope(|s| {
        let handles: Vec<_> = (0..6).map(|_| s.spawn(open)).collect();
        for h in handles {
            h.join().unwrap().unwrap();
        }
    });
    let v: String = f
        .sql()
        .query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(v, "5");
}

/// A changed note waits for a vector of its new text; the old text's vector is kept, so changing
/// it back needs none made.
#[test]
fn a_changed_note_loses_its_embedding() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let c = f.sql();
    c.execute("INSERT INTO meta(key, value) VALUES ('model', 'm')", [])
        .unwrap();
    c.execute(
        "INSERT INTO vectors(model, recipe, text_hash, data, used)
         SELECT 'm', 1, text_hash, x'00', '2026-12-02' FROM notes",
        [],
    )
    .unwrap();
    c.execute("UPDATE notes SET embedded = 1", []).unwrap();
    let raw = f.read("a.md");
    f.put("a.md", &raw.replace("alpha", "omega"));
    f.pass(&mut idx);
    assert_eq!(f.count("SELECT count(*) FROM notes WHERE embedded = 0"), 1);
    f.put("a.md", &raw);
    f.pass(&mut idx);
    assert_eq!(f.count("SELECT count(*) FROM notes WHERE embedded = 1"), 1);
}

#[test]
fn a_changed_note_replaces_its_links() {
    let f = Fixture::new();
    f.put("a.md", "see [[b]]\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let raw = f.read("a.md");
    f.put("a.md", &raw.replace("[[b]]", "[[c]]"));
    f.pass(&mut idx);
    let c = f.sql();
    let mut st = c.prepare("SELECT target FROM links").unwrap();
    let links: Vec<String> = st
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert_eq!(links, vec!["c"]);
}

/// Two files that trade the ids in their frontmatter keep their records by place: an id never
/// takes a path a record that was here holds (spec, step 2).
#[test]
fn two_notes_that_swap_ids_keep_their_records() {
    let f = Fixture::new();
    f.put("a.md", &format!("---\nid: {ID_A}\n---\nfirst\n"));
    f.put("b.md", &format!("---\nid: {ID_B}\n---\nsecond\n"));
    let mut idx = f.index();
    f.pass(&mut idx);
    f.put("a.md", &format!("---\nid: {ID_B}\n---\nfirst, edited\n"));
    f.put("b.md", &format!("---\nid: {ID_A}\n---\nsecond, edited\n"));
    let r = f.pass(&mut idx);
    assert_eq!(r.changed, 2);
    assert_eq!(f.uuid_of("a.md").unwrap(), ID_A);
    assert_eq!(f.uuid_of("b.md").unwrap(), ID_B);
}

#[cfg(unix)]
#[test]
fn a_note_that_fails_to_read_keeps_its_row() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let path = f.vault.path().join("a.md");
    let raw = f.read("a.md");
    f.put("a.md", &raw.replace("alpha", "alpha, edited"));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let r = idx.reindex(&f.vault(), crate::now());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    let r = r.unwrap();
    assert_eq!(r.removed, 0);
    assert_eq!(r.skipped.len(), 1, "{:?}", r.skipped);
    assert_eq!(idx.note_count().unwrap(), 1);
    assert_eq!(f.fts("alpha"), vec!["a.md"]);
}

/// An index written under older reading rules is re-derived note by note, so a fixed disclosure
/// rule reaches notes that did not change; under the same rules unchanged notes are left alone.
#[test]
fn an_index_from_older_rules_rereads_every_note() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let stale = |rules: &str| {
        let c = f.sql();
        c.execute(
            "UPDATE notes SET disclosure = 'private' WHERE path = 'a.md'",
            [],
        )
        .unwrap();
        c.execute("UPDATE meta SET value = ?1 WHERE key = 'rules'", [rules])
            .unwrap();
    };
    let disclosure = || -> String {
        f.sql()
            .query_row(
                "SELECT disclosure FROM notes WHERE path = 'a.md'",
                [],
                |r| r.get(0),
            )
            .unwrap()
    };
    stale(&brain_note::RULES.to_string());
    f.pass(&mut idx);
    assert_eq!(
        disclosure(),
        "private",
        "same rules: an unchanged note is not reread"
    );
    stale("0");
    f.pass(&mut idx);
    assert_eq!(disclosure(), "shared");
}

/// Another brain may read other words out of the same bytes, a title for one. The note did not
/// change, so nothing says it did.
#[test]
fn a_reread_under_new_rules_never_dates_an_unchanged_file() {
    let f = Fixture::new();
    f.put("a.md", "alpha\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    f.store()
        .execute("UPDATE notes SET words_hash = zeroblob(32)", [])
        .unwrap();
    f.sql()
        .execute("UPDATE meta SET value = '0' WHERE key = 'rules'", [])
        .unwrap();
    f.pass(&mut idx);
    let (changed, reread): (Option<String>, bool) = f
        .store()
        .query_row(
            "SELECT changed, words_hash != zeroblob(32) FROM notes",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert!(reread);
    assert_eq!(changed, None);
}

/// A folder that is briefly unreadable is not a deleted one: its notes keep their rows, and
/// their embeddings with them.
#[cfg(unix)]
#[test]
fn notes_in_a_folder_that_fails_to_read_keep_their_rows() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.put("top.md", "top\n");
    f.put("sub/one.md", "alpha\n");
    f.put("sub/two.md", "beta\n");
    f.put("subway/three.md", "gamma\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let sub = f.vault.path().join("sub");
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o000)).unwrap();
    fs::remove_file(f.vault.path().join("subway/three.md")).unwrap();
    let r = idx.reindex(&f.vault(), crate::now());
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o755)).unwrap();
    let r = r.unwrap();
    assert_eq!(r.removed, 1, "only subway/three.md was deleted");
    assert_eq!(idx.note_count().unwrap(), 3);
    assert_eq!(f.fts("alpha"), vec!["sub/one.md"]);
}

#[cfg(unix)]
#[test]
fn an_existing_index_file_is_made_private() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    drop(f.index());
    fs::set_permissions(f.db(), fs::Permissions::from_mode(0o644)).unwrap();
    drop(f.index());
    let mode = fs::metadata(f.db()).unwrap().permissions().mode();
    assert_eq!(mode & 0o077, 0, "{mode:o}");
}

#[test]
fn stats_count_every_state() {
    let f = Fixture::new();
    for i in 0..4 {
        f.put(&format!("n{i}.md"), &format!("note {i}\n"));
    }
    f.put("broken.md", "---\nnever closed\n");
    fs::write(f.vault.path().join("bin.md"), [0xff]).unwrap();
    let mut idx = f.index();
    f.pass(&mut idx);
    let c = f.sql();
    c.execute(
        "UPDATE notes SET embedded = 1 WHERE path IN ('n0.md', 'n1.md')",
        [],
    )
    .unwrap();
    c.execute("UPDATE notes SET embedded = -1 WHERE path = 'n2.md'", [])
        .unwrap();
    c.execute(
        "INSERT INTO skipped(path, why) VALUES ('n2.md', 'embedding failed: x')",
        [],
    )
    .unwrap();
    let s = idx.stats().unwrap();
    assert_eq!((s.notes, s.embedded, s.failed, s.pending), (5, 2, 1, 2));
    let skipped: Vec<(&str, usize)> = s.skipped.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    assert_eq!(skipped, vec![("embedding failed", 1), ("not utf-8", 1)]);
}

#[test]
fn path_of_finds_a_note_by_id() {
    let f = Fixture::new();
    f.put("a.md", &format!("---\nid: {ID_A}\n---\nx\n"));
    let mut idx = f.index();
    f.pass(&mut idx);
    let id: uuid::Uuid = ID_A.parse().unwrap();
    assert_eq!(idx.path_of(&id).unwrap().as_deref(), Some("a.md"));
    assert_eq!(idx.path_of(&uuid::Uuid::nil()).unwrap(), None);
}

/// An index built before frontmatter values were unescaped holds `say \"hi\"` as a title; the
/// reading rules went up with that change, so the next reindex rereads the unchanged note.
#[test]
fn an_index_from_before_unescaped_titles_rereads_them() {
    let f = Fixture::new();
    f.put("a.md", "---\ntitle: \"say \\\"hi\\\": now\"\n---\nalpha\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let c = f.sql();
    c.execute(
        "UPDATE notes SET title = 'say \\\"hi\\\": now' WHERE path = 'a.md'",
        [],
    )
    .unwrap();
    // 2: the rules every index was built under before the change.
    c.execute("UPDATE meta SET value = '2' WHERE key = 'rules'", [])
        .unwrap();
    f.pass(&mut idx);
    let title: String = c
        .query_row("SELECT title FROM notes WHERE path = 'a.md'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(title, "say \"hi\": now");
}

/// A line brain takes for a credential, built here so no scanner reads one in this file, and a
/// clean line of the same length.
fn key_and_clean() -> (String, String) {
    let key = format!("PASSWORD={}\n", "q7".repeat(6));
    let clean = format!("{}\n", "z".repeat(key.len() - 1));
    (key, clean)
}

#[test]
fn a_note_outside_working_memory_is_indexed_whatever_it_holds() {
    let f = Fixture::new();
    let (key, _) = key_and_clean();
    for rel in ["a.md", "3-permanent/b.md", "private/c.md"] {
        f.put(rel, &key);
    }
    f.put("working-memory/proj/d.md", &key);
    let mut idx = f.index();
    let r = f.pass(&mut idx);
    assert_eq!(idx.note_count().unwrap(), 3);
    let skipped: Vec<_> = r.skipped.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(skipped, ["working-memory/proj/d.md"]);
}

/// A copy indexed clean, then holding a key, its size and time unchanged: only a change to the
/// reading rules makes a pass look again.
fn indexed_then_keyed() -> (Fixture, Index, String) {
    let f = Fixture::new();
    let (key, clean) = key_and_clean();
    let rel = "working-memory/proj/a.md".to_string();
    let id = format!("---\nid: {ID_A}\n---\n");
    f.put(&rel, &format!("{id}{clean}"));
    let mut idx = f.index();
    f.pass(&mut idx);
    let path = f.vault.path().join(&rel);
    let at = fs::metadata(&path).unwrap().modified().unwrap();
    f.put(&rel, &format!("{id}{key}"));
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(at)
        .unwrap();
    f.pass(&mut idx);
    assert_eq!(idx.note_count().unwrap(), 1, "nothing looked again yet");
    f.sql()
        .execute("UPDATE meta SET value = '5' WHERE key = 'rules'", [])
        .unwrap();
    (f, idx, rel)
}

#[test]
fn an_indexed_copy_is_withheld_once_the_reading_rules_change() {
    let (f, mut idx, _) = indexed_then_keyed();
    let r = f.pass(&mut idx);
    assert_eq!(idx.note_count().unwrap(), 0);
    assert_eq!(r.gone.len(), 1, "its traces go with it");
}

/// A withheld copy owes its purge once: after it is done, later passes ask for nothing.
#[test]
fn a_withheld_copy_is_owed_its_purge_once() {
    let (f, mut idx, _) = indexed_then_keyed();
    let gone = f.pass(&mut idx).gone;
    brain_index::store::Store::open(f.data.path())
        .unwrap()
        .mark_purged(&gone)
        .unwrap();
    assert_eq!(f.pass(&mut idx).gone, Vec::<uuid::Uuid>::new());
}

#[cfg(unix)]
#[test]
fn a_copy_unreadable_on_the_update_pass_is_withheld_once_it_reads() {
    use std::os::unix::fs::PermissionsExt;
    let (f, mut idx, rel) = indexed_then_keyed();
    let path = f.vault.path().join(rel);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let r = idx.reindex(&f.vault(), crate::now());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    r.unwrap();
    f.pass(&mut idx);
    assert_eq!(idx.note_count().unwrap(), 0);
}

/// The folder is brain's whatever case the disk keeps it in.
#[test]
fn a_copy_under_a_differently_cased_memory_folder_is_withheld() {
    let f = Fixture::new();
    let (key, _) = key_and_clean();
    f.put("Working-Memory/proj/a.md", &key);
    let mut idx = f.index();
    let r = f.pass(&mut idx);
    assert_eq!(idx.note_count().unwrap(), 0);
    assert_eq!(r.skipped.len(), 1, "{:?}", r.skipped);
}

/// An index built before posts were dated reads each post again, though its file is unchanged.
#[test]
fn an_old_index_rereads_an_unchanged_post() {
    let f = Fixture::new();
    let post = "rooms/r/20261120T100000Z-bond.md";
    f.put(
        post,
        "---\nroom: r\nauthor: a\nposted: 2026-11-20T10:00:00Z\ntitle: bond\n---\nbond fee\n",
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    f.store()
        .execute("UPDATE notes SET said = NULL", [])
        .unwrap();
    f.sql()
        .execute("UPDATE meta SET value = '13' WHERE key = 'rules'", [])
        .unwrap();
    f.pass(&mut idx);
    let said: Option<String> = f
        .store()
        .query_row("SELECT said FROM notes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(said.as_deref().map(|s| &s[..10]), Some("2026-11-20"));
}

/// An index built before reminders were left out holds them, unchanged on disk: the next pass
/// rereads them and drops them.
#[test]
fn an_old_index_drops_an_unchanged_reminder() {
    let f = Fixture::new();
    let post = "rooms/r/20261120T100000Z-bond.md";
    let body = |key: &str| format!("---\nroom: r\nauthor: a\n{key}: ask\n---\nbond fee\n");
    f.put(post, &body("slip_by"));
    let mut idx = f.index();
    f.pass(&mut idx);
    assert_eq!(idx.note_count().unwrap(), 1);
    // The same bytes and time, as the index of the old release saw them.
    let path = f.vault.path().join(post);
    let when = fs::metadata(&path).unwrap().modified().unwrap();
    f.put(post, &body("slip_of"));
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(when)
        .unwrap();
    f.sql()
        .execute("UPDATE meta SET value = '14' WHERE key = 'rules'", [])
        .unwrap();
    let r = f.pass(&mut idx);
    assert_eq!(r.skipped.len(), 1);
    assert_eq!(idx.note_count().unwrap(), 0);
}
