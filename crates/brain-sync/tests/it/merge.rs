//! Two writers of one note: appends, and edits to different lines, merge; anything else is a
//! conflict copy.

use brain_seal::ActorKind;
use brain_sync::merge::merge;
use brain_sync::{Intent, Origin};

use crate::pass::{Pass, deleted, pass, put, sha};
use crate::support::{FILE, LOG};

const COPY: &str = "a (conflict, Desk, 2026-12-19 1234).md";

/// This computer took `base` at version 1, then the person made it `mine`; a teammate's `theirs`
/// arrives at version 2, the log having taken it first.
fn edited_while(base: &str, mine: &str, theirs: &str) -> Pass {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", base)]);
    p.write("a.md", mine);
    p.arrive(vec![put(2, FILE, "a.md", theirs)]);
    p
}

fn sent(p: &Pass) -> (Option<u64>, String) {
    let found = p.changes();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].file, FILE);
    let body = String::from_utf8(found[0].body.clone().unwrap()).unwrap();
    (found[0].base, body)
}

#[test]
fn two_appends_to_one_note_both_land_in_log_order() {
    let base = "# Log\n- one\n";
    let first = "# Log\n- one\n- theirs\n";
    let second = "# Log\n- one\n- mine\n";
    let both = "# Log\n- one\n- theirs\n- mine\n";
    assert_eq!(merge(base, first, second).as_deref(), Some(both));
    assert_eq!(
        merge(base, second, first).as_deref(),
        Some("# Log\n- one\n- mine\n- theirs\n"),
        "the log's order, not the caller's"
    );

    // A base with no final newline: each addition starts with the newline that ends it.
    assert_eq!(
        merge("a", "a\nb", "a\nc").as_deref(),
        Some("a\nb\nc"),
        "the newline that ends the base is not put in twice"
    );
    assert_eq!(merge("a", "a\nb\n", "a\nc\n").as_deref(), Some("a\nb\nc\n"));
    // Additions without a final newline get one between them, never a joined line.
    assert_eq!(merge("a\n", "a\nb", "a\nc").as_deref(), Some("a\nb\nc"));
    assert_eq!(merge("", "b", "c").as_deref(), Some("b\nc"));

    let p = edited_while(base, second, first);
    assert_eq!(p.files(), ["a.md"], "no conflict copy");
    assert_eq!(p.read("a.md"), both);
    assert_eq!(
        sent(&p),
        (Some(2), both.to_string()),
        "a put on the first version"
    );
}

#[test]
fn a_last_line_extended_by_both_is_a_conflict_copy() {
    assert_eq!(merge("a", "ab", "ac"), None);
    assert_eq!(
        merge("- a\n- b", "- a\n- b, theirs", "- a\n- b, mine"),
        None
    );

    let p = edited_while("- a\n- b", "- a\n- b, mine", "- a\n- b, theirs");
    assert_eq!(p.read("a.md"), "- a\n- b, theirs");
    assert_eq!(p.read(COPY), "- a\n- b, mine");
}

#[test]
fn edits_to_different_lines_both_land() {
    let front = "---\ntitle: Plan\ntags: [a]\nstatus: open\n---\nBody\n";
    assert_eq!(
        merge(
            front,
            "---\ntitle: Plan 2\ntags: [a]\nstatus: open\n---\nBody\n",
            "---\ntitle: Plan\ntags: [a]\nstatus: done\n---\nBody\n",
        )
        .as_deref(),
        Some("---\ntitle: Plan 2\ntags: [a]\nstatus: done\n---\nBody\n"),
        "two front matter keys apart"
    );
    let list = "- one\n- two\n- three\n- four\n";
    assert_eq!(
        merge(
            list,
            "- ONE\n- two\n- three\n- four\n",
            "- one\n- two\n- THREE\n- four\n"
        )
        .as_deref(),
        Some("- ONE\n- two\n- THREE\n- four\n"),
        "two list items apart"
    );
    let table = "| a | 1 |\n| b | 2 |\n| c | 3 |\n| d | 4 |\n";
    assert_eq!(
        merge(
            table,
            "| a | 1 |\n| b | 2 |\n| c | 3 |\n| d | 40 |\n",
            "| a | 1 |\n| b | 20 |\n| c | 3 |\n| d | 4 |\n",
        )
        .as_deref(),
        Some("| a | 1 |\n| b | 20 |\n| c | 3 |\n| d | 40 |\n"),
        "two rows of a table apart"
    );

    let p = edited_while(
        list,
        "- one\n- two\n- THREE\n- four\n",
        "- ONE\n- two\n- three\n- four\n",
    );
    assert_eq!(p.files(), ["a.md"]);
    let both = "- ONE\n- two\n- THREE\n- four\n";
    assert_eq!(p.read("a.md"), both);
    assert_eq!(sent(&p), (Some(2), both.to_string()));
}

