//! Which numbers a week's note holds, told one by one: a pull takes its place only with every one
//! of them, in a note of this build, of release 0.14.1 and of a build that counted by row. Every
//! value is invented, as in `tests`.

use std::path::{Path, PathBuf};

use brain_note::Split;

use super::note::Saved;
use super::pull::Pulled;
use super::tests::{ALL_READ, Fake, P1_NUMBERS, chosen, fake, note_text, run, save};
use crate::import::provider::{Rendered, id_of, note, sha, write};

/// The marks in the note release 0.14.1 wrote of `whole`, as it wrote them.
const MARKS_0_14_1: &str = "0cefd2e4f33c4619 14fb4a38c2da4c79 233efe8fa29242ab 5c7db5578c0a491c \
                            6c8187e2a54b43e3 7b1e8609b53b4d01 847f6f1b6c704adc b740036651ec46f0 \
                            cdd0ec3790534ee5 d57eb1037ccd418a dc5c8ed7b8fe4331 dd3c65e87e3947ec \
                            e39d4cc2d0d24442 f6c704ead785408b";

/// Zernio with every number of the week in.
fn whole() -> Fake {
    fake().on("/analytics?postId=p2", 200, P1_NUMBERS)
}

/// `whole`, where p1 on Instagram has lost its saves and gained its views: as many numbers as
/// before, in the row and in all.
fn swapped() -> Fake {
    let numbers = P1_NUMBERS.replace(r#""saves":7,"views":null"#, r#""views":900"#);
    assert_ne!(numbers, P1_NUMBERS);
    whole().on("/analytics?postId=p1", 200, &numbers)
}

fn week_note(vault: &Path) -> PathBuf {
    vault.join("feeds/zernio/2026-W51.md")
}

/// A vault whose note of the week is brain's own, with `held` in its frontmatter.
fn noted(held: &[(&str, &str)]) -> tempfile::TempDir {
    let vault = tempfile::tempdir().unwrap();
    let rel = PathBuf::from("feeds/zernio/2026-W51.md");
    let text = note(&id_of("zernio:2026-W51"), held, "me", "Old\n").unwrap();
    let first = rel.clone();
    write(vault.path(), &[Rendered { rel, first, text }]).unwrap();
    vault
}

/// `pulled` leaves the note in `vault` as it was.
fn kept(vault: &Path, pulled: &Pulled) {
    let before = std::fs::read_to_string(week_note(vault)).unwrap();
    let saved = save(vault, pulled).unwrap();
    assert!(matches!(saved, Saved::KeptFuller), "{saved:?}");
    assert_eq!(std::fs::read_to_string(week_note(vault)).unwrap(), before);
}

/// `pulled` takes the place of the note in `vault`.
fn replaced(vault: &Path, pulled: &Pulled) {
    let saved = save(vault, pulled).unwrap();
    assert!(matches!(saved, Saved::Written(_)), "{saved:?}");
    assert_eq!(
        std::fs::read_to_string(week_note(vault)).unwrap(),
        note_text(pulled)
    );
}

#[test]
fn a_row_that_loses_one_number_and_gains_another_keeps_the_note() {
    let vault = tempfile::tempdir().unwrap();
    replaced(vault.path(), &run(&whole(), &chosen()));
    let second = run(&swapped(), &chosen());
    assert_eq!(second.read, ALL_READ, "{:?}", second.rows);
    kept(vault.path(), &second);

    // Both the number lost and the one gained are in a later pull, which takes its place.
    let both = P1_NUMBERS.replace(r#""views":null"#, r#""views":900"#);
    let third = run(&whole().on("/analytics?postId=p1", 200, &both), &chosen());
    assert_eq!(third.read, ALL_READ + 1, "{:?}", third.rows);
    replaced(vault.path(), &third);
}

#[test]
fn a_note_of_release_0_14_1_is_judged_by_its_marks() {
    let count = ALL_READ.to_string();
    let held = [
        ("numbers_read", count.as_str()),
        ("cells_read", MARKS_0_14_1),
    ];
    let vault = noted(&held);
    kept(vault.path(), &run(&swapped(), &chosen()));
    replaced(vault.path(), &run(&whole(), &chosen()));
}

#[test]
fn a_note_holds_the_marks_and_the_count_release_0_14_1_reads() {
    let text = note_text(&run(&whole(), &chosen()));
    let fm = Split::parse(&text).fm.unwrap().unwrap();
    assert_eq!(fm.words("cells_read").as_deref(), Some(MARKS_0_14_1));
    assert_eq!(fm.words("numbers_read"), Some(ALL_READ.to_string()));
}

#[test]
fn a_note_that_counts_by_row_is_judged_by_its_counts() {
    // As a build before the marks wrote it.
    let pulled = run(&whole(), &chosen());
    let counts = |more: usize| {
        let of = |r: &super::pull::Row| {
            let row = sha(format!("{}\n{}\n{}", r.account_id, r.platform, r.post).as_bytes());
            format!("{}.{}", &row[..8], r.got.count() + more)
        };
        pulled.rows.iter().map(of).collect::<Vec<_>>().join(" ")
    };
    // The total alone would let either be replaced.
    for (more, stays) in [(0, false), (1, true)] {
        let vault = noted(&[("numbers_read", "1"), ("numbers_by_row", &counts(more))]);
        if stays {
            kept(vault.path(), &pulled);
        } else {
            replaced(vault.path(), &pulled);
        }
    }
}
