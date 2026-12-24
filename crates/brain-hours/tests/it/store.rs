use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use brain_hours::{Client, Hours, SignKind, Switch};
use brain_index::db::{self, Durability};
use brain_index::{files, fold, store};
use jiff::civil::Date;
use rusqlite::{Connection, ErrorCode};
use tempfile::TempDir;

fn day(offset: i64) -> Date {
    Date::constant(2026, 12, 7)
        .checked_add(jiff::Span::new().days(offset))
        .unwrap()
}

fn client(id: &str, name: &str) -> Client {
    Client {
        id: id.into(),
        name: name.into(),
        active: true,
    }
}

fn seeded() -> TempDir {
    let dir = crate::data();
    let h = Hours::open(dir.path()).unwrap();
    h.set_switch(Switch::On).unwrap();
    h.client_add(&client("acme", "Acme Ltd")).unwrap();
    h.contact_add("acme", "ceo@acme-contact.example").unwrap();
    h.domain_add("acme", "acme-domain.example").unwrap();
    h.project_add("p1", "acme", "Acme App").unwrap();
    h.client_add(&client("kept", "Kept Co")).unwrap();
    dir
}

/// An hours record as 0.9.0 left it in the archive the upgrade keeps.
fn archive_legacy(data: &Path) -> PathBuf {
    let archive = data.join(files::LEGACY_ARCHIVE);
    brain_platform::fs::create_dir_private(&archive).unwrap();
    let path = archive.join("hours.db.1");
    let conn = db::open(
        &path,
        brain_hours::LEGACY_HOURS_MIGRATIONS,
        Durability::Full,
    )
    .unwrap();
    conn.execute(
        "INSERT INTO clients(id, name) VALUES ('acme', 'Acme Ltd'), ('kept', 'Kept Co')",
        [],
    )
    .unwrap();
    db::seal(conn, &path, &archive.join("hours.db.2")).unwrap();
    archive.join("hours.db.2")
}

fn names(copy: &Path) -> Vec<String> {
    Connection::open(copy)
        .unwrap()
        .prepare("SELECT name FROM clients ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn copies(data: &Path) -> Vec<PathBuf> {
    fs::read_dir(data.join(files::BRAIN_COPIES))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect()
}

fn restore_brain(data: &Path) {
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(data.join(format!("{}{end}", files::BRAIN)));
    }
    store::restore(data, day(2)).unwrap();
}

#[test]
fn a_reader_before_brain_made_creates_nothing() {
    let dir = TempDir::new().unwrap();
    let refused = |data: &Path| Hours::open(data).err().unwrap().is::<store::Updating>();
    assert!(refused(dir.path()));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);

    // A store with no `brain.made` is not one a door may write to, or migrate.
    let brain = dir.path().join(files::BRAIN);
    drop(db::open(&brain, store::MIGRATIONS, Durability::Full).unwrap());
    let before = fs::read(&brain).unwrap();
    assert!(refused(dir.path()));
    assert_eq!(fs::read(&brain).unwrap(), before);
}

#[test]
fn a_placement_write_counts_the_directory_once() {
    let dir = crate::data();
    let h = Hours::open(dir.path()).unwrap();
    let version = || h.setting("directory_version").unwrap().unwrap();
    let acme = client("acme", "Acme Ltd");
    let steps: [(&str, &dyn Fn(), &str); 13] = [
        ("a client added", &|| h.client_add(&acme).unwrap(), "1"),
        ("the same again", &|| h.client_add(&acme).unwrap(), "1"),
        (
            "a client renamed",
            &|| h.client_add(&client("acme", "Acme")).unwrap(),
            "2",
        ),
        (
            "a client no longer worked for",
            &|| {
                let off = Client {
                    active: false,
                    ..client("acme", "Acme")
                };
                h.client_add(&off).unwrap();
            },
            "3",
        ),
        (
            "a domain",
            &|| h.domain_add("acme", "acme.example").unwrap(),
            "4",
        ),
        (
            "the same domain, ignored",
            &|| h.domain_add("acme", "acme.example").unwrap(),
            "4",
        ),
        (
            "a contact places nothing",
            &|| h.contact_add("acme", "ana@acme.example").unwrap(),
            "4",
        ),
        (
            "a project",
            &|| h.project_add("p1", "acme", "App").unwrap(),
            "5",
        ),
        (
            "the same project",
            &|| h.project_add("p1", "acme", "App").unwrap(),
            "5",
        ),
        (
            "a project renamed",
            &|| h.project_add("p1", "acme", "Kiln").unwrap(),
            "6",
        ),
        (
            "a sign",
            &|| h.sign_add("p1", SignKind::Word, "kiln").unwrap(),
            "7",
        ),
        (
            "the same sign, ignored",
            &|| h.sign_add("p1", SignKind::Word, "kiln").unwrap(),
            "7",
        ),
        (
            "a client removed, with all of its own",
            &|| h.client_remove("acme").unwrap(),
            "8",
        ),
    ];
    for (step, write, counted) in steps {
        write();
        assert_eq!(version(), counted, "{step}");
    }

    // Writes inside one change, as an import makes them, are counted and kept together.
    h.transaction(|| {
        h.client_add(&client("b", "Bolt"))?;
        h.client_add(&client("c", "Cask"))
    })
    .unwrap();
    assert_eq!(version(), "10");
    let failed = h.transaction(|| -> anyhow::Result<()> {
        h.client_add(&client("d", "Dune"))?;
        anyhow::bail!("cut short")
    });
    assert!(failed.is_err());
    assert_eq!(version(), "10");
    assert!(h.directory().unwrap().client("d").is_none());
    h.client_add(&client("d", "Dune")).unwrap();
    assert_eq!(version(), "11");
}

