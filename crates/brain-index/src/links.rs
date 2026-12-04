//! The notes' links as a search walks them: personalised PageRank from the notes it found first.

use std::collections::{HashMap, HashSet};

/// A walk stops once its scores move by less than this in all.
const SETTLED: f64 = 1e-8;
/// A note the walk barely reaches is not ranked by it.
const REACHED: f64 = 1e-6;

/// Which notes link which, in either direction, each note known by its place in `paths`.
pub(crate) struct Links {
    paths: Vec<String>,
    to: Vec<Vec<u32>>,
}

impl Links {
    pub(crate) fn new(paths: Vec<String>) -> Self {
        let to = vec![Vec::new(); paths.len()];
        Links { paths, to }
    }

    pub(crate) fn join(&mut self, a: usize, b: usize) {
        self.to[a].push(b as u32);
        self.to[b].push(a as u32);
    }

    /// The `TOP_K` notes the walk reaches from `seeds`, best first, the seeds left out. Notes
    /// that score the same keep the order they were given in.
    pub(crate) fn walk(&self, seeds: &[String], damping: f32, iterations: usize) -> Vec<&str> {
        let scores = self.scores(seeds, damping, iterations);
        let seeds: HashSet<&str> = seeds.iter().map(String::as_str).collect();
        let mut reached: Vec<usize> = (0..scores.len())
            .filter(|&i| scores[i] > REACHED && !seeds.contains(self.paths[i].as_str()))
            .collect();
        reached.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
        reached.truncate(ll_core::TOP_K);
        reached
            .into_iter()
            .map(|i| self.paths[i].as_str())
            .collect()
    }

    /// Each note's personalised PageRank, a seed with fewer links to it weighing more.
    fn scores(&self, seeds: &[String], damping: f32, iterations: usize) -> Vec<f64> {
        let wanted: HashSet<&str> = seeds.iter().map(String::as_str).collect();
        let at: HashMap<&str, usize> = self
            .paths
            .iter()
            .enumerate()
            .filter(|(_, p)| wanted.contains(p.as_str()))
            .map(|(i, p)| (p.as_str(), i))
            .collect();
        let mut from: Vec<(usize, f64)> = seeds
            .iter()
            .filter_map(|s| at.get(s.as_str()).copied())
            .filter(|&i| !self.to[i].is_empty())
            .map(|i| (i, 1.0 / (self.to[i].len() as f64 + 1.0)))
            .collect();
        let total: f64 = from.iter().map(|(_, w)| w).sum();
        for (_, w) in &mut from {
            *w /= total;
        }

        let d = f64::from(damping);
        let mut scores = vec![0.0; self.paths.len()];
        let mut next = scores.clone();
        for &(i, w) in &from {
            scores[i] = w;
        }
        for _ in 0..iterations {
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
            let moved: f64 = scores.iter().zip(&next).map(|(a, b)| (a - b).abs()).sum();
            std::mem::swap(&mut scores, &mut next);
            if moved < SETTLED {
                break;
            }
        }
        scores
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ll_core::graph::{GraphEdges, personalized_pagerank};

    const DAMPING: f32 = 0.5;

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
        let reached = links.walk(&names(1), DAMPING, ll_core::PAGERANK_ITERS);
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
            let ours = links.walk(&seeds, DAMPING, ll_core::PAGERANK_ITERS);
            assert_eq!(ours.len(), theirs.len(), "round {round}");
            // Compared by score, so that ties at the cut may name different notes.
            let all = links.scores(&seeds, DAMPING, ll_core::PAGERANK_ITERS);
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
}
