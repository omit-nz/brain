//! Deletes, expiry and backups. The bytes test decrypts the store's pages itself, as SQLCipher
//! writes them, since a deleted row is gone from every query long before it is gone from the disk.

use std::path::Path;

use aes::Aes256;
use brain_platform::clock::{Clock, SystemClock};
use cbc::cipher::block_padding::NoPadding;
use cbc::cipher::{BlockModeDecrypt, KeyIvInit};
use rusqlite::Connection;

use brain_screen::{LONGEST_SECS, SAMPLE_SECS};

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
    let bytes = match std::fs::read(file(&o.dirs).with_extension("db-wal")) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => panic!("reading the WAL: {e}"),
    };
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

/// A mark the daemon folded onto `stretch`, and the stretch marked, as the fold leaves them.
fn mark_on(o: &Opened, at: i64, stretch: i64) {
    let conn = raw(o);
    conn.execute(
        "INSERT INTO screen_marks (at, stretch_id) VALUES (?1, ?2)",
        [at, stretch],
    )
    .unwrap();
    conn.execute(
        "UPDATE screen_segments SET marked = 1 WHERE stretch_id = ?1",
        [stretch],
    )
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
    // The span's edges: a segment that ends at its start and one that starts at its end stay,
    // and so does a mark at its end; a segment with no length at its start goes.
    let ends_at_from = o
        .store
        .open_segment(&segment("ends at from", "", 280))
        .unwrap();
    o.store.close_segment(ends_at_from, 300).unwrap();
    let starts_at_to = o
        .store
        .open_segment(&segment("starts at to", "", 500))
        .unwrap();
    o.store.close_segment(starts_at_to, 520).unwrap();
    let no_length = o
        .store
        .open_segment(&segment("no length", "", 300))
        .unwrap();
    o.store.close_segment(no_length, 300).unwrap();
    for at in [150, 300, 450, 500, 650] {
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
    assert_eq!(titles, ["before", "ends at from", "starts at to", "after"]);
    let marks: Vec<i64> = conn
        .prepare("SELECT at FROM screen_marks ORDER BY at")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(marks, [150, 500, 650]);

    // One transaction: a mark that cannot go keeps every segment too.
    conn.execute_batch(
        "CREATE TRIGGER no_mark_goes BEFORE DELETE ON screen_marks
         BEGIN SELECT RAISE(ABORT, 'kept'); END;",
    )
    .unwrap();
    assert!(o.store.delete_range(0, 1_000).is_err());
    assert_eq!(count(&conn, "SELECT count(*) FROM screen_segments"), 4);
    assert_eq!(count(&conn, "SELECT count(*) FROM screen_marks"), 3);
    assert!(!o.store.purge_pending().unwrap());

    assert!(o.store.delete_range(10, 5).is_err());
}

#[test]
fn a_delete_reaches_the_bytes() {
    let o = open();
    let id = o
        .store
        .open_segment(&segment("pelican canary in the file", "", 100))
        .unwrap();
    o.store.close_segment(id, 160).unwrap();
    raw(&o)
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .unwrap();
    assert!(
        holds(&plain_pages(&o), CANARY),
        "the decryption reads the file before the delete"
    );
    let id = o
        .store
        .open_segment(&segment("pelican canary in the WAL", "", 200))
        .unwrap();
    o.store.close_segment(id, 260).unwrap();
    assert!(
        holds(&plain_wal(&o), CANARY),
        "the decryption reads the WAL before the delete"
    );

    o.store.delete_range(0, 1_000).unwrap();

    assert!(!o.store.purge_pending().unwrap());
    assert!(!holds(&plain_pages(&o), CANARY), "a title is in the file");
    assert!(!holds(&plain_wal(&o), CANARY), "a title is in the WAL");
}

#[test]
fn a_checkpoint_a_reader_blocks_leaves_a_purge_row() {
    let o = open();
    let id = o.store.open_segment(&segment("pelican", "", 100)).unwrap();
    o.store.close_segment(id, 160).unwrap();

    let reader = hold_read(&o);
    let began = std::time::Instant::now();
    o.store.delete_range(0, 1_000).unwrap();
    // Its tries wait for no lock: about a second in all, where a 5 second wait on each would
    // take near a minute.
    let took = began.elapsed();
    assert!(took < std::time::Duration::from_secs(10), "{took:?}");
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
    // A reader keeps the checkpoint from finishing, so a purge row written here would stay.
    let reader = hold_read(&o);
    o.store.set_setting("k", "v").unwrap();
    o.store.delete_range(5_000, 6_000).unwrap();
    assert_eq!(o.store.expire(0).unwrap(), 0);
    assert!(!o.store.purge_pending().unwrap());
    drop(reader);
}

#[test]
fn a_checkpoint_finishes_when_the_reader_leaves() {
    let o = open();
    let id = o.store.open_segment(&segment("pelican", "", 100)).unwrap();
    o.store.close_segment(id, 160).unwrap();
    let reader = hold_read(&o);
    let leaves = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        drop(reader);
    });
    o.store.delete_range(0, 1_000).unwrap();
    leaves.join().unwrap();
    assert!(!o.store.purge_pending().unwrap());
}

