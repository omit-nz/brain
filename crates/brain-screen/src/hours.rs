//! Hours from the screen store's closed segments, inside the store's door: each closed segment is
//! cut at the five-minute marks and each piece placed by `brain_hours::classify` with the
//! directory's rules. A piece the rules leave undecided writes no span, for part 2's model to
//! fill. A span holds a client, a rule, the kind of app and times: never a title, an address or
//! an app's id.

use brain_hours::{AppType, BLOCK_MS, Hours, Put, Segment, Signals, Source, Span, classify};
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

/// Keeps `at` (seconds) as the time brain's capture took over, unless it took over earlier.
pub(crate) fn took_over_at(hours: &Hours, at: i64) -> anyhow::Result<()> {
    let at_ms = at * 1000;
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

/// Places `seg` as spans keyed `<key>:<piece start>`, one per piece the rules decide, all in one
/// change of the hours store. A private segment is not read. How many spans were placed.
pub(crate) fn closed(to: &ToHours, key: &str, seg: &Closed, now_ms: i64) -> anyhow::Result<u32> {
    if seg.private {
        return Ok(0);
    }
    let whole = Segment {
        uid: String::new(),
        bundle_id: seg.bundle_id.clone(),
        title: seg.title.clone(),
        url: seg.url.clone(),
        started_at_ms: seg.started_at * 1000,
        ended_at_ms: seg.ended_at * 1000,
        private: false,
        app_type: app_type(&seg.bundle_id, to.terminals),
    };
    let directory = to.hours.directory()?;
    to.hours.transaction(|| {
        let mut placed = 0;
        let mut start = whole.started_at_ms;
        while start < whole.ended_at_ms {
            let end = whole
                .ended_at_ms
                .min((start.div_euclid(BLOCK_MS) + 1) * BLOCK_MS);
            let piece = Segment {
                started_at_ms: start,
                ended_at_ms: end,
                ..whole.clone()
            };
            let decision = classify(&piece, &directory, &(to.signals)(end)?);
            if decision.client_id.is_some() {
                let put = to.hours.put_span(&Span {
                    key: format!("{key}:{start}"),
                    start_ms: start,
                    end_ms: end,
                    client_id: decision.client_id,
                    project_id: decision.project_id,
                    out: false,
                    app_type: whole.app_type,
                    source: Source::Rules,
                    rule: decision.rule,
                    written_at_ms: now_ms,
                })?;
                placed += u32::from(matches!(put, Put::Written | Put::Replaced | Put::Kept));
            }
            start = end;
        }
        Ok(placed)
    })
}

/// Takes `start..end` (seconds) out of the spans of weeks still open.
pub(crate) fn forget(hours: &Hours, start: i64, end: i64) -> anyhow::Result<()> {
    hours.drop_unlocked(start * 1000, end * 1000)
}
