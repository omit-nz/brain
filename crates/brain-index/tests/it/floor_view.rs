//! What a caller below a floor reads of an index: nothing of the folder, through every reader.

use std::fs;
use std::path::Path;

use brain_index::floors::Drift;
use brain_index::store::Store;
use brain_index::{Asker, Index, Query, Scope};
use brain_note::floor::{Caller, Floor, Tier, caller_satisfies};

use super::{Fixture, accept};

fn caller(tier: Tier, provider: &str) -> Caller {
    Caller {
        tier,
        provider: provider.into(),
        person: None,
    }
}

fn paths(idx: &Index, word: &str, scope: Scope) -> Vec<String> {
    let q = Query {
        text: word,
        limit: 20,
        kinds: None,
        scope,
        rerank: false,
        include_rooms: false,
        today: super::today(),
    };
    let mut p: Vec<String> = idx
        .search(&q, None, None)
        .unwrap()
        .hits
        .into_iter()
        .map(|h| h.path)
        .collect();
    p.sort();
    p
}

/// An open note and a retainer note that share a word, the retainers folder floored `commercial`
/// and accepted.
fn firm() -> (Fixture, Index) {
    let f = Fixture::new();
    f.put("notes/open.md", "quokka open\n");
    f.put("retainers/case.md", "quokka retainer\n");
    f.put(
        "retainers/.brain-floor.toml",
        "id = \"f1\"\nmin_tier = \"commercial\"\n",
    );
    let mut idx = f.index_with_floors();
    f.pass(&mut idx);
    accept(&idx, &f.vault(), "retainers").unwrap();
    (f, idx)
}

#[test]
fn a_consumer_view_hides_floored_notes_from_search_lookup_due_and_counts() {
    let (_f, idx) = firm();
    assert_eq!(paths(&idx, "quokka", Scope::Mine).len(), 2);
    idx.as_caller(Some(&caller(Tier::Consumer, "google")))
        .unwrap();
    assert_eq!(paths(&idx, "quokka", Scope::Mine), ["notes/open.md"]);
    assert!(idx.lookup("retainers/case.md").unwrap().is_none());
    assert_eq!(idx.note_count().unwrap(), 1);
    idx.as_caller(Some(&caller(Tier::Commercial, "anthropic")))
        .unwrap();
    assert_eq!(paths(&idx, "quokka", Scope::Mine).len(), 2);
    assert!(idx.lookup("retainers/case.md").unwrap().is_some());
    assert_eq!(idx.note_count().unwrap(), 2);
}

#[test]
fn an_unknown_caller_meets_only_the_open_floor() {
    let (_f, idx) = firm();
    idx.as_caller(None).unwrap();
    assert_eq!(paths(&idx, "quokka", Scope::Mine), ["notes/open.md"]);
}

#[test]
fn the_view_follows_the_caller_on_the_next_call() {
    let (_f, idx) = firm();
    idx.as_caller(Some(&caller(Tier::Commercial, "anthropic")))
        .unwrap();
    assert_eq!(paths(&idx, "quokka", Scope::Mine).len(), 2);
    idx.as_caller(Some(&caller(Tier::Consumer, "anthropic")))
        .unwrap();
    assert_eq!(paths(&idx, "quokka", Scope::Mine).len(), 1);
}

/// A door that has not said who asks reads as a caller brain cannot place, never as the person.
#[test]
fn a_reader_meets_only_the_open_floor_until_a_door_says_who_asks() {
    let (f, on) = firm();
    drop(on);
    let idx = Index::open(f.data.path())
        .unwrap()
        .with_floors(true)
        .unwrap();
    assert_eq!(paths(&idx, "quokka", Scope::Mine), ["notes/open.md"]);
    assert!(idx.lookup("retainers/case.md").unwrap().is_none());
    assert_eq!(idx.note_count().unwrap(), 1);
}

#[test]
fn the_owner_reads_everything_and_the_person_applied_after_a_caller_does_again() {
    let (f, on) = firm();
    drop(on);
    let idx = Index::open_as_owner(f.data.path())
        .unwrap()
        .with_floors(true)
        .unwrap();
    assert_eq!(paths(&idx, "quokka", Scope::Mine).len(), 2);
    idx.as_caller(None).unwrap();
    assert_eq!(paths(&idx, "quokka", Scope::Mine).len(), 1);
    idx.as_person();
    assert_eq!(paths(&idx, "quokka", Scope::Mine).len(), 2);
}

