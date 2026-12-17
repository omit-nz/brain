use brain_index::floors::Drift;
use brain_note::floor::{Floor, Tier};

use super::*;

const COMMERCIAL: &str = "id = \"f1\"\nmin_tier = \"commercial\"\n";

fn vault_with_retainers(f: &Fixture) -> Index {
    f.put("notes/open.md", "# Open\n\nsupplier prices\n");
    f.put("retainers/case.md", "# Case\n\nretainer terms\n");
    f.put("retainers/.brain-floor.toml", COMMERCIAL);
    let mut idx = f.index();
    f.pass(&mut idx);
    idx
}

fn in_force(idx: &Index) -> Vec<(String, Option<Tier>)> {
    idx.floors_in_force()
        .unwrap()
        .into_iter()
        .map(|i| (i.folder, i.floor.tier))
        .collect()
}

fn tier_of(idx: &Index, folder: &str) -> Option<Tier> {
    idx.floors_in_force()
        .unwrap()
        .into_iter()
        .find(|i| i.folder == folder)
        .and_then(|i| i.floor.tier)
}

#[test]
fn an_index_with_no_floor_files_reads_every_row_as_open() {
    let f = Fixture::new();
    f.put("notes/open.md", "# Open\n\nwords\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    assert!(idx.floors_in_force().unwrap().is_empty());
}

#[test]
fn a_floor_file_no_record_names_is_owner_only_until_accepted() {
    let f = Fixture::new();
    let idx = vault_with_retainers(&f);
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Owner));
    accept(&idx, &f.vault(), "retainers").unwrap();
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Commercial));
}

#[test]
fn an_edit_looser_changes_nothing_once_accepted() {
    let f = Fixture::new();
    let mut idx = vault_with_retainers(&f);
    accept(&idx, &f.vault(), "retainers").unwrap();
    f.put(
        "retainers/.brain-floor.toml",
        "id = \"f1\"\nmin_tier = \"consumer\"\n",
    );
    // Until the pass has seen it the folder is unresolved, which is owner only.
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Owner));
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Commercial));
}

#[test]
fn an_edit_stricter_holds_after_the_pass() {
    let f = Fixture::new();
    let mut idx = vault_with_retainers(&f);
    accept(&idx, &f.vault(), "retainers").unwrap();
    f.put(
        "retainers/.brain-floor.toml",
        "id = \"f1\"\nmin_tier = \"owner\"\n",
    );
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Owner));
}

#[test]
fn a_changed_floor_file_is_unresolved_until_the_pass() {
    let f = Fixture::new();
    let idx = vault_with_retainers(&f);
    accept(&idx, &f.vault(), "retainers").unwrap();
    f.put(
        "retainers/.brain-floor.toml",
        "id = \"f1\"\nmin_tier = \"commercial\"\n# edited\n",
    );
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Owner));
}

#[test]
fn a_deleted_floor_file_changes_nothing() {
    let f = Fixture::new();
    let mut idx = vault_with_retainers(&f);
    accept(&idx, &f.vault(), "retainers").unwrap();
    std::fs::remove_file(f.vault.path().join("retainers/.brain-floor.toml")).unwrap();
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Commercial));
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Commercial));
}

#[test]
fn a_copied_folder_keeps_its_floor_and_deleting_the_original_keeps_both() {
    let f = Fixture::new();
    let mut idx = vault_with_retainers(&f);
    accept(&idx, &f.vault(), "retainers").unwrap();
    f.put("copy/case.md", "# Case\n\nretainer terms\n");
    f.put("copy/.brain-floor.toml", COMMERCIAL);
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "copy"), Some(Tier::Commercial));
    std::fs::remove_dir_all(f.vault.path().join("retainers")).unwrap();
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Commercial));
    assert_eq!(tier_of(&idx, "copy"), Some(Tier::Commercial));
}