#[test]
fn a_purge_id_is_never_used_twice() {
    let o = open();
    let conn = raw(&o);
    let insert = "INSERT INTO screen_purges (requested_at) VALUES (1) RETURNING id";
    let first: i64 = conn.query_row(insert, [], |r| r.get(0)).unwrap();
    conn.execute("DELETE FROM screen_purges", []).unwrap();
    let second: i64 = conn.query_row(insert, [], |r| r.get(0)).unwrap();
    assert!(second > first, "{second} after {first}");
}

#[test]
fn expiry_removes_segments_after_90_days() {
    let o = open();
    let now = 400 * DAY;
    let keep = 90 * DAY;
    let closed = |title: &str, at: i64| {
        let id = o.store.open_segment(&segment(title, "", at)).unwrap();
        o.store.close_segment(id, at + 60).unwrap();
    };
    closed("old", now - 91 * DAY);
    closed("recent", now - 89 * DAY);
    // A segment left open by a daemon that died goes by its start; the one being written stays.
    o.store
        .open_segment(&segment("left open", "", now - 100 * DAY))
        .unwrap();
    o.store
        .open_segment(&segment("being written", "", now - 60))
        .unwrap();
    mark(&o, now - 91 * DAY);
    mark(&o, now - DAY);

    assert_eq!(o.store.expire(now - keep).unwrap(), 2);

    let conn = raw(&o);
    let titles: Vec<String> = conn
        .prepare("SELECT title FROM screen_segments ORDER BY started_at")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(titles, ["recent", "being written"]);
    assert_eq!(count(&conn, "SELECT count(*) FROM screen_marks"), 1);
    assert!(!o.store.purge_pending().unwrap());
}

#[test]
fn a_segment_left_open_closes_at_the_latest_it_ran() {
    let o = open();
    // Left open with another after it: it ran until the next began at the latest.
    let left = o.store.open_segment(&segment("left", "", 100)).unwrap();
    let done = o.store.open_segment(&segment("done", "", 200)).unwrap();
    o.store.close_segment(done, 260).unwrap();
    // Left open last: a stretch's segment ran no longer than 15 minutes and one sample.
    let last = o.store.open_segment(&segment("last", "", 5_000)).unwrap();
    // Left open a minute ago: it ran until now at the latest, not into the future.
    let now = SystemClock.now().as_second();
    let recent = o
        .store
        .open_segment(&segment("recent", "", now - 60))
        .unwrap();
    // Left open an hour ahead, under a clock set back since: it ends where it began, never
    // before, and the hour ahead does not carry the minute ago past now.
    let ahead = o
        .store
        .open_segment(&segment("ahead", "", now + 3_600))
        .unwrap();

    assert_eq!(o.store.close_left_open().unwrap(), 4);
    assert_eq!(o.store.close_left_open().unwrap(), 0);

    let ends: Vec<(i64, Option<i64>)> = raw(&o)
        .prepare("SELECT id, ended_at FROM screen_segments ORDER BY id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(
        ends,
        [
            (left, Some(200)),
            (done, Some(260)),
            (last, Some(5_000 + LONGEST_SECS + SAMPLE_SECS)),
            (recent, ends[3].1),
            (ahead, Some(now + 3_600))
        ]
    );
    let end = ends[3].1.unwrap();
    let after = SystemClock.now().as_second();
    assert!((now..=after).contains(&end), "{end} is not now");
}

