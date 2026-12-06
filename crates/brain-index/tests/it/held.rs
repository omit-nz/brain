//! What a hold keeps out of every answer before the daemon has deleted anything.

use brain_index::store::Store;
use brain_index::whatsapp::{Delete, HeldBy};
use brain_index::{Index, Query, Scope};

use super::{Fixture, now, today};

const SAVE: &str = "0-inbox";

fn found(idx: &Index, text: &str, scope: Scope) -> Vec<String> {
    let query = Query {
        text,
        limit: 20,
        kinds: None,
        scope,
        rerank: false,
        today: today(),
    };
    let mut paths: Vec<String> = idx
        .search(&query, None)
        .unwrap()
        .hits
        .into_iter()
        .map(|hit| hit.path)
        .collect();
    paths.sort();
    paths
}

/// An indexed vault where every note says "quokka", and the store has a chat whose folder is
/// named `dir`.
fn chat_notes(notes: &[&str], dir: &str) -> (Fixture, Index) {
    let f = Fixture::new();
    for path in notes {
        f.put(path, "quokka\n");
    }
    let mut idx = f.index();
    f.pass(&mut idx);
    f.share_all();
    f.store()
        .execute(
            "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
             SELECT 1, id, X'0A', 'A', 0 FROM vaults",
            [],
        )
        .unwrap();
    f.store()
        .execute(
            "INSERT INTO wa_folders(vault, dir, jid_hash) SELECT id, ?1, X'0A' FROM vaults",
            [dir],
        )
        .unwrap();
    (f, idx)
}

fn hold(f: &Fixture) {
    f.store()
        .execute(
            "INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'0A', 'person')",
            [],
        )
        .unwrap();
}

#[test]
fn a_held_chats_recorded_day_leaves_every_answer_and_the_file_beside_it_stays() {
    let day = format!("{SAVE}/whatsapp/ada/2026-12-04.md");
    let near = format!("{SAVE}/whatsapp/ada-2/2026-12-04.md");
    let mine = format!("{SAVE}/whatsapp/ada/mine.md");
    let (f, idx) = chat_notes(&[&day, &near, &mine, "kept.md"], "ada");
    // A day brain wrote, and one whose record says only that this file of the person's stood
    // where it would have written.
    f.store()
        .execute(
            "INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, stopped, rendered_at)
             VALUES (1, '2026-12-04', 1, ?1, X'00', 0, 'x'), (1, '2026-12-05', 1, ?2, X'', 1, 'x')",
            [&day, &mine],
        )
        .unwrap();
    assert_eq!(found(&idx, "quokka", Scope::Mine).len(), 4);

    hold(&f);

    // A file the person put in the chat's folder is a note like any other.
    let left = [near.as_str(), mine.as_str(), "kept.md"];
    assert_eq!(found(&idx, "quokka", Scope::Mine), left);
    assert_eq!(idx.lookup(&day).unwrap().map(|n| n.path), None);
    assert_eq!(idx.stats().unwrap().notes, 3);
    let newest = idx.newest(today(), 10).unwrap();
    assert!(newest.iter().all(|n| n.path != day));
}

/// A word only a held chat has is a word brain does not have.
#[test]
fn a_word_only_a_held_chat_has_is_not_found() {
    // Written under an earlier save folder, so it is shared with the rest.
    let day = "old/whatsapp/ada/d.md";
    let (f, mut idx) = chat_notes(&["kept.md"], "ada");
    f.put(day, "axolotl\n");
    f.pass(&mut idx);
    f.store()
        .execute(
            "INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at)
             VALUES (1, '2026-12-04', 1, ?1, X'00', 'x')",
            [day],
        )
        .unwrap();
    let known = |idx: &Index| {
        [Scope::Mine, Scope::SharedOnly].map(|scope| {
            let query = Query {
                text: "axolotl",
                limit: 20,
                kinds: None,
                scope,
                rerank: false,
                today: today(),
            };
            idx.search(&query, None).unwrap().words
        })
    };
    assert_eq!(known(&idx), [true, true]);

    hold(&f);

    assert_eq!(known(&idx), [false, false]);
}

