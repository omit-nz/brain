//! People profiles: what a writer says on more than one day, joined by brain's own code. Lines
//! are embedded with the bundled model and joined here by plain counting; no model writes any part
//! of a profile, and this module loads none.

use std::collections::BTreeSet;

/// One line of a writer, as the source keeps it: `(chat, sender, msg_id)` is its key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub chat: i64,
    pub sender: Vec<u8>,
    pub msg_id: String,
    pub day: String,
    pub at: i64,
    pub text: String,
}

/// A writer's lines that say the same thing on `days` days: indexes into what `cluster` was
/// given, oldest first, so the last is the line shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cluster {
    pub writer: Vec<u8>,
    pub lines: Vec<usize>,
    pub days: usize,
}

/// The cosine at or above which a line joins the cluster holding its nearest line. Not yet chosen:
/// no bound met Part 3's bar (`docs/omit/plans/2026-12-08-people-profiles-1-measure.md`).
pub const JOIN_BOUND: f32 = 0.80;
/// A cluster is common speech when more than this share of the writers with a pattern have a line
/// within the bound of it.
pub const COMMON_SHARE: f64 = 0.25;
/// A line of fewer words says too little to be a pattern.
pub const MIN_WORDS: usize = 4;
/// Letters that stand in for the word floor in scripts written without spaces.
pub const MIN_CHARS_UNSPACED: usize = 12;

/// Whether a line says enough to be a pattern: `MIN_WORDS` words, or `MIN_CHARS_UNSPACED` letters
/// of a script written without spaces, links left out of both.
pub fn long_enough(text: &str) -> bool {
    let words: Vec<&str> = text
        .split_whitespace()
        .filter(|w| {
            !["http://", "https://", "www."]
                .iter()
                .any(|l| w.starts_with(l))
        })
        .collect();
    let spaced = words
        .iter()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .count();
    let unspaced = words
        .iter()
        .flat_map(|w| w.chars())
        .filter(|&c| c.is_alphabetic() && written_unspaced(c))
        .count();
    spaced >= MIN_WORDS || unspaced >= MIN_CHARS_UNSPACED
}

/// Thai, Lao, Myanmar, Khmer, Hiragana, Katakana and Han.
fn written_unspaced(c: char) -> bool {
    matches!(
        c as u32,
        0x0E00..=0x0EFF
            | 0x1000..=0x109F
            | 0x1780..=0x17FF
            | 0x3040..=0x30FF
            | 0x31F0..=0x31FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2FA1F
    )
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Each writer's patterns. A writer's lines are read by day, time and key, whatever order they are
/// given in, and each joins the cluster holding its nearest earlier line when that line is within
/// `bound`, else starts one. A cluster on fewer than two days is no pattern. A cluster is common
/// speech, in no profile, when the other writers with a pattern who have a line within `bound` of
/// it are more than `share` of all writers with a pattern: so writers with no pattern count neither
/// for it nor against it, and a writer alone keeps what they say.
pub fn cluster(lines: &[(Line, Vec<f32>)], bound: f32, share: f64) -> Vec<Cluster> {
    let near = |a: usize, b: usize| cosine(&lines[a].1, &lines[b].1) >= bound;
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by_key(|&i| {
        let l = &lines[i].0;
        (&l.sender, &l.day, l.at, &l.msg_id, l.chat)
    });
    let mut found: Vec<Cluster> = Vec::new();
    for writer in order.chunk_by(|&a, &b| lines[a].0.sender == lines[b].0.sender) {
        let first = found.len();
        for (n, &i) in writer.iter().enumerate() {
            let nearest = writer[..n]
                .iter()
                .map(|&j| (cosine(&lines[i].1, &lines[j].1), j))
                .filter(|&(c, _)| c >= bound)
                .max_by(|a, b| a.0.total_cmp(&b.0));
            match nearest
                .and_then(|(_, j)| found[first..].iter_mut().find(|c| c.lines.contains(&j)))
            {
                Some(c) => c.lines.push(i),
                None => found.push(Cluster {
                    writer: lines[i].0.sender.clone(),
                    lines: vec![i],
                    days: 0,
                }),
            }
        }
    }
    for c in &mut found {
        c.days = c
            .lines
            .iter()
            .map(|&i| &lines[i].0.day)
            .collect::<BTreeSet<_>>()
            .len();
    }
    found.retain(|c| c.days >= 2);
    let active: BTreeSet<&[u8]> = found.iter().map(|c| c.writer.as_slice()).collect();
    let others = |c: &Cluster| {
        active
            .iter()
            .filter(|&&w| w != c.writer.as_slice())
            .filter(|&&w| {
                (0..lines.len())
                    .any(|j| lines[j].0.sender == w && c.lines.iter().any(|&i| near(i, j)))
            })
            .count()
    };
    found
        .iter()
        .filter(|c| others(c) as f64 / active.len() as f64 <= share)
        .cloned()
        .collect()
}
