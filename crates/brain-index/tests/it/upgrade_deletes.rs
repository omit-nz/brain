//! A data folder as v0.13.2, the last public release, leaves it once ana, bo and cy have deleted
//! notes, a room and past sessions, then opened by a writer's start: what was deleted stays
//! deleted, and what was kept is all there.
//!
//! The release's files are made from the first steps of each list, which it shipped as they stand
//! here, and its deletes are the statements it ran.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use brain_index::sessions::{Exchange, Parsed, Sessions, Taken, day_of};
use brain_index::{Index, Query, Scope, db, files, fold, scrub, store, upgrade};
use brain_note::mark::{self, Mark};
use brain_note::{Note, Place};
use jiff::{Timestamp, ToSpan};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::fold::{column, holding, said};
use crate::upgrade::cut;
use crate::{Fixture, now, today};

const VAULT: &str = "0190a000-0000-7000-8000-0000000000f0";
const ANA: &str = "0190a000-0000-7000-8000-000000000001";
const BO: &str = "0190a000-0000-7000-8000-000000000002";
const KILN: &str = "0190a000-0000-7000-8000-000000000003";
const OFFER: &str = "0190a000-0000-7000-8000-000000000004";
const MOVE: &str = "0190a000-0000-7000-8000-000000000005";
const SHED: &str = "0190a000-0000-7000-8000-000000000006";
const ALIAS: &str = "7c1d9e2a-4b3f-4e5a-8c6d-0f1e2a3b4c5d";

const NOTES: [(&str, &str, &str); 6] = [
    (
        ANA,
        "ana-fern.md",
        "---\nconfirmed: 2026-12-01\n---\nana waters the heron fern on mondays\n",
    ),
    (
        BO,
        "bo-key.md",
        "---\nowner: bo\n---\nbo keeps the spare key in the kingfisher pot\n",
    ),
    (KILN, "rooms/kiln/ana.md", "cy lights the curlew kiln\n"),
    (
        OFFER,
        "cy-offer.md",
        "---\nconfirmed: 2026-12-01\n---\ncy offered the walrus price of forty\n",
    ),
    (
        MOVE,
        "bo-move.md",
        "---\nconfirmed: 2026-12-01\n---\nbo moves to the narwhal office in may\n",
    ),
    (SHED, "rooms/shed/cy.md", "ana called off the ocelot rota\n"),
];

/// Question record, session, folder, words: one exchange kept, then one for each way the release
/// deletes, by session, by days and by leaving a folder out.
const SAID: [(&str, &str, &str, &str); 4] = [
    (
        "u-ana",
        "s-ana",
        "/work/kiln",
        "ana walked the pelican path",
    ),
    ("u-bo", "s-bo", "/work/kiln", "bo said the numbat plan"),
    ("u-days", "s-days", "/work/kiln", "bo priced the tapir job"),
    ("u-cy", "s-cy", "/work/shed", "cy left the wombat crate"),
];

/// Counted from one reading of the clock, so a run over midnight names the same days twice.
fn days_ago(days: i64) -> Timestamp {
    static NOW: LazyLock<Timestamp> = LazyLock::new(now);
    *NOW - (days * 24).hours()
}

/// `file` with the first `steps` of `list`, as v0.13.2 opened and counted it.
fn released(f: &Fixture, file: &str, list: &db::Migrations, steps: usize) -> Connection {
    let c = Connection::open(f.data.path().join(file)).unwrap();
    c.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA secure_delete = ON; PRAGMA foreign_keys = ON",
    )
    .unwrap();
    for (_, sql) in &list.steps[..steps] {
        c.execute_batch(sql).unwrap();
    }
    c.execute(
        "INSERT INTO meta(key, value) VALUES ('schema_version', ?1)",
        [steps.to_string()],
    )
    .unwrap();
    c
}

/// Where the release's daily copy `number`, of `days` ago, is.
fn copy_at(f: &Fixture, number: u64, days: i64) -> PathBuf {
    let dir = f.data.path().join(files::COPIES);
    dir.join(format!("{number}.{}.db", day_of(days_ago(days))))
}

