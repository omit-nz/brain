//! Deletes, expiry and backups. The bytes test decrypts the store's pages itself, as SQLCipher
//! writes them, since a deleted row is gone from every query long before it is gone from the disk.

use std::path::Path;

use aes::Aes256;
use cbc::cipher::block_padding::NoPadding;
use cbc::cipher::{BlockModeDecrypt, KeyIvInit};
use rusqlite::Connection;

use crate::store::{Opened, file, open, raw, segment};

const DAY: i64 = 86_400;
const CANARY: &[u8] = b"pelican canary";

/// SQLCipher 4's page: 4096 bytes, the last 80 kept for its IV (16) and HMAC (64); the first page
/// starts with the file's 16 byte salt.
const PAGE: usize = 4096;
const RESERVE: usize = 80;
const SALT: usize = 16;

/// Every page of the store's file, decrypted.
fn plain_pages(o: &Opened) -> Vec<u8> {
    let bytes = std::fs::read(file(&o.dirs)).unwrap();
    assert_eq!(bytes.len() % PAGE, 0);
    let pages = bytes.chunks(PAGE).enumerate();
    pages
        .flat_map(|(i, page)| decrypt(o, i == 0, page))
        .collect()
}

/// Every page in the store's WAL, decrypted: a 32 byte header, then frames of a 24 byte header
/// (the page number first) and a page.
fn plain_wal(o: &Opened) -> Vec<u8> {
    let bytes = std::fs::read(file(&o.dirs).with_extension("db-wal")).unwrap_or_default();
    let frames = bytes.get(32..).unwrap_or_default().chunks(24 + PAGE);
    frames
        .flat_map(|frame| {
            let first = frame[..4] == [0, 0, 0, 1];
            decrypt(o, first, &frame[24..])
        })
        .collect()
}

fn decrypt(o: &Opened, first: bool, page: &[u8]) -> Vec<u8> {
    let key = o.keys.key().unwrap();
    let start = if first { SALT } else { 0 };
    let end = PAGE - RESERVE;
    let mut body = page[start..end].to_vec();
    cbc::Decryptor::<Aes256>::new_from_slices(&key, &page[end..end + 16])
        .unwrap()
        .decrypt_padded::<NoPadding>(&mut body)
        .unwrap();
    body
}

fn holds(bytes: &[u8], what: &[u8]) -> bool {
    bytes.windows(what.len()).any(|w| w == what)
}

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn mark(o: &Opened, at: i64) {
    raw(o)
        .execute("INSERT INTO screen_marks (at) VALUES (?1)", [at])
        .unwrap();
}

/// A connection in a read transaction, which keeps a checkpoint from finishing.
fn hold_read(o: &Opened) -> Connection {
    let reader = raw(o);
    reader.execute_batch("BEGIN").unwrap();
    count(&reader, "SELECT count(*) FROM screen_segments");
    reader
}

#[test]
fn a_delete_removes_segments_and_marks_in_its_span() {
    let o = open();
    let before = o.store.open_segment(&segment("before", "", 100)).unwrap();
    o.store.close_segment(before, 200).unwrap();
    let across = o.store.open_segment(&segment("across", "", 250)).unwrap();
    o.store.close_segment(across, 350).unwrap();
    o.store.open_segment(&segment("open", "", 400)).unwrap();
    let after = o.store.open_segment(&segment("after", "", 600)).unwrap();
    o.store.close_segment(after, 700).unwrap();
    for at in [150, 300, 450, 650] {
        mark(&o, at);
    }

    o.store.delete_range(300, 500).unwrap();

    let conn = raw(&o);
    let titles: Vec<String> = conn
        .prepare("SELECT title FROM screen_segments ORDER BY started_at")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(titles, ["before", "after"]);
    let marks: Vec<i64> = conn
        .prepare("SELECT at FROM screen_marks ORDER BY at")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(marks, [150, 650]);

    // One transaction: a mark that cannot go keeps every segment too.
    conn.execute_batch(
        "CREATE TRIGGER no_mark_goes BEFORE DELETE ON screen_marks
         BEGIN SELECT RAISE(ABORT, 'kept'); END;",
    )
    .unwrap();
    assert!(o.store.delete_range(0, 1_000).is_err());
    assert_eq!(count(&conn, "SELECT count(*) FROM screen_segments"), 2);
    assert_eq!(count(&conn, "SELECT count(*) FROM screen_marks"), 2);
    assert!(!o.store.purge_pending().unwrap());

    assert!(o.store.delete_range(10, 5).is_err());
}