/// A change holds the write from its start, so another writer waits its turn and never leaves it
/// to fail on what it has read. One inside another is undone alone.
#[test]
fn a_change_takes_the_write_before_it_reads() {
    let dir = crate::data();
    let h = Hours::open(dir.path()).unwrap();
    let other = Connection::open(dir.path().join(files::BRAIN)).unwrap();
    other.busy_timeout(Duration::ZERO).unwrap();
    let write = "INSERT INTO settings(key, value) VALUES ('other', '1')";
    h.transaction(|| {
        h.switch()?;
        let refused = other.execute(write, []).unwrap_err();
        assert_eq!(refused.sqlite_error_code(), Some(ErrorCode::DatabaseBusy));
        h.client_add(&client("acme", "Acme Ltd"))?;
        let inner = h.transaction(|| -> anyhow::Result<()> {
            h.client_add(&client("cut", "Cut Short"))?;
            anyhow::bail!("cut short")
        });
        assert!(inner.is_err());
        Ok(())
    })
    .unwrap();
    let listed = h.directory().unwrap();
    assert!(listed.client("acme").is_some());
    assert!(listed.client("cut").is_none());
    // The write is let go with the change.
    other.execute(write, []).unwrap();
}

/// A client taken off the list leaves no word of its own in a copy or the archive, not even in a
/// page SQLite freed.
#[test]
fn removing_a_client_leaves_no_byte_in_brain_copies_or_the_archive() {
    let dir = seeded();
    assert!(store::copy_today(dir.path(), day(0)).unwrap());
    assert!(store::copy_today(dir.path(), day(1)).unwrap());
    let archived = archive_legacy(dir.path());

    let h = Hours::open(dir.path()).unwrap();
    h.client_remove("acme").unwrap();

    let mut targets = copies(dir.path());
    assert_eq!(targets.len(), 2);
    targets.push(archived);
    for path in &targets {
        let bytes = fs::read(path).unwrap();
        for word in [
            &b"acme-contact"[..],
            b"acme-domain",
            b"Acme Ltd",
            b"Acme App",
        ] {
            assert!(
                !bytes.windows(word.len()).any(|w| w == word),
                "{} still holds {}",
                path.display(),
                String::from_utf8_lossy(word)
            );
        }
        assert_eq!(names(path), ["Kept Co"], "{}", path.display());
    }
    let unknown = h.client_remove("acme").unwrap_err().to_string();
    assert_eq!(unknown, "no client acme");
}

/// One already off the list may still be in a copy, so removing it again finishes the job.
#[test]
fn a_removal_run_again_finishes_the_copies() {
    let dir = seeded();
    let archived = archive_legacy(dir.path());
    Connection::open(dir.path().join(files::BRAIN))
        .unwrap()
        .execute("DELETE FROM clients WHERE id = 'acme'", [])
        .unwrap();
    Hours::open(dir.path())
        .unwrap()
        .client_remove("acme")
        .unwrap();
    assert_eq!(names(&archived), ["Kept Co"]);
}

/// A removal an assistant asks for has no terminal to say it on, whether or not the scrub fails
/// on another file.
#[test]
fn a_removal_that_cannot_reach_a_kept_file_leaves_a_notice() {
    for another_fails in [false, true] {
        let dir = seeded();
        let archive = dir.path().join(files::LEGACY_ARCHIVE);
        brain_platform::fs::create_dir_private(&archive).unwrap();
        fs::write(archive.join("odd.db"), "not a database ".repeat(400)).unwrap();
        if another_fails {
            Connection::open(archive.join("stray.db"))
                .unwrap()
                .execute_batch("CREATE TABLE clients(x)")
                .unwrap();
        }

        let done = Hours::open(dir.path()).unwrap().client_remove("acme");

        assert_eq!(done.is_err(), another_fails, "{done:?}");
        let told: String = Connection::open(dir.path().join(files::BRAIN))
            .unwrap()
            .query_row(
                "SELECT value FROM meta WHERE key = 'notice.unscrubbed'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(told.contains("odd.db"), "{told}");
    }
}

/// A kept value of the store at `path`.
fn kept(path: &Path, key: &str) -> String {
    Connection::open(path)
        .unwrap()
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
            r.get(0)
        })
        .unwrap()
}

