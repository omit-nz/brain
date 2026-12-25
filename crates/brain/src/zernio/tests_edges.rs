//! Edges a third reading found: bracket runs that survive a defuse, a key ending in a quote,
//! reasons from Zernio written outside the table, numbers a platform could not sync, and the
//! branches of the pull and of connect that no earlier test would miss. Every value is invented,
//! as in `tests`.

use std::cell::{Cell, RefCell};
use std::io;

use super::client::redact;
use super::note::{Saved, cell};
use super::pull::{Got, Origin};
use super::tests::save;
use super::tests::{API, NONE_V2, P1_NUMBERS, POSTS_1, chosen, fake, note_text, run, test_key};
use super::tests_key::home;
use super::{Key, Secrets};

#[test]
fn no_run_of_brackets_leaves_a_wikilink() {
    for text in [
        "[[a]]",
        "[[[b]]]",
        "[[[[c]]]]",
        "x[[[[[y]]]]]z",
        "][[]][[ ][ [][]]",
        "[ [[ ] ]] [[[",
    ] {
        let out = cell(text);
        assert!(!out.contains("[["), "{text:?} gave {out:?}");
        assert!(!out.contains("]]"), "{text:?} gave {out:?}");
    }
}

#[test]
fn a_key_ending_in_a_quote_leaves_nothing_of_itself() {
    let k = ["zk", "live", "Q7fake", "endsInQuote\""].join("_");
    let key = Key::parse(&k).unwrap();
    let json = serde_json::to_string(&k).unwrap();
    let escaped = &json[1..json.len() - 1];
    assert_eq!(redact(&format!("at {escaped} end"), &key), "at [key] end");
    assert_eq!(redact(&format!("at {k} end"), &key), "at [key] end");
}

#[test]
fn reasons_from_zernio_stay_on_one_line_and_never_make_a_link() {
    let body = "line one\nline two [[x]]\n- a list item";
    let p = run(&fake().on("/analytics?postId=p1", 500, body), &chosen());
    let text = note_text(&p);
    let reason = text
        .lines()
        .find(|l| l.contains("line one"))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(reason.contains("line one line two"), "{reason}");
    assert!(!text.contains("[["), "{text}");
    assert!(!text.lines().any(|l| l == "- a list item"), "{text}");
}

#[test]
fn unavailable_with_zeros_says_no_data() {
    let zeros = r#"{"postId":"p1","status":"published","syncStatus":"unavailable","platformAnalytics":[
      {"platform":"instagram","status":"published","syncStatus":"unavailable","accountId":"acc_ig",
       "errorMessage":"Analytics are not offered for this media type.",
       "analytics":{"likes":0,"comments":0,"views":0,"reach":0,"saves":0}}]}"#;
    let p = run(&fake().on("/analytics?postId=p1", 200, zeros), &chosen());
    let ig = p
        .rows
        .iter()
        .find(|r| r.post == "p1" && r.platform == "instagram")
        .unwrap();
    assert!(matches!(ig.got, Got::NoData(_)), "{:?}", ig.got);
    let text = note_text(&p);
    let line = text
        .lines()
        .find(|l| l.contains("| instagram | booked") && l.contains("Planting"))
        .unwrap();
    assert!(
        line.ends_with("| no data | no data | no data | no data | no data |"),
        "{line}"
    );
}

#[test]
fn a_pull_zernio_kept_busy_never_replaces_a_fuller_note() {
    let vault = tempfile::tempdir().unwrap();
    let full = run(
        &fake().on("/analytics?postId=p2", 200, P1_NUMBERS),
        &chosen(),
    );
    assert!(matches!(
        save(vault.path(), &full).unwrap(),
        Saved::Written(_)
    ));
    let path = vault.path().join("feeds/zernio/2026-W51.md");
    let before = std::fs::read_to_string(&path).unwrap();
    let busy = r#"{"error":"Rate limit exceeded.","details":{"retryAfterSeconds":1}}"#;
    let t = fake().at(
        "https://zernio.invalid/api/v1/analytics?postId=p1",
        vec![(429, busy.into()), (429, busy.into())],
    );
    let cut = run(&t, &chosen());
    assert!(matches!(
        save(vault.path(), &cut).unwrap(),
        Saved::KeptFuller
    ));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn a_booked_post_outside_the_week_does_not_hide_its_native_copy() {
    // p1 went out the week before; its Instagram copy, `n_dup` with the same platform id, reads
    // as published this week. Only a booked post with a row here may hide a native one.
    let earlier = POSTS_1
        .replace("2026-12-15T09:00:00.000Z", "2026-12-08T09:00:00.000Z")
        .replace("2026-12-15T09:00:05.000Z", "2026-12-08T09:00:05.000Z")
        .replace("2026-12-15T09:00:06.000Z", "2026-12-08T09:00:06.000Z");
    let t = fake()
        .on("/posts?limit=100&page=1&includeHidden=true", 200, &earlier)
        .on("/analytics?postId=n_dup", 200, P1_NUMBERS);
    let p = run(&t, &chosen());
    assert!(!p.rows.iter().any(|r| r.post == "p1"), "{:?}", p.rows);
    let dup = p.rows.iter().find(|r| r.post == "n_dup");
    assert_eq!(dup.map(|r| r.origin), Some(Origin::Native), "{:?}", p.rows);
}

/// One booked post on `acc_ig` this week, with this post status and no status of its own target.
fn one_post(post_status: &str, target_status: Option<&str>) -> String {
    let target = target_status.map_or(String::new(), |s| format!(r#","status":"{s}""#));
    format!(
        r#"{{"posts":[{{"_id":"q1","content":"One post","status":"{post_status}",
          "scheduledFor":"2026-12-16T09:00:00.000Z",
          "platforms":[{{"platform":"instagram","accountId":"acc_ig"{target}}}]}}],
         "pagination":{{"page":1,"limit":100,"total":1,"pages":1}}}}"#
    )
}

