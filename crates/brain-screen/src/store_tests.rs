//! The store's behaviour, ported from desk's tests. Desk read text back through `search`; brain
//! has no reader, so these count rows and check the file instead.

use std::path::{Path, PathBuf};

use brain_index::db;
use brain_platform::fs::{Privacy, write_atomic};
use brain_platform::screen::AppType;
use rusqlite::Connection;

use crate::{Key, LinkKind, MIGRATIONS, Never, NewSegment, Purge, Source, Store};

const NOTES: &str = "com.example.notes";
const CHROME: &str = "com.google.Chrome";
const KEY: Key = Key([5; 32]);

fn open() -> (tempfile::TempDir, PathBuf, Store) {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("screen");
    let store = Store::open(&dir, &KEY).unwrap();
    (d, dir, store)
}

fn raw(dir: &Path) -> Connection {
    db::open_keyed(&dir.join(crate::FILE), MIGRATIONS, &KEY.0).unwrap()
}

fn segment(store: &Store, bundle_id: &str, title: &str, url: &str, at: i64) -> i64 {
    store
        .open_segment(&NewSegment {
            bundle_id: bundle_id.into(),
            title: title.into(),
            url: url.into(),
            started_at: at,
            private: false,
            company_id: None,
        })
        .unwrap()
}

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn hold_read(dir: &Path) -> Connection {
    let reader = raw(dir);
    reader.execute_batch("BEGIN").unwrap();
    count(&reader, "SELECT count(*) FROM screen_text");
    reader
}

#[cfg(unix)]
#[test]
fn screen_folder_and_files_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let (_d, dir, store) = open();
    segment(&store, NOTES, "t", "", 1);
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dir), 0o700);
    for e in std::fs::read_dir(&dir).unwrap() {
        let p = e.unwrap().path();
        assert_eq!(mode(&p) & 0o077, 0, "{}", p.display());
    }
}

#[test]
fn a_wrong_key_is_refused_naming_the_file() {
    let (_d, dir, store) = open();
    drop(store);
    let err = Store::open(&dir, &Key([6; 32])).err().unwrap();
    assert!(format!("{err:#}").contains("screen.db"), "{err:#}");
}

#[test]
fn same_text_twice_is_stored_once() {
    let (_d, dir, store) = open();
    let id = segment(&store, NOTES, "t", "", 1);
    assert!(
        store
            .add_text(id, 2, "hello there", Source::Ax, &[])
            .unwrap()
    );
    assert!(
        !store
            .add_text(id, 3, "hello there", Source::Ax, &[])
            .unwrap()
    );
    assert!(
        store
            .add_text(id, 4, "something else", Source::Ocr, &[])
            .unwrap()
    );
    assert!(
        store
            .add_text(id, 5, "hello there", Source::Ax, &[])
            .unwrap()
    );
    assert_eq!(count(&raw(&dir), "SELECT count(*) FROM screen_text"), 3);
}

#[test]
fn prune_drops_text_older_than_cutoff_keeps_segments() {
    let (_d, dir, store) = open();
    let id = segment(&store, NOTES, "t", "", 1);
    store
        .add_text(id, 10, "old words", Source::Ax, &[])
        .unwrap();
    store
        .add_text(id, 20, "new words", Source::Ax, &[])
        .unwrap();
    assert_eq!(store.prune(15).unwrap(), Purge::Done);
    let conn = raw(&dir);
    assert_eq!(count(&conn, "SELECT count(*) FROM screen_text"), 1);
    assert_eq!(count(&conn, "SELECT count(*) FROM screen_segments"), 1);
    assert_eq!(
        count(
            &conn,
            "SELECT count(*) FROM screen_text WHERE text = 'new words'"
        ),
        1
    );
}