/// A daily copy as the release made one, of `store.db` as it stands.
fn copied(f: &Fixture, store: &Connection, number: u64, days: i64) {
    fs::create_dir_all(f.data.path().join(files::COPIES)).unwrap();
    let to = copy_at(f, number, days);
    store
        .execute("VACUUM INTO ?1", [to.to_str().unwrap()])
        .unwrap();
}

/// `store.db`, its daily copies and `index-2.db`: every note taken in, then a copy, then what the
/// release's passes did with the files that went.
fn old_notes(f: &Fixture) {
    let root = f.vault().root;
    let id = VAULT.parse().unwrap();
    mark::write(&root, &Mark { id, made: false }).unwrap();
    let root = root.to_str().unwrap();
    let store = released(f, files::STORE, fold::STORE.steps, 3);
    store
        .execute(
            "INSERT INTO vaults(id, path, save_folder, made) VALUES (?1, ?2, '0-inbox', 0)",
            [VAULT, root],
        )
        .unwrap();
    store
        .execute(
            "INSERT INTO sources(id, vault, kind, name, path) VALUES (1, ?1, 'home', 'home', ?2)",
            [VAULT, root],
        )
        .unwrap();
    let index = released(f, files::INDEX_2, db::INDEX_MIGRATIONS, 2);
    for (id, path, text) in NOTES {
        f.put(path, text);
        let note = Note::parse(Path::new(path), text, Place::Kept);
        let words = Sha256::digest(format!(
            "{}\n{}",
            note.own_title.as_deref().unwrap_or(""),
            note.body
        ));
        let meta = fs::metadata(f.vault.path().join(path)).unwrap();
        let size = meta.len() as i64;
        let mtime = meta.modified().unwrap();
        let mtime = mtime.duration_since(std::time::UNIX_EPOCH).unwrap();
        let mtime = mtime.as_nanos() as i64;
        let confirmed = text.contains("confirmed:").then_some("2026-12-01");
        let owner = text.contains("owner:").then_some("bo");
        // The release kept a line as its value alone, with no key.
        store
            .execute(
                "INSERT INTO notes(id, source, path, size, mtime_ns, file_hash, words_hash, here,
                                   first_seen, owner, line_owner, confirmed, line_confirmed)
                 VALUES (?1, 1, ?2, ?3, ?4, ?5, ?6, 1, '2026-11-01', ?7, ?8, ?9, ?10)",
                params![
                    id,
                    path,
                    size,
                    mtime,
                    &note.hash[..],
                    &words[..],
                    owner,
                    owner,
                    confirmed,
                    confirmed,
                ],
            )
            .unwrap();
        if confirmed.is_some() {
            store
                .execute(
                    "INSERT INTO confirmed_words(note, title, body) VALUES (?1, ?2, ?3)",
                    [id, &note.title, &note.body],
                )
                .unwrap();
        }
        store
            .execute(
                "INSERT INTO history(note, at, what, new_path, who)
                 VALUES (?1, '2026-11-01T00:00:00Z', 'new', ?2, 'pass')",
                [id, path],
            )
            .unwrap();
        // The release's index holds no row of a note whose file it saw gone.
        if [ANA, BO, KILN].contains(&id) {
            index
                .execute(
                    "INSERT INTO notes(note, path, hash, size, mtime_ns, title, tags, kind, place,
                                       disclosure, text_hash)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, '', 'knowledge', 'kept', 'private', x'00')",
                    params![id, path, &note.hash[..], size, mtime, note.title],
                )
                .unwrap();
            index
                .execute(
                    "INSERT INTO notes_content VALUES (last_insert_rowid(), ?1, '', ?2)",
                    [&note.title, &note.body],
                )
                .unwrap();
        }
    }
    store
        .execute("INSERT INTO ids(id, note) VALUES (?1, ?2)", [ALIAS, BO])
        .unwrap();
    copied(f, &store, 1, 3);

    // Two days ago cy's note and the shed room were removed: two passes, then the purge.
    for (id, path) in [(OFFER, "cy-offer.md"), (SHED, "rooms/shed/cy.md")] {
        store
            .execute(
                "UPDATE notes SET here = 0, gone_at = ?1 WHERE id = ?2",
                [&days_ago(2).to_string(), id],
            )
            .unwrap();
        store
            .execute("DELETE FROM confirmed_words WHERE note = ?1", [id])
            .unwrap();
        store
            .execute(
                "INSERT INTO history(note, at, what, old_path, who)
                 VALUES (?1, ?2, 'gone', ?3, 'pass')",
                [id, &days_ago(2).to_string(), path],
            )
            .unwrap();
        fs::remove_file(f.vault.path().join(path)).unwrap();
    }
    fs::remove_dir(f.vault.path().join("rooms/shed")).unwrap();
    copied(f, &store, 2, 1);

    // bo's note went just before the update, and the release saw it missing once.
    store
        .execute("UPDATE notes SET missed = 1 WHERE id = ?1", [MOVE])
        .unwrap();
    fs::remove_file(f.vault.path().join("bo-move.md")).unwrap();
    fs::write(f.data.path().join(files::MADE), "").unwrap();
}

