//! brain proposes a newer note as replacing an older one on its subject when the two disagree on a
//! price or a percentage, and never settles a pair itself.

use std::path::Path;

use brain_index::propose::{self, Batch};
use brain_index::store::{PROPOSALS_READ, Store};
use brain_index::{Link, Made};
use jiff::civil::{Date, date};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{Fixture, now, today};

const TODAY: Date = date(2026, 11, 28);
const OLD: &str = "widget-price.md";
const NEW: &str = "widget-price-change.md";

fn note(title: &str, day: Option<&str>, body: &str) -> String {
    let date = day.map_or(String::new(), |d| format!("date: {d}\n"));
    format!("---\ntitle: {title}\n{date}---\n{body}\n")
}

/// Two dated notes on the widget plan price that disagree on it.
fn disagreeing(f: &Fixture) {
    f.put(
        OLD,
        &note(
            "Widget plan price",
            Some("2026-11-01"),
            "The widget plan price is NZ$900 a month.",
        ),
    );
    f.put(
        NEW,
        &note(
            "Widget plan price",
            Some("2026-11-08"),
            "The widget plan price is NZ$1,200 a month from now on.",
        ),
    );
    f.put("bread.md", "The sourdough starter is fed every morning.\n");
}

fn run(f: &Fixture, limit: usize) -> Batch {
    propose::batch(f.data.path(), limit, TODAY, now()).unwrap()
}

/// Indexes the vault, then runs batches until the history is read.
fn settle(f: &Fixture) {
    let mut idx = f.index();
    f.pass(&mut idx);
    while run(f, propose::BATCH).more {}
}

