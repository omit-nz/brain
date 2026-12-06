//! What a session reports brain missed: kept in the activity store, never in a note, and folded
//! into a search test set as cases.

use std::fs;

use serde_json::{Value, json};

use super::Home;
use super::mcp::{indexed, snapshot};

fn report(h: &Home, source: &str, shown: Option<&str>) -> String {
    let mut args = vec![
        "misses",
        "report",
        "--query",
        "pruning plan",
        "--kind",
        "missing",
        "--expected",
        "when to prune",
        "--truth",
        "in March",
        "--source",
        source,
    ];
    if let Some(shown) = shown {
        args.extend(["--shown", shown]);
    }
    h.run(&args)
}

fn cases(h: &Home) -> Vec<Value> {
    h.run(&["misses", "cases"])
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn lines(path: &std::path::Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[test]
fn a_report_is_listed_and_the_vault_is_untouched() {
    let h = indexed(&[("a.md", "orchard pruning plan\n")]);
    let before = snapshot(h.vault.path());
    let usage = h.run(&["usage"]);
    assert_eq!(report(&h, "a.md", None).trim(), "miss 1");
    assert_eq!(snapshot(h.vault.path()), before);
    assert_eq!(h.run(&["usage"]), usage, "a report counts nothing");
    let listed = h.json(&["misses", "--json"]);
    let listed = listed.as_array().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["door"], "cli");
    assert_eq!(listed[0]["query"], "pruning plan");
    assert_eq!(listed[0]["kind"], "missing");
    assert_eq!(listed[0]["source"], "a.md");
    assert!(h.run(&["misses"]).contains("pruning plan"));
}

#[test]
fn a_report_whose_source_is_a_note_becomes_a_measured_case() {
    let h = indexed(&[
        ("notes/a.md", "orchard pruning plan\n"),
        ("old.md", "pruning in winter\n"),
    ]);
    let id = h.json(&["search", "--json", "orchard"])["hits"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let absolute = h.vault.path().join("notes/a.md");
    report(&h, "notes/a.md", Some("old.md"));
    report(&h, &id, None);
    report(&h, absolute.to_str().unwrap(), None);
    let made = cases(&h);
    assert_eq!(made.len(), 3);
    for case in &made {
        assert_eq!(case["expect"], json!(["notes/a.md"]), "{case}");
        assert!(case.get("status").is_none(), "{case}");
        assert_eq!(case["question"], "pruning plan");
        assert_eq!(case["kind"], "missing");
        assert_eq!(case["expected"], "when to prune");
        assert_eq!(case["truth"], "in March");
        assert_eq!(case["confirmed"], false);
        assert_eq!(case["from"], "report_miss, cli");
    }
    assert_eq!(made[0]["must_not_present_as_current"], json!(["old.md"]));
    assert_eq!(made[1]["must_not_present_as_current"], json!([]));
    // Oldest first, each named by its store and number.
    let store = made[0]["report"]
        .as_str()
        .unwrap()
        .split_once('/')
        .unwrap()
        .0
        .to_string();
    for (n, case) in made.iter().enumerate() {
        assert_eq!(case["report"], format!("{store}/{}", n + 1));
        assert_eq!(case["id"], n + 1);
    }
}

#[test]
fn a_report_whose_truth_is_outside_the_notes_is_kept_unmeasured() {
    let h = indexed(&[("a.md", "orchard pruning plan\n")]);
    report(&h, "https://example.com/pull/1", Some("a.md"));
    let made = cases(&h);
    assert_eq!(made[0]["expect"], json!([]));
    assert_eq!(made[0]["source"], "https://example.com/pull/1");
    assert_eq!(made[0]["status"], "truth outside the notes");
}

#[test]
fn cases_into_a_file_add_each_report_once() {
    let h = indexed(&[("a.md", "orchard pruning plan\n")]);
    let set = h.user.path().join("cases.jsonl");
    // The last line written by hand, with no newline after it.
    fs::write(
        &set,
        "{\"id\": 1, \"question\": \"q\", \"expect\": []}\n{\"id\": 7, \"question\": \"q\", \"expect\": []}",
    )
    .unwrap();
    let into = |h: &Home| h.run(&["misses", "cases", "--into", set.to_str().unwrap()]);
    report(&h, "a.md", None);
    report(&h, "a.md", None);
    assert_eq!(
        into(&h).trim(),
        format!("added 2 cases to {}", set.display())
    );
    let held = lines(&set);
    assert_eq!(held.len(), 4);
    assert_eq!(
        (held[2]["id"].clone(), held[3]["id"].clone()),
        (json!(8), json!(9))
    );
    assert!(held[2]["report"].as_str().unwrap().ends_with("/1"));
    assert!(held[3]["report"].as_str().unwrap().ends_with("/2"));
    let bytes = fs::read(&set).unwrap();
    assert_eq!(
        into(&h).trim(),
        format!("added 0 cases to {}", set.display())
    );
    assert_eq!(fs::read(&set).unwrap(), bytes);
    report(&h, "a.md", None);
    into(&h);
    let held = lines(&set);
    assert_eq!(held.len(), 5);
    assert_eq!(held[4]["id"], 10);
}

#[test]
fn reports_from_two_stores_are_told_apart() {
    let one = indexed(&[("a.md", "orchard pruning plan\n")]);
    let two = indexed(&[("a.md", "orchard pruning plan\n")]);
    let set = one.user.path().join("cases.jsonl");
    for h in [&one, &two] {
        report(h, "a.md", None);
        h.run(&["misses", "cases", "--into", set.to_str().unwrap()]);
    }
    let held = lines(&set);
    assert_eq!(held.len(), 2);
    assert_ne!(held[0]["report"], held[1]["report"]);
}
