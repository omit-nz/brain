//! What a caller below a floor reads of an index: nothing of the folder, through every reader.

use std::fs;
use std::path::Path;

use brain_index::{Index, Query, Scope};
use brain_note::floor::{Caller, Tier};

use super::Fixture;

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
    idx.accept_floor(&f.vault(), "retainers").unwrap();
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
    idx.accept_floor(&f.vault(), "Retainers").unwrap();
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
    idx.accept_floor(&f.vault(), "").unwrap();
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
fn no_raw_notes_read_outside_the_allow_list() {
    // Writers and the store's own connection read the table; every reader goes through
    // `visible_notes`, which is the one place the caller's floors are applied.
    const ALLOWED: &[&str] = &[
        "brain-index/src/reindex.rs",
        "brain-index/src/embed.rs",
        "brain-index/src/upgrade.rs",
        "brain-index/src/store.rs",
        "brain-index/src/caller_view.rs",
        "brain-index/src/search.rs",
    ];
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let raw = regex_lite(&[
        "main.notes",
        "FROM notes ",
        "JOIN notes ",
        "INTO notes",
        "UPDATE notes ",
    ]);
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
                    if !ALLOWED.contains(&rel.as_str()) && raw.iter().any(|w| text.contains(w)) {
                        stray.push(rel);
                    }
                }
            }
        }
    }
    assert!(
        stray.is_empty(),
        "raw reads of notes outside the allow list: {stray:?}"
    );
}

fn regex_lite(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_string()).collect()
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