/// Every supersessions row as (from path, to path, by, state), in path order.
fn rows(f: &Fixture) -> Vec<(String, String, String, String)> {
    let c = f.store();
    let mut st = c
        .prepare(
            "SELECT a.path, b.path, s.\"by\", s.state FROM supersessions s
             JOIN notes a ON a.id = s.from_note JOIN notes b ON b.id = s.to_note
             ORDER BY a.path, b.path",
        )
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

fn proposed(from: &str, to: &str) -> (String, String, String, String) {
    (from.into(), to.into(), "proposal".into(), "proposed".into())
}

fn id(f: &Fixture, path: &str) -> Uuid {
    f.record_of(path).unwrap().parse().unwrap()
}

fn read_to(f: &Fixture) -> Option<String> {
    Store::open(f.data.path())
        .unwrap()
        .meta(PROPOSALS_READ)
        .unwrap()
}

#[test]
fn two_dated_notes_that_disagree_on_a_price_are_proposed() {
    let f = Fixture::new();
    disagreeing(&f);
    settle(&f);
    assert_eq!(rows(&f), vec![proposed(NEW, OLD)]);
}

#[test]
fn undated_or_gone_notes_never_pair() {
    let f = Fixture::new();
    disagreeing(&f);
    f.put(
        "widget-undated.md",
        &note(
            "Widget plan price",
            None,
            "The widget plan price is NZ$1,500.",
        ),
    );
    settle(&f);
    assert_eq!(rows(&f), vec![proposed(NEW, OLD)]);

    let f = Fixture::new();
    f.put(
        OLD,
        &note("Widget plan price", Some("2026-11-01"), "It is NZ$900."),
    );
    settle(&f);
    std::fs::remove_file(f.vault.path().join(OLD)).unwrap();
    f.put(
        NEW,
        &note("Widget plan price", Some("2026-11-08"), "It is NZ$1,200."),
    );
    settle(&f);
    assert_eq!(rows(&f), vec![]);
}

#[test]
fn same_day_notes_never_pair() {
    let f = Fixture::new();
    disagreeing(&f);
    f.put(
        NEW,
        &note(
            "Widget plan price",
            Some("2026-11-01"),
            "The widget plan price is NZ$1,200 a month.",
        ),
    );
    settle(&f);
    assert_eq!(rows(&f), vec![]);
}

#[test]
fn a_post_never_pairs_with_a_note() {
    let f = Fixture::new();
    disagreeing(&f);
    std::fs::remove_file(f.vault.path().join(NEW)).unwrap();
    let post = "rooms/pricing/widget-price-change.md";
    f.put(
        post,
        &note(
            "Widget plan price",
            Some("2026-11-08"),
            "The widget plan price is NZ$1,200 a month from now on.",
        ),
    );
    settle(&f);
    assert_eq!(rows(&f), vec![]);
}

#[test]
fn a_one_word_title_makes_no_pair() {
    let f = Fixture::new();
    f.put(
        OLD,
        &note("Widgets", Some("2026-11-01"), "Widgets cost NZ$900."),
    );
    f.put(
        NEW,
        &note("Widgets", Some("2026-11-08"), "Widgets cost NZ$1,200."),
    );
    settle(&f);
    assert_eq!(rows(&f), vec![]);
}

/// The older note holds the newer's title words, but the newer holds none of the older's: the
/// pair is the newer's subject's to make, so it is made whichever note is indexed last.
#[test]
fn the_subject_is_the_newer_notes_whichever_arrives_last() {
    let older = note(
        "Studio rates list",
        Some("2026-11-01"),
        "The kiln firing price is NZ$40 a load.",
    );
    let newer = note(
        "Kiln firing price",
        Some("2026-11-08"),
        "Each load now costs NZ$55.",
    );
    for older_last in [false, true] {
        let f = Fixture::new();
        let (first, second) = if older_last {
            (("kiln-new.md", &newer), ("studio-rates.md", &older))
        } else {
            (("studio-rates.md", &older), ("kiln-new.md", &newer))
        };
        f.put(first.0, first.1);
        settle(&f);
        f.put(second.0, second.1);
        settle(&f);
        assert_eq!(
            rows(&f),
            vec![proposed("kiln-new.md", "studio-rates.md")],
            "older last: {older_last}"
        );
    }

    // Swapped titles: the newer's words are not in the older, so no pair, either way round.
    let older = note(
        "Kiln firing price",
        Some("2026-11-01"),
        "Each load costs NZ$40.",
    );
    let newer = note(
        "Studio rates list",
        Some("2026-11-08"),
        "The kiln firing price is NZ$55 a load.",
    );
    for older_last in [false, true] {
        let f = Fixture::new();
        let (first, second) = if older_last {
            (("studio-new.md", &newer), ("kiln-old.md", &older))
        } else {
            (("kiln-old.md", &older), ("studio-new.md", &newer))
        };
        f.put(first.0, first.1);
        settle(&f);
        f.put(second.0, second.1);
        settle(&f);
        assert_eq!(rows(&f), vec![], "older last: {older_last}");
    }
}

#[test]
fn a_corrects_line_stops_a_proposal() {
    for line in [format!("corrects: {OLD}"), format!("supersedes: {OLD}")] {
        let f = Fixture::new();
        disagreeing(&f);
        f.put(
            NEW,
            &format!(
                "---\ntitle: Widget plan price\ndate: 2026-11-08\n{line}\n---\nThe widget plan price is NZ$1,200 a month.\n"
            ),
        );
        settle(&f);
        assert_eq!(rows(&f), vec![], "{line}");
    }
}

#[test]
fn notes_that_agree_or_state_one_price_are_not_proposed() {
    let f = Fixture::new();
    f.put(
        OLD,
        &note(
            "Widget plan price",
            Some("2026-11-01"),
            "The widget plan price is NZ$900 a month.",
        ),
    );
    f.put(
        NEW,
        &note(
            "Widget plan price",
            Some("2026-11-08"),
            "Still $900 for the widget plan price.",
        ),
    );
    f.put(
        "widget-price-talk.md",
        &note(
            "Widget plan price",
            Some("2026-11-12"),
            "We talked the widget plan price over again.",
        ),
    );
    settle(&f);
    assert_eq!(rows(&f), vec![]);
}

#[test]
fn an_older_note_arriving_late_is_checked_as_the_older_side() {
    let f = Fixture::new();
    f.put(
        NEW,
        &note(
            "Widget plan price",
            Some("2026-11-08"),
            "The widget plan price is NZ$1,200 a month.",
        ),
    );
    settle(&f);
    f.put(
        OLD,
        &note(
            "Widget plan price",
            Some("2026-11-01"),
            "The widget plan price is NZ$900 a month.",
        ),
    );
    settle(&f);
    assert_eq!(rows(&f), vec![proposed(NEW, OLD)]);
}

fn saved(f: &Fixture, rel: &str, text: &str) {
    f.put(rel, text);
    let mut s = Store::open(f.data.path()).unwrap();
    let made = Made {
        rel: Path::new(rel),
        id: Uuid::now_v7(),
        hash: Sha256::digest(text.as_bytes()).into(),
        status: None,
        corrects: None,
    };
    s.saved(&f.vault(), &made, now(), today()).unwrap();
}

#[test]
fn a_capture_is_checked_by_the_next_batch() {
    let f = Fixture::new();
    f.put(
        OLD,
        &note(
            "Widget plan price",
            Some("2026-11-01"),
            "The widget plan price is NZ$900 a month.",
        ),
    );
    settle(&f);
    saved(
        &f,
        NEW,
        &note(
            "Widget plan price",
            Some("2026-11-08"),
            "The widget plan price is NZ$1,200 a month.",
        ),
    );
    settle(&f);
    assert_eq!(rows(&f), vec![proposed(NEW, OLD)]);
}

#[test]
fn a_note_saved_before_it_is_indexed_is_not_skipped() {
    let f = Fixture::new();
    f.put(
        OLD,
        &note(
            "Widget plan price",
            Some("2026-11-01"),
            "The widget plan price is NZ$900 a month.",
        ),
    );
    settle(&f);
    let before = read_to(&f);
    saved(
        &f,
        NEW,
        &note(
            "Widget plan price",
            Some("2026-11-08"),
            "The widget plan price is NZ$1,200 a month.",
        ),
    );
    let b = run(&f, propose::BATCH);
    assert_eq!((b.checked, b.written), (0, 0));
    assert_eq!(read_to(&f), before, "the watermark waits for the index");
    settle(&f);
    assert_eq!(rows(&f), vec![proposed(NEW, OLD)]);
}

#[test]
fn a_note_proposes_at_most_three() {
    let f = Fixture::new();
    // Five notes in all, so the subject is not too common to be one.
    for (day, price) in [(1, 100), (3, 300), (5, 500), (7, 700)] {
        f.put(
            &format!("widget-{day}.md"),
            &note(
                "Widget plan price",
                Some(&format!("2026-11-{day:02}")),
                &format!("The widget plan price is NZ${price}."),
            ),
        );
    }
    let mut idx = f.index();
    f.pass(&mut idx);
    // Only the newest is checked: the others are read past already.
    let mut s = Store::open(f.data.path()).unwrap();
    let last: i64 = f
        .store()
        .query_row("SELECT MAX(id) FROM history", [], |r| r.get(0))
        .unwrap();
    s.write_proposals(&[], &[], last, now()).unwrap();
    f.put(
        "widget-10.md",
        &note(
            "Widget plan price",
            Some("2026-11-10"),
            "The widget plan price is NZ$1,000.",
        ),
    );
    settle(&f);
    assert_eq!(
        rows(&f),
        vec![
            proposed("widget-10.md", "widget-3.md"),
            proposed("widget-10.md", "widget-5.md"),
            proposed("widget-10.md", "widget-7.md"),
        ]
    );
}

#[test]
fn a_pair_stored_the_other_way_is_not_written() {
    let f = Fixture::new();
    disagreeing(&f);
    let mut idx = f.index();
    f.pass(&mut idx);
    let mut s = Store::open(f.data.path()).unwrap();
    s.link(&id(&f, OLD), Link::Supersedes, &id(&f, NEW), now())
        .unwrap();
    while run(&f, propose::BATCH).more {}
    assert_eq!(
        rows(&f),
        vec![(OLD.into(), NEW.into(), "command".into(), "accepted".into())]
    );
}

#[test]
fn an_edit_that_keeps_the_difference_keeps_the_row() {
    let f = Fixture::new();
    disagreeing(&f);
    settle(&f);
    f.put(
        NEW,
        &note(
            "Widget plan price",
            Some("2026-11-08"),
            "The widget plan price went to NZ$1,200 a month. Tell the team.",
        ),
    );
    settle(&f);
    assert_eq!(rows(&f), vec![proposed(NEW, OLD)]);
}

#[test]
fn an_edit_that_agrees_drops_only_a_proposed_row() {
    let f = Fixture::new();
    disagreeing(&f);
    let third = "widget-price-later.md";
    f.put(
        third,
        &note(
            "Widget plan price",
            Some("2026-11-15"),
            "The widget plan price is NZ$1,500 a month.",
        ),
    );
    let mut idx = f.index();
    f.pass(&mut idx);
    let mut s = Store::open(f.data.path()).unwrap();
    s.link(&id(&f, third), Link::Supersedes, &id(&f, NEW), now())
        .unwrap();
    while run(&f, propose::BATCH).more {}
    assert_eq!(
        rows(&f),
        vec![
            proposed(NEW, OLD),
            (
                third.into(),
                NEW.into(),
                "command".into(),
                "accepted".into()
            ),
            proposed(third, OLD),
        ]
    );
    // The newer now agrees with the older, and the person's row stays whatever the words say.
    f.put(
        NEW,
        &note(
            "Widget plan price",
            Some("2026-11-08"),
            "The widget plan price is NZ$900 a month.",
        ),
    );
    settle(&f);
    assert_eq!(
        rows(&f),
        vec![
            (
                third.into(),
                NEW.into(),
                "command".into(),
                "accepted".into()
            ),
            proposed(third, OLD),
        ]
    );
}

#[test]
fn an_edit_to_the_older_note_keeps_a_valid_pair() {
    let f = Fixture::new();
    disagreeing(&f);
    settle(&f);
    f.put(
        OLD,
        &note(
            "Widget plan price",
            Some("2026-11-01"),
            "The widget plan price is NZ$900 a month, billed on the first.",
        ),
    );
    settle(&f);
    assert_eq!(rows(&f), vec![proposed(NEW, OLD)]);
}

#[test]
fn a_backfill_reads_from_the_first_history_row() {
    let f = Fixture::new();
    disagreeing(&f);
    let mut idx = f.index();
    f.pass(&mut idx);
    assert_eq!(read_to(&f), None);
    let b = run(&f, propose::BATCH);
    assert_eq!((b.checked, b.written, b.more), (3, 1, false));
    let last: i64 = f
        .store()
        .query_row("SELECT MAX(id) FROM history", [], |r| r.get(0))
        .unwrap();
    assert_eq!(read_to(&f), Some(last.to_string()));
    assert!(
        !Store::open(f.data.path())
            .unwrap()
            .proposals_owed()
            .unwrap()
    );
}

#[test]
fn a_batch_checks_at_most_its_limit() {
    let f = Fixture::new();
    disagreeing(&f);
    f.put("tea.md", "Green tea steeps for two minutes.\n");
    f.put("rope.md", "The rope is coiled by the door.\n");
    let mut idx = f.index();
    f.pass(&mut idx);
    let first = run(&f, 2);
    assert_eq!((first.checked, first.more), (2, true));
    let second = run(&f, 2);
    assert_eq!((second.checked, second.more), (2, true));
    let third = run(&f, 2);
    assert_eq!((third.checked, third.more), (1, false));
    assert_eq!(rows(&f), vec![proposed(NEW, OLD)]);
}

#[test]
fn batches_write_only_proposed_rows() {
    let f = Fixture::new();
    disagreeing(&f);
    f.put(
        "widget-price-later.md",
        &note(
            "Widget plan price",
            Some("2026-11-15"),
            "The widget plan price is 12% off: NZ$1,056.",
        ),
    );
    settle(&f);
    let all = rows(&f);
    assert!(!all.is_empty());
    assert!(
        all.iter()
            .all(|(_, _, by, state)| by == "proposal" && state == "proposed"),
        "{all:?}"
    );
}

/// A note the index chooses never to hold, such as a room post copied from another room, does
/// not hold the watermark for ever.
#[test]
fn a_note_the_index_skips_does_not_stop_the_batches() {
    let f = Fixture::new();
    f.put(
        OLD,
        &note(
            "Widget plan price",
            Some("2026-11-01"),
            "The widget plan price is NZ$900 a month.",
        ),
    );
    settle(&f);
    saved(
        &f,
        "rooms/pricing/copied.md",
        "---\ncopy_of: rooms/sales/original.md\n---\nThe widget plan price is NZ$1,200.\n",
    );
    saved(
        &f,
        NEW,
        &note(
            "Widget plan price",
            Some("2026-11-08"),
            "The widget plan price is NZ$1,200 a month.",
        ),
    );
    settle(&f);
    assert!(
        !Store::open(f.data.path())
            .unwrap()
            .proposals_owed()
            .unwrap()
    );
    assert_eq!(rows(&f), vec![proposed(NEW, OLD)]);
}

/// The newer note's subject matches words by their stems, so the late older note finds it by
/// them too.
#[test]
fn a_late_older_note_finds_a_newer_title_by_its_stems() {
    let older = note(
        "Studio rates list",
        Some("2026-11-01"),
        "The kiln load price is NZ$40.",
    );
    let newer = note(
        "Kilns loads prices",
        Some("2026-11-08"),
        "Each one now costs NZ$55.",
    );
    for older_last in [false, true] {
        let f = Fixture::new();
        let (first, second) = if older_last {
            (("kiln-new.md", &newer), ("studio-rates.md", &older))
        } else {
            (("studio-rates.md", &older), ("kiln-new.md", &newer))
        };
        f.put(first.0, first.1);
        settle(&f);
        f.put(second.0, second.1);
        settle(&f);
        assert_eq!(
            rows(&f),
            vec![proposed("kiln-new.md", "studio-rates.md")],
            "older last: {older_last}"
        );
    }
}

/// A row the index skipped for another reason, such as a failed embedding, does not hide a
/// note the index holds.
#[test]
fn a_held_note_whose_embedding_failed_is_still_checked() {
    let f = Fixture::new();
    disagreeing(&f);
    let newer = f.read(NEW);
    std::fs::remove_file(f.vault.path().join(NEW)).unwrap();
    settle(&f);
    f.put(NEW, &newer);
    let mut idx = f.index();
    f.pass(&mut idx);
    f.sql()
        .execute(
            "INSERT INTO skipped(path, why) VALUES (?1, 'embedding failed: x')",
            [NEW],
        )
        .unwrap();
    while run(&f, propose::BATCH).more {}
    assert_eq!(rows(&f), vec![proposed(NEW, OLD)]);
}

#[test]
fn a_batch_reads_past_rows_that_touch_no_note() {
    let f = Fixture::new();
    disagreeing(&f);
    settle(&f);
    let mut s = Store::open(f.data.path()).unwrap();
    s.link(&id(&f, OLD), Link::Corrects, &id(&f, "bread.md"), now())
        .unwrap();
    assert!(s.proposals_owed().unwrap());
    run(&f, propose::BATCH);
    assert!(!s.proposals_owed().unwrap());
}

#[test]
fn an_edit_while_the_other_note_is_gone_keeps_the_row() {
    let f = Fixture::new();
    disagreeing(&f);
    settle(&f);
    let old = f.read(OLD);
    std::fs::remove_file(f.vault.path().join(OLD)).unwrap();
    settle(&f);
    f.put(
        NEW,
        &note(
            "Widget plan price",
            Some("2026-11-08"),
            "The widget plan price is NZ$1,200 a month. Tell the team.",
        ),
    );
    settle(&f);
    f.put(OLD, &old);
    settle(&f);
    assert_eq!(rows(&f), vec![proposed(NEW, OLD)]);
}

#[test]
fn a_title_repeating_one_word_makes_no_pair() {
    let f = Fixture::new();
    f.put(
        OLD,
        &note("Widget widget", Some("2026-11-01"), "Widgets cost NZ$900."),
    );
    f.put(
        NEW,
        &note(
            "Widget widget",
            Some("2026-11-08"),
            "Widgets cost NZ$1,200.",
        ),
    );
    settle(&f);
    assert_eq!(rows(&f), vec![]);
}
