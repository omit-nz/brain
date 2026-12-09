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
    let held: Vec<u8> = one(&f, "SELECT words_hash FROM notes WHERE id = ?1", &id);
    assert_eq!(held, words_hash(&note));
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

/// A skip recorded after a pass read its records, whose walk can still find the file in the
/// inbox, stays a skip.
#[test]
fn a_skip_a_pass_began_before_stays() {
    let (f, mut idx) = indexed();
    f.put("0-inbox/hose.md", "the hose is by the tank\n");
    f.pass(&mut idx);
    let id: Uuid = f.record_of("0-inbox/hose.md").unwrap().parse().unwrap();
    let gate = f.data.path().join("gate");
    fs::write(&gate, "").unwrap();
    // nextest runs each test in its own process, so this reaches no other test.
    unsafe { std::env::set_var("BRAIN_TEST_PASS_GATE", &gate) };
    let vault = f.vault();
    let pass = std::thread::spawn(move || idx.reindex(&vault, now()));
    let waiting = gate.with_extension("waiting");
    while !waiting.exists() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    open(&f).set_kept(&id, Sorted::Skipped, now()).unwrap();
    fs::remove_file(&waiting).unwrap();
    pass.join().unwrap().unwrap();
    unsafe { std::env::remove_var("BRAIN_TEST_PASS_GATE") };
    let kept: Option<String> = one(&f, "SELECT kept FROM notes WHERE id = ?1", &id);
    assert_eq!(kept.as_deref(), Some("skipped"));
}

/// A skipped note the person moved back and then kept while a pass ran stays kept.
#[test]
fn a_keep_a_pass_began_before_stays() {
    let (f, mut idx) = indexed();
    f.put("0-inbox/hose.md", "the hose is by the tank\n");
    f.pass(&mut idx);
    let id: Uuid = f.record_of("0-inbox/hose.md").unwrap().parse().unwrap();
    open(&f).set_kept(&id, Sorted::Skipped, now()).unwrap();
    let gate = f.data.path().join("gate");
    fs::write(&gate, "").unwrap();
    // nextest runs each test in its own process, so this reaches no other test.
    unsafe { std::env::set_var("BRAIN_TEST_PASS_GATE", &gate) };
    let vault = f.vault();
    let pass = std::thread::spawn(move || idx.reindex(&vault, now()));
    let waiting = gate.with_extension("waiting");
    while !waiting.exists() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    open(&f).set_kept(&id, Sorted::Kept, now()).unwrap();
    fs::remove_file(&waiting).unwrap();
    pass.join().unwrap().unwrap();
    unsafe { std::env::remove_var("BRAIN_TEST_PASS_GATE") };
    let kept: Option<String> = one(&f, "SELECT kept FROM notes WHERE id = ?1", &id);
    assert_eq!(kept.as_deref(), Some("kept"));
}

/// A skipped note moved back that the person skips again after the walk found it stays skipped.
#[test]
fn a_skip_made_again_after_the_walk_stays() {
    let (f, mut idx) = indexed();
    f.put("0-inbox/hose.md", "the hose is by the tank\n");
    f.pass(&mut idx);
    let id: Uuid = f.record_of("0-inbox/hose.md").unwrap().parse().unwrap();
    let (inbox, archive) = (
        f.vault.path().join("0-inbox/hose.md"),
        f.vault.path().join("_archive/hose.md"),
    );
    fs::create_dir_all(archive.parent().unwrap()).unwrap();
    fs::rename(&inbox, &archive).unwrap();
    open(&f).set_kept(&id, Sorted::Skipped, now()).unwrap();
    fs::rename(&archive, &inbox).unwrap();
    let gate = f.data.path().join("gate");
    fs::write(&gate, "").unwrap();
    // nextest runs each test in its own process, so this reaches no other test.
    unsafe { std::env::set_var("BRAIN_TEST_WALKED_GATE", &gate) };
    let vault = f.vault();
    let pass = std::thread::spawn(move || idx.reindex(&vault, now()));
    let waiting = gate.with_extension("waiting");
    while !waiting.exists() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    fs::rename(&inbox, &archive).unwrap();
    open(&f).set_kept(&id, Sorted::Skipped, now()).unwrap();
    fs::remove_file(&waiting).unwrap();
    pass.join().unwrap().unwrap();
    unsafe { std::env::remove_var("BRAIN_TEST_WALKED_GATE") };
    let kept: Option<String> = one(&f, "SELECT kept FROM notes WHERE id = ?1", &id);
    assert_eq!(kept.as_deref(), Some("skipped"));
}