#[test]
fn a_floor_file_that_does_not_parse_is_owner_only_and_cannot_be_accepted() {
    let f = Fixture::new();
    f.put("notes/open.md", "# Open\n\nwords\n");
    f.put("retainers/.brain-floor.toml", "min_tier = \"gold\"\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Owner));
    assert!(accept(&idx, &f.vault(), "retainers").is_err());
    assert_eq!(
        idx.floors_in_force().unwrap()[0].floor.tier,
        Floor::owner_only().tier
    );
}

#[test]
fn a_code_folder_outside_the_vault_holds_the_floor_the_person_set_and_setting_it_again_changes_it()
{
    let f = Fixture::new();
    drop(f.index());
    let store = brain_index::store::Store::open(f.data.path()).unwrap();
    let code = f.data.path().join("clients").join("Quokka");
    let floor = |tier| Floor {
        tier: Some(tier),
        ..Floor::default()
    };
    assert!(store.outside_accepted().unwrap().is_empty());
    store
        .set_outside_floor(&code, &floor(Tier::Commercial))
        .unwrap();
    // The folder resolved and as typed, one record: the name of a project is made from the second.
    let held = store.outside_accepted().unwrap();
    assert!(!held.is_empty());
    assert!(held.iter().all(|(_, f)| f.tier == Some(Tier::Commercial)));
    let id = held[0].1.id.clone();
    assert!(held.iter().all(|(_, f)| f.id == id), "{held:?}");
    let typed = brain_note::norm::spelled(&code).unwrap();
    assert!(held.iter().any(|(k, _)| *k == typed), "{held:?}");
    // The same folder, spelled in another case, is the same record.
    let other_case = f.data.path().join("clients").join("QUOKKA");
    store
        .set_outside_floor(&other_case, &floor(Tier::Owner))
        .unwrap();
    let held = store.outside_accepted().unwrap();
    assert!(
        held.iter()
            .all(|(_, f)| f.tier == Some(Tier::Owner) && f.id == id),
        "{held:?}"
    );
    // The vault's own records are not these.
    assert!(f.index().floors_in_force().unwrap().is_empty());
}

/// The store refuses it too: another folder may have been floored while the person answered.
#[test]
fn a_folder_outside_the_vault_is_not_accepted_under_an_id_another_holds_at_another_floor() {
    let f = Fixture::new();
    drop(f.index());
    let store = brain_index::store::Store::open(f.data.path()).unwrap();
    let floor = |tier| Floor {
        tier: Some(tier),
        id: Some("m1".to_string()),
        ..Floor::default()
    };
    let first = f.data.path().join("first");
    let second = f.data.path().join("second");
    store
        .accept_outside_floor(&first, &floor(Tier::Commercial))
        .unwrap();
    let refused = store.accept_outside_floor(&second, &floor(Tier::Consumer));
    assert!(refused.is_err());
    let held = store.outside_record(&first).unwrap().unwrap();
    assert_eq!(held.tier, Some(Tier::Commercial));
}

#[test]
fn a_floor_file_written_after_the_pass_is_owner_only_before_the_next_one() {
    let f = Fixture::new();
    f.put("notes/open.md", "# Open\n\nwords\n");
    f.put("retainers/case.md", "# Case\n\nretainer terms\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "retainers"), None);
    f.put("retainers/.brain-floor.toml", COMMERCIAL);
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Owner));
    // Nested too: a folder two levels down, and the vault root.
    f.put("a/b/.brain-floor.toml", "min_tier = \"commercial\"\n");
    f.put(".brain-floor.toml", "min_tier = \"commercial\"\n");
    assert_eq!(tier_of(&idx, "a/b"), Some(Tier::Owner));
    assert_eq!(tier_of(&idx, ""), Some(Tier::Owner));
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Owner));
}

