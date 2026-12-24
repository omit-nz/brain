//! Whether each promise will be kept, worked out from the rows on every read and never stored.

use std::collections::{BTreeMap, BTreeSet};

const DAY: i64 = 24 * 60 * 60 * 1000;

// Priors from a backtest of other work, moved only by a backtest.

/// Samples of a node's own pool and tier before it has a forecast.
const FORECAST_FROM: usize = 10;
/// The forecast from then on, over every tier of the pool.
const POOL_PERCENTILE: usize = 90;
/// Samples of a node's own pool and tier before they are forecast from alone.
const OWN_TIER_FROM: usize = 30;
const OWN_TIER_PERCENTILE: usize = 80;
/// The forecast is the larger of those over these last days.
const OWN_TIER_WINDOWS: [i64; 2] = [10 * DAY, 20 * DAY];
/// What the work left is multiplied by to see whether a promise is to be watched.
const BUFFER_PERCENT: i64 = 150;

/// A row of `work_nodes`, as far as health reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub id: String,
    pub title: String,
    pub tier: String,
    pub state: String,
    pub pool: Option<String>,
    pub target_date: Option<i64>,
    pub due: Option<i64>,
    pub blocker_class: Option<String>,
    pub blocker_ref: String,
}

/// A row of `work_edges`. Either kind holds up the far end, so the kind is not asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub from: String,
    pub to: String,
}

/// A row of `work_moves`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Move {
    pub node: String,
    pub from_state: String,
    pub to_state: String,
    pub at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    AtRisk,
    NeedsDate,
    Watch,
    OnTrack,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Health {
    /// Every open promise, in the order of the nodes given.
    pub promises: Vec<Promise>,
    /// Every open node worked on for longer than its forecast, in that order too.
    pub over_forecast: Vec<Flag>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flag {
    pub node: String,
    pub cause: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Promise {
    pub id: String,
    pub status: Status,
    /// The root cause, a line each: none when the promise is on track and waits on no tooling.
    pub cause: Vec<String>,
}

/// The health of every open promise at `now_ms`.
pub fn health(nodes: &[Node], edges: &[Edge], moves: &[Move], now_ms: i64) -> Health {
    let graph = Graph::of(nodes, edges, moves, now_ms);
    let promises = nodes
        .iter()
        .filter(|n| n.due.is_some() && is_open(n))
        .map(|n| graph.promise(n))
        .collect();
    let over = |n: &&Node| {
        graph
            .work
            .get(n.id.as_str())
            .is_some_and(|w| w.active > w.forecast)
    };
    let flag = |n: &Node| Flag {
        node: n.id.clone(),
        cause: format!(
            "{} has been worked on for longer than its forecast{}",
            name(n),
            graph.class(n)
        ),
    };
    Health {
        promises,
        over_forecast: nodes.iter().filter(over).map(flag).collect(),
    }
}

/// A finished node of a pool, and the time it spent active.
struct Sample<'a> {
    pool: &'a str,
    tier: &'a str,
    finished: i64,
    took: i64,
}

/// The time each node that ever ran has spent active. Every move adds or takes the time since it,
/// so the order of two of one moment does not matter.
fn active_times(moves: &[Move], now: i64) -> BTreeMap<&str, i64> {
    let mut active = BTreeMap::new();
    for m in moves {
        if m.to_state == "active" {
            *active.entry(m.node.as_str()).or_default() += now - m.at;
        } else if m.from_state == "active" {
            *active.entry(m.node.as_str()).or_default() -= now - m.at;
        }
    }
    active
}

/// What each finished node tells, in the order they finished. One that never ran tells nothing.
fn samples<'a>(
    nodes: &BTreeMap<&'a str, &'a Node>,
    moves: &'a [Move],
    active: &BTreeMap<&str, i64>,
) -> Vec<Sample<'a>> {
    let mut samples: Vec<Sample> = moves
        .iter()
        .filter(|m| m.to_state == "done")
        .filter_map(|m| {
            let node = nodes.get(m.node.as_str()).filter(|n| n.state == "done")?;
            Some(Sample {
                pool: node.pool.as_deref()?,
                tier: &node.tier,
                finished: m.at,
                took: *active.get(m.node.as_str())?,
            })
        })
        .collect();
    samples.sort_by_key(|s| s.finished);
    samples
}