#[test]
fn a_note_brain_wrote_for_a_held_chat_is_out_wherever_the_save_folder_is_now() {
    let (f, idx) = chat_notes(&["old/whatsapp/ada/d.md", "kept.md"], "ada");
    f.store()
        .execute(
            "INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at)
             VALUES (1, '2026-12-04', 1, 'old/whatsapp/ada/d.md', X'00', 'x')",
            [],
        )
        .unwrap();

    assert_eq!(found(&idx, "quokka", Scope::SharedOnly).len(), 2);

    hold(&f);

    for scope in [Scope::Mine, Scope::SharedOnly] {
        assert_eq!(found(&idx, "quokka", scope), ["kept.md"]);
    }
}

#[test]
fn what_is_queued_for_deleting_is_out_for_its_own_vault_only() {
    let (f, idx) = chat_notes(&["gone/a.md", "other/a.md", "kept.md"], "ada");
    f.store()
        .execute_batch(
            "INSERT INTO vaults(id, path, save_folder, made) VALUES ('w', '/w', 'x', 0);
             INSERT INTO wa_purge(vault, path, queued_at)
             SELECT id, 'gone', 'x' FROM vaults WHERE id <> 'w';
             INSERT INTO wa_purge(vault, path, queued_at) VALUES ('w', 'other', 'x');",
        )
        .unwrap();

    assert_eq!(
        found(&idx, "quokka", Scope::Mine),
        ["kept.md", "other/a.md"]
    );
    let owed = Store::open(f.data.path()).unwrap().wa_purges("w").unwrap();
    let owed: Vec<_> = owed.into_iter().map(|(_, path, _)| path).collect();
    assert_eq!(owed, ["other"]);
}

/// A day note with held words that the person keeps is out wherever they have moved it.
#[test]
fn a_kept_note_with_held_words_is_out_even_where_it_was_moved_to() {
    let day = "old/whatsapp/club/d.md";
    let (f, mut idx) = chat_notes(&[day, "kept.md"], "club");
    f.store()
        .execute(
            "INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at)
             VALUES (1, '2026-12-04', 1, ?1, X'00', 'x')",
            [day],
        )
        .unwrap();
    assert_eq!(found(&idx, "quokka", Scope::Mine).len(), 2);

    f.store()
        .execute("UPDATE wa_days SET held_words = 1", [])
        .unwrap();
    assert_eq!(found(&idx, "quokka", Scope::Mine), ["kept.md"]);

    std::fs::rename(f.vault.path().join(day), f.vault.path().join("mine.md")).unwrap();
    f.pass(&mut idx);

    assert_eq!(found(&idx, "quokka", Scope::Mine), ["kept.md"]);

    // A day of another notes folder at that path says nothing of this one's note.
    f.store()
        .execute_batch(
            "INSERT INTO vaults(id, path, save_folder, made) VALUES ('x', '/x', 'x', 0);
             UPDATE wa_chats SET vault = 'x';",
        )
        .unwrap();
    assert_eq!(found(&idx, "quokka", Scope::Mine).len(), 2);
    f.store()
        .execute(
            "UPDATE wa_chats SET vault = (SELECT id FROM vaults WHERE id <> 'x')",
            [],
        )
        .unwrap();

    f.store()
        .execute("UPDATE wa_days SET held_words = 0", [])
        .unwrap();
    assert_eq!(found(&idx, "quokka", Scope::Mine).len(), 2);
}

/// A hold whose deleting still waits for its yes has the chat's days on record, and so where one
/// was moved from.
#[test]
fn a_held_chats_moved_note_is_out_before_its_deleting_has_its_yes() {
    let day = "old/whatsapp/ada/d.md";
    let (f, mut idx) = chat_notes(&["kept.md"], "ada");
    f.put(
        day,
        "quokka, said at enough length to be known when it is moved elsewhere\n",
    );
    f.pass(&mut idx);
    f.store()
        .execute(
            "INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at)
             VALUES (1, '2026-12-04', 1, ?1, X'00', 'x')",
            [day],
        )
        .unwrap();
    std::fs::rename(f.vault.path().join(day), f.vault.path().join("mine.md")).unwrap();
    f.pass(&mut idx);
    assert_eq!(found(&idx, "quokka", Scope::Mine), ["kept.md", "mine.md"]);

    hold(&f);

    assert_eq!(found(&idx, "quokka", Scope::Mine), ["kept.md"]);
}

