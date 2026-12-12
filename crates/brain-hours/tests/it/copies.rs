use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use brain_hours::{
    AppType, Client, Hours, Restoring, SignKind, Source, Span, Switch, copy_today, ready, set_aside,
};
use brain_index::copies::Restored;
use brain_platform::clock::day_start;
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use rusqlite::Connection;
use tempfile::TempDir;

const MIN: i64 = 60_000;

fn tz() -> TimeZone {
    TimeZone::get("Pacific/Auckland").unwrap()
}

fn monday() -> i64 {
    day_start("2026-12-07T10:00:00+13:00".parse().unwrap(), &tz()).as_millisecond()
}

fn day(offset: i64) -> Date {
    Date::constant(2026, 12, 7)
        .checked_add(jiff::Span::new().days(offset))
        .unwrap()
}

fn now() -> Timestamp {
    "2026-12-11T05:00:00Z".parse().unwrap()
}

fn lose_logs(data: &Path) {
    for end in ["-wal", "-shm"] {
        let _ = fs::remove_file(data.join(format!("hours.db{end}")));
    }
}

fn seeded_hours() -> TempDir {
    let dir = TempDir::new().unwrap();
    let h = Hours::open_in(dir.path(), tz()).unwrap();
    h.set_switch(Switch::On).unwrap();
    h.client_add(&Client {
        id: "acme".into(),
        name: "Acme Ltd".into(),
        active: true,
    })
    .unwrap();
    h.project_add("p1", "acme", "Acme App").unwrap();
    h.sign_add("p1", SignKind::Repo, "git.example.test/acme/app")
        .unwrap();
    h.put_span(&Span {
        key: "s1".into(),
        start_ms: monday(),
        end_ms: monday() + 45 * MIN,
        client_id: Some("acme".into()),
        project_id: Some("p1".into()),
        out: false,
        app_type: AppType::Terminal,
        source: Source::Person,
        rule: None,
        written_at_ms: monday() + 45 * MIN,
    })
    .unwrap();
    drop(h);
    dir
}

fn assert_seeded_present(dir: &Path) {
    let h = Hours::open_in(dir, tz()).unwrap();
    assert_eq!(h.switch().unwrap(), Switch::On);
    let d = h.directory().unwrap();
    assert_eq!(d.client("acme").unwrap().name, "Acme Ltd");
    assert_eq!(d.projects.len(), 1);
    let totals = h.day_totals(monday()).unwrap();
    let acme = totals
        .clients
        .iter()
        .find(|c| c.client_id == "acme")
        .expect("Acme minutes restored");
    assert_eq!(acme.minutes, 45);
}

#[test]
fn copy_today_does_nothing_before_hours_exist() {
    let dir = TempDir::new().unwrap();
    assert!(!copy_today(dir.path(), day(0)).unwrap());
    assert!(!dir.path().join("hours.db").exists());
    assert!(!dir.path().join("hours.made").exists());
    assert!(!dir.path().join("hours-copies").exists());
}

#[test]
fn copy_today_keeps_one_per_day_and_newest_seven_without_touching_store_copies() {
    let dir = seeded_hours();
    let store_copies = dir.path().join("store-copies");
    fs::create_dir(&store_copies).unwrap();
    fs::write(store_copies.join("1.2026-12-07.db"), b"store snapshot").unwrap();

    assert!(copy_today(dir.path(), day(0)).unwrap());
    assert!(!copy_today(dir.path(), day(0)).unwrap());

    let hours_copies = dir.path().join("hours-copies");
    fs::write(hours_copies.join("2.2026-12-08.db.tmp.99"), b"half made").unwrap();

    for offset in 1..=9 {
        assert!(copy_today(dir.path(), day(offset)).unwrap());
    }

    let mut names: Vec<String> = fs::read_dir(&hours_copies)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    let expected: Vec<String> = (4..=10)
        .map(|n| format!("{n}.{}.db", day((n - 1) as i64)))
        .collect();
    let mut expected_sorted = expected;
    expected_sorted.sort();
    assert_eq!(names, expected_sorted);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for name in &names {
            let mode = fs::metadata(hours_copies.join(name))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o077, 0, "{name} mode {mode:o}");
        }
    }

    assert_eq!(
        fs::read(store_copies.join("1.2026-12-07.db")).unwrap(),
        b"store snapshot"
    );
}

