//! `brain memory follow`: the copies of Claude Code's auto-memory stay in step with their
//! sources, and nothing is taken away on doubt.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use brain_index::sessions::project_name;
use brain_platform::fs::Lock;

use super::Home;
use super::daemon::{Daemon, until};

mod accepts;
mod clearing;
mod dated;
mod moved;
mod restore;

/// Claude Code's projects folder, with one project's memory.
struct Projects {
    dir: tempfile::TempDir,
}

impl Projects {
    fn new() -> Projects {
        Projects {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn file(&self, name: &str) -> PathBuf {
        self.file_in("-proj", name)
    }

    fn file_in(&self, project: &str, name: &str) -> PathBuf {
        self.path()
            .join(project)
            .join("memory")
            .join(format!("{name}.md"))
    }

    fn write(&self, name: &str, text: &str) {
        self.write_in("-proj", name, text);
    }

    fn write_in(&self, project: &str, name: &str, text: &str) {
        let p = self.file_in(project, name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(
            p,
            format!("---\nname: {name}\ndescription: {text}\ntype: project\n---\n"),
        )
        .unwrap();
    }

    fn remove(&self, name: &str) {
        fs::remove_file(self.file(name)).unwrap();
    }
}

fn copy_path(vault: &Path, name: &str) -> PathBuf {
    copy_path_in(vault, "-proj", name)
}

fn copy_path_in(vault: &Path, project: &str, name: &str) -> PathBuf {
    vault
        .join("working-memory")
        .join(project)
        .join(format!("{name}.md"))
}

fn copy(h: &Home, name: &str) -> Option<String> {
    copy_in(h, "-proj", name)
}

fn copy_in(h: &Home, project: &str, name: &str) -> Option<String> {
    fs::read_to_string(copy_path_in(h.vault.path(), project, name)).ok()
}

fn archived(h: &Home, name: &str) -> bool {
    archived_in(h, "-proj", name)
}

fn archived_in(h: &Home, project: &str, name: &str) -> bool {
    h.vault
        .path()
        .join("_archive/working-memory")
        .join(project)
        .join(format!("{name}.md"))
        .exists()
}

fn follow(h: &Home, p: &Projects) -> String {
    h.run(&["memory", "follow", p.path().to_str().unwrap()])
}

/// One pass. A source is only taken for gone when two passes in a row find it so.
fn pass(h: &Home) -> String {
    h.run(&["memory", "run"])
}

fn following(names: &[&str]) -> (Home, Projects) {
    let h = Home::new();
    h.init();
    let p = Projects::new();
    for name in names {
        p.write(name, &format!("{name} first"));
    }
    follow(&h, &p);
    (h, p)
}

#[test]
fn a_new_memory_is_copied() {
    let (h, p) = following(&["one"]);
    assert!(copy(&h, "one").unwrap().contains("one first"));
    p.write("two", "two first");
    let said = pass(&h);
    assert!(said.contains("1 copied"), "{said}");
    assert!(copy(&h, "two").unwrap().contains("two first"));
}

#[test]
fn a_file_already_where_a_copy_would_go_is_kept() {
    let (h, p) = following(&["one"]);
    h.put("working-memory/-proj/two.md", "mine\n");
    p.write("two", "two first");
    let said = pass(&h);
    assert!(copy(&h, "two").unwrap().ends_with("mine\n"));
    assert!(said.contains("working-memory/-proj/two.md"), "{said}");
}

#[test]
fn a_changed_memory_replaces_its_copy() {
    let (h, p) = following(&["one"]);
    let id = |text: &str| {
        text.lines()
            .find(|l| l.starts_with("id:"))
            .unwrap()
            .to_string()
    };
    let before = id(&copy(&h, "one").unwrap());
    p.write("one", "one second");
    pass(&h);
    let after = copy(&h, "one").unwrap();
    assert!(after.contains("one second"), "{after}");
    assert_eq!(id(&after), before);
}

#[test]
fn a_copy_the_person_removed_stays_removed() {
    let (h, _p) = following(&["one"]);
    fs::remove_file(copy_path(h.vault.path(), "one")).unwrap();
    pass(&h);
    assert_eq!(copy(&h, "one"), None);
}

#[test]
fn an_edited_copy_survives_its_source_changing() {
    let (h, p) = following(&["one"]);
    h.put("working-memory/-proj/one.md", "my own words\n");
    p.write("one", "one second");
    let said = pass(&h);
    assert!(copy(&h, "one").unwrap().ends_with("my own words\n"));
    assert!(said.contains("working-memory/-proj/one.md"), "{said}");
}

#[test]
fn a_gone_source_takes_its_copy_out_of_search() {
    let (h, p) = following(&["one", "two"]);
    p.remove("one");
    pass(&h);
    assert!(copy(&h, "one").is_some(), "one pass is not enough");
    let said = pass(&h);
    assert!(said.contains("1 archived"), "{said}");
    assert_eq!(copy(&h, "one"), None);
    assert!(archived(&h, "one"));
    assert!(copy(&h, "two").is_some());
    let found = h.json(&["search", "--json", "first"]);
    let paths: Vec<&str> = found["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["working-memory/-proj/two.md"]);
}

#[test]
fn a_source_that_came_back_between_passes_is_not_archived() {
    let (h, p) = following(&["one", "two"]);
    p.remove("one");
    pass(&h);
    p.write("one", "one first");
    pass(&h);
    p.remove("one");
    pass(&h);
    assert!(copy(&h, "one").is_some());
}

#[test]
fn an_edited_copy_survives_its_source_going() {
    let (h, p) = following(&["one", "two"]);
    h.put("working-memory/-proj/one.md", "my own words\n");
    p.remove("one");
    pass(&h);
    let said = pass(&h);
    assert!(said.contains("working-memory/-proj/one.md"), "{said}");
    assert!(copy(&h, "one").unwrap().ends_with("my own words\n"));
    // Forgotten after that: it is the person's note now.
    let again = pass(&h);
    assert!(!again.contains("one.md"), "{again}");
}

/// No marker holds a pass, and no pass dates a copy: not one made, changed or brought back.
#[test]
fn follow_runs_over_a_stray_clearing_marker_and_dates_nothing() {
    let (h, p) = following(&["one", "two"]);
    fs::write(h.home.path().join("data/clearing.json"), "[\"2026-11-25\"]").unwrap();
    p.remove("one");
    pass(&h);
    pass(&h);
    assert!(archived(&h, "one"));
    p.write("one", "one first");
    p.write("two", "two second");
    p.write("three", "three first");
    let said = follow(&h, &p);
    for did in ["1 copied", "1 updated", "1 restored"] {
        assert!(said.contains(did), "{said}");
    }
    for name in ["one", "two", "three"] {
        let text = copy(&h, name).unwrap();
        assert!(!text.contains("review:"), "{text}");
    }
}

#[test]
fn a_missing_or_empty_memory_folder_removes_nothing() {
    let (h, p) = following(&["one"]);
    p.remove("one");
    for _ in 0..3 {
        let out = h.brain().args(["memory", "run"]).output().unwrap();
        assert!(!out.status.success(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("nothing changed"));
    }
    assert!(copy(&h, "one").is_some());
    let gone = p.path().to_path_buf();
    drop(p);
    let out = h.brain().args(["memory", "run"]).output().unwrap();
    assert!(!out.status.success(), "{}", gone.display());
    assert!(copy(&h, "one").is_some());
}

#[test]
fn an_unreadable_source_removes_nothing() {
    let (h, p) = following(&["one", "two"]);
    fs::write(p.file("one"), [0xff, 0xfe, 0x00]).unwrap();
    pass(&h);
    pass(&h);
    assert!(copy(&h, "one").is_some());
}

#[cfg(unix)]
#[test]
fn an_unsearchable_project_folder_removes_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let (h, p) = following(&["one"]);
    p.write("two", "two first");
    let other = p.path().join("-other/memory");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("kept.md"), "---\nname: kept\n---\n").unwrap();
    pass(&h);
    let project = p.path().join("-proj");
    let mode = |m| fs::set_permissions(&project, fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    pass(&h);
    pass(&h);
    mode(0o755);
    assert!(copy(&h, "one").is_some() && copy(&h, "two").is_some());
}

#[test]
fn following_after_a_one_time_import_copies_nothing_twice() {
    let h = Home::new();
    h.init();
    let p = Projects::new();
    p.write("one", "one first");
    import(&h, p.path());
    let said = follow(&h, &p);
    assert!(said.contains("0 copied, 0 updated, 0 archived"), "{said}");
    // The one-time import's copy is followed from here on.
    p.write("one", "one second");
    pass(&h);
    assert!(copy(&h, "one").unwrap().contains("one second"));
}

/// `brain import` with a one-note vault beside the memory folder.
fn import(h: &Home, memory: &Path) {
    let from = tempfile::tempdir().unwrap();
    fs::write(from.path().join("a.md"), "a\n").unwrap();
    h.run(&[
        "import",
        "learning-loop",
        "--from",
        from.path().to_str().unwrap(),
        "--memory",
        memory.to_str().unwrap(),
    ]);
}

#[test]
fn a_follow_never_archives_what_another_folder_gave() {
    let h = Home::new();
    h.init();
    let backup = Projects::new();
    backup.write("old", "old first");
    import(&h, backup.path());
    let live = Projects::new();
    live.write("new", "new first");
    follow(&h, &live);
    pass(&h);
    pass(&h);
    assert!(copy(&h, "old").is_some());
}

#[test]
fn an_import_from_elsewhere_survives_the_next_pass() {
    let (h, _p) = following(&["one"]);
    let other = Projects::new();
    other.write("extra", "extra first");
    import(&h, other.path());
    pass(&h);
    pass(&h);
    assert!(copy(&h, "extra").is_some() && copy(&h, "one").is_some());
}

#[test]
fn following_into_a_new_vault_copies_every_memory() {
    let (h, p) = following(&["one"]);
    let next = tempfile::tempdir().unwrap();
    h.run(&[
        "init",
        "--me",
        "riley",
        "--vault",
        next.path().to_str().unwrap(),
    ]);
    // A second init keeps what is followed.
    pass(&h);
    assert!(copy_path(next.path(), "one").exists());
    assert!(p.file("one").exists());
}

#[test]
fn a_missing_vault_is_never_recreated() {
    let (h, p) = following(&["one"]);
    let vault = h.vault.path().to_path_buf();
    fs::remove_dir_all(&vault).unwrap();
    p.write("two", "two first");
    let out = h
        .brain()
        .current_dir(h.home.path())
        .args(["memory", "run"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert!(!vault.exists());
}

#[test]
fn unfollow_leaves_the_copies_and_follows_no_more() {
    let (h, p) = following(&["one"]);
    h.run(&["memory", "unfollow"]);
    p.write("two", "two first");
    let out = h.brain().args(["memory", "run"]).output().unwrap();
    assert!(!out.status.success());
    assert!(copy(&h, "one").is_some());
    assert_eq!(copy(&h, "two"), None);
}

/// The ledger is read, changed and saved under one lock.
#[test]
fn an_import_and_a_follow_never_write_the_ledger_at_once() {
    let (h, p) = following(&["one"]);
    let held = Lock::acquire(&h.home.path().join("data/import.lock")).unwrap();
    let follow: &[&str] = &["memory", "run"];
    let vault = tempfile::tempdir().unwrap();
    fs::write(vault.path().join("a.md"), "a\n").unwrap();
    let import: &[&str] = &[
        "import",
        "learning-loop",
        "--from",
        vault.path().to_str().unwrap(),
    ];
    let mut waiting: Vec<_> = [follow, import]
        .into_iter()
        .map(|args| {
            crate::confined(&crate::built(), h.user.path())
                .args(args)
                .env("BRAIN_HOME", h.home.path())
                .env_remove("ORT_DYLIB_PATH")
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    std::thread::sleep(Duration::from_millis(700));
    for child in &mut waiting {
        assert!(child.try_wait().unwrap().is_none(), "ran under a held lock");
    }
    drop(held);
    for child in &mut waiting {
        assert!(child.wait().unwrap().success());
    }
    assert!(p.file("one").exists());
}

#[test]
fn a_sync_pass_is_traced() {
    let (h, p) = following(&["one"]);
    let store = omit_agent_trace::Store::open(&h.home.path().join("data/traces.db")).unwrap();
    let runs = || {
        store
            .runs()
            .unwrap()
            .into_iter()
            .filter(|r| r.name == "memory follow")
            .collect::<Vec<_>>()
    };
    assert_eq!(runs().len(), 1);
    pass(&h);
    assert_eq!(runs().len(), 1, "a pass that changes nothing is not traced");
    p.write("one", "one second");
    pass(&h);
    let spans = store.spans(&runs()[0].id).unwrap();
    let names: Vec<_> = spans.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["update", "source"]);
    let file = format!("file:{}", p.file("one").canonicalize().unwrap().display());
    assert!(spans[1].sources.contains(&file), "{:?}", spans[1].sources);
    assert!(spans[1].sources.iter().any(|s| s.starts_with("note:")));
}

/// A copy made before the ledger kept the source folder could be from anywhere.
#[test]
fn a_copy_of_unknown_origin_is_never_archived() {
    let (h, p) = following(&["one", "two"]);
    let path = h.home.path().join("data/import-ledger.json");
    let mut ledger: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    for entry in ledger.as_object_mut().unwrap().values_mut() {
        let entry = entry.as_object_mut().unwrap();
        entry.remove("from");
        entry.remove("vault");
    }
    fs::write(&path, ledger.to_string()).unwrap();
    p.remove("one");
    pass(&h);
    pass(&h);
    pass(&h);
    assert!(copy(&h, "one").is_some());
}

/// The archiving pass records what it did without the words it took away.
#[test]
fn a_pass_that_archives_keeps_its_trace() {
    let (h, p) = following(&["one", "two"]);
    p.remove("one");
    pass(&h);
    pass(&h);
    let store = omit_agent_trace::Store::open(&h.home.path().join("data/traces.db")).unwrap();
    let runs: Vec<_> = store
        .runs()
        .unwrap()
        .into_iter()
        .filter(|r| r.name == "memory follow")
        .collect();
    let spans: Vec<_> = runs
        .iter()
        .map(|r| store.spans(&r.id).unwrap())
        .find(|spans| spans.iter().any(|s| s.name == "archive"))
        .expect("a run that archived");
    assert!(!format!("{spans:?}").contains("one first"), "{spans:?}");
}

#[cfg(unix)]
mod renamed {
    use std::os::unix::fs::symlink;

    use super::*;

    /// Moves `-proj/memory` to `-new/memory` and leaves a link behind.
    fn rename_project(p: &Projects) {
        let new = p.path().join("-new");
        fs::create_dir_all(&new).unwrap();
        fs::rename(p.path().join("-proj/memory"), new.join("memory")).unwrap();
        symlink(new.join("memory"), p.path().join("-proj/memory")).unwrap();
    }

    fn new_source(p: &Projects, text: &str) {
        fs::write(
            p.path().join("-new/memory/one.md"),
            format!("---\nname: one\ndescription: {text}\ntype: project\n---\n"),
        )
        .unwrap();
    }

    fn new_copy(h: &Home) -> Option<String> {
        fs::read_to_string(h.vault.path().join("working-memory/-new/one.md")).ok()
    }

    fn hits(h: &Home, query: &str) -> usize {
        h.json(&["search", "--json", query])["hits"]
            .as_array()
            .unwrap()
            .len()
    }

    #[test]
    fn a_memory_folder_left_behind_a_link_moves_its_copies() {
        let (h, p) = following(&["one"]);
        let before = copy(&h, "one").unwrap();
        rename_project(&p);
        pass(&h);
        assert_eq!(new_copy(&h), Some(before));
        assert_eq!(copy(&h, "one"), None);
        assert!(!archived(&h, "one"), "moved, not archived");
        assert_eq!(hits(&h, "first"), 1);
        new_source(&p, "one second");
        pass(&h);
        pass(&h);
        assert!(new_copy(&h).unwrap().contains("one second"));
        assert_eq!(copy(&h, "one"), None);
    }

    /// As after a one-time import, whose ledger names no source folder.
    #[test]
    fn a_renamed_project_moves_copies_of_unknown_origin() {
        let (h, p) = following(&["one"]);
        let path = h.home.path().join("data/import-ledger.json");
        let mut ledger: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        for entry in ledger.as_object_mut().unwrap().values_mut() {
            let entry = entry.as_object_mut().unwrap();
            entry.remove("from");
            entry.remove("vault");
        }
        fs::write(&path, ledger.to_string()).unwrap();
        rename_project(&p);
        pass(&h);
        assert!(new_copy(&h).unwrap().contains("one first"));
        assert_eq!(copy(&h, "one"), None);
    }

    /// The move can come before brain follows anything: a one-time import by a release with no
    /// follow, the project renamed with a link left behind, and only then the first pass.
    #[test]
    fn a_project_moved_between_the_import_and_the_first_follow_is_the_same_notes() {
        let h = Home::new();
        h.init();
        let p = Projects::new();
        for name in ["one", "two", "three"] {
            p.write(name, &format!("{name} first"));
        }
        import(&h, p.path());
        // The ledger as the release without follow wrote it: no source folder, no vault.
        let path = h.home.path().join("data/import-ledger.json");
        let mut ledger: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        for entry in ledger.as_object_mut().unwrap().values_mut() {
            let entry = entry.as_object_mut().unwrap();
            entry.remove("from");
            entry.remove("vault");
        }
        fs::write(&path, ledger.to_string()).unwrap();
        let before = ["one", "two", "three"].map(|n| copy(&h, n).unwrap());
        fs::create_dir_all(p.path().join("-new")).unwrap();
        fs::rename(p.path().join("-proj/memory"), p.path().join("-new/memory")).unwrap();
        symlink("../-new/memory", p.path().join("-proj/memory")).unwrap();
        // Changed since the import, and written since the import.
        new_source(&p, "one second");
        fs::write(p.path().join("-new/memory/four.md"), "four first\n").unwrap();
        let links = tempfile::tempdir().unwrap();
        let link = links.path().join("projects");
        symlink(p.path(), &link).unwrap();
        let said = h.run(&["memory", "follow", link.to_str().unwrap()]);
        assert!(
            said.contains("1 copied, 1 updated, 0 archived, 3 moved"),
            "{said}"
        );
        assert!(said.contains("0 skipped"), "the link is not news: {said}");
        let new = |n: &str| {
            fs::read_to_string(h.vault.path().join(format!("working-memory/-new/{n}.md"))).unwrap()
        };
        assert_eq!(
            [new("two"), new("three")],
            [before[1].clone(), before[2].clone()]
        );
        let id = |text: &str| text.lines().nth(1).unwrap().to_string();
        assert_eq!(id(&new("one")), id(&before[0]));
        assert!(new("one").contains("one second"));
        assert!(!h.vault.path().join("working-memory/-proj/one.md").exists());
        for query in ["second", "two", "three"] {
            assert_eq!(hits(&h, query), 1, "{query}");
        }
        for _ in 0..2 {
            let said = pass(&h);
            assert!(
                said.contains("0 copied, 0 updated, 0 archived, 0 moved"),
                "{said}"
            );
        }
    }

    /// A pass killed after it moved a copy and before it saved the ledger.
    #[test]
    fn a_rename_cut_short_is_finished_by_the_next_pass() {
        let (h, p) = following(&["one"]);
        rename_project(&p);
        let moved = h.vault.path().join("working-memory/-new");
        fs::create_dir_all(&moved).unwrap();
        fs::rename(copy_path(h.vault.path(), "one"), moved.join("one.md")).unwrap();
        pass(&h);
        new_source(&p, "one second");
        let said = pass(&h);
        assert!(said.contains("1 updated"), "{said}");
        assert!(new_copy(&h).unwrap().contains("one second"));
    }

    #[test]
    fn an_edited_or_removed_copy_stays_so_after_a_rename() {
        let (h, p) = following(&["one", "two"]);
        h.put("working-memory/-proj/one.md", "my own words\n");
        fs::remove_file(copy_path(h.vault.path(), "two")).unwrap();
        rename_project(&p);
        pass(&h);
        assert!(new_copy(&h).unwrap().ends_with("my own words\n"));
        assert!(!h.vault.path().join("working-memory/-new/two.md").exists());
    }

    /// Both names were copied before the old one became a link: one copy is left in search.
    #[test]
    fn a_second_copy_of_a_renamed_project_leaves_search() {
        let (h, p) = following(&["one"]);
        fs::create_dir_all(p.path().join("-new/memory")).unwrap();
        new_source(&p, "one first");
        pass(&h);
        assert!(new_copy(&h).is_some());
        fs::remove_dir_all(p.path().join("-proj/memory")).unwrap();
        symlink(p.path().join("-new/memory"), p.path().join("-proj/memory")).unwrap();
        pass(&h);
        assert_eq!(copy(&h, "one"), None);
        assert!(archived(&h, "one"));
        assert!(new_copy(&h).is_some());
    }

    #[test]
    fn a_link_that_leads_out_of_the_followed_folder_changes_nothing() {
        let (h, p) = following(&["one"]);
        let elsewhere = tempfile::tempdir().unwrap();
        let memory = elsewhere.path().join("memory");
        fs::rename(p.path().join("-proj/memory"), &memory).unwrap();
        symlink(&memory, p.path().join("-proj/memory")).unwrap();
        // Something else to read, so the folder is not taken for an empty one.
        fs::create_dir_all(p.path().join("-other/memory")).unwrap();
        fs::write(p.path().join("-other/memory/x.md"), "x\n").unwrap();
        pass(&h);
        pass(&h);
        assert!(copy(&h, "one").unwrap().contains("one first"));
    }

    #[test]
    fn a_link_to_the_projects_folder_is_followed_as_what_it_points_at() {
        let h = Home::new();
        h.init();
        let p = Projects::new();
        p.write("one", "one first");
        let links = tempfile::tempdir().unwrap();
        let link = links.path().join("projects");
        symlink(p.path(), &link).unwrap();
        h.run(&["memory", "follow", link.to_str().unwrap()]);
        assert!(copy(&h, "one").is_some());
        // The link going does not: what it pointed at is what is followed.
        fs::remove_file(&link).unwrap();
        p.write("one", "one second");
        pass(&h);
        assert!(copy(&h, "one").unwrap().contains("one second"));
    }
}

#[test]
fn a_followed_copy_keeps_its_sources_date() {
    let h = Home::new();
    h.init();
    let p = Projects::new();
    p.write("one", "one first");
    crate::set_changed(&p.file("one"), "2026-03-05T12:00:00Z");
    follow(&h, &p);
    let at = || crate::changed_at(&copy_path(h.vault.path(), "one"));
    assert_eq!(at(), crate::changed_at(&p.file("one")));
    p.write("one", "one second");
    crate::set_changed(&p.file("one"), "2026-04-06T12:00:00Z");
    pass(&h);
    assert_eq!(at(), crate::changed_at(&p.file("one")));
}

/// A copy made before copies took their source's date says when brain copied it, which is later
/// than the words are.
#[test]
fn a_pass_dates_an_older_copy_back_and_never_forward() {
    let (h, p) = following(&["one"]);
    let (source, copy) = (p.file("one"), copy_path(h.vault.path(), "one"));
    crate::set_changed(&source, "2026-03-05T12:00:00Z");
    pass(&h);
    assert_eq!(crate::changed_at(&copy), crate::changed_at(&source));
    // Touched, as a move or a checkout does, with the words as they were.
    crate::set_changed(&source, "2026-06-07T12:00:00Z");
    pass(&h);
    assert!(crate::changed_at(&copy) < crate::changed_at(&source));
}

#[test]
fn a_copy_whose_source_is_deleted_keeps_its_date() {
    let h = Home::new();
    h.init();
    let p = Projects::new();
    p.write("one", "one first");
    p.write("two", "two first");
    crate::set_changed(&p.file("one"), "2026-03-05T12:00:00Z");
    import(&h, p.path());
    let copied = copy_path(h.vault.path(), "one");
    let before = crate::changed_at(&copied);
    p.remove("one");
    let said = follow(&h, &p);
    assert!(said.contains("0 skipped"), "{said}");
    assert_eq!(crate::changed_at(&copied), before);
}

/// Two projects each with a memory of one name, the old one's folder then linked to the other's:
/// neither's words are lost.
#[cfg(unix)]
#[test]
fn two_memories_of_one_name_keep_their_words_when_the_projects_are_linked() {
    let (h, p) = following(&["one"]);
    let other = p.path().join("-new/memory");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("one.md"), "another memory entirely\n").unwrap();
    pass(&h);
    fs::remove_dir_all(p.path().join("-proj/memory")).unwrap();
    std::os::unix::fs::symlink(&other, p.path().join("-proj/memory")).unwrap();
    pass(&h);
    pass(&h);
    pass(&h);
    let records = fs::read_to_string(h.home.path().join("data/follow-archive.json")).unwrap();
    assert!(records.contains("memory/-proj/one.md"), "{records}");
    // Wherever brain keeps them: the one in the vault or its archive, the live one in search.
    let mut dirs = vec![h.vault.path().to_path_buf()];
    let mut files = Vec::new();
    while let Some(dir) = dirs.pop() {
        for e in fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
            if e.is_dir() {
                dirs.push(e);
            } else {
                files.push(fs::read_to_string(e).unwrap_or_default());
            }
        }
    }
    assert!(files.iter().any(|text| text.contains("one first")));
    let found = h.json(&["search", "--json", "entirely"]);
    assert_eq!(found["hits"].as_array().unwrap().len(), 1, "{found}");
}

#[cfg(unix)]
mod links {
    use std::os::unix::fs::symlink;

    use super::*;

    /// The memories of `-proj`, copied under `-new` too, with other words.
    fn also_under_new(p: &Projects, names: &[String]) {
        let new = p.path().join("-new/memory");
        fs::create_dir_all(&new).unwrap();
        for name in names {
            fs::write(
                new.join(format!("{name}.md")),
                format!("other words {name}\n"),
            )
            .unwrap();
        }
    }

    fn link_old_to_new(p: &Projects) {
        fs::remove_dir_all(p.path().join("-proj/memory")).unwrap();
        symlink(p.path().join("-new/memory"), p.path().join("-proj/memory")).unwrap();
    }

    /// Every markdown file's text anywhere in the vault, the archive included.
    fn vault_texts(h: &Home) -> Vec<String> {
        let mut dirs = vec![h.vault.path().to_path_buf()];
        let mut texts = Vec::new();
        while let Some(dir) = dirs.pop() {
            for e in fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
                if e.is_dir() {
                    dirs.push(e);
                } else {
                    texts.push(fs::read_to_string(e).unwrap_or_default());
                }
            }
        }
        texts
    }

    /// A person tidies away the second copy, then links: the old copy is the only one left.
    #[test]
    fn a_copy_that_is_the_only_one_left_is_moved_not_archived() {
        let (h, p) = following(&["one"]);
        fs::create_dir_all(p.path().join("-new/memory")).unwrap();
        fs::copy(p.file("one"), p.path().join("-new/memory/one.md")).unwrap();
        pass(&h);
        let second = h.vault.path().join("working-memory/-new/one.md");
        fs::remove_file(&second).unwrap();
        link_old_to_new(&p);
        pass(&h);
        pass(&h);
        assert!(second.exists());
        assert!(!archived(&h, "one"));
    }

    /// Two memories of one name with different words, one copy tidied away: neither the move nor
    /// anything after it writes over the other's words.
    #[test]
    fn a_move_never_writes_over_a_memorys_words() {
        let (h, p) = following(&["one"]);
        also_under_new(&p, &["one".to_string()]);
        pass(&h);
        fs::remove_file(h.vault.path().join("working-memory/-new/one.md")).unwrap();
        link_old_to_new(&p);
        for _ in 0..3 {
            pass(&h);
        }
        assert!(vault_texts(&h).iter().any(|t| t.contains("one first")));
        let records = fs::read_to_string(h.home.path().join("data/follow-archive.json")).unwrap();
        assert!(records.contains("memory/-proj/one.md"), "{records}");
        let ledger = fs::read_to_string(h.home.path().join("data/import-ledger.json")).unwrap();
        assert!(!ledger.contains("memory/-proj/one.md"), "{ledger}");
        assert!(
            !h.vault.path().join("working-memory/-new/one.md").exists(),
            "a removed copy stays removed"
        );
    }

    /// A memory folder linked to a disk of its own, and the disk goes away for a while.
    #[test]
    fn a_link_whose_target_goes_away_archives_nothing() {
        let (h, p) = following(&["one"]);
        fs::create_dir_all(p.path().join("-other/memory")).unwrap();
        fs::write(p.path().join("-other/memory/x.md"), "x\n").unwrap();
        let disk = tempfile::tempdir().unwrap();
        let away = disk.path().join("memory");
        fs::rename(p.path().join("-proj/memory"), &away).unwrap();
        symlink(&away, p.path().join("-proj/memory")).unwrap();
        pass(&h);
        fs::rename(&away, disk.path().join("unplugged")).unwrap();
        for _ in 0..3 {
            pass(&h);
        }
        assert!(copy(&h, "one").is_some());
        assert!(!archived(&h, "one"));
    }
}

/// Whoever reads a run is told which of its notes are archived.
#[test]
fn a_call_that_named_an_archived_memory_says_so() {
    let (h, p) = following(&["one", "two"]);
    let text = copy(&h, "one").unwrap();
    let id = text.lines().find_map(|l| l.strip_prefix("id: ")).unwrap();
    let mut m = super::mcp::Mcp::start(&h);
    m.text("search_my_brain", serde_json::json!({"query": "one first"}));
    super::calls::written(&h, 1);
    drop(m);
    let calls = || h.json(&["calls", "--json"])[0].clone();
    let before = calls();
    let named = before["notes"].as_array().unwrap();
    assert!(named.iter().any(|n| n == id), "{before}");
    assert_eq!(before["archived"], serde_json::json!([]), "{before}");
    p.remove("one");
    pass(&h);
    pass(&h);
    assert!(archived(&h, "one"));
    let after = calls();
    assert_eq!(after["archived"], serde_json::json!([id]), "{after}");
    let said = h.run(&["calls"]);
    assert!(said.trim_end().ends_with("(1 archived)"), "{said}");
    // An index that cannot say is no answer.
    let index = rusqlite::Connection::open(h.index_db()).unwrap();
    let rename = |from: &str, to: &str| {
        let sql = format!("ALTER TABLE notes RENAME COLUMN {from} TO {to}");
        index.execute_batch(&sql).unwrap();
    };
    rename("note", "aside");
    h.brain().args(["calls"]).assert().failure();
    rename("aside", "note");
    // The records still name it once it is back; the index holding it says it is not archived.
    p.write("one", "one first");
    pass(&h);
    assert_eq!(copy(&h, "one"), Some(text.clone()));
    assert_eq!(calls()["archived"], serde_json::json!([]));
}

/// What `brain search` shows of the copy `name`, if anything.
fn found(h: &Home, name: &str) -> bool {
    h.run(&["search", "kiln"])
        .contains(&format!("working-memory/-proj/{name}.md"))
}

/// A memory that holds a key: one line beside it, and the key.
fn keyed_text() -> String {
    format!("kept by the door, DB_PASSWORD={}", "q7".repeat(6))
}

#[test]
fn a_memory_holding_a_key_is_copied_as_a_note_that_holds_none_of_it() {
    let h = Home::new();
    h.init();
    let p = Projects::new();
    p.write("plain", "kiln hours");
    p.write("keyed", &keyed_text());
    follow(&h, &p);
    let stub = copy(&h, "keyed").unwrap();
    for held in ["kept by the door", &"q7".repeat(6), "DB_PASSWORD"] {
        assert!(!stub.contains(held), "{held}: {stub}");
    }
    let source = p.file("keyed").canonicalize().unwrap();
    for says in [
        "visibility: private",
        "withheld: credential",
        "brain did not copy this memory",
        &source.display().to_string(),
    ] {
        assert!(stub.contains(says), "{says}: {stub}");
    }
    assert!(found(&h, "plain"));
    assert!(!found(&h, "keyed"));
    let said = h.run(&["status"]);
    assert!(
        said.contains("not searched: working-memory/-proj/keyed.md"),
        "{said}"
    );
    // The next pass leaves the stub as it is.
    assert!(pass(&h).contains("0 copied, 0 updated"));
}

/// Rewrites what the ledger records of one copy, to leave things as another brain would have.
fn record(h: &Home, name: &str, field: &str, bytes: &str) {
    use sha2::{Digest, Sha256};
    let path = h.home.path().join("data/import-ledger.json");
    let mut ledger: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let hash: String = Sha256::digest(bytes.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    ledger[format!("memory/-proj/{name}.md")][field] = hash.into();
    fs::write(&path, ledger.to_string()).unwrap();
}

/// An earlier release copied a keyed memory whole. brain takes the words back out of a copy it
/// made, and never out of one the person has written in.
#[test]
fn a_whole_copy_of_a_keyed_memory_is_rewritten_unless_the_person_edited_it() {
    let (h, _p) = keyed(&["ours".to_string(), "theirs".to_string()]);
    let whole = format!("---\nvisibility: private\n---\n{}\n", keyed_text());
    for name in ["ours", "theirs"] {
        fs::write(copy_path(h.vault.path(), name), &whole).unwrap();
    }
    record(&h, "ours", "dst_hash", &whole);
    let said = pass(&h);
    assert!(said.contains("1 updated"), "{said}");
    // The edited one's source has not changed, so there is nothing to say of it.
    assert!(said.contains("0 kept as they are"), "{said}");
    assert!(copy(&h, "ours").unwrap().contains("withheld: credential"));
    assert_eq!(copy(&h, "theirs").unwrap(), whole);
}

/// A rule that stops matching a memory gives its words back, though the memory did not change.
#[test]
fn a_stub_whose_source_holds_no_key_is_copied_again() {
    let (h, p) = keyed(&["one".to_string()]);
    p.write("one", "kiln hours are on the wall");
    record(
        &h,
        "one",
        "src_hash",
        &fs::read_to_string(p.file("one")).unwrap(),
    );
    let said = pass(&h);
    assert!(said.contains("1 updated"), "{said}");
    assert!(
        copy(&h, "one")
            .unwrap()
            .contains("kiln hours are on the wall")
    );
}

/// The writer is held, so no index pass runs to purge what the stub replaced.
#[test]
fn a_stub_written_over_a_copy_purges_what_traces_kept_of_it() {
    let h = Home::new();
    h.init();
    let p = Projects::new();
    p.write("one", "the glaze shelf is by the window");
    let _writer = Lock::acquire(&h.home.path().join("data/writer.lock")).unwrap();
    follow(&h, &p);
    assert!(traced(&h).contains("glaze shelf"), "{}", traced(&h));
    p.write("one", &keyed_text());
    pass(&h);
    assert!(!traced(&h).contains("glaze shelf"), "{}", traced(&h));
}

/// What a person wrote in a stub is theirs: brain leaves it, and says how to have it searched.
#[test]
fn a_stub_the_person_wrote_in_is_kept_and_can_be_searched() {
    let (h, p) = keyed(&["one".to_string()]);
    let stub = copy(&h, "one").unwrap();
    assert!(stub.contains("delete its `withheld` line"), "{stub}");
    let mine = format!("{stub}\nthe spare is in the blue drawer\n");
    fs::write(copy_path(h.vault.path(), "one"), &mine).unwrap();
    let said = pass(&h);
    assert!(said.contains("0 updated"), "{said}");
    assert!(said.contains("0 kept as they are"), "{said}");
    let status = h.run(&["status"]);
    assert!(status.contains("any `withheld` line"), "{status}");
    p.write("one", "kiln hours are on the wall");
    pass(&h);
    assert_eq!(copy(&h, "one").unwrap(), mine);
    fs::write(
        copy_path(h.vault.path(), "one"),
        mine.replace("withheld: credential\n", ""),
    )
    .unwrap();
    h.run(&["index"]);
    assert!(h.run(&["search", "blue drawer"]).contains("one.md"));
}

/// The stub names where to take the key out, so it follows the memory to another folder.
#[test]
fn a_stub_names_the_folder_now_followed() {
    let (h, p) = keyed(&["one".to_string()]);
    let moved = Projects::new();
    fs::create_dir_all(moved.file("one").parent().unwrap()).unwrap();
    fs::copy(p.file("one"), moved.file("one")).unwrap();
    follow(&h, &moved);
    let now = moved.file("one").canonicalize().unwrap();
    let stub = copy(&h, "one").unwrap();
    assert!(stub.contains(&now.display().to_string()), "{stub}");
    assert!(pass(&h).contains("0 copied, 0 updated"));
}

/// An archived memory that comes back holding a key takes its earlier words out of the traces.
#[test]
fn a_memory_back_with_a_key_purges_what_traces_kept_of_it() {
    let h = Home::new();
    h.init();
    let p = Projects::new();
    p.write("one", "the glaze shelf is by the window");
    p.write("other", "kiln hours");
    let _writer = Lock::acquire(&h.home.path().join("data/writer.lock")).unwrap();
    follow(&h, &p);
    p.remove("one");
    pass(&h);
    pass(&h);
    assert!(archived(&h, "one"));
    p.write("one", &keyed_text());
    pass(&h);
    assert!(copy(&h, "one").unwrap().contains("withheld: credential"));
    assert!(!traced(&h).contains("glaze shelf"), "{}", traced(&h));
}

/// Every reply the traces hold.
fn traced(h: &Home) -> String {
    let store = omit_agent_trace::Store::open(&h.home.path().join("data/traces.db")).unwrap();
    store
        .runs()
        .unwrap()
        .iter()
        .flat_map(|run| store.spans(&run.id).unwrap())
        .map(|span| format!("{:?}", span.response))
        .collect()
}

#[test]
fn a_memory_with_its_key_removed_is_searched_again() {
    let h = Home::new();
    h.init();
    let p = Projects::new();
    p.write(
        "keyed",
        &format!("kiln login DB_PASSWORD={}", "q7".repeat(6)),
    );
    follow(&h, &p);
    assert!(!found(&h, "keyed"));
    p.write("keyed", "kiln login is kept in the safe");
    pass(&h);
    assert!(found(&h, "keyed"));
}

/// `names` as memories holding a credential, followed.
fn keyed(names: &[String]) -> (Home, Projects) {
    let h = Home::new();
    h.init();
    let p = Projects::new();
    for name in names {
        p.write(
            name,
            &format!(
                "the kiln log is kept by the door, DB_PASSWORD={}",
                "q7".repeat(6)
            ),
        );
    }
    follow(&h, &p);
    (h, p)
}

#[test]
fn status_names_what_it_withheld() {
    let (h, _p) = keyed(&["one".to_string()]);
    let said = h.run(&["status"]);
    assert!(
        said.contains("not searched: working-memory/-proj/one.md"),
        "{said}"
    );
    assert!(
        said.contains("take the key out of its source memory"),
        "{said}"
    );
    let v = h.json(&["status", "--json"]);
    assert_eq!(
        v["withheld"],
        serde_json::json!(["working-memory/-proj/one.md"])
    );
    assert_eq!(v["index_behind"], false);
}

#[test]
fn status_names_ten_withheld_and_counts_the_rest() {
    let names: Vec<String> = (0..12).map(|n| format!("note-{n:02}")).collect();
    let (h, _p) = keyed(&names);
    let said = h.run(&["status"]);
    assert_eq!(said.matches("not searched: ").count(), 10, "{said}");
    assert!(
        said.contains("and 2 more (`brain status --json` lists them)"),
        "{said}"
    );
    assert_eq!(
        h.json(&["status", "--json"])["withheld"]
            .as_array()
            .unwrap()
            .len(),
        12
    );
}

#[test]
fn status_says_when_another_brain_built_the_index() {
    let (h, _p) = keyed(&["one".to_string()]);
    let line = "the index was built by another version of brain";
    assert!(!h.run(&["status"]).contains(line));
    rusqlite::Connection::open(h.index_db())
        .unwrap()
        // As one left by a newer brain and read after going back.
        .execute("UPDATE meta SET value = '99' WHERE key = 'rules'", [])
        .unwrap();
    let said = h.run(&["status"]);
    let said = said
        .lines()
        .find(|l| l.starts_with(line))
        .expect("the line");
    // `brain start` refuses where there is no login item.
    assert_eq!(
        said.contains("`brain start`"),
        brain_platform::service::SUPPORTED,
        "{said}"
    );
    assert_eq!(h.json(&["status", "--json"])["index_behind"], true);
    h.run(&["index"]);
    assert!(!h.run(&["status"]).contains(line));
}

#[test]
fn the_follow_trace_keeps_no_text_of_a_withheld_copy() {
    let (h, _p) = keyed(&["one".to_string()]);
    let replies = traced(&h);
    assert!(
        replies.contains("withheld: looks like it holds a credential"),
        "{replies}"
    );
    assert!(!replies.contains("kept by the door"), "{replies}");
}

/// A file name may hold a line break, which would pass for a line of brain's own.
#[cfg(unix)]
#[test]
fn status_keeps_a_withheld_name_on_one_line() {
    let (h, _p) = keyed(&["one\ndaemon: stopped".to_string()]);
    let said = h.run(&["status"]);
    assert!(
        said.contains("not searched: working-memory/-proj/one daemon: stopped.md"),
        "{said}"
    );
}

/// An index built before the credential rule widened is read again: a row it kept for a copy that
/// now holds a key goes, though the file looks unchanged.
#[test]
fn an_index_from_before_a_rule_change_drops_what_now_holds_a_key() {
    let h = Home::new();
    h.init();
    let key = "q7".repeat(6);
    let keyed = format!("password:\n\n{key}\n");
    let clean = format!("{:<1$}\n", "plover plover", keyed.len() - 1);
    h.put("working-memory/-p/a.md", &clean);
    h.run(&["index"]);
    assert!(h.run(&["search", "plover"]).contains("a.md"));
    let path = h.vault.path().join("working-memory/-p/a.md");
    let before = std::fs::metadata(&path).unwrap().modified().unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    // The same size and time, as a file the rule alone now reads differently.
    let pad = text.len() - keyed.len();
    std::fs::write(&path, format!("{keyed}{}", " ".repeat(pad))).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(before)
        .unwrap();
    rusqlite::Connection::open(h.index_db())
        .unwrap()
        .execute("UPDATE meta SET value = '6' WHERE key = 'rules'", [])
        .unwrap();
    h.run(&["index"]);
    assert!(!h.run(&["search", "plover"]).contains("a.md"));
}

/// A real folder under `root`, and the name Claude Code would give its project.
fn work_folder(root: &Path, rel: &str) -> (PathBuf, String) {
    let folder = root.join(rel);
    fs::create_dir_all(&folder).unwrap();
    let name = project_name(&folder.canonicalize().unwrap());
    (folder, name)
}

fn skip(h: &Home, folder: &Path) {
    h.run(&["transcripts", "skip", folder.to_str().unwrap()]);
}

#[cfg(unix)]
#[test]
fn a_left_out_folder_gives_no_memory() {
    let work = tempfile::tempdir().unwrap();
    let (kiln, kiln_project) = work_folder(work.path(), "kiln");
    let (_, below) = work_folder(work.path(), "kiln/glazes");
    let (_, sibling) = work_folder(work.path(), "glaze");
    let (h, p) = following(&[]);
    for project in [&kiln_project, &below, &sibling] {
        p.write_in(project, "one", "one first");
    }
    let link = work.path().join("by-link");
    std::os::unix::fs::symlink(&kiln, &link).unwrap();
    skip(&h, &link);
    let said = pass(&h);
    assert_eq!(copy_in(&h, &kiln_project, "one"), None);
    assert_eq!(copy_in(&h, &below, "one"), None);
    assert!(copy_in(&h, &sibling, "one").is_some());
    let line = format!("skipped: memory/{kiln_project}: left out: ");
    let folder = kiln.canonicalize().unwrap();
    assert!(
        said.lines()
            .any(|l| l.starts_with(&line) && l.ends_with(folder.to_str().unwrap())),
        "{said}"
    );
}

#[test]
fn an_import_leaves_out_a_left_out_folder() {
    let work = tempfile::tempdir().unwrap();
    let (kiln, kiln_project) = work_folder(work.path(), "kiln");
    let h = Home::new();
    h.init();
    let p = Projects::new();
    p.write_in(&kiln_project, "one", "one first");
    p.write("two", "two first");
    skip(&h, &kiln);
    import(&h, p.path());
    assert_eq!(copy_in(&h, &kiln_project, "one"), None);
    assert!(copy(&h, "two").is_some());
}

#[cfg(unix)]
#[test]
fn a_left_out_project_is_reported_before_its_links() {
    let work = tempfile::tempdir().unwrap();
    let (kiln, linked) = work_folder(work.path(), "kiln");
    let (shed, bare) = work_folder(work.path(), "shed");
    let (h, p) = following(&["one"]);
    fs::create_dir_all(p.path().join(&linked)).unwrap();
    std::os::unix::fs::symlink(
        p.path().join("-proj/memory"),
        p.path().join(&linked).join("memory"),
    )
    .unwrap();
    fs::create_dir_all(p.path().join(&bare)).unwrap();
    skip(&h, &kiln);
    skip(&h, &shed);
    let said = pass(&h);
    for project in [linked, bare] {
        let line = format!("skipped: memory/{project}: left out: ");
        assert!(said.lines().any(|l| l.starts_with(&line)), "{said}");
    }
    assert!(!said.contains("link:"), "{said}");
}

#[test]
fn no_sessions_store_leaves_nothing_out_and_makes_none() {
    let (h, p) = following(&[]);
    p.write("one", "one first");
    pass(&h);
    assert!(copy(&h, "one").is_some());
    assert!(!h.home.path().join("data/transcripts.db").exists());
}

#[test]
fn an_unreadable_skip_list_copies_nothing() {
    let (h, p) = following(&["one"]);
    p.write("two", "two first");
    fs::write(
        h.home.path().join("data/brain.db"),
        "not a database".repeat(300),
    )
    .unwrap();
    let out = h.brain().args(["memory", "run"]).output().unwrap();
    assert!(!out.status.success());
    assert_eq!(copy(&h, "two"), None);
}

/// A followed folder whose one project is a real folder's, so it can be left out.
fn following_a_folder(work: &Path, names: &[&str]) -> (Home, Projects, PathBuf, String) {
    let (kiln, project) = work_folder(work, "kiln");
    let (h, p) = following(&[]);
    for name in names {
        p.write_in(&project, name, &format!("{name} first"));
    }
    pass(&h);
    (h, p, kiln, project)
}

#[test]
fn skipping_a_folder_archives_the_memory_it_gave() {
    let work = tempfile::tempdir().unwrap();
    let (h, _p, kiln, project) = following_a_folder(work.path(), &["one"]);
    assert!(copy_in(&h, &project, "one").is_some());
    skip(&h, &kiln);
    let said = pass(&h);
    assert!(said.contains("1 archived"), "{said}");
    assert!(archived_in(&h, &project, "one"));
    assert_eq!(copy_in(&h, &project, "one"), None);
    let found = h.json(&["search", "--json", "first"]);
    assert_eq!(found["hits"].as_array().unwrap().len(), 0, "{found}");
}

#[test]
fn an_edited_copy_survives_its_folder_being_left_out() {
    let work = tempfile::tempdir().unwrap();
    let (h, _p, kiln, project) = following_a_folder(work.path(), &["one"]);
    let rel = format!("working-memory/{project}/one.md");
    h.put(&rel, "my own words\n");
    skip(&h, &kiln);
    let said = pass(&h);
    assert!(
        copy_in(&h, &project, "one")
            .unwrap()
            .ends_with("my own words\n")
    );
    assert!(said.contains(&format!("kept as it is: {rel}")), "{said}");
}

#[test]
fn an_unskipped_folder_gives_its_memory_again() {
    let work = tempfile::tempdir().unwrap();
    let (h, p, kiln, project) = following_a_folder(work.path(), &["one"]);
    skip(&h, &kiln);
    pass(&h);
    assert!(archived_in(&h, &project, "one"));
    assert_eq!(copy_in(&h, &project, "one"), None);
    p.write_in(&project, "one", "one second");
    h.run(&["transcripts", "unskip", kiln.to_str().unwrap()]);
    pass(&h);
    let back = copy_in(&h, &project, "one").unwrap();
    assert!(back.contains("one second"), "{back}");
}

#[test]
fn a_left_out_project_beside_a_gone_one_is_archived_alone() {
    let work = tempfile::tempdir().unwrap();
    let (h, p, kiln, project) = following_a_folder(work.path(), &["one"]);
    p.write("two", "two first");
    p.write("three", "three first");
    pass(&h);
    p.remove("two");
    skip(&h, &kiln);
    pass(&h);
    assert!(archived_in(&h, &project, "one"));
    assert!(copy(&h, "two").is_some(), "missing once is not gone");
}

#[test]
fn a_vanished_folder_still_bails_beside_a_left_out_project() {
    let work = tempfile::tempdir().unwrap();
    let (h, p, kiln, project) = following_a_folder(work.path(), &["one"]);
    p.write("two", "two first");
    pass(&h);
    fs::remove_dir_all(p.path().join("-proj")).unwrap();
    skip(&h, &kiln);
    for _ in 0..2 {
        let out = h.brain().args(["memory", "run"]).output().unwrap();
        assert!(!out.status.success(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("holds no memory file"));
        assert!(copy(&h, "two").is_some());
        // What the person left out goes whatever else is missing.
        assert_eq!(copy_in(&h, &project, "one"), None);
        assert!(archived_in(&h, &project, "one"));
    }
}

#[test]
fn an_unreadable_skip_list_imports_nothing() {
    let h = Home::new();
    h.init();
    let p = Projects::new();
    p.write("one", "one first");
    let from = tempfile::tempdir().unwrap();
    fs::write(from.path().join("a.md"), "a\n").unwrap();
    fs::create_dir_all(h.home.path().join("data")).unwrap();
    fs::write(
        h.home.path().join("data/brain.db"),
        "not a database".repeat(300),
    )
    .unwrap();
    let out = h
        .brain()
        .args(["import", "learning-loop", "--from"])
        .arg(from.path())
        .arg("--memory")
        .arg(p.path())
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert_eq!(copy(&h, "one"), None);
}

#[test]
fn a_skip_list_that_is_not_a_file_copies_nothing() {
    let (h, p) = following(&["one"]);
    p.write("two", "two first");
    fs::remove_file(h.home.path().join("data/brain.db")).unwrap();
    fs::create_dir_all(h.home.path().join("data/brain.db")).unwrap();
    let out = h.brain().args(["memory", "run"]).output().unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert_eq!(copy(&h, "two"), None);
}

#[test]
fn a_memory_kept_under_another_config_folder_is_never_copied() {
    let h = Home::new();
    h.init();
    let followed = h.user.path().join(".claude/projects");
    let other = h.user.path().join(".claude-other");
    for (root, name) in [(&followed, "here"), (&other.join("projects"), "there")] {
        let memory = root.join("-proj/memory");
        fs::create_dir_all(&memory).unwrap();
        fs::write(memory.join(format!("{name}.md")), "---\nname: m\n---\n").unwrap();
    }
    h.run(&["memory", "follow", followed.to_str().unwrap()]);
    h.brain()
        .args(["memory", "run"])
        .env("CLAUDE_CONFIG_DIR", &other)
        .assert()
        .success();
    assert!(copy(&h, "here").is_some());
    assert_eq!(copy(&h, "there"), None);
}

#[test]
fn a_left_out_project_copied_from_another_followed_folder_stays() {
    let work = tempfile::tempdir().unwrap();
    let (h, _first, kiln, project) = following_a_folder(work.path(), &["one"]);
    let second = Projects::new();
    fs::create_dir_all(second.path().join(&project)).unwrap();
    second.write("two", "two first");
    follow(&h, &second);
    skip(&h, &kiln);
    pass(&h);
    assert!(copy_in(&h, &project, "one").is_some());
}

/// A memory moved under a left out project and linked back is that project's.
#[cfg(unix)]
#[test]
fn a_memory_linked_into_a_left_out_project_is_left_out_with_it() {
    let work = tempfile::tempdir().unwrap();
    let (kiln, project) = work_folder(work.path(), "kiln");
    let (h, p) = following(&["one"]);
    let moved = p.path().join(&project).join("memory");
    fs::create_dir_all(moved.parent().unwrap()).unwrap();
    fs::rename(p.path().join("-proj/memory"), &moved).unwrap();
    std::os::unix::fs::symlink(&moved, p.path().join("-proj/memory")).unwrap();
    p.write_in("-other", "two", "two first");
    skip(&h, &kiln);
    let said = pass(&h);
    assert_eq!(copy(&h, "one"), None, "{said}");
    assert!(archived(&h, "one"));
    assert!(said.contains("memory/-proj: left out: "), "{said}");
}

/// A lost pass fails, and still says what it did before it failed.
#[test]
fn a_lost_pass_says_what_it_did() {
    let work = tempfile::tempdir().unwrap();
    let (h, p, kiln, project) = following_a_folder(work.path(), &["one", "three"]);
    p.write("two", "two first");
    pass(&h);
    let edited = h.vault.path().join("working-memory").join(&project);
    fs::write(edited.join("one.md"), "mine now\n").unwrap();
    fs::remove_dir_all(p.path().join("-proj")).unwrap();
    skip(&h, &kiln);
    let out = h.brain().args(["memory", "run"]).output().unwrap();
    assert!(!out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stdout);
    for line in ["1 archived", "kept as it is: ", "skipped: memory/"] {
        assert!(said.contains(line), "{line}: {said}");
    }
}

/// A memory file moved under a left out project and linked back is that project's.
#[cfg(unix)]
#[test]
fn a_memory_file_linked_into_a_left_out_project_is_left_out_with_it() {
    let work = tempfile::tempdir().unwrap();
    let (kiln, project) = work_folder(work.path(), "kiln");
    let (h, p) = following(&["one", "two"]);
    let moved = p.path().join(&project).join("memory");
    fs::create_dir_all(&moved).unwrap();
    let from = p.path().join("-proj/memory/one.md");
    fs::rename(&from, moved.join("one.md")).unwrap();
    std::os::unix::fs::symlink(moved.join("one.md"), &from).unwrap();
    skip(&h, &kiln);
    let said = pass(&h);
    assert_eq!(copy(&h, "one"), None, "{said}");
    assert!(archived(&h, "one"));
    assert!(said.contains("memory/-proj/one.md: left out: "), "{said}");
    assert!(copy(&h, "two").is_some(), "{said}");
}

/// The daemon says why a pass failed beside what it did, as the command does.
#[test]
fn the_daemon_says_a_lost_pass_and_what_it_did() {
    let work = tempfile::tempdir().unwrap();
    let (h, p, kiln, _project) = following_a_folder(work.path(), &["one"]);
    p.write("two", "two first");
    pass(&h);
    fs::remove_dir_all(p.path().join("-proj")).unwrap();
    skip(&h, &kiln);
    let d = Daemon::start_with(&h, &[("BRAIN_TEST_FOLLOW_EVERY_MS", "100")]);
    until(
        "the lost pass said",
        || d.stderr().contains("holds no memory file"),
        || d.stderr(),
    );
    assert!(d.stderr().contains("1 archived"), "{}", d.stderr());
}
