//! Gaps: questions no note answered, logged against the nearest area and filled once a note
//! answers them.

use crate::daemon::test_ms;
use brain_index::activity::Activity;
use brain_index::rerank::Reranker;
use brain_index::{Asker, Hit, Index, Query, Scope, Scores, is_gap};
use brain_platform::clock::Clock;
use brain_report::Event;
use ll_core::embed::EmbeddingProvider;

/// How many of the newest open gaps a recheck searches again.
const RECHECK: usize = 200;

/// How long a recheck waits between looks at whether a person is searching.
const YIELD: std::time::Duration = std::time::Duration::from_millis(10);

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
/// were filled. `scores` is what earlier rechecks were told by the cross-encoder; what the last one
/// did not ask for is forgotten first, so a recheck that fails does not hold up the forgetting.
pub fn recheck(
    index: Index,
    activity: &Activity,
    provider: Option<&dyn EmbeddingProvider>,
    reranker: Option<&dyn Reranker>,
    clock: &dyn Clock,
    scores: &mut Scores,
    interactive: &dyn Fn() -> bool,
) -> anyhow::Result<usize> {
    scores.keep_asked();
    let mut filled = 0;
    for gap in activity.open_gaps(RECHECK)? {
        // Looked for as the one that asked: a gap a caller below a floor logged is not answered
        // from what is under it, and a row from before askers were recorded is the person's. A
        // model reads which gaps were filled, so none is filled from a note tagged `no-ai`.
        gap.by.as_ref().unwrap_or(&Asker::Person).apply(&index)?;
        index.keep_tagged_back()?;
        pause();
        // A person's search is waited on and a recheck is not.
        while interactive() {
            std::thread::sleep(YIELD);
        }
        let q = Query {
            text: &gap.query,
            limit: 1,
            kinds: None,
            scope: Scope::Mine,
            rerank: reranker.is_some(),
            include_rooms: false,
            today: clock.today(),
        };
        if !is_gap(&index.search_remembering(&q, provider, reranker, scores)?) {
            // A save may have taken the gap back since it was read.
            if activity.fill_gap(gap.id, clock.now())? {
                activity.count(clock.today(), Event::GapFilled, Some(gap.door))?;
                filled += 1;
            }
        }
    }
    Ok(filled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use brain_platform::clock::FixedClock;
    use brain_report::Door;
    use std::cell::Cell;

    /// A recheck makes no search while a person's is waiting, and goes on when it is not.
    #[test]
    fn a_recheck_waits_while_a_person_is_searching() {
        let dir = tempfile::tempdir().unwrap();
        crate::usage::make(dir.path());
        let activity = Activity::open(dir.path()).unwrap();
        let at = "2026-12-05T03:00:00Z".parse().unwrap();
        activity
            .log_gap(
                at,
                Door::Cli,
                "what colour is the kiln door",
                None,
                &Asker::Person,
            )
            .unwrap();
        let index = Index::building(dir.path()).unwrap();
        let waiting = Cell::new(5u32);
        let interactive = || {
            let left = waiting.get();
            waiting.set(left.saturating_sub(1));
            left > 0
        };
        recheck(
            index,
            &activity,
            None,
            None,
            &FixedClock(at),
            &mut Scores::default(),
            &interactive,
        )
        .unwrap();
        // Asked six times: five of them held it back, and the sixth let it search.
        assert_eq!(waiting.get(), 0);
    }
}
