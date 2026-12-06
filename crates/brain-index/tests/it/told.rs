use std::fs;
use std::path::Path;

use brain_index::store::Store;
use brain_index::{Link, Made, Sorted, words_hash};
use brain_note::{Note, Place, Status};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{Fixture, now, today};

const NOTE: &str = "---\nowner: kim\n---\n# Gate\nthe gate code is behind the mailbox\n";

fn hash(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

fn open(f: &Fixture) -> Store {
    Store::open(f.data.path()).unwrap()
}

/// A fixture whose record already knows the vault, from a pass over one other note.
fn indexed() -> (Fixture, brain_index::Index) {
    let f = Fixture::new();
    f.put("seed.md", "seed words\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    (f, idx)
}

fn made<'a>(rel: &'a str, id: Uuid, text: &str) -> Made<'a> {
    Made {
        rel: Path::new(rel),
        id,
        hash: hash(text),
        status: None,
        corrects: None,
    }
}

fn one<T: rusqlite::types::FromSql>(f: &Fixture, sql: &str, id: &Uuid) -> T {
    f.store()
        .query_row(sql, [id.to_string()], |r| r.get(0))
        .unwrap()
}

fn indexed_rows(f: &Fixture, id: &Uuid) -> i64 {
    rusqlite::Connection::open(f.db())
        .unwrap()
        .query_row(
            "SELECT count(*) FROM notes WHERE note = ?1",
            [id.to_string()],
            |r| r.get(0),
        )
        .unwrap()
}