#[test]
fn missing_hours_db_restores_clients_switch_and_spans_from_newest_whole_copy() {
    let dir = seeded_hours();
    assert!(copy_today(dir.path(), day(0)).unwrap());
    assert!(copy_today(dir.path(), day(1)).unwrap());

    // Damage the newer copy (2.<day1>.db) so restore must fall back to 1.<day0>.db.
    let newest = dir
        .path()
        .join("hours-copies")
        .join(format!("2.{}.db", day(1)));
    fs::write(&newest, b"damaged copy").unwrap();

    lose_logs(dir.path());
    fs::remove_file(dir.path().join("hours.db")).unwrap();

    ready(dir.path(), now()).unwrap();
    assert_seeded_present(dir.path());
}

#[test]
fn copy_today_on_missing_hours_db_never_rotates_away_saved_copies() {
    let dir = seeded_hours();
    assert!(copy_today(dir.path(), day(0)).unwrap());

    lose_logs(dir.path());
    fs::remove_file(dir.path().join("hours.db")).unwrap();

    for offset in 1..=10 {
        assert!(!copy_today(dir.path(), day(offset)).unwrap());
    }

    ready(dir.path(), now()).unwrap();
    assert_seeded_present(dir.path());
}

#[test]
fn unreadable_hours_db_is_set_aside_with_its_wal_and_restored_by_the_writer() {
    let dir = seeded_hours();
    assert!(copy_today(dir.path(), day(0)).unwrap());

    lose_logs(dir.path());
    fs::write(dir.path().join("hours.db"), b"corrupt header").unwrap();
    fs::write(dir.path().join("hours.db-wal"), b"corrupt wal bytes").unwrap();

    ready(dir.path(), now()).unwrap();
    assert_seeded_present(dir.path());

    let aside = set_aside(dir.path());
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert!(aside[0].starts_with("hours.db.unreadable-"), "{aside:?}");
    assert_eq!(
        fs::read(dir.path().join(&aside[0])).unwrap(),
        b"corrupt header"
    );
    assert_eq!(
        fs::read(dir.path().join(format!("{}-wal", aside[0]))).unwrap(),
        b"corrupt wal bytes"
    );
}

#[test]
fn hours_db_from_a_newer_brain_is_refused_and_never_set_aside() {
    let dir = seeded_hours();
    lose_logs(dir.path());
    let conn = Connection::open(dir.path().join("hours.db")).unwrap();
    conn.execute(
        "INSERT INTO schema_migrations(namespace, id, applied_at) VALUES ('hours', '9999_newer', '')",
        [],
    )
    .unwrap();
    drop(conn);
    ready(dir.path(), now()).unwrap();

    let err = match Hours::open_in(dir.path(), tz()) {
        Ok(_) => panic!("expected newer brain refusal"),
        Err(e) => e,
    };
    let rendered = format!("{err:#}");
    assert!(
        rendered.contains("newer"),
        "expected newer brain refusal, got: {rendered}"
    );
    assert!(set_aside(dir.path()).is_empty());
}

#[test]
fn a_first_open_makes_hours_and_marks_them_made() {
    let dir = TempDir::new().unwrap();
    drop(Hours::open_in(dir.path(), tz()).unwrap());
    assert!(dir.path().join("hours.db").is_file());
    assert!(dir.path().join("hours.made").exists());
}

#[test]
fn an_open_never_makes_hours_over_lost_ones() {
    let dir = seeded_hours();
    assert!(copy_today(dir.path(), day(0)).unwrap());
    lose_logs(dir.path());
    fs::remove_file(dir.path().join("hours.db")).unwrap();
    let err = Hours::open_in(dir.path(), tz()).err().unwrap();
    assert!(err.is::<Restoring>(), "{err:#}");
    assert!(!dir.path().join("hours.db").exists());

    // The copies alone show hours were kept here.
    fs::remove_file(dir.path().join("hours.made")).unwrap();
    let err = Hours::open_in(dir.path(), tz()).err().unwrap();
    assert!(err.is::<Restoring>(), "{err:#}");
    assert!(!dir.path().join("hours.db").exists());
}