#[test]
fn edits_to_the_same_or_touching_lines_are_a_conflict_copy() {
    let base = "- one\n- two\n- three\n";
    assert_eq!(
        merge(base, "- ONE\n- two\n- three\n", "- uno\n- two\n- three\n"),
        None,
        "the same line"
    );
    assert_eq!(
        merge(base, "- ONE\n- two\n- three\n", "- one\n- TWO\n- three\n"),
        None,
        "touching lines"
    );
    assert_eq!(
        merge(base, "- one\n- three\n", "- one\n- TWO\n- three\n"),
        None,
        "a line one removed and the other changed"
    );

    let p = edited_while(base, "- one\n- TWO\n- three\n", "- ONE\n- two\n- three\n");
    assert_eq!(p.files(), [COPY, "a.md"]);
    assert_eq!(p.read("a.md"), "- ONE\n- two\n- three\n");
    assert_eq!(p.read(COPY), "- one\n- TWO\n- three\n");
}

#[test]
fn a_note_that_is_not_text_is_a_conflict_copy() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "a\n")]);
    std::fs::write(p.folder.join("a.md"), b"a\n\xff\n").unwrap();
    p.arrive(vec![put(2, FILE, "a.md", "a\nb\n")]);
    assert_eq!(p.read("a.md"), "a\nb\n");
    assert_eq!(std::fs::read(p.folder.join(COPY)).unwrap(), b"a\n\xff\n");
}

/// A small deterministic generator, so a failure names its seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self, below: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % below as u64) as usize
    }
}

/// `base` with some lines changed and some added, each new line marked `tag`.
fn edit(rng: &mut Rng, base: &[String], tag: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (n, line) in base.iter().enumerate() {
        match rng.next(6) {
            0 => out.push(format!("{tag} changed {n}")),
            1 => {
                out.push(line.clone());
                out.push(format!("{tag} added after {n}"));
            }
            _ => out.push(line.clone()),
        }
    }
    if rng.next(2) == 0 {
        out.push(format!("{tag} added at the end"));
    }
    out
}

fn text(lines: &[String]) -> String {
    lines.iter().map(|l| format!("{l}\n")).collect()
}

#[test]
fn no_merge_loses_a_line_either_side_added() {
    let mut merged = 0;
    for seed in 0..2000 {
        let mut rng = Rng(seed);
        let base: Vec<String> = (0..rng.next(12)).map(|n| format!("line {n}")).collect();
        let first = edit(&mut rng, &base, "first");
        let second = edit(&mut rng, &base, "second");
        let Some(out) = merge(&text(&base), &text(&first), &text(&second)) else {
            continue;
        };
        merged += 1;
        let lines: Vec<&str> = out.lines().collect();
        for kept in base
            .iter()
            .filter(|l| first.contains(l) && second.contains(l))
        {
            let count = lines.iter().filter(|l| **l == kept).count();
            assert_eq!(count, 1, "seed {seed}: kept {kept:?} in {out:?}");
        }
        for added in first.iter().chain(&second).filter(|l| !base.contains(l)) {
            let count = lines.iter().filter(|l| **l == added).count();
            assert_eq!(count, 1, "seed {seed}: {added:?} in {out:?}");
        }
    }
    assert!(merged > 200, "only {merged} cases merged");
}