/// How long a node of `pool` and `tier` takes, told from `samples` at the time `at`. `None` is
/// uncalibrated: there are too few to tell.
fn forecast(samples: &[Sample], pool: &str, tier: &str, at: i64) -> Option<i64> {
    let pooled = || samples.iter().filter(|s| s.pool == pool);
    let own = || pooled().filter(|s| s.tier == tier);
    let count = own().count();
    if count < FORECAST_FROM {
        return None;
    }
    let windows = OWN_TIER_WINDOWS.iter().filter_map(|window| {
        let recent = own().filter(|s| at - s.finished <= *window);
        percentile(recent.map(|s| s.took), OWN_TIER_PERCENTILE)
    });
    let own_tier = if count < OWN_TIER_FROM {
        None
    } else {
        windows.max()
    };
    own_tier.or_else(|| percentile(pooled().map(|s| s.took), POOL_PERCENTILE))
}

/// By nearest rank.
fn percentile(times: impl Iterator<Item = i64>, percent: usize) -> Option<i64> {
    let mut times: Vec<i64> = times.collect();
    times.sort_unstable();
    let rank = (times.len() * percent).div_ceil(100);
    times.get(rank.checked_sub(1)?).copied()
}

fn is_open(node: &Node) -> bool {
    !matches!(node.state.as_str(), "done" | "dropped")
}

/// The classes whose `blocker_ref` is a node's id.
fn blocked_on_a_node(node: &Node) -> bool {
    matches!(
        node.blocker_class.as_deref(),
        Some("owner_decision" | "external_wait" | "dependency")
    )
}

struct Graph<'a> {
    nodes: BTreeMap<&'a str, &'a Node>,
    /// The nodes with an edge into each.
    into: BTreeMap<&'a str, BTreeSet<&'a str>>,
    /// The open nodes that have a forecast. Any other is judged by its owner's date.
    work: BTreeMap<&'a str, Work>,
    now: i64,
}

struct Work {
    forecast: i64,
    active: i64,
}

/// When a node finishes, how much of that is its own, and what it waited for last.
struct Step<'a> {
    finish: i64,
    adds: i64,
    after: Option<&'a str>,
}

impl<'a> Graph<'a> {
    fn of(nodes: &'a [Node], edges: &'a [Edge], moves: &'a [Move], now: i64) -> Graph<'a> {
        let mut into: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
        for edge in edges {
            into.entry(edge.to.as_str())
                .or_default()
                .insert(edge.from.as_str());
        }
        let by_id = nodes.iter().map(|n| (n.id.as_str(), n)).collect();
        let active = active_times(moves, now);
        let samples = samples(&by_id, moves, &active);
        let work = nodes.iter().filter(|n| is_open(n)).filter_map(|n| {
            let work = Work {
                forecast: forecast(&samples, n.pool.as_deref()?, &n.tier, now)?,
                active: active.get(n.id.as_str()).copied().unwrap_or_default(),
            };
            Some((n.id.as_str(), work))
        });
        Graph {
            work: work.collect(),
            nodes: by_id,
            into,
            now,
        }
    }

    fn before(&self, id: &str) -> impl DoubleEndedIterator<Item = &'a Node> {
        let from = self.into.get(id).into_iter().flatten();
        from.filter_map(|id| self.nodes.get(id).copied())
    }