#[test]
fn a_delete_reaches_the_bytes() {
    let o = open();
    let id = o
        .store
        .open_segment(&segment("pelican canary title", "", 100))
        .unwrap();
    o.store.close_segment(id, 160).unwrap();
    raw(&o)
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .unwrap();
    assert!(
        holds(&plain_pages(&o), CANARY),
        "the decryption reads the row before its delete"
    );
    let reader = hold_read(&o);
    o.store
        .set_setting("written", "after the checkpoint, into the WAL")
        .unwrap();
    assert!(
        holds(&plain_wal(&o), b"into the WAL"),
        "the decryption reads the WAL"
    );
    drop(reader);

    o.store.delete_range(0, 1_000).unwrap();

    assert!(!o.store.purge_pending().unwrap());
    assert!(!holds(&plain_pages(&o), CANARY), "the title is in the file");
    assert!(!holds(&plain_wal(&o), CANARY), "the title is in the WAL");
}

#[test]
fn a_checkpoint_a_reader_blocks_leaves_a_purge_row() {
    let o = open();
    let id = o.store.open_segment(&segment("pelican", "", 100)).unwrap();
    o.store.close_segment(id, 160).unwrap();

    let reader = hold_read(&o);
    o.store.delete_range(0, 1_000).unwrap();
    assert!(o.store.purge_pending().unwrap());
    assert_eq!(count(&reader, "SELECT count(*) FROM screen_segments"), 1);

    // A busy checkpoint is not an error, also when nothing changed.
    o.store.delete_range(5_000, 6_000).unwrap();
    assert_eq!(o.store.expire(0).unwrap(), 0);
    assert!(o.store.purge_pending().unwrap());

    drop(reader);
    assert_eq!(o.store.expire(0).unwrap(), 0);
    assert!(!o.store.purge_pending().unwrap());
    assert_eq!(count(&raw(&o), "SELECT count(*) FROM screen_purges"), 0);
}

#[test]
fn nothing_deleted_leaves_no_purge_row() {
    let o = open();
    o.store.delete_range(0, 1_000).unwrap();
    assert_eq!(o.store.expire(1_000).unwrap(), 0);
    assert_eq!(count(&raw(&o), "SELECT count(*) FROM screen_purges"), 0);
}

#[test]
fn expiry_removes_segments_after_90_days() {
    let o = open();
    let now = 400 * DAY;
    let keep = 90 * DAY;
    let old = o
        .store
        .open_segment(&segment("old", "", now - 91 * DAY))
        .unwrap();
    o.store.close_segment(old, now - 91 * DAY + 60).unwrap();
    let recent = o
        .store
        .open_segment(&segment("recent", "", now - 89 * DAY))
        .unwrap();
    o.store.close_segment(recent, now - 89 * DAY + 60).unwrap();
    // An open segment is the one being written; expiry leaves it to close first.
    o.store
        .open_segment(&segment("open", "", now - 100 * DAY))
        .unwrap();
    mark(&o, now - 91 * DAY);
    mark(&o, now - DAY);

    assert_eq!(o.store.expire(now - keep).unwrap(), 1);

    let conn = raw(&o);
    assert_eq!(count(&conn, "SELECT count(*) FROM screen_segments"), 2);
    assert_eq!(
        count(
            &conn,
            "SELECT count(*) FROM screen_segments WHERE title = 'old'"
        ),
        0
    );
    assert_eq!(count(&conn, "SELECT count(*) FROM screen_marks"), 1);
    assert!(!o.store.purge_pending().unwrap());
}

#[test]
fn the_screen_folder_is_out_of_backups() {
    let o = open();
    let dir = o.dirs.data.join(brain_index::files::SCREEN_DIR);
    if cfg!(target_os = "macos") {
        assert!(excluded(&dir), "{} is in backups", dir.display());
        assert!(!excluded(&o.dirs.data), "the data folder is excluded too");
    }
}

/// What `tmutil` says of `path`: `[Excluded]` when it is kept out of backups.
fn excluded(path: &Path) -> bool {
    let out = std::process::Command::new("/usr/bin/tmutil")
        .arg("isexcluded")
        .arg(path)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8_lossy(&out.stdout).contains("[Excluded]")
}