#[test]
fn an_open_never_makes_hours_over_an_emptied_one() {
    let dir = seeded_hours();
    assert!(copy_today(dir.path(), day(0)).unwrap());
    lose_logs(dir.path());
    let hours = dir.path().join("hours.db");
    fs::write(&hours, b"").unwrap();
    let err = Hours::open_in(dir.path(), tz()).err().unwrap();
    assert!(err.is::<Restoring>(), "{err:#}");
    assert_eq!(fs::metadata(&hours).unwrap().len(), 0);
    assert_eq!(
        ready(dir.path(), now()).unwrap(),
        Some(Restored::FromCopy(day(0)))
    );
    assert_seeded_present(dir.path());
}

/// A first open makes `hours.db` empty a moment before it writes its first page, so an empty one
/// where hours were never kept is being made, and the writer leaves it.
#[test]
fn ready_leaves_an_empty_hours_db_a_first_open_is_making() {
    let dir = TempDir::new().unwrap();
    let hours = dir.path().join("hours.db");
    fs::write(&hours, b"").unwrap();
    assert_eq!(ready(dir.path(), now()).unwrap(), None);
    assert!(hours.is_file());
}

#[test]
fn an_emptied_hours_db_is_restored_by_the_writer() {
    let dir = seeded_hours();
    assert!(copy_today(dir.path(), day(0)).unwrap());
    lose_logs(dir.path());
    fs::write(dir.path().join("hours.db"), b"").unwrap();
    ready(dir.path(), now()).unwrap();
    assert_seeded_present(dir.path());
}

/// The state a removal in the documented order leaves for a moment: copies and marker gone,
/// `hours.db` still there. Whoever looks at it then must not write the marker back, or the record
/// the removal takes next reads as lost and comes back fresh.
fn seeded_hours_with_marker_removed() -> TempDir {
    let dir = seeded_hours();
    fs::remove_file(dir.path().join("hours.made")).unwrap();
    dir
}

#[test]
fn an_open_of_hours_already_there_writes_no_marker() {
    let dir = seeded_hours_with_marker_removed();
    drop(Hours::open_in(dir.path(), tz()).unwrap());
    assert!(!dir.path().join("hours.made").exists());
}

#[test]
fn ready_for_hours_already_there_writes_no_marker() {
    let dir = seeded_hours_with_marker_removed();
    assert_eq!(ready(dir.path(), now()).unwrap(), None);
    assert!(!dir.path().join("hours.made").exists());
}

#[test]
fn a_copy_of_hours_already_there_writes_no_marker_and_its_copy_shows_them_kept() {
    let dir = seeded_hours_with_marker_removed();
    assert!(copy_today(dir.path(), day(0)).unwrap());
    assert!(!dir.path().join("hours.made").exists());
    fs::remove_file(dir.path().join("hours.db")).unwrap();
    assert!(brain_hours::lost(dir.path()));
}

/// A client taken off the list leaves no word of its own in a copy, not even in a page SQLite
/// freed.
#[test]
fn a_removed_client_is_scrubbed_from_every_copy() {
    let dir = seeded_hours();
    let h = Hours::open_in(dir.path(), tz()).unwrap();
    h.contact_add("acme", "ceo@acme-contact.example").unwrap();
    h.domain_add("acme", "acme-domain.example").unwrap();
    h.client_add(&Client {
        id: "kept".into(),
        name: "Kept Co".into(),
        active: true,
    })
    .unwrap();
    drop(h);
    assert!(copy_today(dir.path(), day(0)).unwrap());
    assert!(copy_today(dir.path(), day(1)).unwrap());

    Hours::open_in(dir.path(), tz())
        .unwrap()
        .client_remove("acme")
        .unwrap();

    let copies = dir.path().join("hours-copies");
    let mut seen = 0;
    for entry in fs::read_dir(&copies).unwrap() {
        let path = entry.unwrap().path();
        let bytes = fs::read(&path).unwrap();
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
        let conn = Connection::open(&path).unwrap();
        let names: Vec<String> = conn
            .prepare("SELECT name FROM clients")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(names, ["Kept Co"]);
        seen += 1;
    }
    assert_eq!(seen, 2);
}

