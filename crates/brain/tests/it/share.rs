//! `brain share`: the request a person, or their AI tool, can make, and the clearing anyone may do.

use std::fs;

use brain_platform::fs::Lock;
use serde_json::Value;

use crate::Home;

/// A home over a vault with a note in `work` and one in `other`, indexed, nothing shared.
fn two() -> Home {
    let h = Home::new();
    h.init();
    h.put("work/a.md", "quokka alpha\n");
    h.put("other/b.md", "quokka bravo\n");
    h.run(&["index"]);
    h
}

fn shared_folder(h: &Home) -> Option<String> {
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .query_row("SELECT shared_folder FROM vaults", [], |r| r.get(0))
        .unwrap()
}

fn requests(h: &Home) -> std::path::PathBuf {
    h.home.path().join("data").join("requests")
}

fn request(h: &Home) -> Option<Value> {
    let raw = fs::read(requests(h).join("share.json")).ok()?;
    Some(serde_json::from_slice(&raw).unwrap())
}

/// Holds the writer's lock, as a running daemon does.
fn writer(h: &Home) -> Lock {
    Lock::acquire(
        &h.home
            .path()
            .join("data")
            .join(brain_index::files::WRITER_LOCK),
    )
    .unwrap()
}

/// What a refused `brain share` said.
fn refused(h: &Home, folder: &str) -> String {
    let out = h.brain().args(["share", folder]).output().unwrap();
    let said = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(1), "{folder}: {said}");
    assert_eq!(request(h), None, "{folder} left a request");
    said
}

fn company(h: &Home) -> String {
    h.run(&["search", "--shared-only", "quokka"])
}

#[test]
fn share_off_clears_at_once_with_no_daemon() {
    let h = two();
    h.share(Some("work"));
    assert!(company(&h).contains("work/a.md"));
    fs::create_dir_all(requests(&h)).unwrap();
    fs::write(requests(&h).join("share.json"), "{}").unwrap();
    let ran = h.home.path().join("window-ran");
    let mut off = h.brain();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let stub = h.home.path().join("window");
        fs::write(&stub, format!("#!/bin/sh\ntouch '{}'\n", ran.display())).unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
        off.env("BRAIN_TEST_DIALOG", stub);
    }
    let out = off.args(["share", "off"]).output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "nothing is shared\n"
    );
    assert_eq!(shared_folder(&h), None);
    assert!(!company(&h).contains("work/a.md"));
    assert!(!requests(&h).join("share.json").exists());
    assert!(!ran.exists());
}

#[cfg(target_os = "macos")]
#[test]
fn share_says_to_start_the_daemon() {
    let h = two();
    let said = refused(&h, "work");
    assert!(said.contains("brain is not running"), "{said}");
    assert!(said.contains("`brain start`"), "{said}");
}

#[cfg(not(target_os = "macos"))]
#[test]
fn share_outside_macos_says_so() {
    let h = two();
    let _daemon = writer(&h);
    let said = refused(&h, "work");
    assert!(said.contains("macOS only"), "{said}");
}

#[test]
fn share_refusal_does_not_echo_raw_input() {
    let h = two();
    let said = refused(&h, "no\u{1b}[31m\nbrain: shared");
    assert!(!said.contains('\u{1b}'), "{said:?}");
    assert_eq!(said.lines().count(), 1, "{said:?}");
}

#[cfg(target_os = "macos")]
#[test]
fn share_stores_the_folder_as_the_disk_spells_it() {
    let h = two();
    h.put("Notes/Deep/c.md", "quokka\n");
    let _daemon = writer(&h);
    let absolute = h.vault.path().join("Notes");
    for (typed, spelled) in [
        ("./Notes/", "Notes"),
        ("Notes", "Notes"),
        ("NOTES", "Notes"),
        (absolute.to_str().unwrap(), "Notes"),
        ("notes/deep", "Notes/Deep"),
        (".", ""),
    ] {
        let out = h.run(&["share", typed]);
        assert!(out.contains("nothing is shared until you say yes"), "{out}");
        let held = request(&h).unwrap();
        assert_eq!(held["folder"], spelled, "{typed}");
        held["at"]
            .as_str()
            .unwrap()
            .parse::<jiff::Timestamp>()
            .unwrap();
    }
    assert_eq!(shared_folder(&h), None);
}