#[test]
fn delete_range_takes_every_overlapping_segment_whole() {
    let (_d, dir, store) = open();
    let now = 1_000_000;
    let before = segment(&store, NOTES, "before", "", now - 3 * 3600);
    store
        .add_text(
            before,
            now - 3 * 3600 + 60,
            "untouched words",
            Source::Ax,
            &[],
        )
        .unwrap();
    store.close_segment(before, now - 3600).unwrap();
    let open_one = segment(&store, NOTES, "running", "", now - 2 * 3600);
    let links = [(
        LinkKind::Company,
        "https://www.linkedin.com/company/x".to_string(),
    )];
    store
        .add_text(open_one, now - 90 * 60, "early", Source::Ax, &links)
        .unwrap();
    store
        .add_text(open_one, now - 10 * 60, "late", Source::Ax, &[])
        .unwrap();

    assert_eq!(store.delete_range(now - 3600, now).unwrap(), Purge::Done);

    let conn = raw(&dir);
    assert_eq!(count(&conn, "SELECT count(*) FROM screen_segments"), 1);
    assert_eq!(count(&conn, "SELECT count(*) FROM screen_text"), 1);
    assert_eq!(count(&conn, "SELECT count(*) FROM screen_links"), 0);
    assert_eq!(
        count(
            &conn,
            "SELECT count(*) FROM screen_text WHERE text = 'untouched words'"
        ),
        1
    );
}

#[test]
fn set_domain_rejects_rules_that_name_no_domain() {
    let (_d, _p, store) = open();
    for rule in ["", ".", "localhost"] {
        assert!(store.set_domain(rule, false).is_err(), "{rule:?}");
    }
    assert!(store.domains().unwrap().is_empty());
    store.set_domain("Example.COM.", false).unwrap();
    assert_eq!(store.domains().unwrap()[0].domain, "example.com");
}

#[test]
fn a_site_switched_off_hides_its_subdomains_and_userinfo_urls_do_not_hide_the_host() {
    let (_d, _p, store) = open();
    assert!(store.domain_enabled("online.bank.co.nz").unwrap());
    store.set_domain("bank.co.nz", false).unwrap();
    assert!(!store.domain_enabled("online.bank.co.nz").unwrap());
    assert!(!store.domain_enabled("bank.co.nz").unwrap());
    assert!(store.domain_enabled("notbank.co.nz").unwrap());
    store.set_domain("bank.co.nz", true).unwrap();
    assert!(store.domain_enabled("online.bank.co.nz").unwrap());
}

#[test]
fn delete_domain_history_takes_subdomains() {
    let (_d, dir, store) = open();
    segment(&store, CHROME, "a", "https://mail.example.com/x", 1);
    segment(&store, CHROME, "b", "https://example.com/", 2);
    segment(&store, CHROME, "c", "https://notexample.com/", 3);
    assert_eq!(
        store.delete_domain_history("Example.com").unwrap(),
        Purge::Done
    );
    let conn = raw(&dir);
    let left: Vec<String> = conn
        .prepare("SELECT url FROM screen_segments")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(left, ["https://notexample.com/"]);
    let synchronous: i64 = store
        .conn()
        .pragma_query_value(None, "synchronous", |r| r.get(0))
        .unwrap();
    assert_eq!(synchronous, 1);
}

