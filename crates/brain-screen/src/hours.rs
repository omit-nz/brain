//! Hours from the screen store's closed segments, inside the store's door: each closed segment is
//! placed by `brain_hours::record_decided`, the bridge's own cut and keys, with the directory's
//! rules. A piece the rules leave undecided writes no span, for part 2's model to fill. A span
//! holds a client, a rule, the kind of app and times: never a title, an address or an app's id.

use brain_hours::{AppType, Hours, Segment, Signals, countable, record_decided};
use brain_platform::screen::{AppKind, Os, app_kind};

/// When brain's own capture first closed a segment, in milliseconds, kept in the hours store: from
/// then on the bridge reads nothing.
const SINCE: &str = "screen_since";

/// What placing a closed segment needs beyond it: the hours store, which apps the person counts as
/// terminals, and what the person's sessions recorded at a moment (in milliseconds).
pub struct ToHours<'a> {
    pub hours: &'a Hours,
    pub terminals: &'a [String],
    pub signals: &'a dyn Fn(i64) -> anyhow::Result<Signals>,
}

/// A closed segment as the store keeps it, in seconds.
pub(crate) struct Closed {
    pub bundle_id: String,
    pub title: String,
    pub url: String,
    pub started_at: i64,
    pub ended_at: i64,
    pub private: bool,
}

/// When brain's own capture took over hours from the bridge, if it has.
pub fn took_over(hours: &Hours) -> anyhow::Result<Option<i64>> {
    Ok(hours.setting(SINCE)?.and_then(|ms| ms.parse().ok()))
}

/// Keeps `at_ms` as the time brain's capture took over, unless it took over earlier.
fn took_over_at(hours: &Hours, at_ms: i64) -> anyhow::Result<()> {
    if took_over(hours)?.is_some_and(|since| since <= at_ms) {
        return Ok(());
    }
    hours.set_setting(SINCE, Some(&at_ms.to_string()))
}

/// The kind of app `bundle_id` is here: a terminal the person named, else the catalogue's.
fn app_type(bundle_id: &str, terminals: &[String]) -> AppType {
    if terminals.iter().any(|t| t.eq_ignore_ascii_case(bundle_id)) {
        return AppType::Terminal;
    }
    match app_kind(Os::HERE, bundle_id) {
        Some(AppKind::Terminal) => AppType::Terminal,
        Some(AppKind::Editor) => AppType::Editor,
        Some(AppKind::Browser(_)) => AppType::Browser,
        _ => AppType::Other,
    }
}

/// `seg` as the rules read it, keyed by `uid`, in milliseconds.
fn segment(to: &ToHours, uid: String, seg: &Closed) -> Segment {
    Segment {
        uid,
        bundle_id: seg.bundle_id.clone(),
        title: seg.title.clone(),
        url: seg.url.clone(),
        started_at_ms: seg.started_at * 1000,
        ended_at_ms: seg.ended_at * 1000,
        private: seg.private,
        app_type: app_type(&seg.bundle_id, to.terminals),
    }
}

/// Places `seg` under `<prefix>:<uid>:<piece start>`, the pieces the rules decide only. How many
/// spans were placed on a client.
fn place(to: &ToHours, prefix: &str, seg: &Segment, now_ms: i64) -> anyhow::Result<u32> {
    let directory = to.hours.directory()?;
    let recorded = record_decided(seg, prefix, &directory, to.hours, now_ms, to.signals)?;
    Ok(recorded.placed)
}

/// Places brain's own segment `id`, and keeps when brain's capture took over, in one change of
/// the hours store.
pub(crate) fn screen(to: &ToHours, id: i64, seg: &Closed, now_ms: i64) -> anyhow::Result<u32> {
    let seg = segment(to, id.to_string(), seg);
    to.hours.transaction(|| {
        let placed = place(to, "seg:screen", &seg, now_ms)?;
        took_over_at(to.hours, seg.started_at_ms)?;
        Ok(placed)
    })
}

/// Places a row of the older capture under the key the bridge placed it under, `uid` being the
/// id the bridge keyed it by. A row `countable` refuses places nothing, and one that runs past
/// the time brain's own capture took over is cut there, since what follows is brain's own.
pub(crate) fn moved(to: &ToHours, uid: &str, seg: &Closed, now_ms: i64) -> anyhow::Result<u32> {
    if !countable(seg.started_at, seg.ended_at, now_ms.div_euclid(1000)) {
        return Ok(0);
    }
    let mut seg = segment(to, uid.to_string(), seg);
    if let Some(since) = took_over(to.hours)? {
        seg.ended_at_ms = seg.ended_at_ms.min(since);
    }
    to.hours.transaction(|| place(to, "seg:old", &seg, now_ms))
}

/// Takes `start..end` (seconds) out of every span of weeks still open, whoever placed it: the
/// person asked for that time to be gone.
pub(crate) fn forget(hours: &Hours, start: i64, end: i64) -> anyhow::Result<()> {
    hours.drop_unlocked(start * 1000, end * 1000)
}
