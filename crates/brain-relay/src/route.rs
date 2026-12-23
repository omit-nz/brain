//! Which log and which operation a request is for. Paths are all under `/v1/o/{org}/l/{log}`.

use brain_wire::{Id, Method, Refused, Request};
use sha2::{Digest, Sha256};

/// What a request asks of a log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    /// `POST /entries`, a `Commit`.
    PostEntries,
    /// `GET /entries?after={seq}`, a `Page`.
    GetEntries,
    /// `GET /arrivals?after={seq}`, an `Arrivals`: Admin, or the kit on the team log.
    GetArrivals,
    /// `POST /owners`, an `Owners` on the team log.
    PostOwners,
    /// `GET /access`, Admin.
    GetAccess,
    /// `POST /b`, Write.
    PostBlobs,
    /// `POST /b/get`, Read.
    GetBlobs,
    /// `POST /removed`, taken only from a key the log lists as `Removed`.
    PostRemoved,
    /// `GET /removed`, Admin.
    GetRemoved,
    /// `GET /socket`, a WebSocket upgrade on the team log, Read.
    Socket,
    /// `POST /join`, on the team log.
    PostJoin,
    /// `GET /join`, Admin: the open requests.
    GetJoinList,
    /// `GET /join/{n}`, only to the key that opened request `n`.
    GetJoin(u64),
    /// `POST /join/{n}/challenge`, Admin.
    PostChallenge(u64),
    /// `POST /join/{n}/reveal`, only from the key that opened request `n`.
    PostReveal(u64),
    /// `POST /join/{n}/welcome`, Admin.
    PostWelcome(u64),
    /// `POST /join/{n}/done`, only from the key that opened request `n`.
    PostDone(u64),
    /// `POST /join/{n}/refuse`, Admin.
    PostRefuse(u64),
    /// `POST /recovery`, a `RecoveryAct`.
    PostRecovery,
    /// `GET /recovery`, Read.
    GetRecovery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Route {
    pub org: Id,
    pub log: Id,
    pub what: What,
}

pub fn route(req: &Request) -> Result<Route, Refused> {
    parse(req).ok_or(Refused::NotFound)
}

/// A number with one spelling.
fn number(text: &str) -> Option<u64> {
    text.parse().ok().filter(|n: &u64| n.to_string() == text)
}

fn parse(req: &Request) -> Option<Route> {
    let (org, rest) = req.path.strip_prefix("/v1/o/")?.split_once("/l/")?;
    let (log, tail) = rest.split_once('/')?;
    let (org, log) = (Id::parse(org).ok()?, Id::parse(log).ok()?);
    let (tail, query) = match tail.split_once('?') {
        Some((tail, query)) => (tail, Some(query)),
        None => (tail, None),
    };
    let parts: Vec<&str> = tail.split('/').collect();
    let what = match (req.method, parts.as_slice(), query) {
        (Method::Post, ["entries"], None) => What::PostEntries,
        (Method::Get, ["entries"], Some(query)) => {
            number(query.strip_prefix("after=")?)?;
            What::GetEntries
        }
        (Method::Get, ["arrivals"], Some(query)) => {
            number(query.strip_prefix("after=")?)?;
            What::GetArrivals
        }
        (Method::Get, ["access"], None) => What::GetAccess,
        (Method::Post, ["b"], None) => What::PostBlobs,
        (Method::Post, ["b", "get"], None) => What::GetBlobs,
        (Method::Post, ["removed"], None) => What::PostRemoved,
        (Method::Get, ["removed"], None) => What::GetRemoved,
        (Method::Post, ["recovery"], None) => What::PostRecovery,
        (Method::Get, ["recovery"], None) => What::GetRecovery,
        (method, parts, None) if org == log => on_team_log(method, parts)?,
        _ => return None,
    };
    Some(Route { org, log, what })
}

/// The routes the team log alone has.
fn on_team_log(method: Method, parts: &[&str]) -> Option<What> {
    Some(match (method, parts) {
        (Method::Get, ["socket"]) => What::Socket,
        (Method::Post, ["owners"]) => What::PostOwners,
        (Method::Post, ["join"]) => What::PostJoin,
        (Method::Get, ["join"]) => What::GetJoinList,
        (Method::Get, ["join", n]) => What::GetJoin(number(n)?),
        (Method::Post, ["join", n, step]) => {
            let n = number(n)?;
            match *step {
                "challenge" => What::PostChallenge(n),
                "reveal" => What::PostReveal(n),
                "welcome" => What::PostWelcome(n),
                "done" => What::PostDone(n),
                "refuse" => What::PostRefuse(n),
                _ => return None,
            }
        }
        _ => return None,
    })
}

/// The name of a log's Durable Object: the hex of SHA-256 over the organisation and the log.
pub fn object_name(org: Id, log: Id) -> String {
    let hash = Sha256::new().chain_update(org.0).chain_update(log.0);
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}