fn count(f: &Fixture, sql: &str) -> i64 {
    f.store().query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn a_record_made_by_the_command_first_is_claimed_by_the_pass() {
    let (f, mut idx) = indexed();
    let id = Uuid::now_v7();
    let text = format!("---\nid: {id}\n---\nthe pump is in the shed\n");
    f.put("0-inbox/pump.md", &text);
    open(&f)
        .saved(
            &f.vault(),
            &made("0-inbox/pump.md", id, &text),
            now(),
            today(),
        )
        .unwrap();
    let r = f.pass(&mut idx);
    assert_eq!(r.beaten, 0);
    assert_eq!(f.record_of("0-inbox/pump.md"), Some(id.to_string()));
    let who: String = one(
        &f,
        "SELECT group_concat(who) FROM history WHERE note = ?1",
        &id,
    );
    assert_eq!(who, "command");
    assert_eq!(indexed_rows(&f, &id), 1);
}

#[test]
fn a_record_a_pass_made_first_takes_the_hash() {
    let (f, mut idx) = indexed();
    let id = Uuid::now_v7();
    let text = format!("---\nid: {id}\n---\nthe pump is in the shed\n");
    f.put("0-inbox/pump.md", &text);
    f.pass(&mut idx);
    open(&f)
        .saved(
            &f.vault(),
            &made("0-inbox/pump.md", id, &text),
            now(),
            today(),
        )
        .unwrap();
    assert_eq!(open(&f).made_hash(&id).unwrap(), Some(hash(&text)));
    assert_eq!(count(&f, "SELECT count(*) FROM notes"), 2);
}

#[test]
fn a_command_record_over_a_path_a_record_still_holds() {
    let (f, mut idx) = indexed();
    f.put("0-inbox/a.md", "an old note about the old pump\n");
    f.pass(&mut idx);
    let old = f.record_of("0-inbox/a.md").unwrap();
    let id = Uuid::now_v7();
    let text = format!("---\nid: {id}\n---\na new note about the new pump\n");
    fs::remove_file(f.vault.path().join("0-inbox/a.md")).unwrap();
    f.put("0-inbox/a.md", &text);
    open(&f)
        .saved(&f.vault(), &made("0-inbox/a.md", id, &text), now(), today())
        .unwrap();
    assert_eq!(f.record_of("0-inbox/a.md"), Some(id.to_string()));
    let missed: i64 = f
        .store()
        .query_row("SELECT missed FROM notes WHERE id = ?1", [&old], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(missed, 1);
}

#[test]
fn a_save_writes_all_or_nothing() {
    let (f, _idx) = indexed();
    let id = Uuid::now_v7();
    let target = f.record_of("seed.md").unwrap().parse().unwrap();
    let text = format!("---\nid: {id}\n---\nthe pump moved\n");
    f.put("0-inbox/c.md", &text);
    f.store().execute("DROP TABLE supersessions", []).unwrap();
    let mut save = made("0-inbox/c.md", id, &text);
    save.corrects = Some(target);
    assert!(open(&f).saved(&f.vault(), &save, now(), today()).is_err());
    assert_eq!(f.record_of("0-inbox/c.md"), None);
}

#[test]
fn a_command_write_is_one_transaction() {
    let (f, _idx) = indexed();
    let id: Uuid = f.record_of("seed.md").unwrap().parse().unwrap();
    f.store().execute("DROP TABLE confirmed_words", []).unwrap();
    let note = Note::parse(Path::new("seed.md"), "seed words\n", Place::Kept);
    assert!(
        open(&f)
            .confirm(&id, &note, "kim", today(), today(), now())
            .is_err()
    );
    let confirmed: Option<String> = one(&f, "SELECT confirmed FROM notes WHERE id = ?1", &id);
    assert_eq!(confirmed, None);
}

#[test]
fn a_confirm_keeps_the_words_and_an_owner_it_found() {
    let (f, mut idx) = indexed();
    f.put("gate.md", NOTE);
    f.pass(&mut idx);
    let id: Uuid = f.record_of("gate.md").unwrap().parse().unwrap();
    let note = Note::parse(Path::new("gate.md"), NOTE, Place::Kept);
    open(&f)
        .confirm(&id, &note, "robin", today(), today(), now())
        .unwrap();
    let owner: String = one(&f, "SELECT owner FROM notes WHERE id = ?1", &id);
    assert_eq!(owner, "kim");
    let hash: Vec<u8> = one(&f, "SELECT confirmed_hash FROM notes WHERE id = ?1", &id);
    assert_eq!(hash, words_hash(&note));
    assert_eq!(open(&f).words_hash_of(&id).unwrap(), words_hash(&note));
    let body: String = one(&f, "SELECT body FROM confirmed_words WHERE note = ?1", &id);
    assert!(body.contains("mailbox"), "{body}");
}

#[test]
fn a_command_writes_history_as_a_command() {
    let (f, _idx) = indexed();
    let id: Uuid = f.record_of("seed.md").unwrap().parse().unwrap();
    let text = "another\n";
    f.put("other.md", text);
    let other = Uuid::now_v7();
    open(&f)
        .saved(&f.vault(), &made("other.md", other, text), now(), today())
        .unwrap();
    let mut s = open(&f);
    s.set_status(&id, Status::Done, today(), now()).unwrap();
    s.set_kept(&id, Sorted::Kept, now()).unwrap();
    s.link(&id, Link::CopyOf, &other, now()).unwrap();
    let told: i64 = one(
        &f,
        "SELECT count(*) FROM history WHERE note = ?1 AND who = 'command' AND what = 'told'",
        &id,
    );
    assert_eq!(told, 3);
}

#[test]
fn a_repeat_writes_nothing() {
    let (f, _idx) = indexed();
    let id: Uuid = f.record_of("seed.md").unwrap().parse().unwrap();
    let text = "another\n";
    f.put("other.md", text);
    let other = Uuid::now_v7();
    open(&f)
        .saved(&f.vault(), &made("other.md", other, text), now(), today())
        .unwrap();
    let mut s = open(&f);
    for _ in 0..2 {
        s.set_status(&id, Status::Done, today(), now()).unwrap();
        s.set_kept(&id, Sorted::Skipped, now()).unwrap();
        s.link(&id, Link::Corrects, &other, now()).unwrap();
    }
    let told: i64 = one(
        &f,
        "SELECT count(*) FROM history WHERE note = ?1 AND who = 'command'",
        &id,
    );
    assert_eq!(told, 3);
    assert_eq!(count(&f, "SELECT count(*) FROM supersessions"), 1);
}

#[test]
fn a_link_to_itself_is_refused() {
    let (f, _idx) = indexed();
    let id: Uuid = f.record_of("seed.md").unwrap().parse().unwrap();
    assert!(open(&f).link(&id, Link::CopyOf, &id, now()).is_err());
}

#[test]
fn at_never_makes_a_record() {
    let (f, _idx) = indexed();
    let s = open(&f);
    let here = s
        .at(&f.vault(), Path::new("seed.md"), hash("seed words\n"))
        .unwrap();
    assert_eq!(here.map(|i| i.to_string()), f.record_of("seed.md"));
    assert_eq!(
        s.at(&f.vault(), Path::new("seed.md"), hash("other words\n"))
            .unwrap(),
        None
    );
    assert_eq!(count(&f, "SELECT count(*) FROM notes"), 1);
}

#[test]
fn a_pass_a_command_beat_does_not_fail() {
    let (f, mut idx) = indexed();
    let id = Uuid::now_v7();
    let text = format!("---\nid: {id}\n---\nthe hose is by the tank\n");
    f.put("0-inbox/hose.md", &text);
    let gate = f.data.path().join("gate");
    fs::write(&gate, "").unwrap();
    // nextest runs each test in its own process, so this reaches no other test.
    unsafe { std::env::set_var("BRAIN_TEST_PASS_GATE", &gate) };
    let vault = f.vault();
    let pass = std::thread::spawn(move || {
        let r = idx.reindex(&vault, now());
        (idx, r)
    });
    let waiting = gate.with_extension("waiting");
    while !waiting.exists() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    open(&f)
        .saved(
            &f.vault(),
            &made("0-inbox/hose.md", id, &text),
            now(),
            today(),
        )
        .unwrap();
    fs::remove_file(&waiting).unwrap();
    let (mut idx, r) = pass.join().unwrap();
    unsafe { std::env::remove_var("BRAIN_TEST_PASS_GATE") };
    assert_eq!(r.unwrap().beaten, 1);
    f.pass(&mut idx);
    assert_eq!(f.record_of("0-inbox/hose.md"), Some(id.to_string()));
    assert_eq!(indexed_rows(&f, &id), 1);
}