#[test]
fn an_unaccepted_floor_cannot_be_loosened_by_borrowing_an_accepted_id() {
    let f = Fixture::new();
    let mut idx = vault_with_retainers(&f);
    accept(&idx, &f.vault(), "retainers").unwrap();
    f.put("suppliers/prices.md", "# Prices\n\nroses\n");
    f.put(
        "suppliers/.brain-floor.toml",
        "id = \"s1\"\nmin_tier = \"owner\"\n",
    );
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "suppliers"), Some(Tier::Owner));
    // A hand edit lends the folder the retainers' accepted id, and a looser tier.
    f.put(
        "suppliers/.brain-floor.toml",
        "id = \"f1\"\nmin_tier = \"consumer\"\n",
    );
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "suppliers"), Some(Tier::Owner));
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "suppliers"), Some(Tier::Owner));
    // Nor can the person accept it as it stands: the record it names is the retainers'. An id of
    // the folder's own is what loosens it.
    assert!(accept(&idx, &f.vault(), "suppliers").is_err());
    assert_eq!(tier_of(&idx, "suppliers"), Some(Tier::Owner));
    f.put(
        "suppliers/.brain-floor.toml",
        "id = \"s2\"\nmin_tier = \"consumer\"\n",
    );
    accept(&idx, &f.vault(), "suppliers").unwrap();
    assert_eq!(tier_of(&idx, "suppliers"), Some(Tier::Consumer));
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Commercial));
}

#[test]
fn an_unaccepted_floor_with_no_id_cannot_borrow_an_accepted_one_on_a_later_pass() {
    let f = Fixture::new();
    f.put(
        "notes/.brain-floor.toml",
        "id = \"c1\"\nmin_tier = \"consumer\"\n",
    );
    f.put("suppliers/.brain-floor.toml", "min_tier = \"owner\"\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    accept(&idx, &f.vault(), "notes").unwrap();
    f.put(
        "suppliers/.brain-floor.toml",
        "id = \"c1\"\nmin_tier = \"consumer\"\n",
    );
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "suppliers"), Some(Tier::Owner));
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "suppliers"), Some(Tier::Owner));
}

#[test]
fn a_borrowed_id_leaves_no_record_on_the_folder() {
    let f = Fixture::new();
    let mut idx = vault_with_retainers(&f);
    accept(&idx, &f.vault(), "retainers").unwrap();
    let file = "suppliers/.brain-floor.toml";
    f.put(file, "id = \"s1\"\nmin_tier = \"owner\"\n");
    f.pass(&mut idx);
    f.put(file, "id = \"f1\"\nmin_tier = \"consumer\"\n");
    f.pass(&mut idx);
    // The folder's own floor, accepted, holds nothing of the record it tried to borrow.
    f.put(file, "id = \"s1\"\nmin_tier = \"consumer\"\n");
    accept(&idx, &f.vault(), "suppliers").unwrap();
    assert_eq!(tier_of(&idx, "suppliers"), Some(Tier::Consumer));
}

#[test]
fn a_never_accepted_floor_file_that_is_deleted_leaves_the_folder_open() {
    let f = Fixture::new();
    let mut idx = vault_with_retainers(&f);
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Owner));
    std::fs::remove_file(f.vault.path().join("retainers/.brain-floor.toml")).unwrap();
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "retainers"), None);
}

/// `disk` holds a floor file the pass saw under one id and then another, so only the person
/// accepting it, spelled `typed`, can let it loose.
fn accept_after_a_changed_id(disk: &str, typed: &str, key: &str) {
    let f = Fixture::new();
    let file = format!("{disk}/.brain-floor.toml");
    f.put(&file, "id = \"s1\"\nmin_tier = \"owner\"\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    f.put(&file, "id = \"s2\"\nmin_tier = \"consumer\"\n");
    f.pass(&mut idx);
    assert_eq!(in_force(&idx), [(key.to_string(), Some(Tier::Owner))]);
    accept(&idx, &f.vault(), typed).unwrap();
    assert_eq!(in_force(&idx), [(key.to_string(), Some(Tier::Consumer))]);
}