#[test]
fn many_agents_appending_leave_no_conflict_copy() {
    // Five writers append twenty lines each to one note. Each pushes on the version it last saw;
    // the log takes a push only on its head, and a writer it refused merges and pushes again.
    let mut rng = Rng(7);
    let mut log = String::from("# Inbox\n");
    let mut seen = vec![log.clone(); 5];
    let mut mine = seen.clone();
    let mut left = [20; 5];
    while left.iter().any(|n| *n > 0) {
        let who = rng.next(5);
        if left[who] > 0 && rng.next(2) == 0 {
            mine[who].push_str(&format!("- agent {who} note {}\n", 20 - left[who]));
            left[who] -= 1;
        }
        if mine[who] == seen[who] {
            continue;
        }
        if seen[who] != log {
            mine[who] = merge(&seen[who], &log, &mine[who]).expect("appends always merge");
            seen[who] = log.clone();
        }
        log = mine[who].clone();
        seen[who] = log.clone();
    }
    for (who, held) in mine.iter().enumerate() {
        if *held != log {
            log = merge(&seen[who], &log, held).expect("appends always merge");
        }
    }
    for who in 0..5 {
        for n in 0..20 {
            let line = format!("- agent {who} note {n}");
            assert_eq!(log.lines().filter(|l| *l == line).count(), 1, "{line}");
        }
    }
    assert_eq!(log.lines().count(), 101);

    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "# Inbox\n")]);
    let mut on_log = String::from("# Inbox\n");
    for n in 0..20u64 {
        let mut here = p.read("a.md");
        here.push_str(&format!("- here {n}\n"));
        p.write("a.md", &here);
        on_log.push_str(&format!("- there {n}\n"));
        p.arrive(vec![put(2 * n + 2, FILE, "a.md", &on_log)]);
        let (base, body) = sent(&p);
        assert_eq!(base, Some(2 * n + 2));
        // The log takes the merge as its next entry, and it comes back.
        on_log = body;
        let row = Intent {
            file: FILE,
            path: "a.md".into(),
            version: 2 * n + 3,
            body_hash: sha(&on_log),
            replaces_hash: Some(sha(&on_log)),
            body: Some(on_log.clone().into_bytes()),
            origin: Origin::Received,
        };
        p.state.intend(LOG, &[row]).unwrap();
        p.state.written(LOG, &[FILE], None).unwrap();
    }
    assert_eq!(p.files(), ["a.md"]);
    assert_eq!(p.read("a.md").lines().count(), 41);
}

#[test]
fn a_merge_is_the_same_on_every_computer() {
    let base = "- a\n- b\n- c\n- d\n";
    let theirs = "- A\n- b\n- c\n- d\n- e\n";
    let mine = "- a\n- b\n- C\n- d\n";
    let once = merge(base, theirs, mine);
    assert_eq!(once, merge(base, theirs, mine));

    // Only the computer whose edit the log refused merges; the others take what it sends.
    let here = edited_while(base, mine, theirs);
    let (on, merged) = sent(&here);
    assert_eq!(Some(merged.as_str()), once.as_deref());
    let there = pass();
    there.arrive(vec![put(1, FILE, "a.md", base)]);
    there.arrive(vec![put(2, FILE, "a.md", theirs)]);
    there.arrive(vec![put(on.unwrap() + 1, FILE, "a.md", &merged)]);
    here.arrive(vec![put(on.unwrap() + 1, FILE, "a.md", &merged)]);
    assert_eq!(here.read("a.md"), there.read("a.md"));
    assert_eq!(here.files(), there.files());
    assert!(here.changes().is_empty() && there.changes().is_empty());
}

