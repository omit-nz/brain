//! Script plugins through the binary: the window that turns one on.

#![cfg(unix)]

use std::fs;

use brain_index::store::Store;
use brain_platform::clock::{Clock, SystemClock};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::Home;
use crate::daemon::{Daemon, until};
use crate::share::{asking, held_window, two, window};

const MANIFEST: &str = "api = 1\nname = \"follow-ups\"\nreads = [\"work\"]\nwork = [\"add\"]\n";
const SCRIPT: &str = "export function run() {}\n";

fn install(h: &Home) {
    let folder = h.home.path().join("data/plugins/follow-ups");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("plugin.toml"), MANIFEST).unwrap();
    fs::write(folder.join("main.js"), SCRIPT).unwrap();
}

fn hash() -> String {
    let mut hash = Sha256::new();
    for part in [MANIFEST, SCRIPT] {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Leaves the request a person's tool leaves, for the files as `install` writes them.
fn leave(h: &Home) {
    let vault = h.vault.path().canonicalize().unwrap();
    let request =
        json!({"vault": vault, "name": "follow-ups", "hash": hash(), "at": SystemClock.now()});
    let requests = h.home.path().join("data/requests");
    fs::create_dir_all(&requests).unwrap();
    fs::write(requests.join("tmp"), request.to_string()).unwrap();
    fs::rename(requests.join("tmp"), requests.join("plugin.json")).unwrap();
}

fn meta(h: &Home, key: &str) -> String {
    Store::open(&h.home.path().join("data"))
        .ok()
        .and_then(|s| s.meta(key).unwrap())
        .unwrap_or_default()
}

fn wait_result(h: &Home, d: &Daemon, outcome: &str) {
    until(
        &format!("a window answered {outcome}"),
        || meta(h, "plugin.result").starts_with(outcome),
        || d.stderr(),
    );
}

fn yes(h: &Home) -> String {
    meta(h, "plugin.approved.follow-ups")
}

#[test]
fn a_yes_turns_a_plugin_on() {
    let h = two();
    install(&h);
    let d = asking(&h, &window(&h, "exit 0"), &[]);
    leave(&h);
    until("the yes kept", || !yes(&h).is_empty(), || d.stderr());
    assert!(yes(&h).ends_with(&format!(" {}", hash())), "{}", yes(&h));
    assert!(meta(&h, "plugin.result").starts_with("yes"));
    let said = fs::read_to_string(h.home.path().join("shown")).unwrap();
    assert!(
        said.starts_with("run|Turn on the plugin \"follow-ups\"?|"),
        "{said}"
    );
    assert!(
        said.contains("the notes in \"work\" and add steps to your work list"),
        "{said}"
    );
    assert!(said.trim_end().ends_with("|Turn on"), "{said}");
}

#[test]
fn a_no_leaves_it_off() {
    let h = two();
    install(&h);
    let d = asking(&h, &window(&h, "exit 1"), &[]);
    leave(&h);
    wait_result(&h, &d, "no");
    assert_eq!(yes(&h), "");
}

#[test]
fn a_yes_to_files_changed_while_the_window_was_open_holds_nothing() {
    let h = two();
    install(&h);
    let (gate, stub) = held_window(&h);
    let d = asking(&h, &stub, &[]);
    leave(&h);
    until(
        "the window open",
        || h.home.path().join("shown").exists(),
        || d.stderr(),
    );
    fs::write(
        h.home.path().join("data/plugins/follow-ups/main.js"),
        "export function run() { 1 }\n",
    )
    .unwrap();
    fs::write(gate, "").unwrap();
    wait_result(
        &h,
        &d,
        "failed: the plugin changed while the window was open",
    );
    assert_eq!(yes(&h), "");
}