#[test]
fn a_folder_is_accepted_however_its_name_is_cased() {
    accept_after_a_changed_id("Suppliers", "suppliers", "suppliers");
}

#[test]
fn a_folder_is_accepted_however_its_name_is_composed() {
    accept_after_a_changed_id("Cafe\u{301}", "Caf\u{e9}", "caf\u{e9}");
}

fn rename(f: &Fixture, from: &str, to: &str) {
    std::fs::rename(f.vault.path().join(from), f.vault.path().join(to)).unwrap();
}

#[test]
fn a_case_rename_keeps_the_accepted_floor() {
    let f = Fixture::new();
    let mut idx = vault_with_retainers(&f);
    accept(&idx, &f.vault(), "retainers").unwrap();
    rename(&f, "retainers", "Retainers");
    let held = [("retainers".to_string(), Some(Tier::Commercial))];
    assert_eq!(in_force(&idx), held);
    f.pass(&mut idx);
    assert_eq!(in_force(&idx), held);
}

#[test]
fn a_case_rename_cannot_borrow_an_accepted_id() {
    let f = Fixture::new();
    let mut idx = vault_with_retainers(&f);
    accept(&idx, &f.vault(), "retainers").unwrap();
    f.put(
        "suppliers/.brain-floor.toml",
        "id = \"s1\"\nmin_tier = \"owner\"\n",
    );
    f.pass(&mut idx);
    rename(&f, "suppliers", "Suppliers");
    f.put(
        "Suppliers/.brain-floor.toml",
        "id = \"f1\"\nmin_tier = \"consumer\"\n",
    );
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "suppliers"), Some(Tier::Owner));
    assert_eq!(in_force(&idx).len(), 2);
}

#[test]
fn a_new_floor_file_at_a_recorded_path_is_owner_only_until_the_pass() {
    let f = Fixture::new();
    let mut idx = vault_with_retainers(&f);
    accept(&idx, &f.vault(), "retainers").unwrap();
    std::fs::remove_file(f.vault.path().join("retainers/.brain-floor.toml")).unwrap();
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Commercial));
    f.put("retainers/.brain-floor.toml", "min_tier = \"owner\"\n");
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Owner));
}

#[test]
fn an_unaccepted_floor_gone_since_the_pass_is_owner_only_until_the_next_one() {
    let f = Fixture::new();
    let mut idx = vault_with_retainers(&f);
    rename(&f, "retainers", "moved");
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Owner));
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "retainers"), None);
}

#[test]
fn a_stricter_file_gone_since_the_pass_holds_until_the_next_one() {
    let f = Fixture::new();
    let mut idx = vault_with_retainers(&f);
    accept(&idx, &f.vault(), "retainers").unwrap();
    let file = "retainers/.brain-floor.toml";
    f.put(file, "id = \"f1\"\nmin_tier = \"owner\"\n");
    f.pass(&mut idx);
    std::fs::remove_file(f.vault.path().join(file)).unwrap();
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Owner));
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Commercial));
}

/// A backslash is part of a name on unix and a separator to the normaliser, so `a\b` and `a/b`
/// are two disk folders of one name on any unix disk, one that folds case included.
#[cfg(unix)]
#[test]
fn two_disk_folders_of_one_name_are_owner_only_when_their_floor_files_differ() {
    let f = Fixture::new();
    f.put("a/b/.brain-floor.toml", COMMERCIAL);
    f.put("a\\b/.brain-floor.toml", COMMERCIAL);
    let mut idx = f.index();
    f.pass(&mut idx);
    accept(&idx, &f.vault(), "a/b").unwrap();
    assert_eq!(
        in_force(&idx),
        [("a/b".to_string(), Some(Tier::Commercial))]
    );
    for looser in ["a/b/.brain-floor.toml", "a\\b/.brain-floor.toml"] {
        f.put(looser, "id = \"f1\"\nmin_tier = \"consumer\"\n");
        assert_eq!(tier_of(&idx, "a/b"), Some(Tier::Owner), "{looser}");
        f.pass(&mut idx);
        assert_eq!(tier_of(&idx, "a/b"), Some(Tier::Owner), "{looser}");
        assert!(accept(&idx, &f.vault(), "a/b").is_err(), "{looser}");
        f.put(looser, COMMERCIAL);
    }
    // Either folder may be the one read second, so each takes a turn at not being text.
    for broken in ["a/b/.brain-floor.toml", "a\\b/.brain-floor.toml"] {
        std::fs::write(f.vault.path().join(broken), [0xff, 0xfe]).unwrap();
        assert!(accept(&idx, &f.vault(), "a/b").is_err(), "{broken}");
        f.put(broken, COMMERCIAL);
    }
}