/// A window opened at 900 and was on screen when the daemon died; it starts again at 1,640 and
/// closes the row. A forget from 1,200 reaches into the minutes it may have run, so it takes it.
#[test]
fn a_forget_reaches_a_segment_a_restart_closed() {
    let o = open();
    o.store
        .open_segment(&segment("pelican canary", "", 900))
        .unwrap();
    o.store.close_left_open().unwrap();
    assert_eq!(o.store.delete_range(1_200, 2_100).unwrap(), 1);
    assert_eq!(count(&raw(&o), "SELECT count(*) FROM screen_segments"), 0);
}

/// Rows whose ids are not in time order, as history copied in beside live capture gives, make
/// SQLite rebuild pages as it deletes; a rebuild moves live cells and leaves their old bytes in
/// the page's gap, which `secure_delete` never zeroes. None of a deleted title may stay.
///
/// The stores are drawn by a fixed xorshift: rows at random times with titles of random length,
/// then one delete. Of the first 175 draws these four left a deleted title in the file before
/// the store vacuumed; each is built and checked. The same rows deleted with `secure_delete` and
/// a checkpoint but no vacuum must still leave one in at least one of them, or a change to SQLite
/// or the schema has moved the layout and the draws no longer test the vacuum.
#[test]
fn a_delete_reaches_bytes_a_page_rebuild_left() {
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut draw = |m: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % m) as i64
    };
    let token = |k: usize| format!("pelican{k:03}q");
    let mut leaked_without_vacuum = false;
    for run in 0..175 {
        let n = 20 + draw(60);
        let rows: Vec<(i64, usize)> = (0..n)
            .map(|_| (draw(1_000) * 10, 1 + draw(40) as usize))
            .collect();
        let from = draw(5_000);
        let to = from + 1 + draw(5_000);
        if ![34, 99, 166, 174].contains(&run) {
            continue;
        }
        let fill = |o: &Opened| {
            for (k, &(at, length)) in rows.iter().enumerate() {
                let title = vec![token(k); length].join(" ");
                let id = o.store.open_segment(&segment(&title, "", at)).unwrap();
                o.store.close_segment(id, at + 1).unwrap();
            }
        };
        let bare = open();
        fill(&bare);
        let conn = raw(&bare);
        conn.execute(
            "DELETE FROM screen_segments WHERE started_at >= ?1 AND started_at < ?2",
            [from, to],
        )
        .unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap();
        drop(conn);
        let pages = plain_pages(&bare);
        leaked_without_vacuum |= rows
            .iter()
            .enumerate()
            .any(|(k, &(at, _))| (from..to).contains(&at) && holds(&pages, token(k).as_bytes()));

        let o = open();
        fill(&o);
        o.store.delete_range(from, to).unwrap();
        assert!(!o.store.purge_pending().unwrap());
        let (pages, wal) = (plain_pages(&o), plain_wal(&o));
        for (k, &(at, _)) in rows.iter().enumerate() {
            let gone = (from..to).contains(&at);
            let t = token(k);
            assert_eq!(
                holds(&pages, t.as_bytes()),
                !gone,
                "run {run}: {t} in the file"
            );
            assert!(
                !gone || !holds(&wal, t.as_bytes()),
                "run {run}: {t} in the WAL"
            );
        }
    }
    assert!(leaked_without_vacuum, "no draw leaks without the vacuum");
}

/// `[from, to)` with `from == to` holds no moment, so it deletes nothing.
#[test]
fn an_empty_span_deletes_nothing() {
    let o = open();
    let id = o.store.open_segment(&segment("kept", "", 250)).unwrap();
    o.store.close_segment(id, 350).unwrap();
    o.store.open_segment(&segment("open", "", 100)).unwrap();
    mark(&o, 300);
    assert_eq!(o.store.delete_range(300, 300).unwrap(), 0);
    let conn = raw(&o);
    assert_eq!(count(&conn, "SELECT count(*) FROM screen_segments"), 2);
    assert_eq!(count(&conn, "SELECT count(*) FROM screen_marks"), 1);
}

#[test]
fn a_segment_id_is_never_used_twice() {
    let o = open();
    let first = o.store.open_segment(&segment("a", "", 100)).unwrap();
    o.store.delete_range(0, 1_000).unwrap();
    let second = o.store.open_segment(&segment("b", "", 100)).unwrap();
    assert!(second > first, "{second} after {first}");
}

