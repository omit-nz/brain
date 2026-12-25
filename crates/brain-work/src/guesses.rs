//! How long finished work took against its guess, by kind of work, read from the moves alone.

use std::collections::BTreeMap;

use rusqlite::Connection;

/// The finished nodes of one kind. The times are of those that were guessed and started, so that
/// guess and real are of the same nodes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Kind {
    /// Empty for nodes that were given none.
    pub kind: String,
    pub finished: usize,
    /// How many of `finished` had no guess, or were closed without being started.
    pub left_out: usize,
    pub guess_ms: i64,
    /// From the first start to done, what was spent blocked included.
    pub real_ms: i64,
    /// Time spent blocked, by blocker class.
    pub blocked_ms: BTreeMap<String, i64>,
}

impl Kind {
    /// Real to guess, `None` when no node has both.
    pub fn ratio(&self) -> Option<f64> {
        (self.guess_ms > 0).then(|| self.real_ms as f64 / self.guess_ms as f64)
    }

    fn count(&mut self, node: &Finished) {
        self.finished += 1;
        let (Some(guess), Some(started), Some(done)) =
            (node.guess_minutes, node.started, node.done)
        else {
            self.left_out += 1;
            return;
        };
        self.guess_ms = self.guess_ms.saturating_add(guess.saturating_mul(60_000));
        self.real_ms = self.real_ms.saturating_add(between(started, done));
        for (class, ms) in &node.blocked_ms {
            let sum = self.blocked_ms.entry(class.clone()).or_default();
            *sum = sum.saturating_add(*ms);
        }
    }
}

/// One finished node, as its moves tell it.
#[derive(Default)]
struct Finished {
    id: String,
    kind: String,
    guess_minutes: Option<i64>,
    started: Option<i64>,
    blocked: Option<i64>,
    done: Option<i64>,
    blocked_ms: BTreeMap<String, i64>,
}

/// None when the clock was set back between the two.
fn between(from: i64, to: i64) -> i64 {
    to.saturating_sub(from).max(0)
}

/// Every kind of work with a finished node, by name. A dropped node is not finished.
pub fn guesses(conn: &Connection) -> rusqlite::Result<Vec<Kind>> {
    // By batch and not by time: the clock can be set back.
    let mut moves = conn.prepare(
        "SELECT n.id, n.work_kind, n.guess_minutes, m.to_state, m.blocker_class, m.at
           FROM work_nodes n
           LEFT JOIN (work_moves m JOIN batches b ON b.id = m.batch) ON m.node = n.id
          WHERE n.state = 'done'
          ORDER BY n.id, b.seq, m.id",
    )?;
    let mut rows = moves.query([])?;
    let mut nodes: Vec<Finished> = Vec::new();
    while let Some(r) = rows.next()? {
        let id: String = r.get(0)?;
        if nodes.last().is_none_or(|n| n.id != id) {
            nodes.push(Finished {
                id,
                kind: r.get(1)?,
                guess_minutes: r.get(2)?,
                ..Finished::default()
            });
        }
        let (Some(node), Some(to), Some(at)) = (
            nodes.last_mut(),
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<i64>>(5)?,
        ) else {
            continue;
        };
        // The class is on the move that leaves `blocked`.
        if let (Some(class), Some(since)) = (r.get::<_, Option<String>>(4)?, node.blocked.take()) {
            *node.blocked_ms.entry(class).or_default() += between(since, at);
        }
        match to.as_str() {
            "active" => drop(node.started.get_or_insert(at)),
            "blocked" => node.blocked = Some(at),
            "done" => node.done = Some(at),
            _ => {}
        }
    }
    let mut kinds: BTreeMap<String, Kind> = BTreeMap::new();
    for node in &nodes {
        let kind = kinds.entry(node.kind.clone()).or_insert_with(|| Kind {
            kind: node.kind.clone(),
            ..Kind::default()
        });
        kind.count(node);
    }
    Ok(kinds.into_values().collect())
}