#[test]
fn the_person_meets_every_floor_and_a_tool_only_what_its_seat_reaches() {
    let floor = |tier| Floor {
        tier: Some(tier),
        ..Floor::open()
    };
    assert!(Asker::Person.meets(&Floor::owner_only()));
    let tool = Asker::Tool(caller(Tier::Commercial, "other"));
    assert!(tool.meets(&floor(Tier::Commercial)));
    assert!(!tool.meets(&floor(Tier::Owner)));
    assert!(Asker::Unknown.meets(&Floor::open()));
    assert!(!Asker::Unknown.meets(&floor(Tier::Consumer)));
}

#[test]
fn a_deleted_floored_note_is_not_told_to_a_consumer() {
    let f = Fixture::new();
    let told = "---\nconfirmed: 2026-11-01\nreview: 2027-01-01\n---\nthe gate code\n";
    f.put("notes/open.md", told);
    f.put("retainers/case.md", told);
    f.put(
        "retainers/.brain-floor.toml",
        "id = \"f1\"\nmin_tier = \"commercial\"\n",
    );
    let mut idx = f.index_with_floors();
    f.pass(&mut idx);
    accept(&idx, &f.vault(), "retainers").unwrap();
    for rel in ["notes/open.md", "retainers/case.md"] {
        fs::remove_file(f.vault.path().join(rel)).unwrap();
    }
    f.pass(&mut idx);
    f.pass(&mut idx);
    let told_paths = |idx: &Index| -> Vec<String> {
        let mut p: Vec<String> = idx
            .lost_told(super::now())
            .unwrap()
            .into_iter()
            .map(|l| l.path)
            .collect();
        p.sort();
        p
    };
    // The positive control: the person, and a caller that meets the floor, are told both.
    assert_eq!(told_paths(&idx), ["notes/open.md", "retainers/case.md"]);
    idx.as_caller(Some(&caller(Tier::Commercial, "anthropic")))
        .unwrap();
    assert_eq!(told_paths(&idx).len(), 2);
    idx.as_caller(Some(&caller(Tier::Consumer, "google")))
        .unwrap();
    assert_eq!(told_paths(&idx), ["notes/open.md"]);
}

#[test]
fn a_path_is_seen_by_the_floor_of_its_folder_indexed_or_not() {
    let (f, idx) = firm();
    // A file no pass has indexed yet is judged by the folders it is in.
    f.put("retainers/new.md", "not indexed\n");
    f.put("notes/new.md", "not indexed\n");
    idx.as_caller(Some(&caller(Tier::Consumer, "google")))
        .unwrap();
    assert!(idx.sees("notes/open.md"));
    assert!(idx.sees("notes/new.md"));
    assert!(!idx.sees("retainers/case.md"));
    assert!(!idx.sees("retainers/new.md"));
    assert!(idx.is_floored("retainers/new.md"));
    assert!(!idx.is_floored("notes/new.md"));
    idx.as_person();
    assert!(idx.sees("retainers/case.md"));
    // Floored for everyone, seen by none of those below it.
    assert!(idx.is_floored("retainers"));
}

#[test]
fn a_path_whose_note_is_stamped_above_the_caller_is_not_seen() {
    let (f, idx) = firm();
    let record = f.record_of("notes/open.md").unwrap();
    f.store()
        .execute(
            "INSERT INTO stamps(key, kind, tier) VALUES (?1, 'note', 'commercial')",
            [&record],
        )
        .unwrap();
    idx.as_caller(Some(&caller(Tier::Consumer, "google")))
        .unwrap();
    assert!(!idx.sees("notes/open.md"));
    idx.as_caller(Some(&caller(Tier::Commercial, "anthropic")))
        .unwrap();
    assert!(idx.sees("notes/open.md"));
}

#[test]
fn an_index_that_cannot_say_who_holds_a_path_does_not_see_it() {
    let (f, idx) = firm();
    idx.as_person();
    assert!(idx.sees("notes/open.md"));
    rusqlite::Connection::open(f.data.path().join(brain_index::files::CACHE))
        .unwrap()
        .execute_batch("DROP TABLE notes")
        .unwrap();
    assert!(!idx.sees("notes/open.md"));
}