/// A delete's span is in seconds since 1970, as every time the store takes; a span in
/// milliseconds is refused rather than taken as one thousands of years away that deletes nothing.
#[test]
fn a_delete_takes_its_span_in_seconds() {
    let o = open();
    let now_s = 1_766_400_000;
    let id = o
        .store
        .open_segment(&segment("a", "", now_s - 600))
        .unwrap();
    o.store.close_segment(id, now_s - 300).unwrap();
    let ms = now_s * 1_000;
    assert!(o.store.delete_range(ms - 900_000, ms).is_err());
    // Each end is checked alone, and a time before 1970 is no time either.
    assert!(o.store.delete_range(now_s - 900, ms).is_err());
    assert!(o.store.delete_range(-1, now_s).is_err());
    assert!(o.store.expire(ms).is_err());
    assert_eq!(o.store.delete_range(now_s - 900, now_s).unwrap(), 1);
}

/// A mark forgotten takes its mark off the rest of its stretch; a stretch keeps its mark while
/// another mark still falls in it.
#[test]
fn a_forgotten_mark_leaves_its_stretch_unmarked() {
    let o = open();
    let on = |stretch: i64, from: i64, to: i64| {
        let mut s = segment("s", "", from);
        s.stretch_id = Some(stretch);
        let id = o.store.open_segment(&s).unwrap();
        o.store.close_segment(id, to).unwrap();
    };
    on(5, 100, 200);
    on(5, 200, 300);
    on(5, 300, 400);
    mark_on(&o, 150, 5);
    on(6, 500, 600);
    on(6, 600, 700);
    mark_on(&o, 550, 6);
    mark_on(&o, 650, 6);
    // A mark that falls on a private segment marked nothing: it was folded onto no stretch, so it
    // keeps none marked.
    let mut private = segment("p", "", 800);
    private.stretch_id = Some(7);
    private.private = true;
    let id = o.store.open_segment(&private).unwrap();
    o.store.close_segment(id, 900).unwrap();
    on(7, 900, 1_000);
    mark(&o, 850);
    mark_on(&o, 950, 7);

    o.store.delete_range(100, 200).unwrap();
    o.store.delete_range(500, 600).unwrap();
    o.store.delete_range(940, 960).unwrap();

    let marked: Vec<(i64, i64, bool)> = raw(&o)
        .prepare("SELECT stretch_id, started_at, marked FROM screen_segments ORDER BY started_at")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(
        marked,
        [
            (5, 200, false),
            (5, 300, false),
            (6, 600, true),
            (7, 800, false),
        ]
    );
}

#[test]
fn the_screen_folder_is_out_of_backups() {
    let o = open();
    let dir = o.dirs.data.join(brain_index::files::SCREEN_DIR);
    if cfg!(target_os = "macos") {
        assert!(excluded(&dir), "{} is in backups", dir.display());
        assert!(!excluded(&o.dirs.data), "the data folder is marked too");
    }
}

/// Whether `path` carries the sticky backup mark `tmutil addexclusion` sets. The mark itself is
/// read, not `tmutil isexcluded`, which also answers yes under a folder macOS leaves out, as the
/// temporary folder a test runs in.
fn excluded(path: &Path) -> bool {
    let out = std::process::Command::new("/usr/bin/xattr")
        .arg(path)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8_lossy(&out.stdout).contains("com.apple.metadata:com_apple_backup_excludeItem")
}