/// Everything a hold keeps out at once, and beside each a neighbour that stays: the rows
/// `readable` leaves out, however its query reads them.
#[test]
fn what_a_hold_keeps_out_is_exactly_these_notes() {
    // A day a held chat wrote under an older save folder, days of another chat with held words,
    // one of them moved, paths queued for deleting and a note kept out by its record. Not the
    // held chat's folder: what stands there and is no recorded day is a note like any other.
    let out = [
        "old/day.md",
        "old/folder.md/inner.md",
        "club/held.md",
        "club/moved-here.md",
        "queued/a.md",
        "single.md",
        "recorded.md",
    ];
    let stay = [
        "0-inbox/whatsapp/ada/2026-12-04.md",
        "0-inbox/whatsapp/ada/deeper/d.md",
        "0-inbox/whatsapp/ada.md",
        "0-inbox/whatsapp/ada-2/2026-12-04.md",
        "0-inbox/whatsapp/ada0/2026-12-04.md",
        "old/day.md0.md",
        "old/folder.md0/inner.md",
        "club/open.md",
        "queued.md",
        "queued0/a.md",
        "single.md.md",
        "theirs/a.md",
    ];
    let notes: Vec<&str> = out.iter().chain(&stay).copied().collect();
    let (f, idx) = chat_notes(&notes, "ada");
    let recorded = f.record_of("recorded.md").unwrap();
    let moved = f.record_of("club/moved-here.md").unwrap();
    let store = f.store();
    store
        .execute_batch(
            "INSERT INTO vaults(id, path, save_folder, made) VALUES ('w', '/w', 'x', 0);
             INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
                 SELECT 2, id, X'0B', 'Club', 1 FROM vaults WHERE id <> 'w';
             INSERT INTO wa_folders(vault, dir, jid_hash)
                 SELECT id, 'club', X'0B' FROM vaults WHERE id <> 'w';
             INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
                 VALUES (3, 'w', X'0C', 'Theirs', 0);
             INSERT INTO wa_folders(vault, dir, jid_hash) VALUES ('w', 'theirs', X'0C');
             INSERT INTO wa_holds(jid_hash, held_by) VALUES (X'0A', 'person'), (X'0A', 'crm'),
                 (X'0C', 'person');
             INSERT INTO wa_days(chat, day, part, note_path, wrote_hash, rendered_at, held_words)
             VALUES (1, '2026-12-01', 1, 'old/day.md', X'00', 'x', 0),
                 (1, '2026-12-02', 1, 'old/folder.md', X'00', 'x', 0),
                 (2, '2026-12-03', 1, 'club/held.md', X'00', 'x', 1),
                 (2, '2026-12-04', 1, 'club/was-here.md', X'00', 'x', 1),
                 (2, '2026-12-05', 1, 'club/open.md', X'00', 'x', 0),
                 (3, '2026-12-04', 1, 'theirs/a.md', X'00', 'x', 1);
             INSERT INTO wa_purge(vault, path, queued_at)
             SELECT id, 'queued', 'x' FROM vaults WHERE id <> 'w';
             INSERT INTO wa_purge(vault, path, queued_at)
             SELECT id, 'single.md', 'x' FROM vaults WHERE id <> 'w';
             INSERT INTO wa_purge(vault, path, queued_at) VALUES ('w', 'club', 'x');",
        )
        .unwrap();
    store
        .execute("INSERT INTO wa_kept(note) VALUES (?1)", [&recorded])
        .unwrap();
    store
        .execute(
            "INSERT INTO history(note, at, what, old_path, new_path, who)
             VALUES (?1, 'x', 'moved', 'club/was-here.md', 'club/moved-here.md', 'pass')",
            [&moved],
        )
        .unwrap();

    let mut kept_out: Vec<String> = idx.kept_out().unwrap().into_iter().collect();
    kept_out.sort();
    let mut expected = out.to_vec();
    expected.sort();
    assert_eq!(kept_out, expected);
    for path in &notes {
        let found = idx.lookup(path).unwrap().is_some();
        assert_eq!(found, stay.contains(path), "{path}");
    }
    assert_eq!(idx.stats().unwrap().notes, stay.len());
}

/// A chat's folder name that is not one plain name would reach further than the chat: every
/// chat's folder, or one outside them.
#[test]
fn a_folder_name_that_is_not_one_name_is_never_queued_for_deleting() {
    for dir in ["", ".", "..", "a/b", "a\\b"] {
        let (f, _idx) = chat_notes(&["kept.md"], dir);
        let store = Store::open(f.data.path()).unwrap();
        store
            .wa_destroy(|tx| tx.hold(&[0x0A], HeldBy::Person, Delete::Now, now(), &|_| [0; 32]))
            .unwrap();
        let vault: String = f
            .store()
            .query_row("SELECT id FROM vaults", [], |r| r.get(0))
            .unwrap();
        assert_eq!(store.wa_purges(&vault).unwrap(), [], "{dir:?}");
        let dirs = "SELECT count(*) FROM wa_purge_dirs";
        let queued: i64 = f.store().query_row(dirs, [], |r| r.get(0)).unwrap();
        assert_eq!(queued, 0, "{dir:?}");
    }
}

