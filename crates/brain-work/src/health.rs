//! Whether each promise will be kept, worked out from the rows on every read and never stored.

use std::collections::{BTreeMap, BTreeSet};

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
    OnTrack,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Health {
    /// Every open promise, in the order of the nodes given.
    pub promises: Vec<Promise>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Promise {
    pub id: String,
    pub status: Status,
    /// The root cause, a line each: none when the promise is on track and waits on no tooling.
    pub cause: Vec<String>,
}

/// The health of every open promise at `now_ms`.
pub fn health(nodes: &[Node], edges: &[Edge], _moves: &[Move], now_ms: i64) -> Health {
    let graph = Graph::of(nodes, edges, now_ms);
    let promises = nodes
        .iter()
        .filter(|n| n.due.is_some() && is_open(n))
        .map(|n| graph.promise(n))
        .collect();
    Health { promises }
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
    now: i64,
}

/// When a node finishes, how much of that is its own, and what it waited for last.
struct Step<'a> {
    finish: i64,
    adds: i64,
    after: Option<&'a str>,
}

impl<'a> Graph<'a> {
    fn of(nodes: &'a [Node], edges: &'a [Edge], now: i64) -> Graph<'a> {
        let mut into: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
        for edge in edges {
            into.entry(edge.to.as_str())
                .or_default()
                .insert(edge.from.as_str());
        }
        Graph {
            nodes: nodes.iter().map(|n| (n.id.as_str(), n)).collect(),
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

    /// The longest path to each node of `chain`.
    fn steps(&self, chain: &[&'a Node]) -> BTreeMap<&'a str, Step<'a>> {
        let mut steps: BTreeMap<&str, Step> = BTreeMap::new();
        for node in chain {
            let last = self
                .before(&node.id)
                .filter_map(|n| Some((steps.get(n.id.as_str())?.finish, n.id.as_str())))
                .max();
            let start = last.map_or(self.now, |(finish, _)| finish);
            let finish = match node.target_date {
                Some(date) if is_open(node) => start.max(date),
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

    /// The node that adds most to the longest path to `promise`, the furthest back of equals.
    fn longest(&self, steps: &BTreeMap<&'a str, Step<'a>>, promise: &'a Node) -> &'a Node {
        let mut most = promise;
        let mut at = promise;
        while let Some(before) = steps[at.id.as_str()].after {
            at = self.nodes[before];
            if is_open(at) && steps[before].adds >= steps[most.id.as_str()].adds {
                most = at;
            }
        }
        most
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
        if let Some(node) = open().find(|n| n.target_date.is_some_and(|date| date < self.now)) {
            let line = format!(
                "{} is late by the owner's date{}",
                name(node),
                self.class(node)
            );
            return (Status::AtRisk, Some(line));
        }
        let due = promise.due.unwrap_or(i64::MAX);
        let steps = self.steps(chain);
        if steps[promise.id.as_str()].finish > due {
            let node = self.longest(&steps, promise);
            let line = if due < self.now {
                format!(
                    "the due date has passed and {} is still open{}",
                    name(node),
                    self.class(node)
                )
            } else {
                format!(
                    "{} takes it past the due date, by the owner's date{}",
                    name(node),
                    self.class(node)
                )
            };
            return (Status::AtRisk, Some(line));
        }
        if let Some(node) = open().find(|n| n.target_date.is_none()) {
            let line = format!(
                "{} has no date, and too little like it is finished to forecast it",
                name(node)
            );
            return (Status::NeedsDate, Some(line));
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
