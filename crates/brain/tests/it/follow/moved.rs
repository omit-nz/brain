//! A notes folder that moved keeps its copies: the ledger and the archive are of the vault's id.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};

use super::*;

const LEDGER: &str = "data/import-ledger.json";
const ARCHIVE: &str = "data/follow-archive.json";
const KEY: &str = "memory/-proj/one.md";

/// A home whose notes folder is `old` inside its vault tempdir, so it can be renamed there,
/// following one project's memory of `names`.
fn followed(names: &[&str]) -> (Home, Projects, PathBuf) {
    let h = Home::new();
    let root = h.vault.path().canonicalize().unwrap();
    h.init_at(&root.join("old"));
    h.set_up();
    let p = Projects::new();
    for name in names {
        p.write(name, &format!("{name} first"));
    }
    follow(&h, &p);
    (h, p, root)
}

fn moved(h: &Home, root: &Path, from: &str, to: &str) {
    fs::rename(root.join(from), root.join(to)).unwrap();
    h.run(&[
        "init",
        "--me",
        "riley",
        "--vault",
        root.join(to).to_str().unwrap(),
    ]);
}

fn read(h: &Home, file: &str) -> Value {
    serde_json::from_str(&fs::read_to_string(h.home.path().join(file)).unwrap()).unwrap()
}

fn write(h: &Home, file: &str, value: &Value) {
    fs::write(h.home.path().join(file), value.to_string()).unwrap();
}

/// The id of the vault recorded at `root`.
fn vault_id(h: &Home, root: &Path) -> String {
    let c = rusqlite::Connection::open(h.store_db()).unwrap();
    c.query_row(
        "SELECT id FROM vaults WHERE path = ?1",
        [root.to_str().unwrap()],
        |r| r.get(0),
    )
    .unwrap()
}

fn copied(root: &Path, folder: &str, name: &str) -> Option<String> {
    fs::read_to_string(copy_path(&root.join(folder), name)).ok()
}

/// The ledger as the release before this one wrote it: no record names a vault's id.
fn as_older(h: &Home) {
    let mut ledger = read(h, LEDGER);
    for entry in ledger.as_object_mut().unwrap().values_mut() {
        entry.as_object_mut().unwrap().remove("vault_id");
    }
    write(h, LEDGER, &ledger);
    if h.home.path().join(ARCHIVE).exists() {
        let mut records = read(h, ARCHIVE);
        for record in records.as_array_mut().unwrap() {
            record.as_object_mut().unwrap().remove("vault_id");
        }
        write(h, ARCHIVE, &records);
    }
}

#[test]
fn the_ledger_keys_on_the_vault_id() {
    let (h, _p, root) = followed(&["one"]);
    let old = root.join("old");
    let id = vault_id(&h, &old);
    let entry = read(&h, LEDGER)[KEY].clone();
    assert_eq!(entry["vault_id"], id.as_str(), "{entry}");
    assert_eq!(entry["vault"], old.to_str().unwrap(), "{entry}");
    let before = copied(&root, "old", "one").unwrap();
    moved(&h, &root, "old", "new");
    let said = pass(&h);
    assert!(said.contains("0 copied, 0 updated, 0 archived"), "{said}");
    assert!(!said.contains("kept as it is"), "{said}");
    assert_eq!(copied(&root, "new", "one").unwrap(), before);
}

#[test]
fn an_older_reader_still_reads_a_rekeyed_ledger() {
    /// `LedgerEntry` as 0.6.0 has it, as far as it names a vault.
    #[derive(Deserialize)]
    struct Older {
        vault: Option<PathBuf>,
    }
    let (h, _p, root) = followed(&["one"]);
    let text = fs::read_to_string(h.home.path().join(LEDGER)).unwrap();
    assert!(text.contains("\"vault_id\""), "{text}");
    let read: BTreeMap<String, Older> = serde_json::from_str(&text).unwrap();
    assert_eq!(read[KEY].vault, Some(root.join("old")));
}