#[test]
fn a_folder_outside_the_vault_takes_no_id_another_folder_holds_at_another_floor() {
    let (_f, idx) = firm();
    let outside = tempfile::tempdir().unwrap();
    let shown = |tier| Floor {
        tier: Some(tier),
        providers: None,
        people: None,
        id: Some("f1".into()),
    };
    let refused = idx.accept_outside_floor(outside.path(), &shown(Tier::Consumer));
    assert!(refused.unwrap_err().to_string().contains("holds the id of"));
    idx.accept_outside_floor(outside.path(), &shown(Tier::Commercial))
        .unwrap();
}

#[test]
fn a_folder_spelled_another_way_is_still_floored() {
    let f = Fixture::new();
    f.put("notes/open.md", "quokka open\n");
    f.put("Retainers/Caf\u{e9} 50%/case.md", "quokka retainer\n");
    f.put(
        "Retainers/.brain-floor.toml",
        "id = \"f1\"\nmin_tier = \"commercial\"\n",
    );
    let mut idx = f.index_with_floors();
    f.pass(&mut idx);
    accept(&idx, &f.vault(), "Retainers").unwrap();
    idx.as_caller(Some(&caller(Tier::Consumer, "google")))
        .unwrap();
    assert_eq!(paths(&idx, "quokka", Scope::Mine), ["notes/open.md"]);
}

#[test]
fn a_floor_at_the_vault_root_hides_every_note() {
    let f = Fixture::new();
    f.put("notes/open.md", "quokka open\n");
    f.put(".brain-floor.toml", "id = \"r1\"\nmin_tier = \"owner\"\n");
    let mut idx = f.index_with_floors();
    f.pass(&mut idx);
    accept(&idx, &f.vault(), "").unwrap();
    idx.as_caller(Some(&caller(Tier::Commercial, "anthropic")))
        .unwrap();
    assert!(paths(&idx, "quokka", Scope::Mine).is_empty());
    assert_eq!(idx.note_count().unwrap(), 0);
}

#[test]
fn a_floored_note_is_never_shared() {
    let (f, idx) = firm();
    f.share_all();
    idx.as_caller(Some(&caller(Tier::Owner, "anthropic")))
        .unwrap();
    assert_eq!(paths(&idx, "quokka", Scope::SharedOnly), ["notes/open.md"]);
    assert_eq!(idx.shared_count("").unwrap(), 1);
}

#[test]
fn a_note_stamped_above_the_caller_is_hidden_by_record_or_by_path() {
    let (f, idx) = firm();
    f.put("notes/derived.md", "quokka derived\n");
    let mut idx = idx;
    f.pass(&mut idx);
    let record = f.record_of("notes/derived.md").unwrap();
    f.store()
        .execute(
            "INSERT INTO stamps(key, kind, tier) VALUES (?1, 'note', 'commercial'),
                    ('notes/open.md', 'path', 'commercial')",
            [&record],
        )
        .unwrap();
    idx.as_caller(Some(&caller(Tier::Consumer, "google")))
        .unwrap();
    assert!(paths(&idx, "quokka", Scope::Mine).is_empty());
    idx.as_caller(Some(&caller(Tier::Commercial, "anthropic")))
        .unwrap();
    assert_eq!(paths(&idx, "quokka", Scope::Mine).len(), 3);
}

#[test]
fn a_stamp_spelled_another_way_still_hides_its_note() {
    let f = Fixture::new();
    f.put("Notes/Upper.md", "quokka upper\n");
    f.put("notes/lower.md", "quokka lower\n");
    f.put("notes/caf\u{e9}.md", "quokka composed\n");
    f.put("notes/slashed.md", "quokka slashed\n");
    let mut idx = f.index_with_floors();
    f.pass(&mut idx);
    f.store()
        .execute(
            "INSERT INTO stamps(key, kind, tier) VALUES
                 ('notes/upper.md', 'path', 'commercial'),
                 ('NOTES/Lower.md', 'path', 'commercial'),
                 ('notes/cafe\u{301}.md', 'path', 'commercial'),
                 ('notes\\slashed.md', 'path', 'commercial')",
            [],
        )
        .unwrap();
    idx.as_caller(Some(&caller(Tier::Consumer, "google")))
        .unwrap();
    assert_eq!(paths(&idx, "quokka", Scope::Mine), [""; 0]);
    idx.as_caller(Some(&caller(Tier::Commercial, "anthropic")))
        .unwrap();
    assert_eq!(paths(&idx, "quokka", Scope::Mine).len(), 4);
}

