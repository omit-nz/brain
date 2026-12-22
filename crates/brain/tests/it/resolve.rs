//! One name for a note: `show`, `correct` and `confirm` take an id, a vault path, a path
//! without `.md`, or a title, where its newest correction wins.

use std::fs;

use serde_json::{Value, json};

use super::Home;
use super::mcp::Mcp;

const ID: &str = "0195f2e0-0000-7000-8000-0000000000d1";
const NOTE: &str = "3-permanent/bin-day.md";
const TEXT: &str = "---\nid: 0195f2e0-0000-7000-8000-0000000000d1\ntitle: Heron Bins\nowner: riley\n---\nbins go out on Monday\n";
const TODAY: &str = "2026-11-29T00:00:00Z";

fn home(notes: &[(&str, &str)]) -> Home {
    let h = Home::new();
    h.init();
    for (rel, text) in notes {
        h.put(rel, text);
    }
    h.run(&["index"]);
    h
}

fn read(h: &Home, rel: &str) -> String {
    fs::read_to_string(h.vault.path().join(rel)).unwrap()
}

/// Every file of the vault's inbox and kept folder.
fn files(h: &Home) -> Vec<String> {
    let mut out: Vec<String> = ["0-inbox", "3-permanent"]
        .iter()
        .filter_map(|dir| fs::read_dir(h.vault.path().join(dir)).ok())
        .flatten()
        .map(|e| e.unwrap().path().display().to_string())
        .collect();
    out.sort();
    out
}