/// Hours turned off stay off through a restore: a copy made while they were on never turns them
/// back on without the person's yes.
#[test]
fn hours_turned_off_stay_off_in_a_restored_record() {
    let dir = seeded_hours();
    assert!(copy_today(dir.path(), day(0)).unwrap());
    Hours::open_in(dir.path(), tz())
        .unwrap()
        .set_switch(Switch::Off)
        .unwrap();
    lose_logs(dir.path());
    fs::remove_file(dir.path().join("hours.db")).unwrap();
    ready(dir.path(), now()).unwrap();
    let h = Hours::open_in(dir.path(), tz()).unwrap();
    assert_eq!(h.switch().unwrap(), Switch::Off);
    assert_eq!(
        h.directory().unwrap().client("acme").unwrap().name,
        "Acme Ltd"
    );
}

fn only_copy(data: &Path) -> PathBuf {
    let mut copies: Vec<PathBuf> = fs::read_dir(data.join("hours-copies"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(copies.len(), 1, "{copies:?}");
    copies.pop().unwrap()
}

fn has_acme(copy: &Path) -> bool {
    Connection::open(copy)
        .unwrap()
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM clients WHERE id = 'acme')",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

/// A copy another connection holds is waited for, never taken for one SQLite cannot read.
#[test]
fn a_scrub_waits_for_a_copy_in_use_and_keeps_it() {
    let dir = seeded_hours();
    assert!(copy_today(dir.path(), day(0)).unwrap());
    let copy = only_copy(dir.path());
    let (held, holding) = mpsc::channel();
    let holder = thread::spawn({
        let copy = copy.clone();
        move || {
            let conn = Connection::open(&copy).unwrap();
            conn.execute_batch("BEGIN EXCLUSIVE").unwrap();
            held.send(()).unwrap();
            thread::sleep(Duration::from_millis(100));
            conn.execute_batch("COMMIT").unwrap();
        }
    });
    holding.recv().unwrap();
    Hours::open_in(dir.path(), tz())
        .unwrap()
        .client_remove("acme")
        .unwrap();
    holder.join().unwrap();
    assert!(copy.is_file());
    assert!(!has_acme(&copy));
}

/// The one copy the scrub deletes is one SQLite cannot read: nothing in it can be changed.
#[test]
fn a_copy_sqlite_cannot_read_is_deleted_by_the_scrub() {
    let dir = seeded_hours();
    assert!(copy_today(dir.path(), day(0)).unwrap());
    let good = only_copy(dir.path());
    let bad = dir
        .path()
        .join("hours-copies")
        .join(format!("2.{}.db", day(1)));
    fs::write(&bad, "not a database").unwrap();
    Hours::open_in(dir.path(), tz())
        .unwrap()
        .client_remove("acme")
        .unwrap();
    assert!(!bad.exists());
    assert!(!has_acme(&good));
}

/// A change being written when a copy falls due is in the copy, so a removal's scrub, which runs
/// after it commits, never misses a copy read before.
#[test]
fn a_copy_waits_for_a_change_being_written() {
    let dir = seeded_hours();
    let writer = Connection::open(dir.path().join("hours.db")).unwrap();
    writer
        .execute_batch("BEGIN IMMEDIATE; DELETE FROM clients WHERE id = 'acme';")
        .unwrap();
    let copying = thread::spawn({
        let data = dir.path().to_path_buf();
        move || copy_today(&data, day(0)).unwrap()
    });
    // Long enough for a copy that does not wait to have read.
    thread::sleep(Duration::from_millis(200));
    writer.execute_batch("COMMIT").unwrap();
    assert!(copying.join().unwrap());
    assert!(!has_acme(&only_copy(dir.path())));
}

/// A copy SQLite reads but cannot change is kept, and the removal says why it did not reach it.
#[cfg(unix)]
#[test]
fn a_copy_that_cannot_be_written_is_kept_and_the_removal_fails() {
    use std::os::unix::fs::PermissionsExt;
    let dir = seeded_hours();
    assert!(copy_today(dir.path(), day(0)).unwrap());
    let copy = only_copy(dir.path());
    fs::set_permissions(&copy, fs::Permissions::from_mode(0o400)).unwrap();
    let removed = Hours::open_in(dir.path(), tz())
        .unwrap()
        .client_remove("acme");
    fs::set_permissions(&copy, fs::Permissions::from_mode(0o600)).unwrap();
    let err = removed.err().unwrap();
    assert!(format!("{err:#}").contains("readonly"), "{err:#}");
    assert!(has_acme(&copy));
}

/// Three copies, the one the folder lists first made read only, and the path of each.
#[cfg(unix)]
fn copies_one_read_only(dir: &Path) -> (Vec<PathBuf>, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    for offset in 0..3 {
        assert!(copy_today(dir, day(offset)).unwrap());
    }
    let all: Vec<PathBuf> = fs::read_dir(dir.join("hours-copies"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(all.len(), 3);
    fs::set_permissions(&all[0], fs::Permissions::from_mode(0o400)).unwrap();
    let locked = all[0].clone();
    (all, locked)
}

#[cfg(unix)]
#[test]
fn a_removal_scrubs_every_copy_past_one_it_cannot_change() {
    use std::os::unix::fs::PermissionsExt;
    let dir = seeded_hours();
    let (all, locked) = copies_one_read_only(dir.path());
    let removed = Hours::open_in(dir.path(), tz())
        .unwrap()
        .client_remove("acme");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o600)).unwrap();
    let err = removed.err().unwrap();
    assert!(format!("{err:#}").contains("readonly"), "{err:#}");
    for copy in all.iter().filter(|c| **c != locked) {
        assert!(!has_acme(copy), "{}", copy.display());
    }
}

#[cfg(unix)]
#[test]
fn a_removal_run_again_finishes_the_copies() {
    use std::os::unix::fs::PermissionsExt;
    let dir = seeded_hours();
    let (all, locked) = copies_one_read_only(dir.path());
    let h = Hours::open_in(dir.path(), tz()).unwrap();
    assert!(h.client_remove("acme").is_err());
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o600)).unwrap();
    h.client_remove("acme").unwrap();
    for copy in &all {
        assert!(!has_acme(copy), "{}", copy.display());
    }
    let err = h.client_remove("acme").err().unwrap();
    assert_eq!(format!("{err:#}"), "no client acme");
}