#[test]
fn pause_and_resume_write_pause_rows() {
    let (_d, dir, store) = open();
    assert!(!store.paused(100));
    assert_eq!(store.paused_until(100).unwrap(), None);
    store.pause(100, 200, "manual").unwrap();
    assert!(store.paused(150));
    assert_eq!(store.paused_until(150).unwrap(), Some(200));
    assert!(!store.paused(200));
    store.resume(120).unwrap();
    assert!(!store.paused(150));
    let row: (i64, i64, String) = raw(&dir)
        .query_row(
            "SELECT started_at, ended_at, reason FROM screen_pauses",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(row, (100, 120, "manual".into()));
}

#[test]
fn settings_and_enabled_default_off() {
    let (_d, _p, store) = open();
    assert!(!store.enabled());
    store.set_enabled(true).unwrap();
    assert!(store.enabled());
    store.set_enabled(false).unwrap();
    assert!(!store.enabled());
    assert_eq!(store.setting("k").unwrap(), None);
    store.set_setting("k", "v").unwrap();
    assert_eq!(store.setting("k").unwrap().as_deref(), Some("v"));
}

#[test]
fn seen_app_uses_catalogue_defaults_and_the_never_file_overrides_case_insensitively() {
    let (_d, dir, store) = open();
    let app = store
        .seen_app("com.1Password.1Password", "1Password")
        .unwrap();
    assert_eq!(app.app_type, AppType::Password);
    assert!(!app.enabled);
    store
        .set_app_enabled("com.1password.1password", true)
        .unwrap();
    let app = store
        .seen_app("com.1Password.1Password", "1Password 8")
        .unwrap();
    assert!(app.enabled);
    assert_eq!(app.name, "1Password 8");
    store.set_app_enabled(NOTES, false).unwrap();
    assert!(
        !store
            .seen_app("COM.EXAMPLE.NOTES", "Notes")
            .unwrap()
            .enabled
    );
    let never = Never::read(&dir).unwrap();
    assert_eq!(never.apps.len(), 2);
}

#[test]
fn a_never_file_that_cannot_be_read_stops_capture_rather_than_recording_everything() {
    let (_d, dir, store) = open();
    write_atomic(
        \&dir,
        Path::new("never.json"),
        b"{ not json",
        Privacy::Private,
    )
    .unwrap();
    assert!(store.seen_app(NOTES, "Notes").is_err());
    assert!(store.domain_enabled("example.com").is_err());
}

#[test]
fn an_app_is_catalogued_only_when_the_catalogue_gives_it_a_type() {
    let (_d, _p, store) = open();
    assert!(store.seen_app(CHROME, "Google Chrome").unwrap().catalogued);
    assert!(!store.seen_app("x.notion", "Notion").unwrap().catalogued);
}

#[test]
fn deleted_rows_are_gone_with_a_reader_open_and_the_file_is_checkpointed_later() {
    let (_d, dir, store) = open();
    let id = segment(&store, NOTES, "title", "", 1);
    store
        .add_text(id, 2, "remember this", Source::Ax, &[])
        .unwrap();
    let secure: i64 = store
        .conn()
        .pragma_query_value(None, "secure_delete", |r| r.get(0))
        .unwrap();
    assert_eq!(
        secure, 1,
        "deleted pages are overwritten, not only unlinked"
    );

    let reader = hold_read(&dir);
    assert_eq!(store.delete_app_history(NOTES).unwrap(), Purge::Pending);
    drop(reader);
    assert_eq!(store.retry_pending_purge().unwrap(), Purge::Done);
    let conn = raw(&dir);
    assert_eq!(count(&conn, "SELECT count(*) FROM screen_text"), 0);
    assert_eq!(count(&conn, "SELECT count(*) FROM screen_purges"), 0);
}

#[test]
fn checkpoint_busy_records_pending_purge() {
    let (_d, dir, store) = open();
    let id = segment(&store, NOTES, "t", "", 1);
    store.add_text(id, 2, "pelican", Source::Ax, &[]).unwrap();
    let reader = hold_read(&dir);
    assert!(!store.purge_pending().unwrap());
    assert_eq!(store.delete_app_history(NOTES).unwrap(), Purge::Pending);
    assert!(store.purge_pending().unwrap());
    assert_eq!(count(&reader, "SELECT count(*) FROM screen_text"), 1);
    assert_eq!(store.retry_pending_purge().unwrap(), Purge::Pending);
    drop(reader);
    assert_eq!(store.retry_pending_purge().unwrap(), Purge::Done);
    assert!(!store.purge_pending().unwrap());
}

#[test]
fn a_purge_recorded_during_the_checkpoint_survives_the_clear() {
    let (_d, dir, store) = open();
    let id = segment(&store, NOTES, "t", "", 1);
    store.add_text(id, 2, "pelican", Source::Ax, &[]).unwrap();
    let reader = hold_read(&dir);
    assert_eq!(store.delete_app_history(NOTES).unwrap(), Purge::Pending);
    let late = std::thread::spawn({
        let dir = dir.clone();
        move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            raw(&dir)
                .execute("INSERT INTO screen_purges (requested_at) VALUES (2)", [])
                .unwrap();
            drop(reader);
        }
    });
    assert_eq!(store.retry_pending_purge().unwrap(), Purge::Done);
    late.join().unwrap();
    assert_eq!(
        count(
            &raw(&dir),
            "SELECT count(*) FROM screen_purges WHERE requested_at = 2"
        ),
        1
    );
    assert!(store.purge_pending().unwrap());
}