/// A copy restored after a removal no longer counts as read, so the hours it placed are read
/// again without the client.
#[test]
fn a_copy_restored_after_a_removal_is_read_again() {
    let dir = seeded();
    assert!(store::copy_today(dir.path(), day(0)).unwrap());
    let h = Hours::open(dir.path()).unwrap();
    let before = h.setting("directory_version").unwrap();
    h.client_remove("acme").unwrap();
    drop(h);
    restore_brain(dir.path());
    let h = Hours::open(dir.path()).unwrap();
    assert!(h.directory().unwrap().client("acme").is_none());
    assert_ne!(h.setting("directory_version").unwrap(), before);
}

/// Only a copy the client is taken out of is counted, and the removal and its count are kept
/// together or not at all, so a removal run again still counts it.
#[test]
fn a_copy_is_counted_with_what_a_removal_takes_out_of_it() {
    let dir = seeded();
    assert!(store::copy_today(dir.path(), day(0)).unwrap());
    let copy = copies(dir.path()).pop().unwrap();
    let before = kept(&copy, "directory_version");
    let h = Hours::open(dir.path()).unwrap();
    h.client_add(&client("late", "Late Co")).unwrap();
    h.client_remove("late").unwrap();
    assert_eq!(kept(&copy, "directory_version"), before);

    Connection::open(&copy)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER no_count BEFORE UPDATE ON settings
             BEGIN SELECT RAISE(ABORT, 'no count'); END",
        )
        .unwrap();
    assert!(h.client_remove("acme").is_err());
    assert_eq!(names(&copy), ["Acme Ltd", "Kept Co"]);
    Connection::open(&copy)
        .unwrap()
        .execute_batch("DROP TRIGGER no_count")
        .unwrap();
    h.client_remove("acme").unwrap();
    assert_eq!(names(&copy), ["Kept Co"]);
    assert_ne!(kept(&copy, "directory_version"), before);
}

/// The store a start set aside is changed in one transaction of the scrub's own, which what
/// hours keep together has to fit inside.
#[test]
fn a_removal_reaches_a_store_that_was_set_aside() {
    let dir = seeded();
    assert!(store::copy_today(dir.path(), day(0)).unwrap());
    let aside = dir.path().join(format!("{}.unreadable-1", files::BRAIN));
    fs::copy(copies(dir.path()).pop().unwrap(), &aside).unwrap();

    Hours::open(dir.path())
        .unwrap()
        .client_remove("acme")
        .unwrap();

    assert_eq!(names(&aside), ["Kept Co"]);
}

/// A copy made while hours were on never turns them back on without the person's yes.
#[test]
fn hours_off_stays_off_in_brain_copies() {
    let dir = seeded();
    assert!(store::copy_today(dir.path(), day(0)).unwrap());
    let archived = archive_legacy(dir.path());
    Hours::open(dir.path())
        .unwrap()
        .set_switch(Switch::Off)
        .unwrap();
    assert_eq!(kept(&archived, "hours"), "off");
    restore_brain(dir.path());
    let h = Hours::open(dir.path()).unwrap();
    assert_eq!(h.switch().unwrap(), Switch::Off);
    let listed = h.directory().unwrap();
    assert_eq!(listed.client("acme").unwrap().name, "Acme Ltd");
}

/// The tables `migrations` makes, by name.
fn tables_of(migrations: &db::Migrations) -> Vec<String> {
    let conn = db::open_memory().unwrap();
    for (_, sql) in migrations.steps {
        conn.execute_batch(sql).unwrap();
    }
    conn.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite~_%' ESCAPE '~'
         ORDER BY name",
    )
    .unwrap()
    .query_map([], |r| r.get(0))
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

/// A table the fold is not told of is left in the archive, rows and all.
#[test]
fn legacy_names_every_table_of_the_file() {
    let legacy = brain_hours::LEGACY;
    let mut named: Vec<String> = legacy
        .tables
        .iter()
        .map(|(_, old)| old.to_string())
        .collect();
    named.sort();
    assert_eq!(named, tables_of(legacy.steps));
}