/// `odd\\..` is one folder name on unix that the normaliser reads as `odd/..`, so a note in it has
/// no normal form.
#[cfg(unix)]
#[test]
fn a_note_and_a_stamp_with_no_normal_form_are_hidden_only_once_something_is() {
    let f = Fixture::new();
    f.put("notes/open.md", "quokka open\n");
    f.put("odd\\../case.md", "quokka odd\n");
    let mut idx = f.index_with_floors();
    f.pass(&mut idx);
    let consumer = caller(Tier::Consumer, "google");
    idx.as_caller(Some(&consumer)).unwrap();
    assert_eq!(paths(&idx, "quokka", Scope::Mine).len(), 2);
    f.store()
        .execute(
            "INSERT INTO stamps(key, kind, tier) VALUES ('odd\\../case.md', 'path', 'commercial')",
            [],
        )
        .unwrap();
    idx.as_caller(Some(&consumer)).unwrap();
    assert_eq!(paths(&idx, "quokka", Scope::Mine), ["notes/open.md"]);
}

/// The index still holds the note, and the walk for floor files does not follow a link.
#[cfg(unix)]
#[test]
fn an_unaccepted_folder_that_leaves_the_walk_is_owner_only_until_the_pass() {
    let f = Fixture::new();
    f.put("notes/open.md", "quokka open\n");
    f.put("suppliers/price.md", "quokka price\n");
    f.put("suppliers/.brain-floor.toml", "min_tier = \"owner\"\n");
    let mut idx = f.index_with_floors();
    f.pass(&mut idx);
    let held = f.vault.path().join(".held");
    fs::rename(f.vault.path().join("suppliers"), &held).unwrap();
    std::os::unix::fs::symlink(&held, f.vault.path().join("suppliers")).unwrap();
    idx.as_caller(Some(&caller(Tier::Consumer, "google")))
        .unwrap();
    assert_eq!(paths(&idx, "quokka", Scope::Mine), ["notes/open.md"]);
}

/// What `work` answers while `folder` of the vault has `mode`, which is put back before the
/// answer is judged.
#[cfg(unix)]
fn locked<T>(f: &Fixture, folder: &str, mode: u32, work: impl FnOnce() -> T) -> T {
    use std::os::unix::fs::PermissionsExt;
    let at = f.vault.path().join(folder);
    let set = |mode| fs::set_permissions(&at, fs::Permissions::from_mode(mode)).unwrap();
    set(mode);
    let answer = work();
    set(0o755);
    answer
}