/// `transcripts.db` after `transcripts delete --session`, `delete --from --to` and `skip`, with
/// the log those deletes leave when another program has the store open.
fn old_sessions(f: &Fixture) {
    let c = released(f, files::TRANSCRIPTS, fold::TRANSCRIPTS.steps, 2);
    c.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .unwrap();
    c.execute_batch(
        "INSERT INTO meta(key, value) VALUES ('switch', 'on'), ('days', '90'), ('brain', '0.13.2')",
    )
    .unwrap();
    for (uuid, session, cwd, text) in SAID {
        said(&c, uuid, session, cwd, text);
    }
    let then = days_ago(10);
    c.execute(
        "UPDATE exchanges SET at = ?1, until = ?1 WHERE uuid = 'u-days'",
        [then.as_millisecond()],
    )
    .unwrap();
    let made = now().as_millisecond();
    let day = day_of(then).to_string();
    for uuid in ["u-bo", "u-days"] {
        c.execute(
            "INSERT INTO tombstones(kind, value, made) VALUES ('record', ?1, ?2)",
            params![uuid, made],
        )
        .unwrap();
    }
    c.execute(
        "INSERT INTO tombstones(kind, value, made) VALUES ('session', 's-bo', ?1)",
        [made],
    )
    .unwrap();
    c.execute(
        "INSERT INTO tombstones(kind, value, last, made) VALUES ('days', ?1, ?1, ?2)",
        params![day, made],
    )
    .unwrap();
    c.execute("INSERT INTO skips(folder) VALUES ('/work/shed')", [])
        .unwrap();
    for session in ["s-bo", "s-days", "s-cy"] {
        c.execute("DELETE FROM titles WHERE session = ?1", [session])
            .unwrap();
        c.execute("DELETE FROM exchanges WHERE session = ?1", [session])
            .unwrap();
    }
}

fn old_activity(f: &Fixture) {
    released(f, files::ACTIVITY, fold::ACTIVITY.steps, 5)
        .execute_batch(
            "INSERT INTO counts VALUES ('2026-12-01', 'search', 'mcp', 4);
             INSERT INTO shown VALUES ('ask-1', 'bo', '2026-12-01T00:00:00Z');",
        )
        .unwrap();
}

fn as_0_13_2_left_it() -> Fixture {
    let f = Fixture::new();
    old_notes(&f);
    old_sessions(&f);
    old_activity(&f);
    f
}

/// A writer's start, and two more passes, so nothing is left only missed.
fn upgraded(f: &Fixture) -> Index {
    upgrade::ready(f.data.path(), &f.vault(), now()).unwrap();
    let mut idx = Index::open(f.data.path()).unwrap();
    f.pass(&mut idx);
    f.pass(&mut idx);
    idx
}