#[test]
fn share_refuses_a_folder_outside_the_vault() {
    let h = two();
    let _daemon = writer(&h);
    let outside = tempfile::tempdir().unwrap();
    for typed in ["../x", "work/../..", outside.path().to_str().unwrap()] {
        let said = refused(&h, typed);
        assert!(said.contains("is not inside your notes folder"), "{said}");
    }
    for typed in ["nowhere", "work/a.md"] {
        let said = refused(&h, typed);
        assert!(said.contains("is not a folder"), "{said}");
    }
}

#[cfg(unix)]
#[test]
fn share_refuses_a_folder_reached_through_a_link() {
    let h = two();
    h.put("work/sub/c.md", "quokka\n");
    std::os::unix::fs::symlink(h.vault.path().join("work"), h.vault.path().join("linked")).unwrap();
    let _daemon = writer(&h);
    for typed in ["linked", "linked/sub"] {
        let said = refused(&h, typed);
        assert!(said.contains("reached through a link"), "{said}");
    }
}

#[test]
fn share_refuses_a_folder_that_is_never_shared() {
    let h = two();
    for rel in [
        "private/x.md",
        "a/inbox/y.md",
        "0-inbox/z.md",
        "saved/in/w.md",
    ] {
        h.put(rel, "quokka\n");
    }
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute("UPDATE vaults SET save_folder = 'saved'", [])
        .unwrap();
    let _daemon = writer(&h);
    for typed in ["private", "a/inbox", "0-inbox"] {
        let said = refused(&h, typed);
        assert!(said.contains("is always private"), "{said}");
    }
    for typed in ["saved", "saved/in", "SAVED"] {
        if h.vault.path().join(typed).is_dir() {
            let said = refused(&h, typed);
            assert!(said.contains("where brain saves"), "{said}");
        }
    }
}

#[test]
fn a_shared_folder_that_goes_missing_shares_nothing_and_status_says_so() {
    let h = two();
    assert!(
        h.run(&["status"])
            .contains("shared folder: none, nothing is shared")
    );
    assert_eq!(h.json(&["status", "--json"])["shared_folder"], Value::Null);
    h.share(Some("work"));
    assert!(h.run(&["status"]).contains("shared folder: work\n"));
    assert_eq!(h.json(&["status", "--json"])["shared_folder"], "work");
    h.share(Some(""));
    assert!(
        h.run(&["status"])
            .contains("shared folder: the whole notes folder\n")
    );
    h.share(Some("work"));
    fs::rename(h.vault.path().join("work"), h.vault.path().join("work2")).unwrap();
    h.run(&["index"]);
    assert!(!company(&h).contains("a.md"));
    let status = h.run(&["status"]);
    assert!(
        status.contains("shared folder: work is not there, so nothing is shared"),
        "{status}"
    );
}

#[test]
fn status_says_a_shared_folder_renamed_in_case_alone_is_not_there() {
    let h = two();
    h.share(Some("work"));
    fs::rename(h.vault.path().join("work"), h.vault.path().join("Work")).unwrap();
    h.run(&["index"]);
    assert!(!company(&h).contains("a.md"));
    let status = h.run(&["status"]);
    assert!(
        status.contains("shared folder: work is not there, so nothing is shared"),
        "{status}"
    );
}

#[test]
fn status_and_the_next_ask_say_a_window_that_did_not_work() {
    let h = two();
    brain_index::store::Store::open(&h.home.path().join("data"))
        .unwrap()
        .set_meta("share.result", "failed: no screen to ask on")
        .unwrap();
    let status = h.run(&["status"]);
    assert!(
        status.contains("the last window did not work: no screen to ask on"),
        "{status}"
    );
    let _daemon = writer(&h);
    let out = h.brain().args(["share", "work"]).output().unwrap();
    let said =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(
        said.contains("the last window did not work: no screen to ask on"),
        "{said}"
    );
}