#[test]
fn the_archive_keys_on_the_vault_id() {
    let (h, p, root) = followed(&["one", "two"]);
    let before = copied(&root, "old", "one").unwrap();
    p.remove("one");
    pass(&h);
    pass(&h);
    assert_eq!(copied(&root, "old", "one"), None);
    let record = read(&h, ARCHIVE)[0].clone();
    assert_eq!(
        record["vault_id"],
        vault_id(&h, &root.join("old")).as_str(),
        "{record}"
    );
    moved(&h, &root, "old", "new");
    p.write("one", "one first");
    let said = pass(&h);
    assert!(said.contains("restored: "), "{said}");
    assert_eq!(copied(&root, "new", "one").unwrap(), before);
}

#[test]
fn a_ledger_from_an_older_release_is_rekeyed_once() {
    let (h, p, root) = followed(&["one", "two"]);
    p.remove("two");
    pass(&h);
    pass(&h);
    as_older(&h);
    let mut ledger = read(&h, LEDGER);
    let other = json!({"id": null, "src_hash": "x", "dst_hash": "x", "vault": "/elsewhere"});
    ledger["memory/-other/x.md"] = other;
    ledger["memory/-other/y.md"] = json!({"id": null, "src_hash": "y", "dst_hash": "y"});
    write(&h, LEDGER, &ledger);
    h.run(&["index"]);
    let id = vault_id(&h, &root.join("old"));
    let ledger = read(&h, LEDGER);
    assert_eq!(ledger[KEY]["vault_id"], id.as_str(), "{ledger}");
    assert_eq!(ledger["memory/-other/x.md"]["vault_id"], Value::Null);
    assert_eq!(ledger["memory/-other/x.md"]["vault"], "/elsewhere");
    assert_eq!(ledger["memory/-other/y.md"]["vault_id"], Value::Null);
    assert_eq!(read(&h, ARCHIVE)[0]["vault_id"], id.as_str());
    let kept = |file: &str| {
        let path = h.home.path().join(file);
        (
            fs::read(&path).unwrap(),
            fs::metadata(&path).unwrap().modified().unwrap(),
        )
    };
    let before = (kept(LEDGER), kept(ARCHIVE));
    h.run(&["index"]);
    assert_eq!((kept(LEDGER), kept(ARCHIVE)), before);
}

#[test]
fn a_ledger_of_a_renamed_vault_is_rekeyed_after_the_first_pass() {
    let (h, p, root) = followed(&["one", "two"]);
    p.remove("two");
    pass(&h);
    pass(&h);
    as_older(&h);
    moved(&h, &root, "old", "new");
    h.run(&["index"]);
    let new = root.join("new");
    let id = vault_id(&h, &new);
    for record in [read(&h, LEDGER)[KEY].clone(), read(&h, ARCHIVE)[0].clone()] {
        assert_eq!(record["vault_id"], id.as_str(), "{record}");
        assert_eq!(record["vault"], new.to_str().unwrap(), "{record}");
    }
}

/// A release before this one compares paths alone, so a record rekeyed before its vault moved is
/// brought to the new path too.
#[test]
fn a_rekeyed_record_follows_its_vault_to_a_new_path() {
    let (h, p, root) = followed(&["one", "two"]);
    p.remove("two");
    pass(&h);
    pass(&h);
    moved(&h, &root, "old", "new");
    h.run(&["index"]);
    for record in [read(&h, LEDGER)[KEY].clone(), read(&h, ARCHIVE)[0].clone()] {
        assert_eq!(
            record["vault"],
            root.join("new").to_str().unwrap(),
            "{record}"
        );
    }
}

