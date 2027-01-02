//! Which numbers a week's note holds, told one by one: a pull takes its place only with every one
//! of them, in a note of this build, of releases 0.14.0 and 0.14.1 and of a build that counted by
//! row. Every value is invented, as in `tests`.

use std::path::{Path, PathBuf};

use brain_note::Split;

use super::note::Saved;
use super::pull::Pulled;
use super::tests::{
    ALL_READ, Fake, NATIVE_IG, NONE_V2, P1_NUMBERS, POSTS_1, chosen, fake, note_text, run, save,
};
use crate::import::provider::{Rendered, id_of, note, sha, write};

const POSTS: &str = "/posts?limit=100&page=1&includeHidden=true";
const NATIVE: &str = "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100";

/// The marks in the note releases 0.14.0 and 0.14.1 write of `whole`, as they write them.
const MARKS_0_14_1: &str = "0cefd2e4f33c4619 14fb4a38c2da4c79 233efe8fa29242ab 5c7db5578c0a491c \
                            6c8187e2a54b43e3 7b1e8609b53b4d01 847f6f1b6c704adc b740036651ec46f0 \
                            cdd0ec3790534ee5 d57eb1037ccd418a dc5c8ed7b8fe4331 dd3c65e87e3947ec \
                            e39d4cc2d0d24442 f6c704ead785408b";

/// The marks in the note releases 0.14.0 and 0.14.1 write of `stories(STORY)`, as they write them:
/// the likes and saves of both stories among them, which this build does not read.
const STORY_MARKS_0_14_1: &str = "0cefd2e4f33c4619 107eb807d844458f 14fb4a38c2da4c79 233efe8fa29242ab \
                                  2fcb66470b85455f 5c7db5578c0a491c 6c8187e2a54b43e3 7b1e8609b53b4d01 \
                                  847f6f1b6c704adc b740036651ec46f0 cdd0ec3790534ee5 d57eb1037ccd418a \
                                  dc5c8ed7b8fe4331 dd3c65e87e3947ec e39d4cc2d0d24442 eff993d701ec450a \
                                  f6c704ead785408b";

/// What Zernio answers of a story: a 0 for its likes and saves, which a story does not report.
const STORY: &str = r#"{"likes":0,"comments":1,"views":80,"reach":70,"saves":0}"#;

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

/// `numbers` as Zernio's answer for an Instagram post.
fn instagram(numbers: &str) -> String {
    format!(
        r#"{{"platformAnalytics":[{{"platform":"instagram","status":"published",
            "syncStatus":"synced","accountId":"acc_ig","analytics":{numbers}}}]}}"#
    )
}

