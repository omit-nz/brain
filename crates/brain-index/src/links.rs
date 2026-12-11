//! The notes' links as a search walks them: personalised PageRank from the notes it found first.

/// How likely the walk is to follow a link rather than start again from a seed.
const DAMPING: f32 = 0.85;
/// A note the walk barely reaches is not ranked by it.
const REACHED: f64 = 1e-6;

/// Which notes link which, in either direction, each note known by its place in `paths`.
pub(crate) struct Links {
    paths: Vec<String>,
    to: Vec<Vec<u32>>,
    /// How many notes the walk spread from, for the tests that hold it to the notes it reaches.
    #[cfg(test)]
    visits: std::cell::Cell<usize>,
}

impl Links {
    pub(crate) fn new(paths: Vec<String>) -> Self {
        let to = vec![Vec::new(); paths.len()];
        Links {
            paths,
            to,
            #[cfg(test)]
            visits: Default::default(),
        }
    }

    /// How many notes are in the graph.
    #[cfg(test)]
    pub(crate) fn nodes(&self) -> usize {
        self.paths.len()
    }

    pub(crate) fn join(&mut self, a: usize, b: usize) {
        self.to[a].push(b as u32);
        self.to[b].push(a as u32);
    }

    /// The `TOP_K` notes the walk reaches from `seeds`, best first, the seeds left out. Notes
    /// that score the same keep the order they were given in.
    pub(crate) fn walk(&self, seeds: &[String]) -> Vec<&str> {
        let from = self.places(seeds);
        let (mut scores, active) = self.scores_with_active(&from);
        for &i in &from {
            scores[i] = 0.0;
        }
        let mut reached: Vec<usize> = active
            .into_iter()
            .filter(|&i| scores[i] > REACHED)
            .collect();
        reached.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
        reached.truncate(ll_core::TOP_K);
        reached
            .into_iter()
            .map(|i| self.paths[i].as_str())
            .collect()
    }

    /// Where the `seeds` that name a note are in `paths`, which are in order.
    fn places(&self, seeds: &[String]) -> Vec<usize> {
        debug_assert!(self.paths.windows(2).all(|w| w[0] <= w[1]));
        let mut at: Vec<usize> = seeds
            .iter()
            .filter_map(|s| self.paths.binary_search(s).ok())
            .collect();
        at.sort_unstable();
        at.dedup();
        at
    }

    /// Each note's personalised PageRank from the notes at `seeds`, a seed with fewer links to
    /// it weighing more, and the notes in ascending order that any of it reached: the rest score
    /// nothing. Each round spreads from the notes the last one reached alone, adding in the same
    /// order as a round over every note would.
    fn scores_with_active(&self, seeds: &[usize]) -> (Vec<f64>, Vec<usize>) {
        let mut from: Vec<(usize, f64)> = seeds
            .iter()
            .filter(|&&i| !self.to[i].is_empty())
            .map(|&i| (i, 1.0 / (self.to[i].len() as f64 + 1.0)))
            .collect();
        let total: f64 = from.iter().map(|(_, w)| w).sum();
        for (_, w) in &mut from {
            *w /= total;
        }

        let d = f64::from(DAMPING);
        let mut scores = vec![0.0; self.paths.len()];
        let mut next = scores.clone();
        let mut queued = vec![false; self.paths.len()];
        let mut active: Vec<usize> = from.iter().map(|&(i, _)| i).collect();
        let mut next_active = Vec::new();
        for &(i, w) in &from {
            scores[i] = w;
        }
        for _ in 0..ll_core::PAGERANK_ITERS {
            next_active.clear();
            for &(i, w) in &from {
                next[i] += (1.0 - d) * w;
                queue(i, &mut queued, &mut next_active);
            }
            for &i in &active {
                #[cfg(test)]
                self.visits.set(self.visits.get() + 1);
                let share = d * scores[i] / self.to[i].len() as f64;
                for &n in &self.to[i] {
                    next[n as usize] += share;
                    queue(n as usize, &mut queued, &mut next_active);
                }
                scores[i] = 0.0;
            }
            for &i in &next_active {
                queued[i] = false;
            }
            next_active.sort_unstable();
            std::mem::swap(&mut scores, &mut next);
            std::mem::swap(&mut active, &mut next_active);
        }
        (scores, active)
    }
}