/// The same, where the skip moves the file only once the pass has begun its write, and records it
/// before the pass would clear it.
#[test]
fn a_skip_made_again_as_the_pass_writes_stays() {
    let (f, mut idx) = indexed();
    f.put("0-inbox/hose.md", "the hose is by the tank\n");
    f.pass(&mut idx);
    let id: Uuid = f.record_of("0-inbox/hose.md").unwrap().parse().unwrap();
    let (inbox, archive) = (
        f.vault.path().join("0-inbox/hose.md"),
        f.vault.path().join("_archive/hose.md"),
    );
    fs::create_dir_all(archive.parent().unwrap()).unwrap();
    fs::rename(&inbox, &archive).unwrap();
    open(&f).set_kept(&id, Sorted::Skipped, now()).unwrap();
    fs::rename(&archive, &inbox).unwrap();
    let gate = f.data.path().join("gate");
    fs::write(&gate, "").unwrap();
    // nextest runs each test in its own process, so this reaches no other test.
    unsafe { std::env::set_var("BRAIN_TEST_WALKED_GATE", &gate) };
    let vault = f.vault();
    let pass = std::thread::spawn(move || idx.reindex(&vault, now()));
    let waiting = gate.with_extension("waiting");
    while !waiting.exists() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let mut store = f.store();
    let skip = store
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    fs::remove_file(&waiting).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(500));
    fs::rename(&inbox, &archive).unwrap();
    skip.execute(
        "UPDATE notes SET kept = 'skipped' WHERE id = ?1 AND kept IS NOT 'skipped'",
        [id.to_string()],
    )
    .unwrap();
    skip.commit().unwrap();
    pass.join().unwrap().unwrap();
    unsafe { std::env::remove_var("BRAIN_TEST_WALKED_GATE") };
    let kept: Option<String> = one(&f, "SELECT kept FROM notes WHERE id = ?1", &id);
    assert_eq!(kept.as_deref(), Some("skipped"));
}

/// A fixture holding `gate.md`, confirmed by kim, and its record id.
fn confirmed_gate() -> (Fixture, brain_index::Index, Uuid) {
    let (f, mut idx) = indexed();
    f.put("gate.md", NOTE);
    f.pass(&mut idx);
    let id: Uuid = f.record_of("gate.md").unwrap().parse().unwrap();
    let note = Note::parse(Path::new("gate.md"), NOTE, Place::Kept);
    open(&f)
        .confirm(&id, &note, "kim", today(), today(), now())
        .unwrap();
    (f, idx, id)
}

fn changed(idx: &brain_index::Index) -> Vec<String> {
    idx.changed_since_confirmed("kim")
        .unwrap()
        .into_iter()
        .map(|d| d.path)
        .collect()
}

#[test]
fn a_frontmatter_edit_keeps_the_confirmation() {
    let (f, mut idx, _) = confirmed_gate();
    f.put(
        "gate.md",
        &NOTE.replace("owner: kim\n", "owner: kim\ntags: [home]\n"),
    );
    f.pass(&mut idx);
    assert!(changed(&idx).is_empty());
}

#[test]
fn a_rename_keeps_the_confirmation() {
    let (f, mut idx, id) = confirmed_gate();
    fs::rename(
        f.vault.path().join("gate.md"),
        f.vault.path().join("moved.md"),
    )
    .unwrap();
    f.pass(&mut idx);
    assert_eq!(f.record_of("moved.md"), Some(id.to_string()));
    assert!(changed(&idx).is_empty());
    let confirmed: Option<String> = one(&f, "SELECT confirmed FROM notes WHERE id = ?1", &id);
    assert_eq!(confirmed, Some(today().to_string()));
}

