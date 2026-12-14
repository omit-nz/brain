//! The notes' links as a search walks them: personalised PageRank from the notes it found first.

/// How likely the walk is to follow a link rather than start again from a seed.
const DAMPING: f32 = 0.85;
/// A note the walk barely reaches is not ranked by it.
const REACHED: f64 = 1e-6;

/// Which notes link which, in either direction, each note known by its place among the notes.
pub(crate) struct Links {
    to: Vec<Vec<u32>>,
}

impl Links {
    pub(crate) fn new(notes: usize) -> Self {
        Links {
            to: vec![Vec::new(); notes],
        }
    }

    pub(crate) fn join(&mut self, a: usize, b: usize) {
        self.to[a].push(b as u32);
        self.to[b].push(a as u32);
    }

    /// The places of the `TOP_K` notes the walk reaches from `seeds`, best first, the seeds left
    /// out. Notes that score the same keep the order of their places.
    pub(crate) fn walk(&self, seeds: &[usize]) -> Vec<usize> {
        let mut scores = self.scores(seeds);
        for &i in seeds {
            scores[i] = 0.0;
        }
        let mut reached: Vec<usize> = (0..scores.len()).filter(|&i| scores[i] > REACHED).collect();
        reached.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
        reached.truncate(ll_core::TOP_K);
        reached
    }

    /// Each note's personalised PageRank from the notes at `seeds`, a seed with fewer links to
    /// it weighing more.
    fn scores(&self, seeds: &[usize]) -> Vec<f64> {
        let mut seeds = seeds.to_vec();
        seeds.sort();
        seeds.dedup();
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
        let mut scores = vec![0.0; self.to.len()];
        let mut next = scores.clone();
        for &(i, w) in &from {
            scores[i] = w;
        }
        for _ in 0..ll_core::PAGERANK_ITERS {
            next.fill(0.0);
            for &(i, w) in &from {
                next[i] += (1.0 - d) * w;
            }
            for (to, &score) in self.to.iter().zip(&scores) {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use ll_core::graph::{GraphEdges, personalized_pagerank};
    use std::collections::HashMap;

    #[test]
    fn a_seed_named_twice_weighs_as_one() {
        let mut links = Links::new(8);
        for (a, b) in [(0, 1), (1, 2), (2, 3), (5, 3), (5, 6), (6, 7), (0, 5)] {
            links.join(a, b);
        }
        assert_eq!(links.walk(&[0, 0, 5]), links.walk(&[0, 5]));
        let ranked = |seeds: &[usize]| links.scores(seeds);
        assert_eq!(ranked(&[0, 0, 5]), ranked(&[0, 5]));
    }

    #[test]
    fn notes_that_score_the_same_keep_their_places() {
        // One note linked to forty others, which all score the same.
        let mut links = Links::new(41);
        for i in (1..41).rev() {
            links.join(0, i);
        }
        assert_eq!(links.walk(&[0]), (1..31).collect::<Vec<_>>());
    }

    #[test]
    fn the_walk_scores_notes_as_ll_core_does() {
        let n = 600;
        let name = |i: usize| format!("n{i:03}.md");
        let mut links = Links::new(n);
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
            graph.entry(name(a)).or_default().push(name(b));
            graph.entry(name(b)).or_default().push(name(a));
        }
        for round in 0..20 {
            // Some seeds have no links at all.
            let mut at: Vec<usize> = (0..8).map(|_| next(n)).collect();
            at.sort();
            at.dedup();
            let mut seeds: Vec<String> = at.iter().map(|&i| name(i)).collect();
            seeds.push("gone.md".into());
            let theirs: HashMap<String, f64> =
                personalized_pagerank(&graph, &seeds, DAMPING, ll_core::PAGERANK_ITERS)
                    .into_iter()
                    .collect();
            let ours = links.walk(&at);
            assert_eq!(ours.len(), theirs.len(), "round {round}");
            let all = links.scores(&at);
            // Compared by score, so that ties at the cut may name different notes.
            let mut mine: Vec<f64> = ours.iter().map(|&i| all[i]).collect();
            let mut want: Vec<f64> = theirs.values().copied().collect();
            mine.sort_by(f64::total_cmp);
            want.sort_by(f64::total_cmp);
            for (m, w) in mine.iter().zip(&want) {
                assert!((m - w).abs() < 1e-12, "round {round}: {m} against {w}");
            }
            for (path, score) in &theirs {
                let at = (0..n).find(|&i| name(i) == *path).unwrap();
                assert!((all[at] - score).abs() < 1e-12, "round {round}: {path}");
            }
        }
    }
}