    /// `promise` and all that holds it up, each node after every node that leads into it. A
    /// dropped node is kept for what waits behind it.
    fn chain(&self, promise: &'a Node) -> Vec<&'a Node> {
        let mut chain = Vec::new();
        let mut seen = BTreeSet::new();
        let mut next = vec![(promise, false)];
        while let Some((node, followed)) = next.pop() {
            if followed {
                chain.push(node);
            } else if seen.insert(node.id.as_str()) {
                next.push((node, true));
                let before = self.before(&node.id).rev();
                next.extend(before.filter(|n| n.state != "done").map(|n| (n, false)));
            }
        }
        chain
    }

    /// The longest path to each node of `chain`, with the work left at `percent` of what it is.
    fn steps(&self, chain: &[&'a Node], percent: i64) -> BTreeMap<&'a str, Step<'a>> {
        let mut steps: BTreeMap<&str, Step> = BTreeMap::new();
        for node in chain {
            let last = self
                .before(&node.id)
                .filter_map(|n| Some((steps.get(n.id.as_str())?.finish, n.id.as_str())))
                .max();
            let start = last.map_or(self.now, |(finish, _)| finish);
            let finish = match (self.work.get(node.id.as_str()), node.target_date) {
                (Some(work), _) => {
                    let left = (work.forecast - work.active).max(0);
                    start.saturating_add(left * percent / 100)
                }
                (None, Some(date)) if is_open(node) => start.max(date),
                _ => start,
            };
            let step = Step {
                finish,
                adds: finish - start,
                after: last.map(|(_, id)| id),
            };
            steps.insert(&node.id, step);
        }
        steps
    }

    /// The node of `which` that adds most to the longest path to `promise`, the furthest back of
    /// equals.
    fn longest(
        &self,
        steps: &BTreeMap<&'a str, Step<'a>>,
        promise: &'a Node,
        which: impl Fn(&Node) -> bool,
    ) -> &'a Node {
        let back = |n: &&'a Node| Some(self.nodes[steps[n.id.as_str()].after?]);
        std::iter::successors(Some(promise), back)
            .filter(|n| which(n))
            .max_by_key(|n| steps[n.id.as_str()].adds)
            .unwrap_or(promise)
    }

    fn promise(&self, promise: &'a Node) -> Promise {
        let chain = self.chain(promise);
        let (status, root) = self.judge(promise, &chain);
        let mut cause: Vec<String> = root.into_iter().collect();
        let tooling = |n: &&Node| is_open(n) && n.blocker_class.as_deref() == Some("tooling_ci");
        if chain.iter().any(tooling) {
            cause.push("waiting on tooling".into());
        }
        Promise {
            id: promise.id.clone(),
            status,
            cause,
        }
    }

    /// A dropped blocker or a date gone by is a fact, so it is the cause named before a finish
    /// that is only worked out.
    fn judge(&self, promise: &'a Node, chain: &[&'a Node]) -> (Status, Option<String>) {
        let open = || chain.iter().copied().filter(|n| is_open(n));
        let dropped = open().find_map(|n| {
            let by = self.nodes.get(n.blocker_ref.as_str())?;
            (blocked_on_a_node(n) && by.state == "dropped").then_some((n, by))
        });
        if let Some((node, by)) = dropped {
            let line = format!(
                "{} is blocked on {}, which was dropped, so nothing will release it{}",
                name(node),
                name(by),
                self.class(node)
            );
            return (Status::AtRisk, Some(line));
        }
        let uncalibrated = || open().filter(|n| !self.work.contains_key(n.id.as_str()));
        let late = |n: &&Node| n.target_date.is_some_and(|date| date < self.now);
        if let Some(node) = uncalibrated().find(late) {
            let line = format!(
                "{} is late by the owner's date{}",
                name(node),
                self.class(node)
            );
            return (Status::AtRisk, Some(line));
        }
        let due = promise.due.unwrap_or(i64::MAX);
        let steps = self.steps(chain, 100);
        if steps[promise.id.as_str()].finish > due {
            let node = self.longest(&steps, promise, is_open);
            let line = if due < self.now {
                format!(
                    "the due date has passed and {} is still open{}",
                    name(node),
                    self.class(node)
                )
            } else {
                let by = if self.work.contains_key(node.id.as_str()) {
                    "its forecast"
                } else {
                    "the owner's date"
                };
                format!(
                    "{} takes it past the due date, by {by}{}",
                    name(node),
                    self.class(node)
                )
            };
            return (Status::AtRisk, Some(line));
        }
        if let Some(node) = uncalibrated().find(|n| n.target_date.is_none()) {
            let line = format!(
                "{} has no date, and too little like it is finished to forecast it",
                name(node)
            );
            return (Status::NeedsDate, Some(line));
        }
        let steps = self.steps(chain, BUFFER_PERCENT);
        if steps[promise.id.as_str()].finish > due {
            let forecast = |n: &Node| self.work.contains_key(n.id.as_str());
            let node = self.longest(&steps, promise, forecast);
            let line = format!(
                "{} would take it past the due date if it ran half as long again{}",
                name(node),
                self.class(node)
            );
            return (Status::Watch, Some(line));
        }
        (Status::OnTrack, None)
    }

    /// The class `node` is blocked by, or that it holds another node up as.
    fn class(&self, node: &Node) -> &'static str {
        let held = || {
            let mut nodes = self.nodes.values();
            nodes.find(|n| blocked_on_a_node(n) && n.blocker_ref == node.id)
        };
        let blocked = if node.blocker_class.is_some() {
            Some(node)
        } else {
            held().copied()
        };
        match blocked.and_then(|n| n.blocker_class.as_deref()) {
            Some("owner_decision") => ": a decision",
            Some("external_wait") => ": an outside wait",
            Some("dependency") => ": a dependency",
            Some("missing_ruling") => ": a missing ruling",
            Some("tooling_ci") => ": tooling",
            Some("tooling_access") => ": access to a tool",
            _ => "",
        }
    }
}

/// A node in a line of its own, whatever its title holds.
fn name(node: &Node) -> String {
    let title: Vec<&str> = node.title.split_whitespace().collect();
    format!("{} (work:{})", title.join(" "), node.id)
}
