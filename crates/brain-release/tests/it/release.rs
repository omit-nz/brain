use std::collections::BTreeMap;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use brain_release::{Accepted, Last, Manifest, Refused, Release, Verified, accept, check, sign};
use ed25519_dalek::{Signer, SigningKey, VerifyingKey};
use jiff::Timestamp;

fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32])
}

fn public(n: u8) -> VerifyingKey {
    key(n).verifying_key()
}

fn t(n: i64) -> Timestamp {
    Timestamp::from_second(n).unwrap()
}

fn notes(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(p, text)| (p.to_string(), text.to_string()))
        .collect()
}

fn on(v: &Verified) -> Last<'_> {
    Last {
        manifest: v.manifest(),
        hash: v.hash(),
    }
}

/// A release signed on top of `last`, for service `a` with key 1.
fn next(last: Option<&Verified>, pairs: &[(&str, &str)], at: i64) -> Release {
    sign(last.map(on), "a", notes(pairs), t(at), &key(1))
}

fn taken(release: Release, served: Option<&Verified>) -> Verified {
    match accept(release, &public(1), "a", served) {
        Ok(Accepted::Next(v)) => *v,
        Ok(Accepted::Current) => panic!("already served"),
        Err(e) => panic!("{e}"),
    }
}

fn refused(release: Release, served: Option<&Verified>) -> Refused {
    match accept(release, &public(1), "a", served) {
        Err(e) => e,
        Ok(_) => panic!("accepted"),
    }
}

/// `manifest`, signed as it stands with key 1.
fn by_hand(manifest: String, notes: BTreeMap<String, String>) -> Release {
    let signature = URL_SAFE_NO_PAD.encode(key(1).sign(manifest.as_bytes()).to_bytes());
    Release {
        manifest,
        signature,
        notes,
    }
}

fn changed(release: &Release, change: impl FnOnce(&mut Manifest)) -> Release {
    let mut m: Manifest = serde_json::from_str(&release.manifest).unwrap();
    change(&mut m);
    by_hand(serde_json::to_string(&m).unwrap(), release.notes.clone())
}

fn approved(v: &Verified, path: &str) -> Timestamp {
    v.manifest().notes[path].approved_at
}

#[test]
fn a_signed_release_is_accepted_and_a_resend_is_current() {
    let release = next(None, &[("a.md", "one")], 1);
    let served = taken(release.clone(), None);
    assert_eq!(served.manifest().number, 1);
    assert_eq!(served.manifest().previous, None);
    assert!(matches!(
        accept(release, &public(1), "a", Some(&served)),
        Ok(Accepted::Current)
    ));
}

#[test]
fn one_changed_byte_anywhere_is_refused() {
    let release = next(None, &[("a.md", "one")], 1);

    let mut manifest = release.clone();
    assert!(manifest.manifest.contains("\"number\":1"));
    manifest.manifest = manifest.manifest.replace("\"number\":1", "\"number\":2");
    assert_eq!(refused(manifest, None), Refused::Signature);

    let mut signature = release.clone();
    let first = if signature.signature.starts_with('A') {
        "B"
    } else {
        "A"
    };
    signature.signature.replace_range(0..1, first);
    assert_eq!(refused(signature, None), Refused::Signature);

    let mut note = release;
    note.notes.insert("a.md".into(), "onf".into());
    assert_eq!(refused(note, None), Refused::Notes);
}

#[test]
fn another_key_or_service_is_refused() {
    let release = next(None, &[("a.md", "one")], 1);
    assert_eq!(
        check(release.clone(), &public(2), "a").err(),
        Some(Refused::Signature)
    );
    assert_eq!(
        check(release, &public(1), "other").err(),
        Some(Refused::Service)
    );
}

#[test]
fn an_extra_or_missing_note_is_refused() {
    let release = next(None, &[("a.md", "one")], 1);
    let mut extra = release.clone();
    extra.notes.insert("b.md".into(), "two".into());
    assert_eq!(refused(extra, None), Refused::Notes);
    let mut missing = release;
    missing.notes.clear();
    assert_eq!(refused(missing, None), Refused::Notes);
}

#[test]
fn a_path_leaving_the_folder_is_refused() {
    for path in [
        "../a.md",
        "/a.md",
        "a/../../b.md",
        "a\\b.md",
        ".git/a.md",
        "a//b.md",
        "a\n.md",
        "a.txt",
        "",
    ] {
        let release = next(None, &[(path, "one")], 1);
        assert_eq!(refused(release, None), Refused::Path, "{path:?}");
    }
    taken(next(None, &[("deep/er/a b.md", "one")], 1), None);
}