#[test]
fn a_path_another_vault_holds_now_is_not_this_ones() {
    let (h, _p, root) = followed(&["one"]);
    moved(&h, &root, "old", "new");
    let old = root.join("old");
    h.run(&["init", "--me", "riley", "--vault", old.to_str().unwrap()]);
    h.run(&["index"]);
    as_older(&h);
    h.run(&[
        "init",
        "--me",
        "riley",
        "--vault",
        root.join("new").to_str().unwrap(),
    ]);
    h.run(&["index"]);
    let entry = read(&h, LEDGER)[KEY].clone();
    assert_eq!(entry["vault_id"], Value::Null, "{entry}");
    assert_eq!(entry["vault"], old.to_str().unwrap(), "{entry}");
}

#[test]
fn a_ledger_entry_with_no_vault_still_counts_as_this_one() {
    let (h, p, root) = followed(&["one"]);
    as_older(&h);
    let mut ledger = read(&h, LEDGER);
    ledger[KEY].as_object_mut().unwrap().remove("vault");
    write(&h, LEDGER, &ledger);
    p.write("one", "one second");
    let said = pass(&h);
    assert!(said.contains("1 updated"), "{said}");
    assert!(copied(&root, "old", "one").unwrap().contains("one second"));
}

#[test]
fn a_new_vault_at_a_path_left_behind_takes_no_records() {
    let (h, _p, root) = followed(&["one"]);
    moved(&h, &root, "old", "new");
    let old = root.join("old");
    h.run(&["init", "--me", "riley", "--vault", old.to_str().unwrap()]);
    let said = pass(&h);
    assert!(said.contains("1 copied"), "{said}");
    assert!(copied(&root, "old", "one").is_some());
}

#[test]
fn a_lost_record_still_knows_its_copies_by_the_mark() {
    let (h, _p, _root) = followed(&["one"]);
    let data = h.home.path().join("data");
    for entry in fs::read_dir(&data).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("store") || name.starts_with("index") {
            match entry.file_type().unwrap().is_dir() {
                true => fs::remove_dir_all(entry.path()).unwrap(),
                false => fs::remove_file(entry.path()).unwrap(),
            }
        }
    }
    let said = pass(&h);
    assert!(said.contains("0 copied, 0 updated, 0 archived"), "{said}");
    assert!(!said.contains("kept as it is"), "{said}");
}

/// Memory is unfollowed first: a follow pass records the id on every source it sees, so only
/// `rekey` is left to write it.
#[test]
fn the_daemon_rekeys_after_its_first_pass() {
    let (h, _p, root) = followed(&["one"]);
    h.person(&["memory", "unfollow"]);
    as_older(&h);
    let d = crate::daemon::Daemon::start_with(&h, &[]);
    let id = vault_id(&h, &root.join("old"));
    crate::daemon::until(
        "the ledger rekeyed",
        || read(&h, LEDGER)[KEY]["vault_id"] == id.as_str(),
        || d.stderr(),
    );
}

#[test]
fn the_daemon_rekeys_once_the_import_lock_is_free() {
    let (h, _p, root) = followed(&["one"]);
    h.person(&["memory", "unfollow"]);
    as_older(&h);
    let held = Lock::acquire(&h.home.path().join("data/import.lock")).unwrap();
    let d = crate::daemon::Daemon::start_with(&h, &[]);
    crate::daemon::until(
        "the first pass",
        || d.stderr().contains("pass 1: "),
        || d.stderr(),
    );
    assert_eq!(read(&h, LEDGER)[KEY]["vault_id"], Value::Null);
    drop(held);
    let id = vault_id(&h, &root.join("old"));
    crate::daemon::until(
        "the ledger rekeyed",
        || read(&h, LEDGER)[KEY]["vault_id"] == id.as_str(),
        || d.stderr(),
    );
}

/// A release before this one recorded no former paths, so the old name is nothing's.
#[test]
fn a_folder_renamed_before_the_update_keeps_no_tie() {
    let (h, _p, root) = followed(&["one"]);
    as_older(&h);
    let mut ledger = read(&h, LEDGER);
    ledger[KEY]["vault"] = json!(root.join("before"));
    write(&h, LEDGER, &ledger);
    h.run(&["index"]);
    assert_eq!(read(&h, LEDGER)[KEY]["vault_id"], Value::Null);
    let said = pass(&h);
    assert!(said.contains("kept as it is: "), "{said}");
}

