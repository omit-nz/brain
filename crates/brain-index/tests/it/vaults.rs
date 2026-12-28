//! Telling a vault moved from a vault copied.

use std::fs;
use std::time::{Duration, Instant};

use brain_index::HashEmbedder;
use brain_index::store::{Door, MOVED, Store};
use brain_index::vaults::{Doubt, Doubted, Recognised, Row, recognise};
use brain_note::mark::Mark;
use brain_platform::fs::dir_id;
use rusqlite::Connection;
use uuid::Uuid;

use crate::Fixture;

const ID: &str = "018f0000-0000-7000-8000-000000000001";
const OTHER: &str = "018f0000-0000-7000-8000-000000000002";

fn mark(id: &str) -> Mark {
    Mark {
        id: Uuid::parse_str(id).unwrap(),
        made: true,
    }
}

fn row(path: &str, identity: Option<&str>, on_disk: Option<Option<&str>>) -> Row {
    Row {
        id: ID.into(),
        path: path.into(),
        identity: identity.map(Into::into),
        path_is_dir: on_disk.is_some(),
        path_identity: on_disk.flatten().map(Into::into),
    }
}

fn of(root_identity: Option<&str>, mark: Option<&Mark>, rows: &[Row]) -> Recognised {
    recognise("/new", root_identity, mark, rows, &|_| 0.0)
}

fn known() -> Recognised {
    Recognised::Known(ID.into())
}

fn rebind() -> Recognised {
    Recognised::Rebind(ID.into())
}

fn two_folders() -> Recognised {
    Recognised::Ask(Doubt::TwoFolders {
        recorded: "/old".into(),
    })
}

#[test]
fn a_known_path_is_known() {
    let rows = [row("/new", None, Some(None))];
    assert_eq!(of(None, None, &rows), known());
}

#[test]
fn a_mark_naming_another_vault_at_a_known_path_is_known() {
    let rows = [row("/new", None, Some(None))];
    assert_eq!(of(None, Some(&mark(OTHER)), &rows), known());
}

#[test]
fn a_mark_naming_no_row_and_a_row_at_the_path_is_known() {
    let rows = [row("/new", Some("a"), Some(Some("a")))];
    assert_eq!(of(Some("a"), Some(&mark(OTHER)), &rows), known());
}

#[test]
fn a_moved_folder_is_rebound_by_its_mark() {
    let rows = [row("/old", Some("a"), None)];
    assert_eq!(of(Some("b"), Some(&mark(ID)), &rows), rebind());
}

#[test]
fn the_folder_with_the_recorded_identity_is_the_vault() {
    let rows = [row("/old", Some("a"), Some(Some("b")))];
    assert_eq!(of(Some("a"), Some(&mark(ID)), &rows), rebind());
}

#[test]
fn a_known_root_and_an_unknown_recorded_identity_asks() {
    let rows = [row("/old", None, Some(Some("b")))];
    assert_eq!(of(Some("a"), Some(&mark(ID)), &rows), two_folders());
}

#[test]
fn a_copy_is_new_when_the_original_has_the_identity() {
    let rows = [row("/old", Some("a"), Some(Some("a")))];
    assert_eq!(
        of(Some("b"), Some(&mark(ID)), &rows),
        Recognised::New { id: None }
    );
}

#[test]
fn a_copied_vault_is_asked_about() {
    let rows = [row("/old", Some("a"), Some(Some("c")))];
    assert_eq!(of(Some("b"), Some(&mark(ID)), &rows), two_folders());
}

#[test]
fn an_unknown_identity_asks_rather_than_guesses() {
    for (root, recorded, there) in [
        (None, None, None),
        (None, Some("a"), Some("a")),
        (Some("b"), Some("a"), None),
    ] {
        let rows = [row("/old", recorded, Some(there))];
        assert_eq!(
            of(root, Some(&mark(ID)), &rows),
            two_folders(),
            "{root:?} {recorded:?} {there:?}"
        );
    }
}

#[test]
fn a_mark_with_no_row_keeps_its_id() {
    let rows = [row("/old", None, None)];
    assert_eq!(
        recognise("/new", None, Some(&mark(OTHER)), &rows, &|_| 1.0),
        Recognised::New {
            id: Some(mark(OTHER).id)
        }
    );
}