#[test]
fn words_changed_back_are_confirmed_again() {
    let (f, mut idx, _) = confirmed_gate();
    f.put(
        "gate.md",
        &NOTE.replace("mailbox", "old mailbox by the road"),
    );
    f.pass(&mut idx);
    assert_eq!(changed(&idx), ["gate.md"]);
    let due = idx.changed_since_confirmed("kim").unwrap();
    assert!(due[0].changed_since, "a changed note says so");
    f.put("gate.md", NOTE);
    f.pass(&mut idx);
    assert!(changed(&idx).is_empty());
}

/// A confirmation restored from a daily copy has no words to compare, so it asks again.
#[test]
fn a_restored_confirmation_asks_again() {
    let (f, idx, id) = confirmed_gate();
    f.store()
        .execute(
            "UPDATE notes SET confirmed_hash = NULL WHERE id = ?1",
            [id.to_string()],
        )
        .unwrap();
    assert_eq!(changed(&idx), ["gate.md"]);
}

#[test]
fn a_note_nobody_owns_is_due() {
    let (f, mut idx) = indexed();
    f.put(
        "nobody.md",
        "---\nreview: 2020-01-01\n---\nthe tap washer\n",
    );
    f.put(
        "sams.md",
        "---\nowner: sam\nreview: 2020-01-01\n---\nsam's tap\n",
    );
    f.pass(&mut idx);
    let due: Vec<String> = idx
        .due("robin", today())
        .unwrap()
        .into_iter()
        .map(|d| d.path)
        .collect();
    assert_eq!(due, ["nobody.md"]);
}

#[test]
fn a_note_nobody_owns_is_open() {
    let (f, mut idx) = indexed();
    let dated = |owner: &str| format!("---\n{owner}status: open\ndate: {}\n---\n", today());
    f.put("nobody.md", &format!("{}the tap washer\n", dated("")));
    f.put("sams.md", &format!("{}sam's tap\n", dated("owner: sam\n")));
    f.put("done.md", "---\nstatus: done\n---\nthe old tap\n");
    f.put(
        "0-inbox/caught.md",
        "---\nstatus: open\n---\na captured tap\n",
    );
    f.pass(&mut idx);
    let mut open: Vec<String> = idx
        .open_items("robin")
        .unwrap()
        .into_iter()
        .map(|o| o.path)
        .collect();
    open.sort();
    assert_eq!(open, ["0-inbox/caught.md", "nobody.md"]);
    let left: Vec<String> = idx
        .written_since("robin", today(), today())
        .unwrap()
        .into_iter()
        .map(|w| w.path)
        .collect();
    assert_eq!(left, ["nobody.md"], "the notes a heading leaves open");
}

/// Two notes a pass has recorded, by their store ids, and the history rows cleared so a test
/// writes its own.
fn two_held() -> (Fixture, Uuid, Uuid) {
    let f = Fixture::new();
    f.put("a.md", "widget plan price NZ$900\n");
    f.put("b.md", "widget plan price NZ$1,200\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let id = |path: &str| -> Uuid {
        f.store()
            .query_row("SELECT id FROM notes WHERE path = ?1", [path], |r| {
                r.get::<_, String>(0)
            })
            .unwrap()
            .parse()
            .unwrap()
    };
    let (a, b) = (id("a.md"), id("b.md"));
    f.store().execute("DELETE FROM history", []).unwrap();
    (f, a, b)
}

fn history(f: &Fixture, id: i64, note: &Uuid, what: &str) {
    let who = if what == "told" { "command" } else { "pass" };
    f.store()
        .execute(
            "INSERT INTO history(id, note, at, what, who) VALUES (?1, ?2, '2026-12-09T00:00:00Z', ?3, ?4)",
            rusqlite::params![id, note.to_string(), what, who],
        )
        .unwrap();
}