/// The checkpoint waits for no lock while it tries; after it the store waits again, so a write
/// made while another connection holds the lock for a moment still goes in.
#[test]
fn a_write_after_a_delete_still_waits_for_the_lock() {
    let o = open();
    let id = o.store.open_segment(&segment("pelican", "", 100)).unwrap();
    o.store.close_segment(id, 160).unwrap();
    o.store.delete_range(0, 1_000).unwrap();

    let writer = raw(&o);
    let (held, holding) = std::sync::mpsc::channel();
    let holder = std::thread::spawn(move || {
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        held.send(()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        writer.execute_batch("COMMIT").unwrap();
    });
    holding.recv().unwrap();
    o.store.set_setting("after", "the delete").unwrap();
    holder.join().unwrap();
}

/// A delete that committed is not a failed delete when clearing its purge row fails: the row
/// stays pending, and the next delete clears it.
#[test]
fn a_purge_row_that_cannot_be_cleared_does_not_fail_the_delete() {
    let o = open();
    let id = o.store.open_segment(&segment("pelican", "", 100)).unwrap();
    o.store.close_segment(id, 160).unwrap();
    raw(&o)
        .execute_batch(
            "CREATE TRIGGER keep_purges BEFORE DELETE ON screen_purges
             BEGIN SELECT RAISE(ABORT, 'kept'); END;",
        )
        .unwrap();

    o.store.delete_range(0, 1_000).unwrap();
    assert!(o.store.purge_pending().unwrap());
    assert_eq!(
        count(&raw(&o), "SELECT count(*) FROM screen_segments"),
        0,
        "the delete held"
    );

    raw(&o).execute_batch("DROP TRIGGER keep_purges").unwrap();
    assert_eq!(o.store.expire(0).unwrap(), 0);
    assert!(!o.store.purge_pending().unwrap());
}

/// A mark on the segment now on screen, still open, keeps its stretch marked through a delete
/// elsewhere.
#[test]
fn a_mark_on_an_open_segment_outlives_a_delete() {
    let o = open();
    let mut s = segment("s", "", 1_000);
    s.stretch_id = Some(8);
    o.store.open_segment(&s).unwrap();
    mark_on(&o, 1_010, 8);
    o.store.delete_range(100, 200).unwrap();
    assert_eq!(
        count(
            &raw(&o),
            "SELECT count(*) FROM screen_segments WHERE marked = 1"
        ),
        1
    );
}

fn stretch_marks(o: &Opened) -> Vec<(i64, bool)> {
    raw(o)
        .prepare("SELECT started_at, marked FROM screen_segments ORDER BY started_at")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// A gated window has no stretch and stays on screen as long as it is in front, so the segment a
/// dead daemon left open ends at the next start or now, not 15 minutes in, and a forget of the
/// time after reaches it.
#[test]
fn a_gated_segment_left_open_closes_at_the_next_start_or_now() {
    let o = open();
    let mut gated = segment("", "", 1_000);
    gated.private = true;
    gated.stretch_id = None;
    o.store.open_segment(&gated).unwrap();
    let next = o.store.open_segment(&segment("next", "", 8_210)).unwrap();
    o.store.close_segment(next, 8_300).unwrap();
    o.store.close_left_open().unwrap();
    let end: i64 = raw(&o)
        .query_row(
            "SELECT ended_at FROM screen_segments WHERE private",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(end, 8_210);
    assert_eq!(o.store.delete_range(4_600, 8_200).unwrap(), 1);
}

/// A stretch's last sample can come just before 15 minutes, and its segment closes a sample
/// after, so one left open runs up to 15 minutes and one sample.
#[test]
fn a_stretch_left_open_runs_up_to_a_sample_past_15_minutes() {
    let o = open();
    o.store.open_segment(&segment("s", "", 1_000)).unwrap();
    o.store.close_left_open().unwrap();
    assert_eq!(o.store.delete_range(1_909, 2_500).unwrap(), 1);
}

/// An open segment with a stretch ran no longer than its longest, so a forget after that leaves
/// it however long ago the daemon died; a gated one has no such end, and goes.
#[test]
fn an_open_stretch_is_bounded_by_its_longest_and_a_gated_one_is_not() {
    let o = open();
    o.store.open_segment(&segment("s", "", 1_000)).unwrap();
    let mut gated = segment("", "", 1_000);
    gated.private = true;
    gated.stretch_id = None;
    o.store.open_segment(&gated).unwrap();
    assert_eq!(o.store.delete_range(1_910, 5_000).unwrap(), 1);
    assert_eq!(
        count(
            &raw(&o),
            "SELECT count(*) FROM screen_segments WHERE NOT private"
        ),
        1
    );
    assert_eq!(o.store.delete_range(1_909, 5_000).unwrap(), 1);
    assert_eq!(count(&raw(&o), "SELECT count(*) FROM screen_segments"), 0);
}

/// A forget that takes a marked stretch's last segment but none of its marks leaves the stretch
/// marked: the mark at 1,500 is outside the span and stays.
#[test]
fn a_forget_beside_a_mark_keeps_its_stretch_marked() {
    let o = open();
    for (from, to) in [(1_000, 1_300), (1_350, 2_000)] {
        let mut s = segment("s", "", from);
        s.stretch_id = Some(5);
        let id = o.store.open_segment(&s).unwrap();
        o.store.close_segment(id, to).unwrap();
    }
    mark_on(&o, 1_500, 5);
    assert_eq!(o.store.delete_range(1_600, 2_500).unwrap(), 1);
    assert_eq!(stretch_marks(&o), [(1_000, true)]);
}

/// A mark folded while its segment was open can lie past the end the segment got; a forget that
/// takes nothing near it leaves its stretch marked.
#[test]
fn a_forget_elsewhere_leaves_every_mark() {
    let o = open();
    let id = o.store.open_segment(&segment("s", "", 100)).unwrap();
    o.store.close_segment(id, 110).unwrap();
    mark_on(&o, 118, 7);
    assert_eq!(o.store.delete_range(90_000, 90_100).unwrap(), 0);
    assert_eq!(stretch_marks(&o), [(100, true)]);
}

fn closed(o: &Opened, stretch: i64, from: i64, to: i64) {
    let mut s = segment("s", "", from);
    s.stretch_id = Some(stretch);
    let id = o.store.open_segment(&s).unwrap();
    o.store.close_segment(id, to).unwrap();
}

/// A forget that takes a stretch's last mark unmarks it, though a forget before took the segment
/// the mark fell on: the mark knows its stretch, so no segment is needed to find it.
#[test]
fn a_forget_of_a_mark_whose_segment_is_gone_unmarks_its_stretch() {
    let o = open();
    closed(&o, 5, 1_000, 1_300);
    closed(&o, 5, 1_350, 2_000);
    mark_on(&o, 1_500, 5);
    o.store.delete_range(1_600, 2_500).unwrap();
    assert_eq!(stretch_marks(&o), [(1_000, true)]);
    o.store.delete_range(1_400, 1_600).unwrap();
    assert_eq!(stretch_marks(&o), [(1_000, false)]);
}

/// A mark folded while its segment was open, past the end the segment later got, still unmarks
/// its stretch when a forget takes it.
#[test]
fn a_forget_of_a_mark_past_its_segment_unmarks_its_stretch() {
    let o = open();
    closed(&o, 1, 100, 110);
    closed(&o, 1, 200, 300);
    mark_on(&o, 118, 1);
    o.store.delete_range(100, 125).unwrap();
    assert_eq!(stretch_marks(&o), [(200, false)]);
}

/// A stretch keeps its mark while one of its marks is left, an open segment's or one exactly at
/// the span's end; the span holds its start.
#[test]
fn a_stretch_keeps_its_mark_while_one_is_left() {
    let o = open();
    closed(&o, 8, 100, 200);
    let mut open_one = segment("s", "", 300);
    open_one.stretch_id = Some(8);
    o.store.open_segment(&open_one).unwrap();
    mark_on(&o, 150, 8);
    mark_on(&o, 310, 8);
    o.store.delete_range(140, 160).unwrap();
    assert_eq!(stretch_marks(&o), [(300, true)]);

    let o = open();
    closed(&o, 9, 100, 200);
    closed(&o, 9, 450, 500);
    mark_on(&o, 150, 9);
    mark_on(&o, 400, 9);
    o.store.delete_range(140, 400).unwrap();
    assert_eq!(stretch_marks(&o), [(450, true)]);

    let o = open();
    closed(&o, 10, 100, 200);
    closed(&o, 10, 300, 400);
    mark_on(&o, 350, 10);
    o.store.delete_range(350, 360).unwrap();
    assert_eq!(stretch_marks(&o), [(100, false)]);
}

/// A gated window left open for days ends only when the daemon starts again, so a private row
/// expires by its start: kept no longer than 90 days from when it began. Another row counts by
/// its end.
#[test]
fn a_private_row_expires_by_its_start() {
    let o = open();
    let day = 86_400;
    let mut gated = segment("", "", 0);
    gated.private = true;
    gated.stretch_id = None;
    let id = o.store.open_segment(&gated).unwrap();
    o.store.close_segment(id, 100 * day).unwrap();
    let kept = o.store.open_segment(&segment("s", "", 0)).unwrap();
    o.store.close_segment(kept, 100 * day).unwrap();
    assert_eq!(o.store.expire(10 * day).unwrap(), 1);
    assert_eq!(stretch_marks(&o), [(0, false)]);
    assert_eq!(
        count(
            &raw(&o),
            "SELECT count(*) FROM screen_segments WHERE private"
        ),
        0
    );
}

/// A mark whose stretch lost every segment keeps no stretch: the id goes to the next stretch,
/// and the old mark must not keep that one marked once its own mark is forgotten. The mark
/// itself stays, as it was not asked for.
#[test]
fn a_mark_left_without_segments_keeps_no_later_stretch_marked() {
    let o = open();
    closed(&o, 1, 1_000, 1_900);
    mark_on(&o, 1_100, 1);
    o.store.delete_range(1_300, 2_000).unwrap();
    closed(&o, 1, 3_000, 3_300);
    closed(&o, 1, 3_300, 3_600);
    mark_on(&o, 3_100, 1);
    o.store.delete_range(3_000, 3_200).unwrap();
    assert_eq!(stretch_marks(&o), [(3_300, false)]);
    assert_eq!(
        count(
            &raw(&o),
            "SELECT count(*) FROM screen_marks WHERE at = 1100"
        ),
        1
    );
}

/// An expiry that takes a segment but not a mark past its end leaves the mark with no stretch,
/// so a later stretch given the same id is not kept marked by it.
#[test]
fn a_mark_left_by_an_expiry_keeps_no_later_stretch_marked() {
    let o = open();
    closed(&o, 1, 100, 110);
    mark_on(&o, 118, 1);
    o.store.expire(115).unwrap();
    closed(&o, 1, 200, 300);
    closed(&o, 1, 300, 400);
    mark_on(&o, 210, 1);
    o.store.delete_range(200, 300).unwrap();
    assert_eq!(stretch_marks(&o), [(300, false)]);
}

/// A span wholly ahead of now holds nothing, so an open gated segment is not in it.
#[test]
fn a_forget_ahead_of_now_leaves_a_gated_segment() {
    let o = open();
    let now = SystemClock.now().as_second();
    let mut gated = segment("", "", now - 60);
    gated.private = true;
    gated.stretch_id = None;
    o.store.open_segment(&gated).unwrap();
    assert_eq!(o.store.delete_range(now + 600, now + 700).unwrap(), 0);
    assert_eq!(o.store.delete_range(now + 3_600, now + 7_200).unwrap(), 0);
    assert_eq!(count(&raw(&o), "SELECT count(*) FROM screen_segments"), 1);
}

/// A gated segment left open with nothing after it ends at now, not at the longest a stretch's
/// segment runs.
#[test]
fn a_gated_segment_left_open_last_closes_at_now() {
    let o = open();
    let started = SystemClock.now().as_second() - 7_200;
    let mut gated = segment("", "", started);
    gated.private = true;
    gated.stretch_id = None;
    o.store.open_segment(&gated).unwrap();
    let before = SystemClock.now().as_second();
    o.store.close_left_open().unwrap();
    let after = SystemClock.now().as_second();
    let end: i64 = raw(&o)
        .query_row("SELECT ended_at FROM screen_segments", [], |r| r.get(0))
        .unwrap();
    assert!(
        (before..=after).contains(&end),
        "{end} not in {before}..={after}"
    );
    assert_ne!(end, started + 910);
}

/// A gated segment left open that starts after now came from a clock since set back, so now
/// says nothing of how long it ran: a forget of the time it covers takes it.
#[test]
fn a_forget_reaches_a_gated_segment_a_fast_clock_left_open() {
    let o = open();
    let now = SystemClock.now().as_second();
    let mut gated = segment("", "", now + 86_400);
    gated.private = true;
    gated.stretch_id = None;
    o.store.open_segment(&gated).unwrap();
    assert_eq!(o.store.delete_range(now + 86_460, now + 86_520).unwrap(), 1);
    assert_eq!(count(&raw(&o), "SELECT count(*) FROM screen_segments"), 0);
    // And by any range that ends after its start, however far past now.
    o.store.open_segment(&gated).unwrap();
    assert_eq!(
        o.store.delete_range(now + 172_800, now + 176_400).unwrap(),
        1
    );
}