/// `odd\..` is one folder name on unix that the normaliser reads as `odd/..`, so it has no key.
#[cfg(unix)]
#[test]
fn a_floor_file_in_a_folder_with_no_key_holds_the_whole_vault() {
    let f = Fixture::new();
    f.put("notes/open.md", "# Open\n\nwords\n");
    f.put("odd\\../.brain-floor.toml", COMMERCIAL);
    let mut idx = f.index();
    f.pass(&mut idx);
    assert_eq!(in_force(&idx), [(String::new(), Some(Tier::Owner))]);
}

#[test]
fn accepting_a_folder_outside_the_vault_is_refused() {
    let f = Fixture::new();
    let idx = vault_with_retainers(&f);
    // A floor file with an id sits outside the vault, where only a spelling of its folder reaches.
    std::fs::write(
        f.data.path().join(".brain-floor.toml"),
        "id = \"x1\"\nmin_tier = \"consumer\"\n",
    )
    .unwrap();
    let outside = f.data.path().display().to_string();
    let beside = format!(
        "../{}",
        f.data.path().file_name().unwrap().to_string_lossy()
    );
    for folder in [beside.as_str(), outside.as_str(), "/retainers"] {
        let shown = brain_note::floor::parse("id = \"x1\"\nmin_tier = \"consumer\"\n").unwrap();
        assert!(
            idx.accept_floor(&f.vault(), folder, &shown).is_err(),
            "{folder}"
        );
    }
    let n: i64 = f
        .store()
        .query_row("SELECT count(*) FROM floors_accepted", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
}

#[test]
fn what_is_recorded_is_the_floor_shown_whatever_the_file_says_by_then() {
    let f = Fixture::new();
    let mut idx = vault_with_retainers(&f);
    let shown = idx.floor_file(&f.vault(), "retainers").unwrap();
    f.put(
        "retainers/.brain-floor.toml",
        "id = \"f1\"\nmin_tier = \"consumer\"\n",
    );
    idx.accept_floor(&f.vault(), "retainers", &shown).unwrap();
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Commercial));
}

/// Two folders that arrived with one id, as a copy or a restored vault has them, are each
/// accepted for themselves: a yes to one opens no other, whether a pass had seen it or not.
#[test]
fn accepting_one_of_two_unaccepted_copies_leaves_the_others_owner_only() {
    let f = Fixture::new();
    for folder in ["alpha", "bravo"] {
        f.put(&format!("{folder}/case.md"), "# Case\n\nretainer terms\n");
        f.put(&format!("{folder}/.brain-floor.toml"), COMMERCIAL);
    }
    let mut idx = f.index();
    f.pass(&mut idx);
    // This one arrives after the last pass.
    f.put("charlie/.brain-floor.toml", COMMERCIAL);
    accept(&idx, &f.vault(), "alpha").unwrap();
    for when in ["before the next pass", "after it"] {
        assert_eq!(tier_of(&idx, "alpha"), Some(Tier::Commercial), "{when}");
        assert_eq!(tier_of(&idx, "bravo"), Some(Tier::Owner), "{when}");
        assert_eq!(tier_of(&idx, "charlie"), Some(Tier::Owner), "{when}");
        f.pass(&mut idx);
    }
}