fn row(f: &Fixture, from: &Uuid, to: &Uuid) -> Option<(String, String)> {
    use rusqlite::OptionalExtension;
    f.store()
        .query_row(
            "SELECT \"by\", state FROM supersessions WHERE from_note = ?1 AND to_note = ?2",
            [from.to_string(), to.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .unwrap()
}

#[test]
fn touched_since_reads_each_note_once_past_the_mark() {
    let (f, a, b) = two_held();
    history(&f, 1, &a, "new");
    history(&f, 2, &b, "new");
    history(&f, 3, &a, "changed");
    history(&f, 4, &b, "told");
    let s = open(&f);
    assert_eq!(s.touched_since(0, 1).unwrap(), vec![(2, b)]);
    assert_eq!(s.touched_since(2, 5).unwrap(), vec![(3, a)]);
    assert_eq!(s.touched_since(3, 5).unwrap(), vec![]);
    let mut seen = Vec::new();
    let mut mark = 0;
    while let Some(&(id, note)) = s.touched_since(mark, 1).unwrap().first() {
        seen.push(note);
        mark = id;
    }
    assert_eq!(seen, vec![b, a]);
}

#[test]
fn write_proposals_is_one_transaction() {
    let (f, a, b) = two_held();
    let mut s = open(&f);
    s.link(&a, Link::Supersedes, &b, now()).unwrap();
    s.refuse(&b, &a, now()).unwrap();
    s.write_proposals(&[(a, b)], &[(a, b), (b, a)], 7, now())
        .unwrap();
    assert_eq!(row(&f, &a, &b), Some(("command".into(), "accepted".into())));
    assert_eq!(row(&f, &b, &a), Some(("command".into(), "refused".into())));
    assert_eq!(
        s.meta(brain_index::store::PROPOSALS_READ)
            .unwrap()
            .as_deref(),
        Some("7")
    );

    let (f, a, b) = two_held();
    let mut s = open(&f);
    s.write_proposals(&[(b, a)], &[], 3, now()).unwrap();
    assert_eq!(
        row(&f, &b, &a),
        Some(("proposal".into(), "proposed".into()))
    );
    assert_eq!(
        count(&f, "SELECT count(*) FROM history"),
        0,
        "a proposal is no command"
    );
    s.write_proposals(&[(b, a)], &[], 3, now()).unwrap();
    assert_eq!(count(&f, "SELECT count(*) FROM supersessions"), 1);
    s.write_proposals(&[], &[(b, a)], 4, now()).unwrap();
    assert_eq!(row(&f, &b, &a), None);
}

#[test]
fn refuse_turns_a_proposal_refused_and_writes_one_told_row() {
    let (f, a, b) = two_held();
    let mut s = open(&f);
    s.write_proposals(&[(b, a)], &[], 0, now()).unwrap();
    s.refuse(&b, &a, now()).unwrap();
    s.refuse(&b, &a, now()).unwrap();
    assert_eq!(row(&f, &b, &a), Some(("command".into(), "refused".into())));
    assert_eq!(
        count(
            &f,
            "SELECT count(*) FROM history WHERE what = 'told' AND who = 'command'"
        ),
        1
    );
}

#[test]
fn refuse_needs_both_notes_held() {
    let (f, a, _) = two_held();
    let mut s = open(&f);
    let err = s.refuse(&a, &Uuid::now_v7(), now()).unwrap_err();
    assert!(
        format!("{err:#}").contains("brain has no record"),
        "{err:#}"
    );
    assert!(s.refuse(&a, &a, now()).is_err());
}

#[test]
fn proposals_owed_follows_the_watermark() {
    let (f, a, b) = two_held();
    let mut s = open(&f);
    assert!(!s.proposals_owed().unwrap(), "no history, nothing owed");
    history(&f, 1, &a, "new");
    history(&f, 2, &b, "new");
    assert!(s.proposals_owed().unwrap());
    s.write_proposals(&[], &[], 2, now()).unwrap();
    assert!(!s.proposals_owed().unwrap());
}
