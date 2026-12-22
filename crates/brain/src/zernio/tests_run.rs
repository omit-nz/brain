//! `brain feed zernio pull` as the command runs it: what it says, and that a note kept as it was
//! is not indexed again. Every value is invented, as in `tests`.

use std::cell::RefCell;

use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::tests::{API, Fake, FakeSecrets, P1_NUMBERS, fake, test_key};
use super::tests_key::home;
use super::{Source, pull_and_save};
use crate::config::Config;

/// What one run said, and each time it asked for the index, whether it held the lock.
fn pull_once(
    t: &Fake,
    secrets: &FakeSecrets,
) -> (anyhow::Result<()>, String, Vec<bool>, tempfile::TempDir) {
    let (dir, dirs) = home();
    brain_platform::fs::create_dir_private(&dir.path().join("vault")).unwrap();
    Config::edit(&dirs, |c| {
        c.feed.zernio.accounts = vec!["acc_ig".into(), "acc_yt".into()];
    })
    .unwrap();
    let indexed = RefCell::new(Vec::new());
    let mut out = Vec::new();
    let r = pull_and_save(
        &dirs,
        &Source {
            transport: t,
            api: API,
            pace: t,
            secrets,
        },
        "2026-12-21T08:00:00Z".parse::<Timestamp>().unwrap(),
        &TimeZone::UTC,
        None,
        &mut out,
        &mut |_, locked, _| {
            indexed.borrow_mut().push(locked);
            Ok(())
        },
    );
    (
        r,
        String::from_utf8(out).unwrap(),
        indexed.into_inner(),
        dir,
    )
}

fn kept() -> FakeSecrets {
    let s = FakeSecrets::default();
    *s.kept.borrow_mut() = Some(test_key());
    s
}

#[test]
fn a_pull_says_what_it_read_and_what_it_wrote() {
    let (r, said, indexed, _dir) = pull_once(&fake(), &kept());
    r.unwrap();
    for line in [
        "Zernio, week 2026-W51: 3 posts this week, numbers for 3 rows.",
        "2 booked through Zernio, 1 published natively.",
        "feeds/zernio/2026-W51.md: written",
    ] {
        assert!(said.contains(line), "{line:?} not in {said}");
    }
    assert_eq!(indexed, [true], "{said}");
}

#[test]
fn a_note_kept_as_it_was_is_not_indexed() {
    let (dir, dirs) = home();
    brain_platform::fs::create_dir_private(&dir.path().join("vault")).unwrap();
    Config::edit(&dirs, |c| {
        c.feed.zernio.accounts = vec!["acc_ig".into(), "acc_yt".into()];
    })
    .unwrap();
    let s = kept();
    let run = |t: &Fake| {
        let indexed = RefCell::new(0);
        let mut out = Vec::new();
        pull_and_save(
            &dirs,
            &Source {
                transport: t,
                api: API,
                pace: t,
                secrets: &s,
            },
            "2026-12-21T08:00:00Z".parse::<Timestamp>().unwrap(),
            &TimeZone::UTC,
            None,
            &mut out,
            &mut |_, _, _| {
                *indexed.borrow_mut() += 1;
                Ok(())
            },
        )
        .unwrap();
        (String::from_utf8(out).unwrap(), indexed.into_inner())
    };
    let (_, first) = run(&fake().on("/analytics?postId=p2", 200, P1_NUMBERS));
    assert_eq!(first, 1);
    let quota = r#"{"details":{"quotaExhausted":true,"resetsAt":"2026-12-22T00:00:00Z"}}"#;
    let (said, again) = run(&fake().on("/analytics?postId=p1", 429, quota));
    assert!(
        said.contains("kept as it was; it holds more numbers than this pull read"),
        "{said}"
    );
    assert_eq!(again, 0, "a note kept as it was was indexed: {said}");
}

#[test]
fn a_pull_with_no_key_says_connect_first() {
    let (r, said, indexed, _dir) = pull_once(&fake(), &FakeSecrets::default());
    let e = format!("{:#}", r.unwrap_err());
    assert!(e.contains("not connected yet"), "{e}");
    assert!(said.is_empty() && indexed.is_empty());
}

#[test]
fn a_pull_zernio_stops_writes_nothing() {
    let quota = r#"{"details":{"quotaExhausted":true,"resetsAt":"2026-12-22T00:00:00Z"}}"#;
    let (r, said, indexed, dir) = pull_once(&Fake::default().on("/accounts", 429, quota), &kept());
    r.unwrap();
    assert!(
        said.contains("Zernio's quota is used up; try again after"),
        "{said}"
    );
    assert!(!said.contains("written"), "{said}");
    assert!(indexed.is_empty());
    assert!(!dir.path().join("vault/feeds").exists());
}