/// Whether the database `db`, or its log, holds `bytes`.
fn on_disk(db: &std::path::Path, bytes: &[u8]) -> bool {
    let log = std::path::PathBuf::from(format!("{}-wal", db.display()));
    [db, &log]
        .iter()
        .filter_map(|file| std::fs::read(file).ok())
        .any(|file| file.windows(bytes.len()).any(|w| w == bytes))
}

#[test]
fn the_paths_of_what_was_deleted_are_hashed_at_once_and_no_others() {
    let f = Fixture::new();
    f.put("0-inbox/whatsapp/quokka-chat/d.md", "one\n");
    f.put(
        "0-inbox/whatsapp/quokka-chat/e.md",
        "the person moves this one\n",
    );
    f.put("0-inbox/whatsapp/quokka-chat-2/d.md", "two\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    std::fs::rename(
        f.vault.path().join("0-inbox/whatsapp/quokka-chat/e.md"),
        f.vault.path().join("mine.md"),
    )
    .unwrap();
    f.pass(&mut idx);
    std::fs::remove_dir_all(f.vault.path().join("0-inbox/whatsapp/quokka-chat")).unwrap();
    f.pass(&mut idx);
    f.pass(&mut idx);
    let vault: String = f
        .store()
        .query_row("SELECT id FROM vaults", [], |r| r.get(0))
        .unwrap();
    let store = Store::open(f.data.path()).unwrap();
    let under = ["0-inbox/whatsapp/quokka-chat".to_string()];

    // The note that is there, and the one that was.
    assert_eq!(store.notes_under(&vault, &under).unwrap().len(), 2);
    let file = ["0-inbox/whatsapp/quokka-chat/d.md".to_string()];
    assert_eq!(store.notes_under(&vault, &file).unwrap().len(), 1);
    assert!(store.notes_under("another", &under).unwrap().is_empty());
    let db = f.data.path().join(brain_index::files::STORE);
    assert!(on_disk(&db, b"quokka-chat/"));
    store.hash_paths_under(&vault, &under).unwrap();
    assert!(!on_disk(&db, b"quokka-chat/"));

    let paths = |sql: &str| -> Vec<String> {
        let conn = f.store();
        let mut st = conn.prepare(sql).unwrap();
        let rows = st.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    };
    let all = paths(
        "SELECT path FROM notes
         UNION ALL SELECT old_path FROM history WHERE old_path IS NOT NULL
         UNION ALL SELECT new_path FROM history WHERE new_path IS NOT NULL",
    );
    assert!(
        all.iter()
            .all(|p| !p.starts_with("0-inbox/whatsapp/quokka-chat/")),
        "{all:?}"
    );
    assert!(all.contains(&"0-inbox/whatsapp/quokka-chat-2/d.md".to_string()));
    // Where the person moved their note to stays in its history, in so many words.
    assert_eq!(
        paths("SELECT new_path FROM history WHERE what = 'moved'"),
        ["mine.md"]
    );
    assert_eq!(
        paths("SELECT path FROM notes WHERE path_hashed = 1").len(),
        1
    );
}

#[test]
fn vectors_no_note_has_the_text_of_are_forgotten() {
    let f = Fixture::new();
    f.put("a.md", "one\n");
    f.put("b.md", "two\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    idx.embed_pending(&brain_index::HashEmbedder::new(8), 8, today())
        .unwrap();
    assert_eq!(f.count("SELECT count(*) FROM vectors"), 2);
    let gone: Vec<u8> = f
        .sql()
        .query_row(
            "SELECT v.data FROM vectors v JOIN notes n ON n.text_hash = v.text_hash
             WHERE n.path = 'a.md'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    std::fs::remove_file(f.vault.path().join("a.md")).unwrap();
    idx.reindex(&f.vault(), now()).unwrap();
    assert!(on_disk(&f.db(), &gone));

    idx.forget_deleted().unwrap();

    assert_eq!(f.count("SELECT count(*) FROM vectors"), 1);
    assert!(!on_disk(&f.db(), &gone));
}
