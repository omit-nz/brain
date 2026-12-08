//! Ties by stated names only, a piece's anchor, and who owns an item after a post names it.

use std::collections::BTreeMap;

use jiff::{SignedDuration, Timestamp};

use crate::words;

/// The keys whose names `text` holds at word edges. A name more than one open item claims, in
/// any case, ties to nothing.
pub fn named_in(text: &str, open_names: &[(String, String)]) -> Vec<String> {
    let mut claims: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for (name, key) in open_names {
        let keys = claims.entry(name.to_lowercase()).or_default();
        if !keys.contains(&key.as_str()) {
            keys.push(key);
        }
    }
    let mut keys: Vec<String> = claims
        .into_iter()
        .filter(|(name, keys)| keys.len() == 1 && words::names(text, name))
        .map(|(_, keys)| keys[0].to_string())
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

/// The key first seen, ties broken by key.
pub fn anchor(keys: &[(String, Timestamp)]) -> String {
    keys.iter()
        .min_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)))
        .map(|(k, _)| k.clone())
        .unwrap_or_default()
}

/// Who owns an item after `poster` names it at `now`. A live owner keeps it; a session that has
/// read nothing for `live` gives it to the poster, as does no owner at all. A party or the
/// person is never taken by a post.
pub fn owner_after(
    current: Option<&str>,
    current_read: Option<Timestamp>,
    poster: &str,
    now: Timestamp,
    live: SignedDuration,
) -> Option<String> {
    match current {
        None => Some(poster.to_string()),
        Some(owner) if owner.starts_with("session:") && owner != poster => {
            let stopped = current_read.is_none_or(|read| now.duration_since(read) >= live);
            Some(if stopped { poster } else { owner }.to_string())
        }
        Some(owner) => Some(owner.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(hours: i64) -> Timestamp {
        "2026-12-01T00:00:00Z".parse::<Timestamp>().unwrap() + SignedDuration::from_hours(hours)
    }

    fn names(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(n, k)| (n.to_string(), k.to_string()))
            .collect()
    }

    #[test]
    fn a_name_two_open_items_claim_ties_neither() {
        let open = names(&[("ios app", "pr:1"), ("ios app", "pr:2"), ("#3", "pr:3")]);
        assert_eq!(named_in("the iOS app and #3", &open), ["pr:3"]);
        let one = names(&[("ios app", "pr:1"), ("ios app", "pr:1")]);
        assert_eq!(named_in("the iOS app", &one), ["pr:1"]);
    }

    #[test]
    fn a_name_two_items_claim_in_different_case_ties_neither() {
        let open = names(&[("iOS app", "pr:1"), ("ios app", "pr:2")]);
        assert_eq!(named_in("the iOS app", &open), Vec::<String>::new());
    }

    #[test]
    fn a_common_word_ties_no_session() {
        let open = names(&[("#1100", "pr:1100")]);
        assert_eq!(
            named_in("ask the cfo after the gym", &open),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_name_inside_a_longer_word_does_not_match() {
        let open = names(&[("#110", "pr:110")]);
        assert_eq!(named_in("see #1100", &open), Vec::<String>::new());
        assert_eq!(named_in("see #110.", &open), ["pr:110"]);
    }

    #[test]
    fn anchor_stays_when_a_newer_key_joins() {
        let mut keys = vec![("b".to_string(), t(1)), ("a".to_string(), t(2))];
        assert_eq!(anchor(&keys), "b");
        keys.push(("0".to_string(), t(5)));
        assert_eq!(anchor(&keys), "b");
    }

    #[test]
    fn an_anchor_tie_is_broken_by_key() {
        let keys = vec![("b".to_string(), t(1)), ("a".to_string(), t(1))];
        assert_eq!(anchor(&keys), "a");
    }

    #[test]
    fn a_live_owner_keeps_an_item_named_by_another_session() {
        let live = SignedDuration::from_hours(2);
        let kept = owner_after(Some("session:a"), Some(t(9)), "session:b", t(10), live);
        assert_eq!(kept.as_deref(), Some("session:a"));
        for owner in ["person", "acme"] {
            let kept = owner_after(Some(owner), None, "session:b", t(10), live);
            assert_eq!(kept.as_deref(), Some(owner));
        }
    }

    #[test]
    fn a_stopped_owners_item_goes_to_the_next_poster() {
        let live = SignedDuration::from_hours(2);
        let moved = owner_after(Some("session:a"), Some(t(8)), "session:b", t(10), live);
        assert_eq!(moved.as_deref(), Some("session:b"));
        let never_read = owner_after(Some("session:a"), None, "session:b", t(10), live);
        assert_eq!(never_read.as_deref(), Some("session:b"));
        let unowned = owner_after(None, None, "session:b", t(10), live);
        assert_eq!(unowned.as_deref(), Some("session:b"));
    }

    #[test]
    fn a_session_named_in_text_owns_nothing() {
        // A post by gym saying "cfo has #1100" ties the item to gym, the poster, never to cfo.
        let open = names(&[("#1100", "pr:1100")]);
        assert_eq!(named_in("cfo has #1100", &open), ["pr:1100"]);
        let owner = owner_after(
            None,
            None,
            "session:gym",
            t(1),
            SignedDuration::from_hours(2),
        );
        assert_eq!(owner.as_deref(), Some("session:gym"));
    }
}