/// A copy listed and then rotated away before the scrub reached it is passed over.
#[cfg(unix)]
#[test]
fn a_removal_passes_over_a_copy_gone_since_the_folder_was_read() {
    let dir = seeded_hours();
    assert!(copy_today(dir.path(), day(0)).unwrap());
    let gone = dir
        .path()
        .join("hours-copies")
        .join(format!("2.{}.db", day(1)));
    std::os::unix::fs::symlink(dir.path().join("rotated-away.db"), &gone).unwrap();
    Hours::open_in(dir.path(), tz())
        .unwrap()
        .client_remove("acme")
        .unwrap();
    assert!(!has_acme(
        &dir.path()
            .join("hours-copies")
            .join(format!("1.{}.db", day(0)))
    ));
}

/// On a day already copied, a copy takes no lock, so a change being written never waits on it.
#[test]
fn a_copy_not_due_waits_for_nothing() {
    let dir = seeded_hours();
    assert!(copy_today(dir.path(), day(0)).unwrap());
    let writer = Connection::open(dir.path().join("hours.db")).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(!copy_today(dir.path(), day(0)).unwrap());
    writer.execute_batch("COMMIT").unwrap();
}

/// What a background look finds after a removal in the documented order: no marker, no copies, no
/// record. Only a person's door makes hours again, never `open_existing`.
#[test]
fn open_existing_makes_no_hours_where_there_are_none() {
    let dir = TempDir::new().unwrap();
    assert!(Hours::open_existing(dir.path()).unwrap().is_none());
    assert!(!dir.path().join("hours.db").exists());
    assert!(!dir.path().join("hours.made").exists());
}

/// An open that finds `hours.db` empty, as a first open cut short leaves it, marks hours made.
#[test]
fn a_first_open_cut_short_still_marks_hours_made() {
    let dir = TempDir::new().unwrap();
    // A folder where SQLite keeps its log fails the open after `hours.db` is made.
    fs::create_dir(dir.path().join("hours.db-wal")).unwrap();
    assert!(Hours::open_in(dir.path(), tz()).is_err());
    fs::remove_dir(dir.path().join("hours.db-wal")).unwrap();
    drop(Hours::open_in(dir.path(), tz()).unwrap());
    assert!(dir.path().join("hours.made").exists());
}