#[test]
fn an_import_into_a_vault_with_no_record_yet_leaves_its_copies_keyed() {
    let h = Home::new();
    h.init();
    let p = Projects::new();
    p.write("one", "one first");
    import(&h, p.path());
    let ledger = read(&h, LEDGER);
    let id = vault_id(&h, &h.vault.path().canonicalize().unwrap());
    assert_eq!(ledger[KEY]["vault_id"], id.as_str(), "{ledger}");
}

#[test]
fn clearing_review_dates_leaves_the_records_keyed() {
    let (h, _p, root) = followed(&["one"]);
    as_older(&h);
    h.run(&[
        "import",
        "clear-review-dates",
        "--imported-on",
        "2026-01-01",
        "--apply",
    ]);
    let entry = read(&h, LEDGER)[KEY].clone();
    assert_eq!(
        entry["vault_id"],
        vault_id(&h, &root.join("old")).as_str(),
        "{entry}"
    );
}

/// The ledger as an older release wrote it, with a copy no memory pass or import reads again.
fn as_older_with_a_note(h: &Home, root: &Path) {
    as_older(h);
    let mut ledger = read(h, LEDGER);
    let mut note = ledger[KEY].clone();
    note["vault"] = json!(root.to_str().unwrap());
    ledger["notes/else.md"] = note;
    write(h, LEDGER, &ledger);
}

#[test]
fn a_memory_run_rekeys_what_it_did_not_read() {
    let (h, _p, root) = followed(&["one"]);
    let old = root.join("old");
    as_older_with_a_note(&h, &old);
    h.person(&["memory", "run"]);
    let ledger = read(&h, LEDGER);
    assert_eq!(
        ledger["notes/else.md"]["vault_id"],
        vault_id(&h, &old).as_str(),
        "{ledger}"
    );
}

#[test]
fn an_import_rekeys_what_it_did_not_read() {
    let (h, p, root) = followed(&["one"]);
    let old = root.join("old");
    as_older_with_a_note(&h, &old);
    import(&h, p.path());
    let ledger = read(&h, LEDGER);
    assert_eq!(
        ledger["notes/else.md"]["vault_id"],
        vault_id(&h, &old).as_str(),
        "{ledger}"
    );
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        match entry.file_type().unwrap().is_dir() {
            true => copy_tree(&entry.path(), &to.join(entry.file_name())),
            false => drop(fs::copy(entry.path(), to.join(entry.file_name())).unwrap()),
        }
    }
}

/// A copy carries the original's `.brain`, and until its first pass has no record of its own.
#[test]
fn a_copied_vault_takes_none_of_the_originals_records() {
    let (h, p, root) = followed(&["one"]);
    let (old, twin) = (root.join("old"), root.join("twin"));
    copy_tree(&old, &twin);
    let init = |at: &Path| h.run(&["init", "--me", "riley", "--vault", at.to_str().unwrap()]);
    init(&twin);
    p.write("one", "one second");
    pass(&h);
    init(&old);
    p.write("one", "one third");
    let said = pass(&h);
    assert!(said.contains("1 updated"), "{said}");
    assert!(copied(&root, "old", "one").unwrap().contains("one third"));
}

#[test]
fn status_counts_nothing_it_cannot_tell_the_vault_of() {
    let (h, p, root) = followed(&["one"]);
    p.write("one", "one second");
    assert_eq!(h.person_json(&["status", "--json"])["behind_source"], 1);
    let id = vault_id(&h, &root.join("old"));
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, 'not json')",
            [format!("vault.{id}.was")],
        )
        .unwrap();
    let status = h.person_json(&["status", "--json"]);
    assert_eq!(status["behind_source"], Value::Null, "{status}");
    assert_eq!(status["memories_archived"], Value::Null, "{status}");
}