/// Puts `i` on `list` unless it is there already, as `queued` says.
fn queue(i: usize, queued: &mut [bool], list: &mut Vec<usize>) {
    if !std::mem::replace(&mut queued[i], true) {
        list.push(i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ll_core::graph::{GraphEdges, personalized_pagerank};
    use std::collections::{HashMap, HashSet};

    fn names(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("n{i:03}.md")).collect()
    }

    #[test]
    fn notes_that_score_the_same_keep_their_given_order() {
        // One note linked to forty others, which all score the same.
        let mut links = Links::new(names(41));
        for i in (1..41).rev() {
            links.join(0, i);
        }
        let reached = links.walk(&names(1));
        assert_eq!(reached, names(31)[1..]);
    }

    #[test]
    fn the_walk_scores_notes_as_ll_core_does() {
        let n = 600;
        let paths = names(n);
        let mut links = Links::new(paths.clone());
        let mut graph = GraphEdges::new();
        let mut x = 7u64;
        let mut next = |m: usize| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
            (x >> 33) as usize % m
        };
        for _ in 0..1500 {
            let (a, b) = (next(n - 20), next(n - 20));
            if a == b {
                continue;
            }
            links.join(a, b);
            graph
                .entry(paths[a].clone())
                .or_default()
                .push(paths[b].clone());
            graph
                .entry(paths[b].clone())
                .or_default()
                .push(paths[a].clone());
        }
        for round in 0..20 {
            // Some seeds have no links at all, and one names no note.
            let mut seeds: Vec<String> = (0..8).map(|_| paths[next(n)].clone()).collect();
            seeds.sort();
            seeds.dedup();
            seeds.push("gone.md".into());
            let theirs: HashMap<String, f64> =
                personalized_pagerank(&graph, &seeds, DAMPING, ll_core::PAGERANK_ITERS)
                    .into_iter()
                    .collect();
            let ours = links.walk(&seeds);
            assert_eq!(ours.len(), theirs.len(), "round {round}");
            // Compared by score, so that ties at the cut may name different notes.
            let (all, _) = links.scores_with_active(&links.places(&seeds));
            let mut mine: Vec<f64> = ours
                .iter()
                .map(|p| all[paths.iter().position(|q| q == p).unwrap()])
                .collect();
            let mut want: Vec<f64> = theirs.values().copied().collect();
            mine.sort_by(f64::total_cmp);
            want.sort_by(f64::total_cmp);
            for (m, w) in mine.iter().zip(&want) {
                assert!((m - w).abs() < 1e-12, "round {round}: {m} against {w}");
            }
            for (path, score) in &theirs {
                let at = paths.iter().position(|q| q == path).unwrap();
                assert!((all[at] - score).abs() < 1e-12, "round {round}: {path}");
            }
        }
    }

    /// Notes `0..5` in a chain, then pairs of linked notes that nothing else reaches.
    fn a_chain_among_pairs() -> Links {
        let mut links = Links::new(names(600));
        for i in 0..4 {
            links.join(i, i + 1);
        }
        for i in (5..599).step_by(2) {
            links.join(i, i + 1);
        }
        links
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic]
    fn paths_out_of_order_are_refused() {
        Links::new(vec!["b.md".into(), "a.md".into()]).places(&["a.md".into()]);
    }

    #[test]
    fn active_frontier_visits_only_reachable_component() {
        let links = a_chain_among_pairs();
        let (scores, _) = links.scores_with_active(&links.places(&names(1)));
        assert!(scores[4] > REACHED);
        assert!(scores[5..].iter().all(|&s| s == 0.0));
        assert!(
            links.visits.get() <= 5 * ll_core::PAGERANK_ITERS,
            "{} visits",
            links.visits.get()
        );
    }

    /// The walk as it was before it kept to the notes it had reached: every note, every round.
    fn dense_scores(links: &Links, seeds: &[usize]) -> Vec<f64> {
        let mut from: Vec<(usize, f64)> = seeds
            .iter()
            .filter(|&&i| !links.to[i].is_empty())
            .map(|&i| (i, 1.0 / (links.to[i].len() as f64 + 1.0)))
            .collect();
        let total: f64 = from.iter().map(|(_, w)| w).sum();
        for (_, w) in &mut from {
            *w /= total;
        }
        let d = f64::from(DAMPING);
        let mut scores = vec![0.0; links.paths.len()];
        let mut next = scores.clone();
        for &(i, w) in &from {
            scores[i] = w;
        }
        for _ in 0..ll_core::PAGERANK_ITERS {
            next.fill(0.0);
            for &(i, w) in &from {
                next[i] += (1.0 - d) * w;
            }
            for (to, &score) in links.to.iter().zip(&scores) {
                if score > 0.0 {
                    let share = d * score / to.len() as f64;
                    for &n in to {
                        next[n as usize] += share;
                    }
                }
            }
            std::mem::swap(&mut scores, &mut next);
        }
        scores
    }

    fn dense_walk<'a>(links: &'a Links, seeds: &[String]) -> Vec<&'a str> {
        let wanted: HashSet<&str> = seeds.iter().map(String::as_str).collect();
        let from: Vec<usize> = (0..links.paths.len())
            .filter(|&i| wanted.contains(links.paths[i].as_str()))
            .collect();
        let mut scores = dense_scores(links, &from);
        for &i in &from {
            scores[i] = 0.0;
        }
        let mut reached: Vec<usize> = (0..scores.len()).filter(|&i| scores[i] > REACHED).collect();
        reached.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
        reached.truncate(ll_core::TOP_K);
        reached
            .into_iter()
            .map(|i| links.paths[i].as_str())
            .collect()
    }

    #[test]
    fn active_frontier_scores_match_dense_iteration_bit_for_bit() {
        let mut links = Links::new(names(600));
        let mut x = 11u64;
        let mut next = |m: usize| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
            (x >> 33) as usize % m
        };
        // A tangle with repeated and two-way links, long chains, cycles, and notes left alone.
        for _ in 0..700 {
            let (a, b) = (next(300), next(300));
            if a != b {
                links.join(a, b);
                links.join(b, a);
                links.join(a, b);
            }
        }
        for i in 300..340 {
            links.join(i, i + 1);
        }
        for i in 350..354 {
            links.join(i, 350 + (i - 349) % 4);
        }
        for i in (400..420).step_by(2) {
            links.join(i, i + 1);
        }
        for round in 0..20 {
            let mut seeds: Vec<String> = (0..1 + round % 6)
                .map(|_| links.paths[next(600)].clone())
                .collect();
            seeds.push(links.paths[300].clone());
            seeds.push(links.paths[next(600)].clone());
            seeds.push(seeds[0].clone());
            seeds.push("gone.md".into());
            let from = links.places(&seeds);
            let (fast, _) = links.scores_with_active(&from);
            let dense = dense_scores(&links, &from);
            for (i, (f, d)) in fast.iter().zip(&dense).enumerate() {
                assert_eq!(f.to_bits(), d.to_bits(), "round {round}, note {i}");
            }
            assert_eq!(
                links.walk(&seeds),
                dense_walk(&links, &seeds),
                "round {round}"
            );
        }
    }
}