#[test]
fn half_the_recorded_hashes_is_asked_about_never_taken() {
    let gone = [row("/old", None, None)];
    assert_eq!(
        recognise("/new", None, None, &gone, &|_| 0.5),
        Recognised::Ask(Doubt::Overlap {
            vault: ID.into(),
            path: "/old".into()
        })
    );
    assert_eq!(
        recognise("/new", None, None, &gone, &|_| 0.49),
        Recognised::New { id: None }
    );
    // A recorded folder that is still there has not moved.
    let there = [row("/old", None, Some(None))];
    assert_eq!(
        recognise("/new", None, None, &there, &|_| 1.0),
        Recognised::New { id: None }
    );
}

#[test]
fn no_mark_and_no_overlap_is_new() {
    assert_eq!(of(None, None, &[]), Recognised::New { id: None });
}

// Through the store and a pass.

/// A vault in a folder of its own inside the fixture's, so the folder can be renamed.
struct Moved {
    f: Fixture,
}

impl Moved {
    fn new(notes: usize) -> Moved {
        let f = Fixture::new();
        fs::create_dir(f.vault.path().join("old")).unwrap();
        let m = Moved { f };
        for n in 0..notes {
            fs::write(m.at("old").join(format!("n{n}.md")), format!("note {n}\n")).unwrap();
        }
        m.pass("old");
        m.f.index()
            .embed_pending(&HashEmbedder::new(8), 100, crate::today())
            .unwrap();
        m
    }

    fn at(&self, name: &str) -> std::path::PathBuf {
        self.f.vault.path().canonicalize().unwrap().join(name)
    }

    fn try_pass(&self, name: &str) -> anyhow::Result<()> {
        let vault = brain_note::Vault::open(&self.at(name))?;
        self.f.index().reindex(&vault, crate::now())?;
        Ok(())
    }

    fn pass(&self, name: &str) {
        self.try_pass(name).unwrap();
    }

    fn rename(&self, from: &str, to: &str) {
        fs::rename(self.at(from), self.at(to)).unwrap();
    }

    /// A copy of the folder, files and mark.
    fn copy(&self, from: &str, to: &str) {
        fs::create_dir(self.at(to)).unwrap();
        for e in fs::read_dir(self.at(from)).unwrap() {
            let e = e.unwrap();
            fs::copy(e.path(), self.at(to).join(e.file_name())).unwrap();
        }
    }