/// Each table goes to its own table of the new namespace, and every one of those is filled: two
/// mapped to one target would leave the other empty.
#[test]
fn legacy_targets_are_the_new_namespace_one_to_one() {
    let mut targets: Vec<String> = brain_hours::LEGACY
        .tables
        .iter()
        .map(|(new, _)| new.to_string())
        .collect();
    targets.sort();
    assert_eq!(targets, tables_of(brain_hours::BRAIN_HOURS_MIGRATIONS));
}

/// One row in every table of an old hours record, as its release's last step left it.
const OLD_ROWS: &[(&str, &str)] = &[
    ("meta", "('note', 'kept')"),
    ("clients", "('c1', 'Client One', 1)"),
    ("client_domains", "('c1', 'example.com')"),
    ("client_contacts", "('c1', 'ana@example.com')"),
    ("projects", "('j1', 'c1', 'Project', 1)"),
    ("project_signs", "('j1', 'word', 'kiln')"),
    ("settings", "('hours', 'off')"),
    (
        "hour_spans",
        "('k1', 1, 2, 'c1', 'j1', 0, 'editor', 'person', NULL, 'c1', 3)",
    ),
    ("weeks", "('2026-01-05', 1, 2)"),
];

fn rows(c: &Connection, sql: &str) -> Vec<String> {
    let mut st = c.prepare(sql).unwrap();
    let n = st.column_count();
    let mut out: Vec<String> = st
        .query_map([], |r| {
            let row: Vec<String> = (0..n)
                .map(|i| format!("{:?}", r.get_ref(i).unwrap()))
                .collect();
            Ok(row.join(" | "))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    out.sort();
    out
}

/// The descriptor the daemon hands the fold, not a copy of it: the file it names is the one read,
/// and every row of every table it maps is in `brain.db`, column for column.
#[test]
fn the_exported_descriptor_folds_every_row_into_brain_db() {
    let legacy = brain_hours::LEGACY;
    let data = tempfile::tempdir().unwrap();
    let old = Connection::open(data.path().join(files::HOURS)).unwrap();
    for (_, sql) in legacy.steps.steps {
        old.execute_batch(sql).unwrap();
    }
    old.execute(
        "INSERT INTO meta(key, value) VALUES ('schema_version', ?1)",
        [legacy.steps.steps.len().to_string()],
    )
    .unwrap();
    for (table, row) in OLD_ROWS {
        old.execute_batch(&format!("INSERT INTO {table} VALUES {row}"))
            .unwrap();
    }

    let held = fold::truth(
        data.path(),
        jiff::Timestamp::from_second(1_796_000_000).unwrap(),
        &[store::MIGRATIONS, brain_hours::BRAIN_HOURS_MIGRATIONS],
        &[legacy],
    )
    .unwrap();

    let read: Vec<&str> = held.read.iter().map(|r| r.file.as_str()).collect();
    assert_eq!(read, [files::HOURS]);
    let brain = Connection::open(data.path().join(files::BRAIN)).unwrap();
    for (new, table) in legacy.tables {
        let columns: Vec<String> = old
            .prepare("SELECT name FROM pragma_table_info(?1)")
            .unwrap()
            .query_map([table], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|c| format!("\"{}\"", c.unwrap()))
            .collect();
        let columns = columns.join(", ");
        let skip = match *table {
            "meta" => " WHERE key != 'schema_version'",
            _ => "",
        };
        let expected = rows(&old, &format!("SELECT {columns} FROM {table}{skip}"));
        assert!(!expected.is_empty(), "{table} has no row");
        assert_eq!(
            rows(&brain, &format!("SELECT {columns} FROM {new}")),
            expected,
            "{table} into {new}"
        );
    }
}

/// An old hours record SQLite cannot read, with daily copies in the folder the descriptor names,
/// is not folded: it is restored from them first.
#[test]
fn the_exported_descriptor_sends_an_unreadable_record_to_its_copies() {
    let legacy = brain_hours::LEGACY;
    let data = tempfile::tempdir().unwrap();
    fs::write(data.path().join(legacy.file), "not a database ".repeat(400)).unwrap();
    let copies = data.path().join(legacy.copies.unwrap());
    fs::create_dir(&copies).unwrap();
    fs::write(copies.join("1.2026-12-01.db"), "a copy").unwrap();

    let failed = fold::truth(
        data.path(),
        jiff::Timestamp::from_second(1_796_000_000).unwrap(),
        &[store::MIGRATIONS, brain_hours::BRAIN_HOURS_MIGRATIONS],
        &[legacy],
    )
    .unwrap_err();

    assert!(
        failed
            .to_string()
            .contains("restored from its daily copies"),
        "{failed:#}"
    );
}