/// Cut short after its tables are made, a first open has already marked hours made: a record that
/// holds tables is one no later open marks.
#[cfg(unix)]
#[test]
fn a_first_open_cut_short_after_its_tables_still_marks_hours_made() {
    let dir = TempDir::new().unwrap();
    // A folder taken for a migration copy from an earlier run fails the open once the tables
    // have committed, where it drops the earlier copies.
    let copy = dir.path().join("hours.db.v0");
    fs::create_dir(&copy).unwrap();
    fs::File::open(&copy)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH)
        .unwrap();
    assert!(Hours::open_in(dir.path(), tz()).is_err());
    fs::remove_dir(&copy).unwrap();
    drop(Hours::open_in(dir.path(), tz()).unwrap());
    assert!(dir.path().join("hours.made").exists());
}

/// Switched to WAL, a first open has written SQLite's first page before any table: cut short
/// there, it leaves `hours.db` holding nothing, though not empty.
fn first_page_only(dir: &Path) {
    let conn = Connection::open(dir.join("hours.db")).unwrap();
    conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get::<_, String>(0))
        .unwrap();
    drop(conn);
    assert!(fs::metadata(dir.join("hours.db")).unwrap().len() > 0);
}

#[test]
fn a_first_open_cut_short_after_the_first_page_still_marks_hours_made() {
    let dir = TempDir::new().unwrap();
    first_page_only(dir.path());
    drop(Hours::open_in(dir.path(), tz()).unwrap());
    assert!(dir.path().join("hours.made").exists());
}

#[test]
fn open_existing_leaves_hours_holding_nothing_to_the_door() {
    let dir = TempDir::new().unwrap();
    first_page_only(dir.path());
    assert!(Hours::open_existing(dir.path()).unwrap().is_none());
    let conn = Connection::open(dir.path().join("hours.db")).unwrap();
    let tables: i64 = conn
        .query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))
        .unwrap();
    assert_eq!(tables, 0);
}

/// Looking at what a read-only `hours.db` holds must not open it read-only first: SQLite would
/// leave its `-wal` and `-shm` read-only beside it, and every later write would fail.
#[cfg(unix)]
#[test]
fn either_open_writes_to_a_read_only_hours_db() {
    use std::os::unix::fs::PermissionsExt;
    type Open = fn(&Path) -> Hours;
    let opens: [Open; 2] = [
        |d| Hours::open_in(d, tz()).unwrap(),
        |d| Hours::open_existing(d).unwrap().unwrap(),
    ];
    for open in opens {
        let dir = seeded_hours();
        let db = dir.path().join("hours.db");
        fs::set_permissions(&db, fs::Permissions::from_mode(0o444)).unwrap();
        let hours = open(dir.path());
        hours.set_switch(Switch::Off).unwrap();
        for end in ["-wal", "-shm"] {
            let m = fs::metadata(dir.path().join(format!("hours.db{end}"))).unwrap();
            assert_eq!(m.permissions().mode() & 0o777, 0o600, "hours.db{end}");
        }
    }
}

/// A background look leaves a first open cut short to the door, which marks it; migrated here,
/// it would be a record no open marks.
#[test]
fn open_existing_leaves_an_empty_hours_db_to_the_door() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("hours.db"), b"").unwrap();
    assert!(Hours::open_existing(dir.path()).unwrap().is_none());
    assert_eq!(fs::metadata(dir.path().join("hours.db")).unwrap().len(), 0);
    drop(Hours::open_in(dir.path(), tz()).unwrap());
    assert!(dir.path().join("hours.made").exists());
}

#[cfg(unix)]
#[test]
fn open_existing_refuses_hours_that_are_a_link_to_an_empty_file() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("empty"), b"").unwrap();
    std::os::unix::fs::symlink(dir.path().join("empty"), dir.path().join("hours.db")).unwrap();
    let Err(e) = Hours::open_existing(dir.path()) else {
        panic!("a linked hours.db opened");
    };
    assert!(format!("{e:#}").contains("is a link"), "{e:#}");
}

#[test]
fn open_existing_opens_the_hours_that_are_there() {
    let dir = seeded_hours();
    let hours = Hours::open_existing(dir.path()).unwrap().unwrap();
    assert_eq!(hours.switch().unwrap(), Switch::On);
}