/// A copy made since the last pass holds the floor its file was copied under, so accepting the
/// original looser is refused, as it is once a pass has seen the copy.
#[test]
fn a_copy_no_pass_has_seen_is_not_loosened_through_its_original() {
    let f = Fixture::new();
    let mut idx = vault_with_retainers(&f);
    accept(&idx, &f.vault(), "retainers").unwrap();
    f.put("copy/.brain-floor.toml", COMMERCIAL);
    f.put(
        "retainers/.brain-floor.toml",
        "id = \"f1\"\nmin_tier = \"consumer\"\n",
    );
    let refused = accept(&idx, &f.vault(), "retainers")
        .unwrap_err()
        .to_string();
    assert!(refused.contains("copy"), "{refused}");
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "copy"), Some(Tier::Commercial));
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Commercial));
}

/// Accepting one folder reads no other afresh: not a floor file gone since the pass, which still
/// holds the notes the index has of it, not a copy changed since, and not a folder moved since
/// that holds another id.
#[test]
fn accepting_a_folder_reads_no_other_afresh() {
    let f = Fixture::new();
    f.put("suppliers/.brain-floor.toml", "min_tier = \"owner\"\n");
    let ledgers = "id = \"l1\"\nmin_tier = \"consumer\"\n";
    f.put("ledgers/.brain-floor.toml", ledgers);
    let mut idx = vault_with_retainers(&f);
    accept(&idx, &f.vault(), "ledgers").unwrap();
    accept(&idx, &f.vault(), "retainers").unwrap();
    f.put("copy/.brain-floor.toml", COMMERCIAL);
    f.pass(&mut idx);
    f.put(
        "copy/.brain-floor.toml",
        "id = \"f1\"\nmin_tier = \"commercial\"\n# edited\n",
    );
    std::fs::remove_file(f.vault.path().join("suppliers/.brain-floor.toml")).unwrap();
    rename(&f, "ledgers", "moved");
    accept(&idx, &f.vault(), "retainers").unwrap();
    for folder in ["suppliers", "copy", "moved"] {
        assert_eq!(tier_of(&idx, folder), Some(Tier::Owner), "{folder}");
    }
}

#[test]
fn only_the_floor_of_a_folder_that_is_gone_can_be_forgotten() {
    let f = Fixture::new();
    let mut idx = vault_with_retainers(&f);
    accept(&idx, &f.vault(), "retainers").unwrap();
    assert!(idx.forget_floor("retainers").is_err());
    let file = f.vault.path().join("retainers/.brain-floor.toml");
    std::fs::remove_file(&file).unwrap();
    assert!(idx.forget_floor("retainers").is_err());
    std::fs::write(&file, COMMERCIAL).unwrap();
    rename(&f, "retainers", ".held");
    // The index still holds the note from there, and the floor is what hides it.
    assert!(idx.forget_floor("retainers").is_err());
    f.pass(&mut idx);
    idx.forget_floor("Retainers").unwrap();
    assert_eq!(tier_of(&idx, "retainers"), None);
    assert!(idx.floor_drift().unwrap().is_empty());
    // Brought back, it has its floor again.
    rename(&f, ".held", "retainers");
    f.pass(&mut idx);
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Commercial));
    // A folder with no note in it is forgotten before any pass, and the pass's row goes too.
    f.put(
        "empty/.brain-floor.toml",
        "id = \"e1\"\nmin_tier = \"owner\"\n",
    );
    f.pass(&mut idx);
    accept(&idx, &f.vault(), "empty").unwrap();
    rename(&f, "empty", ".empty");
    idx.forget_floor("empty").unwrap();
    assert_eq!(tier_of(&idx, "empty"), None);
}

