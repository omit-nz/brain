use std::fs;
use std::path::{Path, PathBuf};

use brain_hours::{Client, Hours, SignKind, Switch};
use brain_index::db::{self, Durability};
use brain_index::{files, store};
use jiff::civil::Date;
use rusqlite::Connection;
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

/// A copy made while hours were on never turns them back on without the person's yes.
#[test]
fn hours_off_stays_off_in_brain_copies() {
    let dir = seeded();
    assert!(store::copy_today(dir.path(), day(0)).unwrap());
    Hours::open(dir.path())
        .unwrap()
        .set_switch(Switch::Off)
        .unwrap();
    restore_brain(dir.path());
    let h = Hours::open(dir.path()).unwrap();
    assert_eq!(h.switch().unwrap(), Switch::Off);
    let listed = h.directory().unwrap();
    assert_eq!(listed.client("acme").unwrap().name, "Acme Ltd");
}