#[cfg(unix)]
#[test]
fn a_folder_brain_cannot_read_is_owner_only_and_a_pass_forgets_nothing() {
    for (folder, mode) in [
        ("a", 0o000),
        ("a", 0o111),
        ("a", 0o444),
        ("a/suppliers", 0o000),
        ("a/suppliers", 0o444),
    ] {
        let f = Fixture::new();
        f.put("notes/open.md", "quokka open\n");
        f.put("a/suppliers/price.md", "quokka price\n");
        f.put("a/suppliers/.brain-floor.toml", "min_tier = \"owner\"\n");
        let mut idx = f.index_with_floors();
        f.pass(&mut idx);
        let (shown, rows) = locked(&f, folder, mode, || {
            f.pass(&mut idx);
            idx.as_caller(Some(&caller(Tier::Consumer, "google")))
                .unwrap();
            let rows: i64 = f
                .store()
                .query_row(
                    "SELECT count(*) FROM floor_seen WHERE folder = 'a/suppliers'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            (paths(&idx, "quokka", Scope::Mine), rows)
        });
        assert_eq!(shown, ["notes/open.md"], "{folder} {mode:o}");
        assert_eq!(rows, 1, "{folder} {mode:o}");
    }
}

/// No row says enough here: the pass saw a looser file than the one there now, or none at all.
#[cfg(unix)]
#[test]
fn an_unread_folder_is_owner_only_whatever_a_pass_saw_in_it() {
    let f = Fixture::new();
    f.put("notes/open.md", "quokka open\n");
    f.put("a/suppliers/price.md", "quokka price\n");
    f.put("b/retainers/case.md", "quokka retainer\n");
    let file = "b/retainers/.brain-floor.toml";
    f.put(file, "id = \"f1\"\nmin_tier = \"commercial\"\n");
    let mut idx = f.index_with_floors();
    f.pass(&mut idx);
    accept(&idx, &f.vault(), "b/retainers").unwrap();
    f.put(file, "id = \"f1\"\nmin_tier = \"owner\"\n");
    f.put("a/suppliers/.brain-floor.toml", "min_tier = \"owner\"\n");
    let commercial = caller(Tier::Commercial, "anthropic");
    for (folder, hidden) in [("b", "b/retainers/case.md"), ("a", "a/suppliers/price.md")] {
        let shown = locked(&f, folder, 0o111, || {
            idx.as_caller(Some(&commercial)).unwrap();
            paths(&idx, "quokka", Scope::Mine)
        });
        assert!(!shown.iter().any(|p| p == hidden), "{folder}: {shown:?}");
    }
}

#[test]
fn a_folder_that_is_not_there_is_not_one_brain_cannot_read() {
    let f = Fixture::new();
    f.put("notes/open.md", "quokka open\n");
    let mut idx = f.index_with_floors();
    f.pass(&mut idx);
    let away = f.data.path().join("away");
    fs::rename(f.vault.path(), &away).unwrap();
    let floors = idx.floors_in_force();
    fs::rename(&away, f.vault.path()).unwrap();
    assert!(floors.unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn drift_names_a_place_brain_cannot_read_as_unreadable() {
    let f = Fixture::new();
    f.put("a/suppliers/price.md", "quokka price\n");
    f.put(
        "a/suppliers/.brain-floor.toml",
        "id = \"f1\"\nmin_tier = \"owner\"\n",
    );
    f.put("b/open.md", "quokka open\n");
    let mut idx = f.index_with_floors();
    f.pass(&mut idx);
    accept(&idx, &f.vault(), "a/suppliers").unwrap();
    assert_eq!(idx.floor_drift().unwrap(), []);
    let unread = |folder: &str| (folder.to_string(), Drift::Unreadable);
    for (folder, mode, want) in [
        // Nothing is recorded there.
        ("b", 0o000, vec![unread("b")]),
        ("a/suppliers", 0o000, vec![unread("a/suppliers")]),
        ("a/suppliers", 0o111, vec![unread("a/suppliers")]),
        // What is recorded under it has not gone.
        ("a", 0o000, vec![unread("a"), unread("a/suppliers")]),
    ] {
        let drift = locked(&f, folder, mode, || idx.floor_drift().unwrap());
        assert_eq!(drift, want, "{folder} {mode:o}");
    }
}

/// Whether a source file's string literals hold SQL that names the `notes` table: `names_notes_table`
/// over each literal that also holds a SQL statement word, so prose and comments do not count.
fn reads_notes_table(source: &str) -> bool {
    source
        .split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_lowercase)
        .filter(|lit| {
            ["select", "insert", "update", "delete"]
                .iter()
                .any(|w| lit.contains(w))
        })
        .any(|lit| names_notes_table(&lit))
}

/// Whether `text` names the `notes` table after one of `verbs`, whatever the case and spacing:
/// `FROM\n  notes`, `join main.notes`, `INTO notes(`. A longer name (`notes_fts`) is another table.
fn names_notes_table(text: &str) -> bool {
    let flat = text
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if flat.contains("main.notes") {
        return true;
    }
    ["from notes", "join notes", "into notes", "update notes"]
        .iter()
        .any(|verb| {
            flat.match_indices(verb).any(|(at, _)| {
                !flat[at + verb.len()..]
                    .starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == '.')
            })
        })
}

/// The named files that read or write the `notes` table directly: the pass that writes it, the
/// embedder that fills vectors for its rows, the upgrade that rebuilds it, the store's own
/// connection, the view that filters it and the search that builds its full-text index. Any other
/// source file in a crate that names the table is a reader that would skip the caller's floors.
/// It reads the spellings of the table name in string literals that hold SQL; a query built from
/// pieces is not caught.
#[test]
fn no_source_file_names_the_notes_table_outside_the_files_that_own_it() {
    const OWNERS: &[&str] = &[
        "brain-index/src/reindex.rs",
        "brain-index/src/embed.rs",
        "brain-index/src/upgrade.rs",
        "brain-index/src/store.rs",
        "brain-index/src/caller_view.rs",
        "brain-index/src/search.rs",
    ];
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut stray = Vec::new();
    for entry in fs::read_dir(&crates).unwrap().flatten() {
        let mut stack = vec![entry.path().join("src")];
        while let Some(dir) = stack.pop() {
            let Ok(read) = fs::read_dir(&dir) else {
                continue;
            };
            for e in read.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    let rel = p
                        .strip_prefix(&crates)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    let text = fs::read_to_string(&p).unwrap();
                    if !OWNERS.contains(&rel.as_str()) && reads_notes_table(&text) {
                        stray.push(rel);
                    }
                }
            }
        }
    }
    assert!(
        stray.is_empty(),
        "the notes table is named outside the files that own it: {stray:?}"
    );
}