/// The record of an id is one floor. A folder holding another's id is accepted only at that very
/// floor, so nothing said of it moves the folder it was copied from.
#[test]
fn a_folder_with_anothers_id_is_accepted_only_at_the_floor_recorded() {
    let f = Fixture::new();
    let mut idx = vault_with_retainers(&f);
    accept(&idx, &f.vault(), "retainers").unwrap();
    for looser_or_stricter in ["consumer", "owner"] {
        f.put(
            "copy/.brain-floor.toml",
            &format!("id = \"f1\"\nmin_tier = \"{looser_or_stricter}\"\n"),
        );
        f.pass(&mut idx);
        let refused = accept(&idx, &f.vault(), "copy").unwrap_err().to_string();
        assert!(refused.contains("retainers"), "{refused}");
    }
    f.put("copy/.brain-floor.toml", COMMERCIAL);
    f.pass(&mut idx);
    accept(&idx, &f.vault(), "copy").unwrap();
    assert_eq!(
        idx.accepted_floor("retainers").unwrap().unwrap().tier,
        Some(Tier::Commercial)
    );
}

#[test]
fn a_floor_accepted_under_a_new_id_takes_the_place_of_the_one_before() {
    let f = Fixture::new();
    let mut idx = vault_with_retainers(&f);
    accept(&idx, &f.vault(), "retainers").unwrap();
    f.put(
        "retainers/.brain-floor.toml",
        "id = \"f2\"\nmin_tier = \"consumer\"\n",
    );
    f.pass(&mut idx);
    // Looser under another id changes nothing until it is accepted.
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Commercial));
    accept(&idx, &f.vault(), "retainers").unwrap();
    assert_eq!(tier_of(&idx, "retainers"), Some(Tier::Consumer));
}

/// A record is kept by the folder's key; what has come apart is named as the disk spells it, and
/// a folder still there under another case is not taken for gone.
#[test]
fn a_lost_floor_file_is_told_apart_from_a_lost_folder() {
    let f = Fixture::new();
    f.put("Retainers/case.md", "# Case\n\nretainer terms\n");
    f.put("Retainers/.brain-floor.toml", COMMERCIAL);
    let mut idx = f.index();
    f.pass(&mut idx);
    accept(&idx, &f.vault(), "Retainers").unwrap();
    assert!(idx.floor_drift().unwrap().is_empty());
    std::fs::remove_file(f.vault.path().join("Retainers/.brain-floor.toml")).unwrap();
    assert_eq!(
        idx.floor_drift().unwrap(),
        [("Retainers".to_string(), Drift::Removed)]
    );
    std::fs::remove_dir_all(f.vault.path().join("Retainers")).unwrap();
    assert_eq!(
        idx.floor_drift().unwrap(),
        [("retainers".to_string(), Drift::Gone)]
    );
}

/// The vault's own record is named `.`, as the person types it.
#[test]
fn a_folder_with_the_vaults_id_is_told_it_is_the_vaults() {
    let f = Fixture::new();
    f.put("notes/open.md", "# Open\n\nwords\n");
    f.put(".brain-floor.toml", COMMERCIAL);
    let mut idx = f.index();
    f.pass(&mut idx);
    accept(&idx, &f.vault(), "").unwrap();
    f.put(
        "notes/.brain-floor.toml",
        "id = \"f1\"\nmin_tier = \"consumer\"\n",
    );
    let refused = accept(&idx, &f.vault(), "notes").unwrap_err().to_string();
    assert!(refused.contains("holds the id of .,"), "{refused}");
}

/// A file nobody accepted, gone before the next pass, leaves nothing that differs.
#[test]
fn a_file_never_accepted_and_removed_is_nothing_to_tell() {
    let f = Fixture::new();
    let idx = vault_with_retainers(&f);
    assert_eq!(
        idx.floor_drift().unwrap(),
        [("retainers".to_string(), Drift::Unaccepted)]
    );
    std::fs::remove_file(f.vault.path().join("retainers/.brain-floor.toml")).unwrap();
    assert!(idx.floor_drift().unwrap().is_empty());
}