pub(super) fn got_for(post_status: &str, target_status: Option<&str>) -> (Got, bool) {
    let t = fake()
        .on(
            "/posts?limit=100&page=1&includeHidden=true",
            200,
            &one_post(post_status, target_status),
        )
        .on(
            "/posts?limit=100&page=2&includeHidden=true",
            200,
            r#"{"posts":[],"pagination":{"pages":1}}"#,
        )
        .on("/analytics?postId=q1", 200, P1_NUMBERS)
        .on_v2(
            "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
            200,
            NONE_V2,
        );
    let p = run(&t, &chosen());
    let row = p.rows.into_iter().find(|r| r.post == "q1").unwrap();
    (row.got, t.asked("/analytics?postId=q1"))
}

#[test]
fn a_failed_post_with_no_target_status_says_failed() {
    assert_eq!(got_for("failed", None), (Got::PostFailed, false));
}

#[test]
fn a_failed_post_with_a_target_still_pending_says_failed() {
    let pending = |post: &str| got_for(post, Some("pending"));
    assert_eq!(pending("failed"), (Got::PostFailed, false));
    assert_eq!(pending("scheduled"), (Got::NotOut("not out yet"), false));
}

#[test]
fn a_partial_post_with_no_target_status_is_read() {
    let (got, asked) = got_for("partial", None);
    assert!(asked, "a partly published post was not asked about");
    assert!(
        matches!(&got, Got::Numbers(n) if n.likes == Some(42.0)),
        "{got:?}"
    );
}

#[test]
fn a_post_awaiting_approval_says_so() {
    assert_eq!(
        got_for("pending_approval", Some("pending")),
        (Got::NotOut("awaiting approval"), false)
    );
}

/// A store that keeps the first `works` keys it is given and refuses every one after.
struct RefusesLater {
    kept: RefCell<Option<String>>,
    works: Cell<usize>,
}

impl Secrets for RefusesLater {
    fn store(&self, key: &Key) -> io::Result<()> {
        if self.works.get() == 0 {
            return Err(io::Error::other("the store is locked"));
        }
        self.works.set(self.works.get() - 1);
        *self.kept.borrow_mut() = Some(key.expose().to_string());
        Ok(())
    }

    fn load(&self) -> io::Result<Option<Key>> {
        Ok(self
            .kept
            .borrow()
            .as_deref()
            .map(|k| Key::parse(k).unwrap()))
    }

    fn forget(&self) -> io::Result<()> {
        *self.kept.borrow_mut() = None;
        Ok(())
    }
}

#[test]
fn a_failed_save_that_cannot_put_the_old_key_back_says_connect_again() {
    let (_dir, dirs) = home();
    // The first connect and the second's new key are kept; putting the old key back is refused.
    let s = RefusesLater {
        kept: RefCell::new(None),
        works: Cell::new(2),
    };
    let k = test_key();
    let t = fake();
    let mut out = Vec::new();
    let mut typed = io::Cursor::new(format!("{k}\nall\n").into_bytes());
    super::connect(&dirs, &t, API, &t, &s, &mut typed, &mut out).unwrap();
    let config = dirs.config.join("config.toml");
    brain_platform::fs::remove(&config).unwrap();
    brain_platform::fs::create_dir_private(&config).unwrap();
    let second = ["zk", "live", "SECONDfake", "KEY", "9876543210"].join("_");
    let mut typed = io::Cursor::new(format!("{second}\nall\n").into_bytes());
    let e = super::connect(&dirs, &t, API, &t, &s, &mut typed, &mut out).unwrap_err();
    let e = format!("{e:#}");
    assert!(e.contains("could not be put back"), "{e}");
    assert!(e.contains("connect again"), "{e}");
    assert!(!e.contains(&second) && !e.contains(&k), "{e}");
}