    fn rows(&self, sql: &str) -> Vec<String> {
        let c = Connection::open(self.f.store_db()).unwrap();
        let mut st = c.prepare(sql).unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn vaults(&self) -> Vec<String> {
        self.rows("SELECT id || ' ' || path || ' ' || ifnull(fs_identity, '') FROM vaults")
    }

    /// Everything a rebind must leave as it was.
    fn kept(&self) -> (Vec<String>, Vec<String>, usize) {
        let stats = self.f.index().stats().unwrap();
        (
            self.rows("SELECT id || ' ' || path FROM notes ORDER BY path"),
            self.rows("SELECT note || ' ' || what FROM history ORDER BY id"),
            stats.pending,
        )
    }

    fn mtimes(&self) -> Vec<String> {
        self.rows("SELECT CAST(mtime_ns AS TEXT) FROM notes WHERE here = 1 ORDER BY path")
    }

    fn id(&self) -> String {
        self.rows("SELECT id FROM vaults").remove(0)
    }

    fn identity(&self, name: &str) -> String {
        dir_id(&self.at(name)).unwrap().unwrap().to_string()
    }

    fn follow_to(&self, name: &str, identity: &str) {
        Store::open(self.f.data.path())
            .unwrap()
            .follow_to(&self.id(), &self.at(name), identity)
            .unwrap();
    }
}

#[test]
fn a_renamed_vault_keeps_every_record_and_embeds_nothing() {
    let m = Moved::new(50);
    let (before, id) = (m.kept(), m.id());
    m.rename("old", "new");
    m.pass("new");
    assert_eq!(m.kept(), before);
    assert_eq!(
        m.vaults(),
        [format!(
            "{id} {} {}",
            m.at("new").display(),
            m.identity("new")
        )]
    );
}

fn rereads(identity: impl Fn(&Moved) -> String) {
    let m = Moved::new(3);
    let (before, times) = (m.kept(), m.mtimes());
    m.rename("old", "new");
    let recorded = identity(&m);
    Connection::open(m.f.store_db())
        .unwrap()
        .execute("UPDATE vaults SET fs_identity = ?1", [&recorded])
        .unwrap();
    // The mark brings the pass to the row, and the identity says the files are others.
    let store = Store::open(m.f.data.path()).unwrap();
    store.move_vault(&m.id(), &m.at("new")).unwrap();
    assert_eq!(m.mtimes(), ["-1", "-1", "-1"]);
    m.pass("new");
    assert_eq!(m.mtimes(), times);
    assert_eq!(m.kept(), before);
}

#[test]
fn a_rebind_to_another_volume_reads_each_file_once() {
    rereads(|_| "m:1:2:3:4".into());
}

#[test]
fn a_same_volume_copy_reads_each_file_once() {
    rereads(|m| {
        let other = m.at("other");
        fs::create_dir(&other).unwrap();
        dir_id(&other).unwrap().unwrap().to_string()
    });
}

#[test]
fn a_plain_rename_reads_no_file_again() {
    let m = Moved::new(3);
    let times = m.mtimes();
    m.rename("old", "new");
    Store::open(m.f.data.path())
        .unwrap()
        .move_vault(&m.id(), &m.at("new"))
        .unwrap();
    assert_eq!(m.mtimes(), times);
}

#[test]
fn a_rebound_vault_with_its_mark_removed_is_still_found() {
    let m = Moved::new(3);
    let (before, id) = (m.kept(), m.id());
    m.rename("old", "new");
    m.follow_to("new", &m.identity("new"));
    fs::remove_file(m.at("new").join(".brain")).unwrap();
    m.pass("new");
    assert_eq!((m.id(), m.vaults().len()), (id, 1));
    assert_eq!(m.kept(), before);
    assert!(m.at("new").join(".brain").is_file());
}

/// Takes `.brain` out of `folder`, as a delete of the folder does before or after its notes.
fn unmark(folder: &std::path::Path) {
    fs::remove_file(folder.join(".brain")).unwrap();
}

#[test]
fn a_running_brain_does_not_write_back_a_mark_it_found() {
    let m = Moved::new(2);
    let vault = brain_note::Vault::open(&m.at("old")).unwrap();
    // One index for the passes, as the daemon keeps.
    let mut running = m.f.index();
    running.reindex(&vault, crate::now()).unwrap();
    unmark(&vault.root);
    let pass = running.reindex(&vault, crate::now()).unwrap();
    assert!(!vault.root.join(".brain").exists());
    assert_eq!(pass.mark_problem, None);
    // The next start writes it, as it does for a folder indexed before there were marks.
    m.pass("old");
    assert!(vault.root.join(".brain").is_file());
}

#[test]
fn a_running_brain_does_not_write_back_a_mark_it_wrote() {
    let m = Moved::new(2);
    let vault = brain_note::Vault::open(&m.at("old")).unwrap();
    unmark(&vault.root);
    let mut running = m.f.index();
    running.reindex(&vault, crate::now()).unwrap();
    assert!(vault.root.join(".brain").is_file());
    unmark(&vault.root);
    running.reindex(&vault, crate::now()).unwrap();
    assert!(!vault.root.join(".brain").exists());
}

/// A pass over a mark that cannot be read says so, and once the person takes it out, as it says
/// to, the same index writes a new one.
fn takes_out_a_bad_mark(running: &mut brain_index::Index, vault: &brain_note::Vault, bad: &str) {
    fs::write(vault.root.join(".brain"), bad).unwrap();
    let said = running.reindex(vault, crate::now()).unwrap().mark_problem;
    let said = said.expect("the mark cannot be read");
    assert!(said.contains("brain cannot read .brain in"), "{said}");
    assert!(said.contains("fix it or take it out"), "{said}");
    unmark(&vault.root);
    running.reindex(vault, crate::now()).unwrap();
    assert!(vault.root.join(".brain").is_file());
}

#[test]
fn a_mark_that_cannot_be_read_is_replaced_once_taken_out() {
    let m = Moved::new(2);
    let vault = brain_note::Vault::open(&m.at("old")).unwrap();
    takes_out_a_bad_mark(&mut m.f.index(), &vault, "not a mark\n");
}

/// As a sync conflict does to a mark under a running brain.
#[test]
fn a_mark_gone_bad_after_it_was_read_is_replaced_once_taken_out() {
    let m = Moved::new(2);
    let vault = brain_note::Vault::open(&m.at("old")).unwrap();
    let mut running = m.f.index();
    running.reindex(&vault, crate::now()).unwrap();
    let conflict = "<<<<<<< here\nmade = true\n=======\nmade = false\n>>>>>>> there\n";
    takes_out_a_bad_mark(&mut running, &vault, conflict);
}

#[test]
fn a_folder_made_again_where_one_was_is_marked() {
    let m = Moved::new(2);
    let vault = brain_note::Vault::open(&m.at("old")).unwrap();
    let mut running = m.f.index();
    running.reindex(&vault, crate::now()).unwrap();
    // Made while the first is still there, so the two cannot share an identity.
    m.rename("old", "aside");
    fs::create_dir(&vault.root).unwrap();
    fs::remove_dir_all(m.at("aside")).unwrap();
    fs::write(vault.root.join("new.md"), "a new note\n").unwrap();
    running.reindex(&vault, crate::now()).unwrap();
    // Where the file system gives a folder no identity, only the next start marks it.
    let known = brain_platform::fs::dir_id(&vault.root).unwrap().is_some();
    assert_eq!(vault.root.join(".brain").is_file(), known);
}

#[test]
fn a_renamed_folder_is_marked_where_it_now_is() {
    let m = Moved::new(2);
    let old = brain_note::Vault::open(&m.at("old")).unwrap();
    let mut running = m.f.index();
    running.reindex(&old, crate::now()).unwrap();
    m.rename("old", "new");
    unmark(&m.at("new"));
    let new = brain_note::Vault::open(&m.at("new")).unwrap();
    running.reindex(&new, crate::now()).unwrap();
    assert!(new.root.join(".brain").is_file());
}

#[cfg(unix)]
#[test]
fn a_mark_that_could_not_be_written_is_tried_again() {
    use std::os::unix::fs::PermissionsExt;
    let m = Moved::new(2);
    let vault = brain_note::Vault::open(&m.at("old")).unwrap();
    unmark(&vault.root);
    let mode = |mode| fs::set_permissions(&vault.root, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o555);
    let mut running = m.f.index();
    let said = running.reindex(&vault, crate::now()).unwrap().mark_problem;
    mode(0o755);
    let said = said.expect("the write was refused");
    assert!(said.contains("could not write .brain"), "{said}");
    running.reindex(&vault, crate::now()).unwrap();
    assert!(vault.root.join(".brain").is_file());
}

/// A copy of a folder is marked anew, over the mark it came with. A delete that takes that mark
/// meanwhile is not undone.
#[test]
fn a_mark_taken_while_a_copy_is_marked_anew_stays_gone() {
    let m = Moved::new(2);
    m.copy("old", "copy");
    let gate = m.f.data.path().join("remark-gate");
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    let copy = m.at("copy");
    std::thread::scope(|s| {
        let pass = s.spawn(|| {
            let _held = brain_platform::fs::gate_this_thread("BRAIN_TEST_REMARK_GATE", &gate);
            m.try_pass("copy")
        });
        while !waiting.exists() {
            assert!(!pass.is_finished(), "the pass never came to mark the copy");
            std::thread::yield_now();
        }
        unmark(&copy);
        fs::remove_file(&waiting).unwrap();
        pass.join().unwrap().unwrap();
    });
    assert!(!copy.join(".brain").exists());
}

#[test]
fn a_copy_beside_its_original_is_a_vault_of_its_own() {
    let m = Moved::new(2);
    let id = m.id();
    m.copy("old", "copy");
    m.pass("copy");
    assert_eq!(m.vaults().len(), 2);
    let marked = brain_note::mark::read(&m.at("copy")).unwrap().unwrap();
    assert_ne!(marked.id.to_string(), id, "its mark is its own");
    assert_eq!(
        brain_note::mark::read(&m.at("old"))
            .unwrap()
            .unwrap()
            .id
            .to_string(),
        id
    );
}

#[test]
fn a_pass_that_must_ask_changes_nothing() {
    // Two folders, and neither is the one recorded.
    let m = Moved::new(4);
    m.copy("old", "copy");
    Connection::open(m.f.store_db())
        .unwrap()
        .execute("UPDATE vaults SET fs_identity = NULL", [])
        .unwrap();
    let before = (m.vaults(), m.kept(), m.f.fts("note").len());
    let said = format!("{:#}", m.try_pass("copy").unwrap_err());
    assert!(said.contains("cannot tell which folder"), "{said}");
    assert!(!said.contains('`'), "{said}");
    assert_eq!((m.vaults(), m.kept(), m.f.fts("note").len()), before);

    // The recorded folder gone, and most of its notes here with no mark.
    fs::remove_file(m.at("copy").join(".brain")).unwrap();
    fs::remove_file(m.at("copy").join("n0.md")).unwrap();
    fs::remove_dir_all(m.at("old")).unwrap();
    let failed = m.try_pass("copy").unwrap_err();
    let said = format!("{failed:#}");
    assert!(
        said.contains("holding at least half of its notes"),
        "{said}"
    );
    // No command for the person to type.
    assert!(!said.contains('`'), "{said}");
    // A typed error, so the daemon can hand the question to a session.
    assert_eq!(failed.downcast_ref::<Doubted>().unwrap().0, said);
    assert_eq!((m.vaults(), m.kept(), m.f.fts("note").len()), before);
    assert!(!m.at("copy").join(".brain").exists());
}

/// The person answers while a pass that must ask reads the folder: the pass takes the answer
/// rather than asking again.
#[test]
fn a_pass_answered_while_it_reads_the_folder_goes_through() {
    let m = Moved::new(4);
    m.copy("old", "copy");
    fs::remove_file(m.at("copy").join(".brain")).unwrap();
    fs::remove_dir_all(m.at("old")).unwrap();
    let gate = m.f.data.path().join("overlap-gate");
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    let (store, id, copy) = (m.store(), m.id(), m.at("copy"));
    let (answered, passed) = std::thread::scope(|s| {
        let pass = s.spawn(|| {
            let _held = brain_platform::fs::gate_this_thread("BRAIN_TEST_OVERLAP_GATE", &gate);
            m.try_pass("copy")
        });
        while !waiting.exists() {
            assert!(!pass.is_finished(), "the pass never read the folder");
            std::thread::yield_now();
        }
        // The pass is let go before a refused answer can panic: the scope joins it.
        let answered = store.move_vault(&id, &copy);
        fs::remove_file(&waiting).unwrap();
        (answered, pass.join().unwrap())
    });
    answered.expect("the pass holds the store's write while it reads the folder");
    passed.unwrap();
    assert_eq!(m.vaults().len(), 1);
    assert_eq!(m.at_path("copy"), Some(id));
}

/// A folder no row names and none overlaps reads its notes once in a pass, though it is looked at
/// both before the write is had and under it.
#[test]
fn a_new_folder_is_read_once_by_a_pass() {
    let m = Moved::new(2);
    fs::remove_dir_all(m.at("old")).unwrap();
    fs::create_dir(m.at("fresh")).unwrap();
    fs::write(m.at("fresh").join("other.md"), "other words\n").unwrap();
    let gate = m.f.data.path().join("overlap-gate");
    fs::write(&gate, "").unwrap();
    let waiting = gate.with_extension("waiting");
    let (passed, reads) = std::thread::scope(|s| {
        let pass = s.spawn(|| {
            let _held = brain_platform::fs::gate_this_thread("BRAIN_TEST_OVERLAP_GATE", &gate);
            m.try_pass("fresh")
        });
        let mut reads = 0;
        while !pass.is_finished() {
            if waiting.exists() {
                reads += 1;
                fs::write(&gate, "").unwrap();
                fs::remove_file(&waiting).unwrap();
            }
            std::thread::yield_now();
        }
        (pass.join().unwrap(), reads)
    });
    passed.unwrap();
    assert_eq!(reads, 1, "the folder's notes were read {reads} times");
    assert_eq!(m.vaults().len(), 2);
}

#[test]
fn a_pass_refreshes_a_stale_folder_identity() {
    let m = Moved::new(1);
    let held = m.identity("old");
    let stale = format!("{}9", held);
    Connection::open(m.f.store_db())
        .unwrap()
        .execute("UPDATE vaults SET fs_identity = ?1", [&stale])
        .unwrap();
    m.pass("old");
    assert!(m.vaults()[0].ends_with(&held), "{:?}", m.vaults());
}

#[test]
fn a_replaced_folder_at_the_same_path_takes_its_own_identity() {
    let m = Moved::new(2);
    let first = m.identity("old");
    m.copy("old", "swap");
    m.rename("old", "aside");
    m.rename("swap", "old");
    m.pass("old");
    let now = m.identity("old");
    assert_ne!(now, first);
    assert!(m.vaults()[0].ends_with(&now), "{:?}", m.vaults());
}

#[cfg(unix)]
#[test]
fn a_permission_denied_recorded_folder_asks_rather_than_rebinds() {
    use std::os::unix::fs::PermissionsExt;
    let m = Moved::new(2);
    fs::create_dir(m.at("locked")).unwrap();
    m.rename("old", "locked/old");
    m.follow_to("locked/old", &m.identity("locked/old"));
    m.copy("locked/old", "copy");
    let before = m.vaults();
    let shut =
        |mode| fs::set_permissions(m.at("locked"), fs::Permissions::from_mode(mode)).unwrap();
    shut(0o000);
    let went = m.try_pass("copy");
    shut(0o700);
    assert!(went.is_err());
    assert_eq!(m.vaults(), before);
}

/// The ledger of what was followed is keyed on where the vault was (store `vault_paths`).
#[test]
fn a_rebind_keeps_every_place_the_vault_was() {
    let m = Moved::new(1);
    let (id, old) = (m.id(), m.at("old"));
    for (from, to) in [("old", "new"), ("new", "newer")] {
        m.rename(from, to);
        m.pass(to);
    }
    let store = Store::open(m.f.data.path()).unwrap();
    let paths = [m.at("newer"), old.clone(), m.at("new")].map(|p| p.display().to_string());
    assert_eq!(store.vault_paths(&id).unwrap(), paths);
    assert_eq!(store.vault_id(&old).unwrap(), Some(id));
}

/// With a daemon running, `init` leaves the rebind to its pass, and a reader may come first.
#[test]
fn a_reader_takes_a_moved_folder_as_the_vault_and_a_copy_not() {
    let m = Moved::new(1);
    let check = |name: &str| {
        brain_index::Index::open(m.f.data.path())
            .unwrap()
            .check(&m.at(name))
    };
    m.copy("old", "copy");
    assert!(check("copy").is_err());
    m.rename("old", "new");
    check("new").unwrap();
}

// The folder's identity, before its path and its mark.

fn other(path: &str, identity: Option<&str>, on_disk: Option<Option<&str>>) -> Row {
    Row {
        id: OTHER.into(),
        ..row(path, identity, on_disk)
    }
}

#[test]
fn a_folder_another_row_records_is_that_row_whatever_holds_the_path() {
    let rows = [
        other("/new", Some("c"), Some(Some("a"))),
        row("/old", Some("a"), None),
    ];
    assert_eq!(of(Some("a"), Some(&mark(ID)), &rows), rebind());
    assert_eq!(of(Some("a"), None, &rows), rebind());
}

#[test]
fn a_moved_copy_is_its_own_row_not_the_one_its_mark_names() {
    for original in [Some(Some("a")), None] {
        let rows = [
            row("/orig", Some("a"), original),
            other("/copy", Some("b"), None),
        ];
        assert_eq!(
            of(Some("b"), Some(&mark(ID)), &rows),
            Recognised::Rebind(OTHER.into())
        );
    }
}

#[test]
fn a_folder_renamed_only_in_case_is_the_vault() {
    let rows = [row("/New", Some("a"), Some(Some("a")))];
    assert_eq!(of(Some("a"), None, &rows), rebind());
}

#[test]
fn the_row_at_the_path_wins_among_rows_that_record_the_folder() {
    let rows = [
        other("/old", Some("a"), None),
        row("/new", Some("a"), Some(Some("a"))),
    ];
    assert_eq!(of(Some("a"), None, &rows), known());
}

impl Moved {
    /// A second vault of the same store, in the folder `name`.
    fn second(&self, name: &str) -> String {
        fs::create_dir(self.at(name)).unwrap();
        fs::write(self.at(name).join("s.md"), format!("{name} words\n")).unwrap();
        self.pass(name);
        self.at_path(name).unwrap()
    }