#[test]
fn bad_arguments_are_refused_before_anything_changes() {
    let (_d, dir, store) = open();
    segment(&store, CHROME, "t", "https://example.com/a", 1);
    assert!(store.delete_range(10, 5).is_err());
    assert!(store.delete_domain_history("localhost").is_err());
    assert!(store.delete_domain_history("").is_err());
    let conn = raw(&dir);
    assert_eq!(count(&conn, "SELECT count(*) FROM screen_segments"), 1);
    assert_eq!(count(&conn, "SELECT count(*) FROM screen_purges"), 0);
    assert_eq!(
        store.delete_domain_history("Example.COM.").unwrap(),
        Purge::Done
    );
    assert_eq!(count(&conn, "SELECT count(*) FROM screen_segments"), 0);
}

#[test]
fn has_segment_follows_deletes() {
    let (_d, _p, store) = open();
    let id = segment(&store, NOTES, "t", "", 1);
    assert!(store.has_segment(id).unwrap());
    store.delete_app_history(NOTES).unwrap();
    assert!(!store.has_segment(id).unwrap());
}

fn company_segment(store: &Store, company: Option<&str>, from: i64, to: Option<i64>) {
    let id = segment(store, CHROME, "t", "https://acme.test", from);
    store.set_segment_company(id, company).unwrap();
    if let Some(to) = to {
        store.close_segment(id, to).unwrap();
    }
}

#[test]
fn company_seconds_clips_to_the_window() {
    let (_d, _p, store) = open();
    company_segment(&store, Some("c1"), 9 * 3600, Some(10 * 3600));
    assert_eq!(
        store.company_seconds(9 * 3600 + 1800, 12 * 3600).unwrap(),
        [("c1".to_string(), 1800)]
    );
}

#[test]
fn company_seconds_counts_a_fresh_open_segment_to_the_end() {
    let (_d, _p, store) = open();
    let to = 200_000;
    company_segment(&store, Some("c1"), to - 600, None);
    assert_eq!(
        store.company_seconds(0, to).unwrap(),
        [("c1".to_string(), 600)]
    );
}

#[test]
fn company_seconds_ignores_an_open_segment_older_than_a_day() {
    let (_d, _p, store) = open();
    let to = 200_000;
    company_segment(&store, Some("c1"), to - 90_000, None);
    assert!(store.company_seconds(0, to).unwrap().is_empty());
}

#[test]
fn company_seconds_skips_unattributed_time() {
    let (_d, _p, store) = open();
    company_segment(&store, None, 100, Some(700));
    assert!(store.company_seconds(0, 1000).unwrap().is_empty());
}

#[test]
fn company_seconds_clips_both_ends_and_groups_by_company() {
    let (_d, _p, store) = open();
    company_segment(&store, Some("c2"), 0, Some(10_000));
    company_segment(&store, Some("c1"), 500, Some(2_000));
    company_segment(&store, Some("c1"), 100, Some(900));
    company_segment(&store, Some("c1"), 2_000, None);
    assert_eq!(
        store.company_seconds(1_000, 3_000).unwrap(),
        [("c1".to_string(), 2_000), ("c2".to_string(), 2_000)]
    );
}
