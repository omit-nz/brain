//! Gaps: questions no note answered, logged against the nearest area and filled once a note
//! answers them.

use crate::daemon::test_ms;
use brain_index::activity::Activity;
use brain_index::{Hit, Index, Query, Scope, Scores, embed, is_gap};
use brain_platform::clock::Clock;
use brain_report::Event;
use ll_core::embed::EmbeddingProvider;

/// How many of the newest open gaps a recheck searches again.
const RECHECK: usize = 200;

/// The top hit's first folder, when it sits in one: the area a gap is nearest.
pub fn area(hits: &[Hit]) -> Option<String> {
    let top = hits.first()?;
    let (folder, _) = top.path.split_once('/')?;
    Some(folder.to_string())
}

/// A test that needs a long recheck sets this.
fn pause() {
    if let Some(pause) = test_ms("BRAIN_TEST_RECHECK_PAUSE_MS") {
        std::thread::sleep(pause);
    }
}

/// Searches the newest open gaps again and fills each one a note now answers. Returns how many
/// were filled. `scores` is what earlier rechecks were told by the cross-encoder, and is left
/// holding what this one asked for.
pub fn recheck(
    index: &Index,
    activity: &Activity,
    provider: Option<&dyn EmbeddingProvider>,
    clock: &dyn Clock,
    scores: &mut Scores,
) -> anyhow::Result<usize> {
    let mut filled = 0;
    for gap in activity.open_gaps(RECHECK)? {
        pause();
        let q = Query {
            text: &gap.query,
            limit: 1,
            kinds: None,
            scope: Scope::Mine,
            rerank: embed::runtime().is_ok(),
            today: clock.today(),
        };
        if !is_gap(&index.search_remembering(&q, provider, scores)?) {
            activity.fill_gap(gap.id, clock.now())?;
            activity.count(clock.today(), Event::GapFilled, Some(gap.door))?;
            filled += 1;
        }
    }
    scores.keep_asked();
    Ok(filled)
}