    fn at_path(&self, name: &str) -> Option<String> {
        let store = Store::open(self.f.data.path()).unwrap();
        let at = store.vault_at(&self.at(name)).unwrap();
        at.map(|(id, _)| id.to_string())
    }

    fn store(&self) -> Store {
        Store::open(self.f.data.path()).unwrap()
    }
}

#[test]
fn a_vault_moved_onto_a_path_takes_it_from_the_vault_recorded_there() {
    let m = Moved::new(1);
    let shared = m.id();
    m.store().grant_share(&shared, "work", 0, &[]).unwrap();
    let unshared = m.second("real");
    fs::remove_dir_all(m.at("old")).unwrap();
    m.rename("real", "old");
    m.pass("old");
    assert_eq!(m.at_path("old").as_deref(), Some(&*unshared));
    assert_eq!(
        m.rows("SELECT id FROM vaults WHERE path <> ''"),
        std::slice::from_ref(&unshared)
    );
    let old = m.at("old").to_string_lossy().into_owned();
    assert_eq!(m.store().vault_paths(&shared).unwrap(), [old]);
    // Its notes found elsewhere, it is asked about by the place it was at.
    fs::create_dir(m.at("elsewhere")).unwrap();
    fs::write(m.at("elsewhere").join("n0.md"), "note 0\n").unwrap();
    let asked = m.store().recognise(&m.at("elsewhere")).unwrap();
    let Recognised::Ask(Doubt::Overlap { vault, path }) = asked else {
        panic!("{asked:?}");
    };
    assert_eq!(
        (vault, path),
        (shared, m.at("old").to_string_lossy().into_owned())
    );
}

#[test]
fn the_vault_that_left_a_path_last_is_the_one_found_there() {
    let m = Moved::new(1);
    let first = m.id();
    m.rename("old", "archive");
    m.store().move_vault(&first, &m.at("archive")).unwrap();
    let last = m.second("old");
    m.rename("old", "b-new");
    m.store().move_vault(&last, &m.at("b-new")).unwrap();
    let found = m.store().vault_id(&m.at("old")).unwrap();
    assert_eq!(found, Some(last));
}

#[test]
fn a_move_to_a_folder_that_is_gone_changes_nothing() {
    let m = Moved::new(1);
    let before = m.vaults();
    assert!(m.store().move_vault(&m.id(), &m.at("nowhere")).is_err());
    assert_eq!(m.vaults(), before);
}

#[cfg(unix)]
#[test]
fn a_pass_through_a_link_left_at_the_root_is_refused() {
    let m = Moved::new(1);
    let vault = brain_note::Vault::open(&m.at("old")).unwrap();
    let before = m.vaults();
    fs::remove_dir_all(m.at("old")).unwrap();
    fs::create_dir(m.at("elsewhere")).unwrap();
    fs::write(m.at("elsewhere").join("salary.md"), "salary\n").unwrap();
    std::os::unix::fs::symlink(m.at("elsewhere"), m.at("old")).unwrap();
    let refused = m.f.index().reindex(&vault, crate::now()).unwrap_err();
    assert!(refused.to_string().contains("is not there"), "{refused}");
    assert!(!m.at("elsewhere").join(".brain").exists());
    assert_eq!(m.vaults(), before);
}

#[test]
fn a_displaced_vault_is_asked_about_by_the_last_place_it_was() {
    let m = Moved::new(1);
    let first = m.id();
    m.rename("old", "two");
    m.store().move_vault(&first, &m.at("two")).unwrap();
    m.rename("two", "old");
    m.store().move_vault(&first, &m.at("old")).unwrap();
    m.second("real");
    fs::remove_dir_all(m.at("old")).unwrap();
    m.rename("real", "old");
    m.pass("old");
    fs::create_dir(m.at("elsewhere")).unwrap();
    fs::write(m.at("elsewhere").join("n0.md"), "note 0\n").unwrap();
    let asked = m.store().recognise(&m.at("elsewhere")).unwrap();
    let Recognised::Ask(Doubt::Overlap { vault, path }) = asked else {
        panic!("{asked:?}");
    };
    assert_eq!(
        (vault, path),
        (first, m.at("old").to_string_lossy().into_owned())
    );
}

#[test]
fn a_door_marks_the_words_it_said_so_words_raised_meanwhile_are_still_said() {
    use brain_index::store::{DOUBT, Door};
    let m = Moved::new(1);
    let store = Store::open(m.f.data.path()).unwrap();
    let idx = brain_index::Index::open(m.f.data.path()).unwrap();
    store.raise(DOUBT, "which folder?").unwrap();
    let unsaid = idx.notices(Door::Status).unwrap();
    assert_eq!(unsaid, [(DOUBT, "which folder?".to_string())]);
    // The daemon raises other words while the door is still printing the first.
    store.raise(DOUBT, "which folder, now?").unwrap();
    for (kind, text) in &unsaid {
        idx.said(kind, Door::Status, text).unwrap();
    }
    let next = idx.notices(Door::Status).unwrap();
    assert_eq!(next, [(DOUBT, "which folder, now?".to_string())]);
}

#[test]
fn a_said_mark_an_earlier_release_left_as_yes_still_counts_until_new_words() {
    use brain_index::store::{DOUBT, Door};
    let m = Moved::new(1);
    let store = Store::open(m.f.data.path()).unwrap();
    store.raise(DOUBT, "which folder?").unwrap();
    Connection::open(m.f.store_db())
        .unwrap()
        .execute(
            "INSERT INTO meta(key, value) VALUES ('notice.doubt.said.status', 'yes')",
            [],
        )
        .unwrap();
    let idx = brain_index::Index::open(m.f.data.path()).unwrap();
    assert_eq!(idx.notice(DOUBT, Door::Status).unwrap(), None);
    store.raise(DOUBT, "which folder, now?").unwrap();
    assert_eq!(
        idx.notice(DOUBT, Door::Status).unwrap().as_deref(),
        Some("which folder, now?")
    );
}

#[test]
fn a_raised_notice_is_said_once_until_its_words_change_or_it_is_withdrawn() {
    use brain_index::store::{DOUBT, Door};
    let m = Moved::new(1);
    let store = Store::open(m.f.data.path()).unwrap();
    let said = || {
        let idx = brain_index::Index::open(m.f.data.path()).unwrap();
        let unsaid = idx.notices(Door::Session).unwrap();
        for (kind, text) in &unsaid {
            idx.said(kind, Door::Session, text).unwrap();
        }
        unsaid.into_iter().map(|(_, text)| text).collect::<Vec<_>>()
    };
    store.raise(DOUBT, "which folder?").unwrap();
    assert_eq!(said(), ["which folder?"]);
    // The same pass failing again says nothing more.
    store.raise(DOUBT, "which folder?").unwrap();
    assert!(said().is_empty());
    store.raise(DOUBT, "which folder, now?").unwrap();
    assert_eq!(said(), ["which folder, now?"]);
    // A pass that went through takes back what it said.
    store.raise(DOUBT, "which folder, now?").unwrap();
    store.withdraw(DOUBT).unwrap();
    store.raise(DOUBT, "which folder, now?").unwrap();
    assert_eq!(said(), ["which folder, now?"]);
    store.withdraw(DOUBT).unwrap();
    assert!(said().is_empty());
}

/// A session start has five seconds in all, so its mark gives a held store up far sooner than a
/// writer's wait.
#[test]
fn a_session_gives_up_its_mark_without_waiting_out_a_writer() {
    let m = Moved::new(1);
    let index = m.f.index();
    let held = Connection::open(m.f.store_db()).unwrap();
    held.execute_batch("BEGIN IMMEDIATE").unwrap();
    let from = Instant::now();
    let refused = index
        .said(MOVED, Door::Session, "moved")
        .expect_err("the store is held");
    let waited = from.elapsed();
    assert_eq!(
        refused
            .downcast_ref::<rusqlite::Error>()
            .and_then(rusqlite::Error::sqlite_error_code),
        Some(rusqlite::ErrorCode::DatabaseBusy),
        "{refused}"
    );
    // Under the five seconds a wait as long as any writer's would take.
    assert!(waited < Duration::from_secs(4), "{waited:?}");
}
