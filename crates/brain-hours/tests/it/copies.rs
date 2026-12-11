use std::fs;
use std::path::Path;

use brain_hours::{
    AppType, Client, Hours, SignKind, Source, Span, Switch, copy_today, ready, set_aside,
};
use brain_index::store::Updating;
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
    assert!(err.is::<Updating>(), "{err:#}");
    assert!(!dir.path().join("hours.db").exists());

    // The copies alone show hours were kept here.
    fs::remove_file(dir.path().join("hours.made")).unwrap();
    let err = Hours::open_in(dir.path(), tz()).err().unwrap();
    assert!(err.is::<Updating>(), "{err:#}");
    assert!(!dir.path().join("hours.db").exists());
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

#[test]
fn a_copy_marks_hours_kept_from_before_copies() {
    let dir = seeded_hours();
    fs::remove_file(dir.path().join("hours.made")).unwrap();
    assert!(copy_today(dir.path(), day(0)).unwrap());
    assert!(dir.path().join("hours.made").exists());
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