#[test]
fn the_notes_table_finder_reads_every_spelling_and_not_another_table() {
    assert!(names_notes_table("SELECT 1 FROM\n    notes WHERE x"));
    assert!(names_notes_table("select * from main.notes"));
    assert!(names_notes_table("INSERT INTO notes(id) VALUES (1)"));
    assert!(names_notes_table("UPDATE   Notes SET x = 1"));
    assert!(names_notes_table("join notes;"));
    assert!(!names_notes_table("FROM notes_fts WHERE x"));
    assert!(!names_notes_table("FROM store.notes s"));
    assert!(!names_notes_table("FROM visible_notes n"));
}

fn vault_of_two(f: &Fixture) {
    f.put("notes/open.md", "quokka open\n");
    f.put("retainers/case.md", "quokka retainer\n");
}

/// Every hit, as everything a reader is shown of it that a pass does not make up.
fn shown(idx: &Index, scope: Scope) -> Vec<String> {
    let q = Query {
        text: "quokka",
        limit: 20,
        kinds: None,
        scope,
        rerank: false,
        include_rooms: false,
        today: super::today(),
    };
    idx.search(&q, None, None)
        .unwrap()
        .hits
        .into_iter()
        .map(|h| {
            format!(
                "{} {} {:?} {} {} {}",
                h.path, h.title, h.kind, h.score, h.snippet, h.body
            )
        })
        .collect()
}

#[test]
fn with_the_gate_off_a_floor_file_changes_nothing_any_caller_reads() {
    let plain = Fixture::new();
    vault_of_two(&plain);
    let mut base = plain.index();
    plain.pass(&mut base);

    let with = Fixture::new();
    vault_of_two(&with);
    with.put(
        "retainers/.brain-floor.toml",
        "id = \"f1\"\nmin_tier = \"owner\"\n",
    );
    with.put(".brain-floor.toml", "min_tier = \"owner\"\n");
    let mut idx = with.index();
    with.pass(&mut idx);
    with.store()
        .execute(
            "INSERT INTO stamps(key, kind, tier) VALUES ('notes/open.md', 'path', 'owner')",
            [],
        )
        .unwrap();

    let unknown = None;
    let consumer = caller(Tier::Consumer, "google");
    let commercial = caller(Tier::Commercial, "anthropic");
    for who in [unknown, Some(&consumer), Some(&commercial)] {
        idx.as_caller(who).unwrap();
        base.as_caller(who).unwrap();
        for scope in [Scope::Mine, Scope::SharedOnly] {
            assert_eq!(shown(&idx, scope), shown(&base, scope), "{who:?}");
        }
        assert_eq!(shown(&idx, Scope::Mine).len(), 2, "{who:?}");
        assert_eq!(idx.note_count().unwrap(), 2, "{who:?}");
    }
    assert!(idx.floors_in_force().unwrap().is_empty());
    let seen: i64 = with
        .store()
        .query_row("SELECT count(*) FROM floor_seen", [], |r| r.get(0))
        .unwrap();
    assert_eq!(seen, 0);
}

#[test]
fn with_the_gate_off_floors_an_earlier_build_recorded_hide_nothing() {
    let (f, on) = firm();
    drop(on);
    let idx = f.index();
    assert!(idx.floors_in_force().unwrap().is_empty());
    for who in [None, Some(&caller(Tier::Consumer, "google"))] {
        idx.as_caller(who).unwrap();
        assert_eq!(paths(&idx, "quokka", Scope::Mine).len(), 2, "{who:?}");
    }
}

#[test]
fn a_floor_file_written_after_the_pass_hides_its_folder_from_a_consumer_at_once() {
    let f = Fixture::new();
    f.put("notes/open.md", "quokka open\n");
    f.put("retainers/case.md", "quokka retainer\n");
    let mut idx = f.index_with_floors();
    f.pass(&mut idx);
    f.put("retainers/.brain-floor.toml", "min_tier = \"consumer\"\n");
    idx.as_caller(Some(&caller(Tier::Consumer, "google")))
        .unwrap();
    assert_eq!(paths(&idx, "quokka", Scope::Mine), ["notes/open.md"]);
    idx.as_caller(Some(&caller(Tier::Owner, "anthropic")))
        .unwrap();
    assert_eq!(paths(&idx, "quokka", Scope::Mine).len(), 2);
}

