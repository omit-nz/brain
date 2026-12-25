//! One post on one platform: whether it went out, when, and the numbers Zernio gave for it.

use jiff::Timestamp;

use super::Key;
use super::client::{Numbers, PlatformNumbers, Post, Target};
use super::note::clip;
use super::pull::Got;

/// The most of Zernio's own words on why there is no data that a note shows.
const REASON_SHOWN: usize = 100;

/// Whether a post went out on one platform, from its own status and the post's.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Out {
    Yes,
    Failed,
    Not(&'static str),
}

pub(super) fn out_of(post: &Post, t: &Target) -> Out {
    let low = |s: &Option<String>| s.as_deref().map(str::to_ascii_lowercase);
    let not_yet = |post: Option<&str>| match post {
        Some("draft") => Out::Not("draft"),
        Some("pending_approval") => Out::Not("awaiting approval"),
        Some("cancelled") => Out::Not("cancelled"),
        _ => Out::Not("not out yet"),
    };
    let post_status = low(&post.status);
    match low(&t.status).as_deref() {
        Some("published") => Out::Yes,
        Some("failed") => Out::Failed,
        Some("cancelled") => Out::Not("cancelled"),
        Some(_) => not_yet(post_status.as_deref()),
        // A target with no status of its own goes by the post's; with neither, as before, out.
        None => match post_status.as_deref() {
            None | Some("published" | "partial") => Out::Yes,
            Some("failed") => Out::Failed,
            other => not_yet(other),
        },
    }
}

pub(super) fn parse(s: &Option<String>) -> Option<Timestamp> {
    s.as_deref().and_then(|s| s.parse::<Timestamp>().ok())
}

/// When a booked post is on one platform: when it went out there, else that platform's own slot.
/// With no time of its own, a platform that went out takes when the post went out, else the
/// post's slot; one that did not takes the post's slot, else when it went out. One time serves
/// the week, the date shown and whether its numbers can be in yet. A platform with no
/// `publishedAt` of its own is placed by its own slot if it has one, else by the post's times; if
/// that time and its native copy straddle a Sunday midnight, the post shows once in each week.
pub(super) fn time_of(post: &Post, t: &Target, out: Out) -> Option<Timestamp> {
    let (first, then) = match out {
        Out::Yes => (&post.published_at, &post.scheduled_for),
        _ => (&post.scheduled_for, &post.published_at),
    };
    parse(&t.published_at)
        .or_else(|| parse(&t.scheduled_for))
        .or_else(|| parse(first))
        .or_else(|| parse(then))
}

/// The entry of `platforms` for this platform and account. One that names no account is taken
/// only when the post is on this platform once, so it cannot be another account's numbers.
pub(super) fn entry_for<'p>(
    platforms: &'p [PlatformNumbers],
    platform: &str,
    account: &str,
    alone: bool,
) -> Option<&'p PlatformNumbers> {
    platforms.iter().find(|p| {
        p.platform.eq_ignore_ascii_case(platform)
            && p.account.as_ref().map_or(alone, |a| a.id() == account)
    })
}

pub(super) fn got_from(
    entry: Option<&PlatformNumbers>,
    platform: &str,
    story: bool,
    key: &Key,
) -> Got {
    let Some(e) = entry else {
        return Got::NoData(None);
    };
    let is =
        |v: &Option<String>, word: &str| v.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(word));
    if is(&e.status, "failed") {
        return Got::PostFailed;
    }
    let said = |why: &str| clip(why, REASON_SHOWN, key);
    // A platform still syncing can answer zeros it has not counted yet: those are pending, not
    // numbers, so the sync state is read first. Its error is why the account's last sync failed.
    if is(&e.sync_status, "pending") {
        return Got::Pending(e.error.as_deref().map(said));
    }
    // Numbers count only once synced: a platform that could not sync can still send zeros.
    let synced = e.sync_status.is_none() || is(&e.sync_status, "synced");
    let numbers = e
        .analytics
        .as_ref()
        .map(Numbers::from)
        .unwrap_or_default()
        .reported_by(platform, story);
    if synced && !numbers.is_empty() {
        return Got::Numbers(numbers);
    }
    // "synced" is no reason for no data; Zernio's error, or a state that is not synced, is.
    let why = e
        .error
        .as_deref()
        .or(e.sync_status.as_deref().filter(|_| !synced));
    Got::NoData(why.map(said))
}