/// The week where the booked p2 and the native n1 are Instagram stories, each with `numbers`.
fn stories(numbers: &str) -> Fake {
    let to = r#""accountId":"acc_ig"}]}"#;
    let story = r#""accountId":"acc_ig","platformSpecificData":{"contentType":"story"}}]}"#;
    let booked = POSTS_1.replace(to, story);
    assert_ne!(booked, POSTS_1);
    let native = NATIVE_IG.replace(
        r#""mediaProductType":null"#,
        r#""mediaProductType":"STORY""#,
    );
    assert_ne!(native, NATIVE_IG);
    fake()
        .on(POSTS, 200, &booked)
        .on_v2(NATIVE, 200, &native)
        .on("/analytics?postId=p2", 200, &instagram(numbers))
        .on("/analytics?postId=n1", 200, &instagram(numbers))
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
fn marks_of_a_storys_likes_and_saves_do_not_keep_a_note_of_release_0_14_1() {
    let vault = noted(&[("numbers_read", "17"), ("cells_read", STORY_MARKS_0_14_1)]);
    let pulled = run(&stories(STORY), &chosen());
    assert_eq!(pulled.read, 13, "{:?}", pulled.rows);
    replaced(vault.path(), &pulled);
}

#[test]
fn any_other_number_lost_keeps_a_note_of_release_0_14_1_with_stories() {
    let vault = noted(&[("numbers_read", "17"), ("cells_read", STORY_MARKS_0_14_1)]);
    // `read` is what is left of the stories week's 13, so a case whose edit broke the answer fails.
    let keeps = |t: Fake, read: usize| {
        let pulled = run(&t, &chosen());
        assert_eq!(pulled.read, read, "{:?}", pulled.rows);
        kept(vault.path(), &pulled);
    };
    // Another number of a story, the booked one and the native one.
    for lost in [r#""comments":1,"#, r#""views":80,"#, r#""reach":70,"#] {
        let fewer = STORY.replace(lost, "");
        assert_ne!(fewer, STORY);
        for story in ["p2", "n1"] {
            let of = format!("/analytics?postId={story}");
            keeps(stories(STORY).on(&of, 200, &instagram(&fewer)), 12);
        }
    }
    // The likes or the saves of a post that is no story, in a week with stories.
    for lost in [r#""likes":42,"#, r#""saves":7,"#] {
        let fewer = P1_NUMBERS.replace(lost, "");
        assert_ne!(fewer, P1_NUMBERS);
        keeps(stories(STORY).on("/analytics?postId=p1", 200, &fewer), 12);
    }
    // A story this pull does not show, so it cannot know it for one.
    keeps(stories(STORY).on_v2(NATIVE, 200, NONE_V2), 10);
}

#[test]
fn likes_lost_on_youtube_keep_the_note_though_zernio_says_story() {
    // Only an Instagram story reports no likes: the word alone excuses nothing on YouTube.
    let to = r#""publishedAt":"2026-12-15T09:00:06.000Z","#;
    let story = format!(r#"{to}"platformSpecificData":{{"contentType":"story"}},"#);
    let booked = POSTS_1.replace(to, &story);
    assert_ne!(booked, POSTS_1);
    let fewer = P1_NUMBERS.replace(r#""likes":9,"#, "");
    assert_ne!(fewer, P1_NUMBERS);

    let count = ALL_READ.to_string();
    let vault = noted(&[
        ("numbers_read", count.as_str()),
        ("cells_read", MARKS_0_14_1),
    ]);
    let week = || whole().on(POSTS, 200, &booked);
    let lost = run(&week().on("/analytics?postId=p1", 200, &fewer), &chosen());
    assert!(
        lost.rows.iter().any(|r| r.platform == "youtube" && r.story),
        "{:?}",
        lost.rows
    );
    kept(vault.path(), &lost);
    replaced(vault.path(), &run(&week(), &chosen()));
}

#[test]
fn a_note_holds_the_marks_and_the_count_release_0_14_1_reads() {
    let text = note_text(&run(&whole(), &chosen()));
    let fm = Split::parse(&text).fm.unwrap().unwrap();
    assert_eq!(fm.words("cells_read").as_deref(), Some(MARKS_0_14_1));
    assert_eq!(fm.words("numbers_read"), Some(ALL_READ.to_string()));
}

#[test]
fn a_note_of_a_week_with_stories_holds_no_marks_for_their_likes_and_saves() {
    let text = note_text(&run(&stories(STORY), &chosen()));
    let fm = Split::parse(&text).fm.unwrap().unwrap();
    let cells = fm.words("cells_read").unwrap();
    let old: Vec<&str> = STORY_MARKS_0_14_1.split_whitespace().collect();
    // The same marks releases 0.14.0 and 0.14.1 write, but for the likes and saves of two stories.
    assert!(cells.split(' ').all(|m| old.contains(&m)), "{cells}");
    assert_eq!(cells.split(' ').count(), old.len() - 4);
    assert_eq!(fm.words("numbers_read").as_deref(), Some("13"));
}

#[test]
fn a_note_that_counts_by_row_is_judged_by_its_counts() {
    // As a build before the marks wrote it.
    let pulled = run(&whole(), &chosen());
    // The counts of the pull, with one more held for the row at `raised`.
    let counts = |raised: Option<usize>| {
        let of = |(i, r): (usize, &super::pull::Row)| {
            let row = sha(format!("{}\n{}\n{}", r.account_id, r.platform, r.post).as_bytes());
            let more = usize::from(raised == Some(i));
            format!("{}.{}", &row[..8], r.got.count() + more)
        };
        let all = pulled.rows.iter().enumerate().map(of);
        all.collect::<Vec<_>>().join(" ")
    };
    // The total alone would let either be replaced.
    // One row short is enough, though every other row holds as much as before.
    let short = pulled.rows.iter().position(|r| r.got.count() > 0);
    assert!(pulled.rows.iter().filter(|r| r.got.count() > 0).count() > 1);
    for (raised, stays) in [(None, false), (short, true)] {
        let vault = noted(&[("numbers_read", "1"), ("numbers_by_row", &counts(raised))]);
        if stays {
            kept(vault.path(), &pulled);
        } else {
            replaced(vault.path(), &pulled);
        }
    }
}