#[test]
fn the_floor_of_a_path_is_the_strictest_of_its_folders() {
    let (f, mut idx) = firm();
    f.put("retainers/vip/x.md", "quokka vip\n");
    f.put(
        "retainers/vip/.brain-floor.toml",
        "id = \"f2\"\nmin_tier = \"owner\"\n",
    );
    f.pass(&mut idx);
    accept(&idx, &f.vault(), "retainers/vip").unwrap();
    assert_eq!(idx.floor_of("notes/open.md").unwrap().tier, None);
    assert_eq!(
        idx.floor_of("retainers/case.md").unwrap().tier,
        Some(Tier::Commercial)
    );
    assert_eq!(
        idx.floor_of("retainers/vip/x.md").unwrap().tier,
        Some(Tier::Owner)
    );
    // A path no normal form can be made of is under the strictest floor.
    assert_eq!(idx.floor_of("../x.md").unwrap(), Floor::owner_only());
}

#[test]
fn a_skipped_file_under_a_floor_is_not_named_or_counted_to_a_caller_below_it() {
    let (f, idx) = firm();
    let c = f.sql();
    for path in ["notes/bad.md", "retainers/bad.md"] {
        c.execute(
            "INSERT INTO skipped(path, why) VALUES (?1, 'not utf-8')",
            [path],
        )
        .unwrap();
    }
    let skipped = |idx: &Index| idx.stats().unwrap().skipped["not utf-8"];
    idx.as_caller(Some(&caller(Tier::Consumer, "google")))
        .unwrap();
    assert_eq!(skipped(&idx), 1);
    idx.as_caller(Some(&caller(Tier::Commercial, "google")))
        .unwrap();
    assert_eq!(skipped(&idx), 2);
    idx.as_person();
    assert_eq!(skipped(&idx), 2);
}

/// A folder outside the vault whose floor the person accepted for `local` and `riley` alone.
fn listed() -> (Fixture, Index, tempfile::TempDir) {
    let (f, idx) = firm();
    let outside = tempfile::tempdir().unwrap();
    let floor = Floor {
        tier: Some(Tier::Commercial),
        providers: Some(vec!["local".into()]),
        people: Some(vec!["riley".into()]),
        id: Some("m1".into()),
    };
    idx.accept_outside_floor(outside.path(), &floor).unwrap();
    (f, idx, outside)
}

#[test]
fn an_outside_floor_file_that_changed_or_broke_keeps_the_lists_accepted_for_it() {
    let (f, _idx, outside) = listed();
    let store = Store::open(f.data.path()).unwrap();
    let asks = |provider: &str, person: &str| Caller {
        person: Some(person.into()),
        ..caller(Tier::Owner, provider)
    };
    for (text, how) in [
        ("id = \"m1\"\nmin_tier = \"consumer\"\n", Drift::Changed),
        ("min_tier = [\n", Drift::Unreadable),
    ] {
        fs::write(outside.path().join(".brain-floor.toml"), text).unwrap();
        let (floor, drift) = store.outside_floor(outside.path()).unwrap();
        assert_eq!(drift, Some(how));
        assert!(caller_satisfies(&floor, Some(&asks("local", "riley"))));
        assert!(!caller_satisfies(&floor, Some(&asks("google", "riley"))));
        assert!(!caller_satisfies(&floor, Some(&asks("local", "dana"))));
    }
}

/// What stands where the folder was is a file, so whether a floor file is there cannot be told.
#[cfg(unix)]
#[test]
fn an_outside_floor_file_brain_cannot_look_for_is_unreadable_and_not_missing() {
    let (f, _idx, outside) = listed();
    let store = Store::open(f.data.path()).unwrap();
    let unknown = outside.path().join("memory");
    fs::write(&unknown, "not a folder\n").unwrap();
    let (floor, drift) = store.outside_floor(&unknown).unwrap();
    assert_eq!(drift, Some(Drift::Unreadable));
    assert_eq!(floor.tier, Some(Tier::Owner));
    // One that is not there at all is still a folder with no floor.
    let (floor, drift) = store.outside_floor(&outside.path().join("none")).unwrap();
    assert!(floor.is_open() && drift.is_none());
}