/// A filter holds the teammate's text, and so the merge, but the merge is on disk already.
#[test]
fn a_death_after_a_merge_a_filter_holds_was_written_keeps_it() {
    let (theirs, both) = ("- a\n- #no-ai\n", "- a\n- #no-ai\n- mine\n");
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "- a\n")]);
    let row = Intent {
        file: FILE,
        path: "a.md".into(),
        version: 2,
        body_hash: sha(theirs),
        replaces_hash: Some(sha(both)),
        body: Some("- a\n".into()),
        origin: Origin::Edited,
    };
    p.state.intend(LOG, &[row]).unwrap();
    p.write("a.md", both);
    let got = p.arrive(vec![put(2, FILE, "a.md", theirs)]);
    assert!(got.conflicts.is_empty(), "{:?}", got.conflicts);
    assert_eq!(p.files(), ["a.md"]);
    assert_eq!(p.read("a.md"), both);
    assert_eq!(p.changes(), []);
}

const BOTH: &str = "- a\n- theirs\n- mine\n";

/// A pass that recorded its merge of `- mine` and `- theirs` and died, leaving `on_disk`.
fn died_merging(on_disk: &str) -> Pass {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "- a\n")]);
    let row = Intent {
        file: FILE,
        path: "a.md".into(),
        version: 2,
        body_hash: sha("- a\n- theirs\n"),
        replaces_hash: Some(sha(BOTH)),
        body: Some("- a\n".into()),
        origin: Origin::Edited,
    };
    p.state.intend(LOG, &[row]).unwrap();
    p.write("a.md", on_disk);
    assert!(p.changes().is_empty(), "an unwritten row sends nothing");
    p
}

#[test]
fn a_death_before_or_after_a_merge_is_written_makes_no_conflict_copy() {
    for on_disk in ["- a\n- mine\n", BOTH] {
        let p = died_merging(on_disk);
        let got = p.arrive(vec![put(2, FILE, "a.md", "- a\n- theirs\n")]);
        assert!(got.conflicts.is_empty(), "{on_disk:?}");
        assert_eq!(p.files(), ["a.md"]);
        assert_eq!(p.read("a.md"), BOTH);
        assert_eq!(sent(&p), (Some(2), BOTH.to_string()));
        let row = p.state.file(LOG, FILE).unwrap().unwrap();
        assert_eq!(row.origin, Origin::Edited, "and stays edited");
    }
}

#[test]
fn a_merge_edited_again_after_a_death_is_a_conflict_copy() {
    let on_disk = "- a\n- theirs\n- mine\n- more\n";
    let p = died_merging(on_disk);
    p.arrive(vec![put(2, FILE, "a.md", "- a\n- theirs\n")]);
    assert_eq!(p.read("a.md"), "- a\n- theirs\n");
    assert_eq!(p.read(COPY), on_disk);
}

#[test]
fn a_teammates_delete_keeps_an_unfinished_merge() {
    let p = died_merging(BOTH);
    p.arrive(vec![deleted(3, FILE)]);
    assert_eq!(p.read("a.md"), BOTH);
}

#[test]
fn a_merged_received_note_is_edited_and_an_adopted_one_stays_local() {
    for (adopted, want) in [(false, Origin::Edited), (true, Origin::Local)] {
        let p = pass();
        if adopted {
            p.write("a.md", "a\n\nb\n");
        }
        p.arrive(vec![put(1, FILE, "a.md", "a\n\nb\n")]);
        p.write("a.md", "a mine\n\nb\n");
        p.arrive(vec![put(2, FILE, "a.md", "a\n\nb theirs\n")]);
        let row = p.state.file(LOG, FILE).unwrap().unwrap();
        assert_eq!(row.origin, want);
        assert_eq!(row.body.as_deref(), Some(b"a\n\nb theirs\n".as_slice()));
    }
}

#[test]
fn a_merged_agent_write_is_still_the_agents() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "- a\n")]);
    p.write("a.md", "- a\n- mine\n");
    p.state
        .record_agent_write("team/a.md", sha("- a\n- mine\n"))
        .unwrap();
    p.arrive(vec![put(2, FILE, "a.md", "- a\n- theirs\n")]);
    assert_eq!(p.changes()[0].actor, ActorKind::Agent);
}