/// The copy the daemon makes the day after.
fn next_daily_copy(f: &Fixture) -> PathBuf {
    let tomorrow = today().tomorrow().unwrap();
    assert!(store::copy_today(f.data.path(), tomorrow).unwrap());
    let dir = f.data.path().join(files::BRAIN_COPIES);
    fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.to_str().unwrap().ends_with(&format!(".{tomorrow}.db")))
        .unwrap()
}

/// The paths a search of notes and rooms gives, the near ones too.
fn found(idx: &Index, word: &str) -> Vec<String> {
    let query = Query {
        text: word,
        limit: 10,
        kinds: None,
        scope: Scope::Mine,
        rerank: false,
        include_rooms: true,
        today: today(),
    };
    let found = idx.search(&query, None, None).unwrap();
    let hits = found.hits.into_iter().chain(found.near);
    hits.map(|h| h.path).collect()
}

fn texts(s: &Sessions, word: &str) -> Vec<String> {
    let hits = s.search(word, 10, None, None).unwrap();
    hits.into_iter().map(|h| h.text).collect()
}

#[test]
fn an_upgrade_from_0_13_2_keeps_deleted_notes_and_rooms_deleted() {
    let f = as_0_13_2_left_it();

    let idx = upgraded(&f);

    for (word, path) in [
        ("heron", "ana-fern.md"),
        ("kingfisher", "bo-key.md"),
        ("curlew", "rooms/kiln/ana.md"),
    ] {
        assert_eq!(found(&idx, word), [path], "{word}");
    }
    for word in ["walrus", "narwhal", "ocelot"] {
        assert_eq!(found(&idx, word), [""; 0], "{word}");
    }
    let copy = next_daily_copy(&f);
    for path in [f.store_db(), copy] {
        let c = Connection::open(&path).unwrap();
        let of = |sql| column(&c, sql);
        let at = path.display();
        assert_eq!(
            of(
                "SELECT id || ' ' || here || ' ' || ifnull(owner, '-') || ' ' ||
                       ifnull(confirmed, '-') || ' ' || first_seen
                FROM notes ORDER BY id"
            ),
            [
                format!("{ANA} 1 - 2026-12-01 2026-11-01"),
                format!("{BO} 1 bo - 2026-11-01"),
                format!("{KILN} 1 - - 2026-11-01"),
                format!("{OFFER} 0 - 2026-12-01 2026-11-01"),
                format!("{MOVE} 0 - 2026-12-01 2026-11-01"),
                format!("{SHED} 0 - - 2026-11-01"),
            ],
            "{at}"
        );
        assert_eq!(
            of("SELECT note || ' ' || body FROM confirmed_words ORDER BY note"),
            [format!("{ANA} ana waters the heron fern on mondays\n")],
            "{at}"
        );
        assert_eq!(
            of("SELECT note || ' ' || what FROM history ORDER BY note, id"),
            [
                format!("{ANA} new"),
                format!("{BO} new"),
                format!("{KILN} new"),
                format!("{OFFER} new"),
                format!("{OFFER} gone"),
                format!("{MOVE} new"),
                format!("{MOVE} gone"),
                format!("{SHED} new"),
                format!("{SHED} gone"),
            ],
            "{at}"
        );
        assert_eq!(
            of("SELECT id || ' ' || note FROM ids"),
            [format!("{ALIAS} {BO}")],
            "{at}"
        );
        assert_eq!(
            of("SELECT day || ' ' || kind || ' ' || n FROM activity_counts"),
            ["2026-12-01 search 4"],
            "{at}"
        );
        assert_eq!(of("SELECT ask FROM room_shown"), ["ask-1"], "{at}");
    }
}