/// What a command that must fail said.
fn refused(h: &Home, args: &[&str]) -> String {
    let out = h.brain().args(args).output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{args:?}");
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// `target` names the note to all three verbs.
fn names_the_note(target: &str) {
    let h = home(&[(NOTE, TEXT)]);
    assert_eq!(h.run(&["show", target]), TEXT, "show {target}");
    let said = h.run(&["--now", TODAY, "confirm", target]);
    assert_eq!(
        said,
        format!("Confirmed: {NOTE}. brain asks again on 2027-02-27.\n")
    );
    let rel = h.run(&["correct", target, "Tuesday now"]);
    let written = read(&h, rel.trim());
    assert!(written.contains(&format!("corrects: {ID}")), "{written}");
}

#[test]
fn an_id_names_a_note() {
    names_the_note(ID);
}

#[test]
fn a_path_names_a_note() {
    names_the_note(NOTE);
}

#[test]
fn a_path_without_md_names_a_note() {
    names_the_note("3-permanent/bin-day");
}

#[test]
fn a_title_names_a_note_whatever_its_case() {
    names_the_note("heron bins");
}

/// `target` names the note at `rel` to all three verbs.
fn names_the_note_at(rel: &str, text: &str, target: &str) {
    let h = home(&[(rel, text)]);
    assert_eq!(h.run(&["show", target]), text, "show {target}");
    let said = h.run(&["--now", TODAY, "confirm", target]);
    assert!(said.starts_with(&format!("Confirmed: {rel}.")), "{said}");
    let written = read(&h, h.run(&["correct", target, "Tuesday now"]).trim());
    assert!(written.contains(&format!("corrects: {ID}")), "{written}");
}

#[test]
fn a_plain_sigma_names_a_note_written_with_a_final_one() {
    let text = TEXT.replace("Heron Bins", "ΛΟΓΟΣ");
    for target in ["3-permanent/οδοσ", "λογοσ"] {
        names_the_note_at("3-permanent/ΟΔΟΣ.md", &text, target);
    }
}

#[test]
fn a_final_sigma_names_a_note_written_with_a_plain_one() {
    let text = TEXT.replace("Heron Bins", "λογοσ");
    for target in ["3-permanent/οδος", "ΛΟΓΟΣ", "λογος"] {
        names_the_note_at("3-permanent/οδοσ.md", &text, target);
    }
}

#[test]
fn two_notes_that_differ_only_by_sigma_take_neither() {
    let note = |title: &str, body: &str| format!("---\ntitle: {title}\n---\n{body}\n");
    let (one, two) = (note("ΛΟΓΟΣ", "one"), note("λογοσ", "two"));
    let h = home(&[("3-permanent/one.md", &one), ("3-permanent/two.md", &two)]);
    let before = files(&h);
    for target in ["ΛΟΓΟΣ", "λογοσ", "λογος"] {
        for args in [
            vec!["show", target],
            vec!["confirm", target],
            vec!["correct", target, "changed"],
        ] {
            let said = refused(&h, &args);
            assert!(said.contains(&format!("2 notes go by {target}")), "{said}");
            assert!(said.contains("3-permanent/one.md"), "{said}");
            assert!(said.contains("3-permanent/two.md"), "{said}");
        }
    }
    assert_eq!(files(&h), before);
    assert_eq!(read(&h, "3-permanent/one.md"), one);
    assert_eq!(read(&h, "3-permanent/two.md"), two);
}

#[test]
fn confirm_moves_the_review_date_and_writes_no_second_note() {
    let h = home(&[(NOTE, TEXT)]);
    let before = files(&h);
    h.run(&["--now", TODAY, "confirm", NOTE]);
    assert!(read(&h, NOTE).contains("review: 2027-02-27\n"));
    h.run(&["--now", "2027-03-09T00:00:00Z", "confirm", NOTE]);
    assert!(read(&h, NOTE).contains("review: 2027-06-07\n"));
    assert_eq!(files(&h), before);
}

#[test]
fn a_title_two_notes_have_takes_neither_and_lists_both() {
    let other = "---\ntitle: Heron Bins\n---\nbins go out on Friday\n";
    let h = home(&[(NOTE, TEXT), ("3-permanent/second.md", other)]);
    let before = files(&h);
    for args in [
        &["show", "Heron Bins"][..],
        &["confirm", "Heron Bins"],
        &["correct", "Heron Bins", "x"],
    ] {
        let said = refused(&h, args);
        assert!(said.contains("2 notes go by Heron Bins"), "{said}");
        assert!(said.contains(NOTE), "{said}");
        assert!(said.contains(ID), "{said}");
        assert!(said.contains("3-permanent/second.md"), "{said}");
    }
    assert_eq!(files(&h), before);
    assert_eq!(read(&h, NOTE), TEXT);
}

/// `correct` run on `day`, then an index: the new note's vault path.
fn corrected(h: &Home, day: &str, target: &str, text: &str) -> String {
    let now = format!("{day}T00:00:00Z");
    let rel = h.run(&["--now", &now, "correct", target, text]);
    h.run(&["index"]);
    rel.trim().to_string()
}

#[test]
fn a_title_a_note_and_its_correction_share_names_the_correction() {
    let h = home(&[("Kiln.md", "---\ntitle: Kiln\n---\nfires on Monday\n")]);
    let first = corrected(&h, "2026-11-29", "Kiln", "Tuesday");
    assert_eq!(h.run(&["show", "Kiln"]), read(&h, &first));
    let second = corrected(&h, "2026-11-30", "Kiln", "Wednesday");
    assert_eq!(h.run(&["show", "Kiln"]), read(&h, &second));
    assert!(h.run(&["show", "Kiln.md"]).contains("fires on Monday"));
}

/// Earlier releases titled a correction `Correction: X`, so the chain passes another title.
#[test]
fn a_correction_of_an_old_releases_correction_wins_the_title() {
    let old = "---\ntitle: \"Correction: Heron Bins\"\ncorrects: 0195f2e0-0000-7000-8000-0000000000d1\n---\nTuesday\n";
    let h = home(&[(NOTE, TEXT), ("0-inbox/old.md", old)]);
    let newest = corrected(&h, "2026-11-30", "0-inbox/old.md", "Wednesday");
    assert_eq!(h.run(&["show", "Heron Bins"]), read(&h, &newest));
}

#[test]
fn an_old_releases_correction_wins_the_title_by_itself() {
    let old = "---\ntitle: \"Correction: Heron Bins\"\ncorrects: 0195f2e0-0000-7000-8000-0000000000d1\n---\nTuesday\n";
    let h = home(&[(NOTE, TEXT), ("0-inbox/old.md", old)]);
    assert_eq!(h.run(&["show", "Heron Bins"]), old);
}

/// Only brain's own correction carries the label: a note a person titled that way is another note.
#[test]
fn a_note_titled_correction_that_corrects_nothing_keeps_its_title() {
    let other = "---\ntitle: \"Correction: Heron Bins\"\n---\nmy own\n";
    let h = home(&[(NOTE, TEXT), ("3-permanent/other.md", other)]);
    assert_eq!(h.run(&["show", "Heron Bins"]), TEXT);
}

#[test]
fn two_notes_of_a_title_superseding_a_third_take_neither() {
    let note =
        |body: &str| format!("---\ntitle: Pricing\nsupersedes: \"[[rate-card]]\"\n---\n{body}\n");
    let (one, two) = (note("one pays"), note("two pays"));
    let h = home(&[
        (
            "3-permanent/rate-card.md",
            "---\ntitle: Rate card\n---\nold\n",
        ),
        ("3-permanent/one.md", &one),
        ("3-permanent/two.md", &two),
    ]);
    let said = refused(&h, &["confirm", "Pricing"]);
    assert!(said.contains("2 notes go by Pricing"), "{said}");
    assert_eq!(read(&h, "3-permanent/one.md"), one);
    assert_eq!(read(&h, "3-permanent/two.md"), two);
}

#[test]
fn confirming_a_title_that_names_an_inbox_correction_says_to_keep_it() {
    let h = home(&[(NOTE, TEXT)]);
    corrected(&h, "2026-11-29", ID, "Tuesday");
    let said = refused(&h, &["confirm", "Heron Bins"]);
    assert!(said.contains("brain inbox keep"), "{said}");
}

/// Earlier releases labelled a correction of a correction again.
#[test]
fn a_correction_twice_labelled_by_an_old_release_wins_the_title() {
    let c1 = "---\nid: 0195f2e0-0001-7000-8000-0000000000d2\ntitle: \"Correction: Heron Bins\"\ncorrects: 0195f2e0-0000-7000-8000-0000000000d1\n---\nTuesday\n";
    let c2 = "---\nid: 0195f2e0-0002-7000-8000-0000000000d3\ntitle: \"Correction: Correction: Heron Bins\"\ncorrects: 0195f2e0-0001-7000-8000-0000000000d2\n---\nFriday\n";
    let h = home(&[
        (NOTE, TEXT),
        ("3-permanent/c1.md", c1),
        ("3-permanent/c2.md", c2),
    ]);
    assert_eq!(h.run(&["show", "Heron Bins"]), c2);
    assert_eq!(h.run(&["show", "Correction: Heron Bins"]), c2);
}

#[test]
fn two_corrections_of_a_retitled_note_are_still_one_history() {
    let h = home(&[(NOTE, TEXT)]);
    corrected(&h, "2026-11-29", ID, "Tuesday");
    let second = corrected(&h, "2026-11-30", ID, "Wednesday");
    h.put(
        NOTE,
        &TEXT.replace("title: Heron Bins", "title: Heron bin day"),
    );
    h.run(&["index"]);
    assert_eq!(h.run(&["show", "Heron Bins"]), read(&h, &second));
}

#[test]
fn the_newest_of_two_corrections_of_one_note_wins() {
    let h = home(&[(NOTE, TEXT)]);
    corrected(&h, "2026-11-29", ID, "Tuesday");
    let newest = corrected(&h, "2026-11-30", ID, "Wednesday");
    assert_eq!(h.run(&["show", "Heron Bins"]), read(&h, &newest));
}

#[test]
fn a_correction_does_not_settle_a_title_another_note_has() {
    let other = "---\ntitle: Heron Bins\n---\nanother street\n";
    let h = home(&[(NOTE, TEXT), ("3-permanent/other.md", other)]);
    let fix = corrected(&h, "2026-11-29", ID, "Tuesday");
    let said = refused(&h, &["confirm", "Heron Bins"]);
    assert!(said.contains("2 notes go by Heron Bins"), "{said}");
    assert!(said.contains(&fix), "{said}");
    assert!(said.contains("3-permanent/other.md"), "{said}");
    assert!(!said.contains(NOTE), "{said}");
}

#[test]
fn no_match_says_what_was_tried_and_lists_near_notes() {
    let h = home(&[
        (NOTE, TEXT),
        ("3-permanent/roses.md", "---\ntitle: Roses\n---\nred\n"),
    ]);
    for args in [
        &["show", "bin night"][..],
        &["confirm", "bin night"],
        &["correct", "bin night", "x"],
    ] {
        let said = refused(&h, args);
        assert!(said.contains("no note is bin night"), "{said}");
        assert!(
            said.contains("an id, a path, a path without .md and a title"),
            "{said}"
        );
        assert!(said.contains(NOTE), "{said}");
        assert!(!said.contains("roses"), "{said}");
    }
}

/// Another session's post is not a note a title can name.
#[test]
fn a_room_post_shares_no_title_with_a_note() {
    let h = home(&[
        (NOTE, TEXT),
        ("rooms/den/post.md", "---\ntitle: Heron Bins\n---\nhi\n"),
    ]);
    assert_eq!(h.run(&["show", "Heron Bins"]), TEXT);
}

#[test]
fn a_search_line_prints_the_id_of_its_note() {
    let h = home(&[(NOTE, TEXT)]);
    let found = h.run(&["search", "bins go out on Monday"]);
    let hits: Value =
        serde_json::from_str(&h.run(&["search", "--json", "bins go out on Monday"])).unwrap();
    let id = hits["hits"][0]["id"]
        .as_str()
        .or(hits["near"][0]["id"].as_str())
        .unwrap();
    assert!(found.contains(&format!(", id {id})")), "{found}");
}

#[test]
fn an_id_names_a_note_however_it_is_written() {
    let h = home(&[(NOTE, TEXT)]);
    for id in [ID.to_uppercase(), ID.replace('-', ""), format!("{{{ID}}}")] {
        assert_eq!(h.run(&["show", &id]), TEXT, "show {id}");
    }
}

#[test]
fn an_empty_name_names_no_note() {
    let text = "---\ntitle: \"\"\n---\nblank\n";
    let h = home(&[("3-permanent/empty.md", text)]);
    for target in ["", "  "] {
        refused(&h, &["confirm", target]);
    }
    assert_eq!(read(&h, "3-permanent/empty.md"), text);
}

#[test]
fn a_title_matches_however_its_accents_are_encoded() {
    let text = "---\ntitle: Cafe\u{301} Rota\n---\nmondays\n";
    let h = home(&[("3-permanent/rota.md", text)]);
    assert_eq!(h.run(&["show", "Caf\u{e9} Rota"]), text);
}

/// A stray file of the same name must not make `show` and `confirm` take different things.
#[test]
fn show_takes_the_note_confirm_takes() {
    let h = home(&[("3-permanent/todo-note.md", "---\ntitle: TODO\n---\nsweep\n")]);
    h.put("TODO", "stray\n");
    assert!(h.run(&["show", "TODO"]).contains("sweep"));
}

#[test]
fn a_shared_title_prints_no_stray_file_of_that_name() {
    let h = home(&[
        ("3-permanent/a.md", "---\ntitle: TODO\n---\none\n"),
        ("3-permanent/b.md", "---\ntitle: TODO\n---\ntwo\n"),
    ]);
    h.put("TODO", "stray\n");
    let said = refused(&h, &["show", "TODO"]);
    assert!(said.contains("2 notes go by TODO"), "{said}");
}

/// A file that only looks like the name in another case does not outrank two notes titled it.
#[test]
fn a_shared_title_is_not_settled_by_a_file_of_that_name() {
    let h = home(&[
        ("index.md", "---\ntitle: Old jobs\n---\nnone\n"),
        ("3-permanent/a.md", "---\ntitle: Index\n---\none\n"),
        ("3-permanent/b.md", "---\ntitle: Index\n---\ntwo\n"),
    ]);
    let said = refused(&h, &["confirm", "Index"]);
    assert!(said.contains("3 notes go by Index"), "{said}");
}

/// A root file whose name is the title, as most notes are laid out.
#[test]
fn a_root_note_does_not_outrank_another_of_its_title() {
    let h = home(&[
        ("Kiln.md", "---\ntitle: Kiln\n---\none\n"),
        ("3-permanent/b.md", "---\ntitle: Kiln\n---\ntwo\n"),
    ]);
    for target in ["Kiln", "kiln"] {
        let said = refused(&h, &["confirm", target]);
        assert!(said.contains(&format!("2 notes go by {target}")), "{said}");
    }
    h.run(&["confirm", "Kiln.md"]);
}

/// One note's path without `.md` is another's title: the name means both, in either case.
#[test]
fn a_path_without_md_and_a_title_of_two_notes_take_neither() {
    let h = home(&[
        ("Index.md", "---\ntitle: Old jobs\n---\nnone\n"),
        ("3-permanent/a.md", "---\ntitle: Index\n---\none\n"),
    ]);
    for target in ["Index", "index"] {
        let said = refused(&h, &["confirm", target]);
        assert!(said.contains(&format!("2 notes go by {target}")), "{said}");
    }
}

/// A final capital sigma lowercases one way at the end of a word and another before `.md`.
#[test]
fn a_path_without_md_ending_in_a_sigma_names_its_note() {
    let name = "\u{39f}\u{394}\u{39f}\u{3a3}";
    let rel = format!("{name}.md");
    let text = "---\ntitle: Street list\n---\nnorth\n";
    let h = home(&[(rel.as_str(), text)]);
    assert_eq!(h.run(&["show", name]), text);
    h.run(&["confirm", name]);
}

#[test]
fn a_room_post_is_named_by_its_path_without_md() {
    let h = home(&[("rooms/den/post.md", "hi\n")]);
    assert_eq!(h.run(&["show", "rooms/den/post"]), "hi\n");
}

#[test]
fn a_path_names_a_note_whatever_its_case() {
    names_the_note("3-Permanent/BIN-DAY.md");
}

#[test]
fn a_note_not_yet_indexed_is_shown_by_its_path() {
    let h = home(&[]);
    h.put("0-inbox/new.md", "just written\n");
    assert_eq!(h.run(&["show", "0-inbox/new.md"]), "just written\n");
}

#[test]
fn confirm_takes_the_persons_yes_to_a_fence_loss() {
    let h = home(&[(NOTE, TEXT)]);
    let said = refused(&h, &["confirm", "fence_loss"]);
    assert!(said.contains("no fence_loss notice is waiting"), "{said}");
}

#[test]
fn the_mcp_tools_take_a_title_and_fence_what_they_list() {
    let h = home(&[
        (NOTE, TEXT),
        ("3-permanent/a.md", "---\ntitle: Twice\n---\none\n"),
        ("3-permanent/b.md", "---\ntitle: Twice\n---\ntwo\n"),
    ]);
    let mut m = Mcp::spawn(&h, &[], &["--now", TODAY]);
    let (said, failed) = m.text("confirm", json!({"target": "Heron Bins"}));
    assert!(!failed && said.starts_with("Confirmed: "), "{said}");
    for (tool, args) in [
        ("confirm", json!({"target": "Twice"})),
        ("correct", json!({"target": "Twice", "correction": "x"})),
    ] {
        let (said, failed) = m.text(tool, args);
        assert!(failed, "{said}");
        assert!(said.contains("2 notes go by Twice"), "{said}");
        assert_eq!(said.matches("<note ").count(), 2, "{said}");
    }
}

#[test]
fn the_mcp_tools_list_every_holder_of_a_long_shared_title() {
    let title = "\u{76e3}\u{67fb}\u{624b}\u{9806}".repeat(50);
    let text = format!("---\ntitle: {title}\n---\nbody\n");
    let paths: Vec<String> = (0..12).map(|i| format!("3-permanent/{i}.md")).collect();
    let notes: Vec<(&str, &str)> = paths.iter().map(|p| (p.as_str(), text.as_str())).collect();
    let h = home(&notes);
    let mut m = Mcp::spawn(&h, &[], &["--now", TODAY]);
    let (said, failed) = m.text("confirm", json!({ "target": title }));
    assert!(failed, "{said}");
    assert_eq!(said.matches("<note ").count(), 12, "{said}");
}