#[test]
fn a_note_moved_and_edited_by_a_teammate_is_a_conflict_copy() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "- a\n")]);
    p.write("a.md", "- a\n- mine\n");
    p.arrive(vec![put(2, FILE, "b.md", "- a\n- theirs\n")]);
    assert_eq!(p.read("b.md"), "- a\n- theirs\n");
    assert_eq!(p.read("a.md"), "- a\n- mine\n");
}

#[test]
fn a_note_with_no_merge_base_is_a_conflict_copy() {
    let p = pass();
    p.arrive(vec![put(1, FILE, "a.md", "- a\n")]);
    p.state.clear_merge_base(LOG, FILE).unwrap();
    p.write("a.md", "- a\n- mine\n");
    let got = p.arrive(vec![put(2, FILE, "a.md", "- a\n- theirs\n")]);
    assert_eq!(got.conflicts.len(), 1);
}

#[test]
fn lines_ending_in_carriage_returns_merge() {
    let got = merge("a\r\n", "a\r\nb\r\n", "a\r\nc\r\n");
    assert_eq!(got.as_deref(), Some("a\r\nb\r\nc\r\n"));
}

#[test]
fn a_line_both_keep_is_there_once_with_or_without_a_final_newline() {
    let base = "one\ntwo\nthree\nfour\nfive";
    let got = merge(
        base,
        "ONE\ntwo\nthree\nfour\nfive",
        "one\ntwo\nthree\nfour\nFIVE",
    );
    assert_eq!(got.as_deref(), Some("ONE\ntwo\nthree\nfour\nFIVE"));
}

#[cfg(unix)]
#[test]
fn a_merge_the_disk_refuses_is_named() {
    use std::os::unix::fs::PermissionsExt;
    let p = pass();
    p.arrive(vec![put(1, FILE, "s/a.md", "- a\n")]);
    p.write("s/a.md", "- a\n- mine\n");
    let folder = p.folder.join("s");
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o500)).unwrap();
    // As root the folder takes the write and there is nothing to see.
    if std::fs::write(folder.join("probe"), "").is_ok() {
        return;
    }
    let got = p.arrive(vec![put(2, FILE, "s/a.md", "- a\n- theirs\n")]);
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(got.left_out[0].why, brain_sync::folder::Why::CannotWrite);
    assert_eq!(p.read("s/a.md"), "- a\n- mine\n");
}

#[test]
fn an_addition_that_only_begins_like_the_other_is_not_taken_for_it() {
    let (base, long, short) = ("list\n", "- x10\n", "- x1");
    for (first, second) in [(long, short), (short, long)] {
        let got = merge(base, &format!("{base}{first}"), &format!("{base}{second}"));
        let got = got.unwrap();
        assert!(got.lines().any(|l| l == "- x1"), "{got:?}");
        assert!(got.lines().any(|l| l == "- x10"), "{got:?}");
    }
}

#[test]
fn a_rename_over_an_unfinished_merge_keeps_the_merged_text() {
    let p = died_merging(BOTH);
    p.arrive(vec![put(2, FILE, "A.md", "- a\n- theirs\n")]);
    assert_eq!(p.files(), ["A.md"]);
    assert_eq!(p.read("A.md"), BOTH);
}

#[test]
fn a_teammate_going_back_to_the_base_leaves_the_edit_to_be_sent() {
    let p = edited_while("- a\n", "- a\n- mine\n", "- a\n");
    assert_eq!(p.files(), ["a.md"]);
    assert_eq!(sent(&p), (Some(2), "- a\n- mine\n".to_string()));
    let row = p.state.file(LOG, FILE).unwrap().unwrap();
    assert!(row.written);
    assert_eq!(row.replaces_hash, None, "nothing here is sync's to replace");
}