#[test]
fn with_the_gate_off_accepting_an_outside_floor_records_nothing() {
    let f = Fixture::new();
    let mut idx = f.index();
    f.pass(&mut idx);
    let outside = tempfile::tempdir().unwrap();
    let floor = Floor {
        id: Some("m1".into()),
        ..Floor::owner_only()
    };
    idx.accept_outside_floor(outside.path(), &floor).unwrap();
    let kept = Store::open(f.data.path())
        .unwrap()
        .accepted_outside_floor(outside.path())
        .unwrap();
    assert_eq!(kept, None);
}

#[test]
fn a_reader_whose_floors_are_switched_off_hides_nothing_more() {
    let (f, on) = firm();
    drop(on);
    let idx = Index::open(f.data.path())
        .unwrap()
        .with_floors(true)
        .unwrap();
    assert!(!idx.sees("retainers/case.md"));
    let idx = idx.with_floors(false).unwrap();
    assert!(idx.sees("retainers/case.md"));
}

#[test]
fn a_stamped_note_is_not_seen_by_another_spelling_of_its_path() {
    let (f, mut idx) = firm();
    f.put("notes/Caf\u{e9}.md", "quokka derived\n");
    f.pass(&mut idx);
    let record = f.record_of("notes/Caf\u{e9}.md").unwrap();
    f.store()
        .execute(
            "INSERT INTO stamps(key, kind, tier) VALUES (?1, 'note', 'commercial')",
            [&record],
        )
        .unwrap();
    idx.as_caller(Some(&caller(Tier::Consumer, "google")))
        .unwrap();
    for spelled in [
        "notes/Caf\u{e9}.md",
        "notes/caf\u{e9}.md",
        "notes/Cafe\u{301}.md",
        "NOTES/CAF\u{c9}.MD",
    ] {
        assert!(!idx.sees(spelled), "{spelled}");
    }
    // Its folder and the notes beside it are not the note.
    for open in ["notes/open.md", "notes", ""] {
        assert!(idx.sees(open), "{open}");
    }
    idx.as_caller(Some(&caller(Tier::Commercial, "anthropic")))
        .unwrap();
    assert!(idx.sees("notes/caf\u{e9}.md"));
}

#[test]
fn a_file_passed_over_under_a_floor_is_not_counted_or_named_to_a_caller_below_it() {
    // A copy of an AI tool's memory that holds a password is passed over and named.
    let (f, mut idx) = firm();
    let key = format!("PASSWORD={}\n", "q7".repeat(6));
    let (open, floored) = ("working-memory/desk/a.md", "working-memory/retainers/a.md");
    f.put(open, &key);
    f.put(floored, &key);
    f.put(
        "working-memory/retainers/.brain-floor.toml",
        "id = \"f2\"\nmin_tier = \"commercial\"\n",
    );
    f.pass(&mut idx);
    accept(&idx, &f.vault(), "working-memory/retainers").unwrap();
    let told = |idx: &Index| {
        let s = idx.stats().unwrap();
        (s.skipped.values().sum::<usize>(), s.withheld)
    };
    let both = vec![open.to_string(), floored.to_string()];
    assert_eq!(told(&idx), (2, both.clone()));
    idx.as_caller(Some(&caller(Tier::Consumer, "google")))
        .unwrap();
    assert_eq!(told(&idx), (1, vec![open.to_string()]));
    idx.as_caller(Some(&caller(Tier::Commercial, "anthropic")))
        .unwrap();
    assert_eq!(told(&idx), (2, both));
}

#[test]
fn a_file_passed_over_is_counted_to_no_caller_below_the_stamp_on_its_note() {
    let (f, mut idx) = firm();
    f.put("notes/derived.md", "quokka derived\n");
    f.pass(&mut idx);
    let record = f.record_of("notes/derived.md").unwrap();
    f.store()
        .execute(
            "INSERT INTO stamps(key, kind, tier) VALUES (?1, 'note', 'commercial')",
            [&record],
        )
        .unwrap();
    f.sql()
        .execute(
            "INSERT INTO skipped(path, why) VALUES ('notes/derived.md', 'embedding failed: x'),
                    ('notes/open.md', 'embedding failed: x')",
            [],
        )
        .unwrap();
    let count = || idx.stats().unwrap().skipped["embedding failed"];
    assert_eq!(count(), 2);
    idx.as_caller(Some(&caller(Tier::Consumer, "google")))
        .unwrap();
    assert_eq!(count(), 1);
    idx.as_caller(Some(&caller(Tier::Commercial, "anthropic")))
        .unwrap();
    assert_eq!(count(), 2);
}