#[test]
fn an_upgrade_from_0_13_2_keeps_deleted_sessions_deleted() {
    let f = as_0_13_2_left_it();
    let data = f.data.path();
    let deleted = ["numbat", "tapir", "wombat"];
    for word in deleted {
        assert!(!holding(data, word).is_empty(), "the log holds {word}");
    }

    upgraded(&f);

    let mut s = Sessions::open(data, now(), "1").unwrap();
    let check = |s: &Sessions| {
        assert_eq!(texts(s, "pelican"), ["ana walked the pelican path"]);
        for word in deleted {
            assert_eq!(texts(s, word), [""; 0], "{word}");
        }
    };
    check(&s);

    // Claude Code's session files stay, and a fork carries the same records under another id.
    let fork = ("u-bo", "s-fork", "/work/kiln", "bo said the numbat plan");
    let exchanges = SAID
        .into_iter()
        .chain([fork])
        .map(|(uuid, session, cwd, text)| {
            let at = if uuid == "u-days" {
                days_ago(10)
            } else {
                now()
            };
            Exchange {
                uuid: uuid.into(),
                records: vec![uuid.into()],
                session: session.into(),
                cwd: Some(cwd.into()),
                branch: None,
                at,
                until: at,
                agent: false,
                typed: false,
                text: text.into(),
                title: None,
            }
        })
        .collect();
    let read = Parsed {
        exchanges,
        ..Parsed::default()
    };
    let taken = s.take_file(Path::new("again.jsonl"), (1, 1), &read);
    let Taken::Read { refused, .. } = taken.unwrap() else {
        panic!("reading is off after the upgrade");
    };
    assert_eq!(refused, 4);
    check(&s);
    drop(s);

    let copy = Connection::open(next_daily_copy(&f)).unwrap();
    assert_eq!(
        column(
            &copy,
            "SELECT kind || ' ' || value FROM session_tombstones ORDER BY kind, value"
        ),
        [
            format!("days {}", day_of(days_ago(10))),
            "record u-bo".into(),
            "record u-days".into(),
            "session s-bo".into(),
        ]
    );
    assert_eq!(
        column(&copy, "SELECT folder FROM session_skips"),
        ["/work/shed"]
    );
    for word in deleted {
        assert_eq!(holding(data, word), Vec::<PathBuf>::new(), "{word}");
    }
}

/// The shed post was never confirmed, so no file of the release holds its words to begin with.
#[test]
fn an_upgrade_from_0_13_2_keeps_no_words_of_a_deleted_note() {
    let f = as_0_13_2_left_it();
    let data = f.data.path();
    // bo's note is still there, and the release has since taken its confirmed words out of the
    // store, as for a note that took a secret for a while: only the older copy holds them.
    Connection::open(copy_at(&f, 1, 3))
        .unwrap()
        .execute(
            "INSERT INTO confirmed_words(note, title, body) VALUES (?1, 'bo-key', 'the gecko')",
            [BO],
        )
        .unwrap();
    for word in ["walrus", "narwhal", "gecko"] {
        assert!(!holding(data, word).is_empty(), "a copy holds {word}");
    }

    upgraded(&f);
    next_daily_copy(&f);

    assert!(!holding(data, "heron").is_empty());
    for word in ["narwhal", "walrus", "gecko"] {
        assert_eq!(holding(data, word), Vec::<PathBuf>::new(), "{word}");
    }
    // ana's note is confirmed still, so the release's copies keep its words.
    for copy in [copy_at(&f, 1, 3), copy_at(&f, 2, 1)] {
        let kept = data.join(files::LEGACY_ARCHIVE).join(files::COPIES);
        let c = Connection::open(kept.join(copy.file_name().unwrap())).unwrap();
        assert_eq!(column(&c, "SELECT note FROM confirmed_words"), [ANA]);
    }
}

/// No later start comes back to the copies once `brain.db` says they are done.
#[test]
fn an_upgrade_cut_once_marked_done_has_taken_the_deleted_words_out() {
    let f = as_0_13_2_left_it();

    cut(&f, "legacy-folded");

    assert_eq!(holding(f.data.path(), "walrus"), Vec::<PathBuf>::new());
}