#[test]
fn replayed_older_and_skipped_numbers_are_refused() {
    let first = next(None, &[("a.md", "one")], 1);
    let one = taken(first.clone(), None);
    let two = taken(next(Some(&one), &[("a.md", "two")], 2), Some(&one));
    assert_eq!(refused(first, Some(&two)), Refused::Order);

    let unsent = check(next(Some(&two), &[("a.md", "three")], 3), &public(1), "a").unwrap();
    let skipped = next(Some(&unsent), &[("a.md", "four")], 4);
    assert_eq!(refused(skipped, Some(&two)), Refused::Order);

    let rival = next(Some(&one), &[("a.md", "other two")], 3);
    assert_eq!(refused(rival, Some(&two)), Refused::Order);

    let wrong_parent = changed(&next(Some(&two), &[("a.md", "two")], 3), |m| {
        m.previous = Some(one.hash().to_string())
    });
    assert_eq!(refused(wrong_parent, Some(&two)), Refused::Order);

    let leapt = changed(&next(Some(&two), &[("a.md", "two")], 3), |m| m.number = 5);
    assert_eq!(refused(leapt, Some(&two)), Refused::Order);
}

#[test]
fn approved_times_follow_the_bytes() {
    let one = taken(next(None, &[("a.md", "x"), ("b.md", "y")], 1), None);
    let moved = [("moved.md", "x"), ("b.md", "y"), ("c.md", "x")];
    let two = taken(next(Some(&one), &moved, 2), Some(&one));
    assert_eq!(approved(&two, "moved.md"), t(1));
    assert_eq!(approved(&two, "c.md"), t(1));
    assert_eq!(approved(&two, "b.md"), t(1));

    let three = taken(next(Some(&two), &[("b.md", "edited")], 3), Some(&two));
    assert_eq!(approved(&three, "b.md"), t(3));
    let four = taken(next(Some(&three), &[("b.md", "y")], 4), Some(&three));
    assert_eq!(approved(&four, "b.md"), t(4));

    let five = taken(next(Some(&four), &[], 5), Some(&four));
    let six = taken(next(Some(&five), &[("b.md", "y")], 6), Some(&five));
    assert_eq!(approved(&six, "b.md"), t(6));
}

#[test]
fn a_changed_approved_time_on_unchanged_bytes_is_refused() {
    let one = taken(next(None, &[("a.md", "x")], 1), None);
    let honest = next(Some(&one), &[("a.md", "x"), ("b.md", "new")], 2);

    let redated = changed(&honest, |m| {
        m.notes.get_mut("a.md").unwrap().approved_at = t(2)
    });
    assert_eq!(refused(redated, Some(&one)), Refused::ApprovedAt);

    let backdated = changed(&honest, |m| {
        m.notes.get_mut("b.md").unwrap().approved_at = t(1)
    });
    assert_eq!(refused(backdated, Some(&one)), Refused::ApprovedAt);
}

#[test]
fn a_new_service_id_takes_any_number_and_keeps_the_times() {
    let one = taken(next(None, &[("a.md", "x")], 1), None);
    let old = next(Some(&one), &[("a.md", "x")], 2);
    let moved = sign(Some(on(&one)), "b", notes(&[("a.md", "x")]), t(9), &key(1));
    let Ok(Accepted::Next(v)) = accept(moved, &public(1), "b", Some(&one)) else {
        panic!("a new id takes its first release");
    };
    assert_eq!(v.manifest().number, 2);
    assert_eq!(approved(&v, "a.md"), t(1));
    let fresh = sign(None, "b", notes(&[("a.md", "x")]), t(9), &key(1));
    assert!(matches!(
        accept(fresh, &public(1), "b", Some(&one)),
        Ok(Accepted::Next(_))
    ));
    assert_eq!(
        accept(old, &public(1), "b", None).err(),
        Some(Refused::Service)
    );
}

#[test]
fn a_new_key_takes_its_first_release() {
    let one = taken(next(None, &[("a.md", "x")], 1), None);
    let mut lost = one.manifest().clone();
    lost.number = 8;
    let last = Last {
        manifest: &lost,
        hash: "unknown to the server",
    };
    let release = sign(Some(last), "a", notes(&[("a.md", "x")]), t(9), &key(2));
    let Ok(Accepted::Next(v)) = accept(release, &public(2), "a", Some(&one)) else {
        panic!("a new key takes its first release");
    };
    assert_eq!(v.manifest().number, 9);
}

#[test]
fn another_format_or_an_unknown_field_is_refused() {
    let release = next(None, &[("a.md", "x")], 1);
    let format = changed(&release, |m| m.format = 2);
    assert_eq!(refused(format, None), Refused::Format);

    let extra = release.manifest.replacen('{', "{\"extra\":1,", 1);
    assert_eq!(
        refused(by_hand(extra, release.notes), None),
        Refused::Malformed
    );
}

#[test]
fn an_empty_release_is_allowed() {
    let one = taken(next(None, &[("a.md", "x")], 1), None);
    let none = taken(next(Some(&one), &[], 2), Some(&one));
    assert!(none.manifest().notes.is_empty());
}
