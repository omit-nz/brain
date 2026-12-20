//! Which log and which operation a request is for. Paths are all under `/v1/o/{org}/l/{log}`.

use brain_wire::{Id, Refused, Request};

/// What a request asks of a log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    /// `POST /entries`, a `Commit`.
    PostEntries,
    /// `GET /entries?after={seq}`, a `Page`.
    GetEntries,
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
    /// `POST /join/{n}/hold`, Admin.
    HoldJoin(u64),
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
    let _ = req;
    todo!("Task 5")
}

/// The name of a log's Durable Object: the hex of SHA-256 over the organisation and the log.
pub fn object_name(org: Id, log: Id) -> String {
    let _ = (org, log);
    todo!("Task 5")
}