/// Cut with `cache.db` in place, the next start finds it made and still has the copies to do.
#[test]
fn an_upgrade_done_again_after_a_cut_takes_the_deleted_words_out() {
    let f = as_0_13_2_left_it();
    cut(&f, "cache-sealed");

    upgraded(&f);

    assert_eq!(holding(f.data.path(), "walrus"), Vec::<PathBuf>::new());
}

/// bo's file is back before the update, so only the upgrade itself has words to take out.
#[test]
fn an_upgrade_names_the_kept_copy_it_cannot_take_words_out_of_and_goes_on() {
    let f = Fixture::new();
    old_notes(&f);
    f.put("bo-move.md", NOTES[4].2);
    let copy = copy_at(&f, 1, 3);
    let mut kept = fs::metadata(&copy).unwrap().permissions();
    kept.set_readonly(true);
    fs::set_permissions(&copy, kept).unwrap();

    upgraded(&f);

    let c = Connection::open(f.store_db()).unwrap();
    let said = column(&c, "SELECT value FROM meta WHERE key = 'notice.unscrubbed'");
    let name = copy.file_name().unwrap().to_str().unwrap();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains("store-copies") && said[0].contains(name),
        "{said:?}"
    );
}

/// A folder brain cannot list or look into, the data folder itself too, may hold what is to go.
#[cfg(unix)]
#[test]
fn a_removal_names_a_folder_it_cannot_look_into() {
    use std::os::unix::fs::PermissionsExt;
    let older = format!("{}/older", files::LEGACY_ARCHIVE);
    for (made, closed, mode) in [
        (files::BRAIN_COPIES.to_string(), files::BRAIN_COPIES, 0o000),
        (format!("{older}/inner"), older.as_str(), 0o400),
        (format!("{older}/store.db"), older.as_str(), 0o400),
        ("inner".to_string(), "", 0o100),
    ] {
        let data = tempfile::tempdir().unwrap();
        let made = data.path().join(made);
        if made.extension().is_some() {
            fs::create_dir_all(made.parent().unwrap()).unwrap();
            fs::write(&made, "").unwrap();
        } else {
            fs::create_dir_all(&made).unwrap();
        }
        let closed = data.path().join(closed);
        fs::set_permissions(&closed, fs::Permissions::from_mode(mode)).unwrap();

        let done = scrub::confirmed_words(data.path(), &[Uuid::now_v7()]);
        let read = scrub::read_every_target(data.path(), |_| Ok(()));

        fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(done.is_err(), "{}: {done:?}", made.display());
        assert!(read.is_err(), "{}", made.display());
    }
}

/// The notice is the only word of a copy that kept what it should not, so the words stage waits
/// for it.
#[test]
fn an_upgrade_whose_notice_cannot_be_left_takes_the_words_out_again() {
    let f = Fixture::new();
    old_notes(&f);
    f.put("bo-move.md", NOTES[4].2);
    let copy = copy_at(&f, 1, 3);
    let mut kept = fs::metadata(&copy).unwrap().permissions();
    kept.set_readonly(true);
    fs::set_permissions(&copy, kept).unwrap();
    cut(&f, "cache-sealed");
    let c = Connection::open(f.store_db()).unwrap();
    c.execute_batch(
        "CREATE TRIGGER no_notice BEFORE INSERT ON meta WHEN new.key = 'notice.unscrubbed'
         BEGIN SELECT RAISE(ABORT, 'no room'); END",
    )
    .unwrap();

    assert!(upgrade::ready(f.data.path(), &f.vault(), now()).is_err());
    c.execute_batch("DROP TRIGGER no_notice").unwrap();
    upgrade::ready(f.data.path(), &f.vault(), now()).unwrap();

    let said = column(&c, "SELECT value FROM meta WHERE key = 'notice.unscrubbed'");
    assert_eq!(said.len(), 1, "{said:?}");
}
