//! The relay's interface as the plan freezes it. These pin names, signatures and the constants the
//! plan states; the behaviour comes with Tasks 5, 6, 10, 14 and 16, and nothing here calls it.

mod later;

use brain_relay::handle::access::get_access;
use brain_relay::handle::entries::{get_blobs, get_entries, post_blobs, post_entries};
use brain_relay::handle::removed::{get_receipts, note_refused, post_receipt};
use brain_relay::sql::Result;
use brain_relay::testing::{MemoryBlobs, SqliteSql};
use brain_relay::{
    Blob, Route, Sql, Then, What, acked, cut, handle, is_admin, object_name, pending, prove,
    record_blobs, route, take_report, visible,
};
use brain_wire::{Cut, Head, Id, Prove, Refused, Report, Request};

type Judge = fn(&dyn Sql, u64, &Route, &Request, bool) -> Result<Then>;
type Serve = fn(&dyn Sql, u64, &Route, &Request) -> Result<Then>;
type Owed = fn(&dyn Sql) -> Result<Vec<(u64, Id, Vec<u8>)>>;
type Seen = fn(&dyn Sql, u64, [u8; 32]) -> Result<Vec<(Id, Head)>>;

#[test]
fn the_core_keeps_the_signatures_task_5_gives_it() {
    let _: fn(&Request) -> std::result::Result<Route, Refused> = route;
    let _: fn(Id, Id) -> String = object_name;
    let _: Judge = handle;
    let _: Judge = post_entries;
    let _: fn(&dyn Sql, &[[u8; 32]]) -> Result<()> = record_blobs;
    let _: fn(&dyn Sql, u64, &[u8; 32]) -> Result<bool> = is_admin;
    let _: fn([u8; 32], &Prove) -> Option<[u8; 32]> = prove;
    let _: fn(&dyn Sql, u64, &Cut) -> Result<()> = cut;
    let _: fn(&dyn Sql, &Report) -> Result<()> = take_report;
    let _: Owed = pending;
    let _: fn(&dyn Sql, u64) -> Result<()> = acked;
    let _: Seen = visible;
    for serve in [get_entries, get_access, post_blobs, get_blobs] as [Serve; 4] {
        let _ = serve;
    }
}

#[test]
fn removal_keeps_its_signatures() {
    let _: Serve = post_receipt;
    let _: Serve = get_receipts;
    let _: fn(&dyn Sql, u64, &[u8; 32]) -> Result<()> = note_refused;
}

#[test]
fn the_testing_storage_is_a_sql_over_a_connection_and_a_blob_map() {
    fn is_sql<S: Sql>() {}
    is_sql::<SqliteSql<'static>>();
    assert!(MemoryBlobs::default().objects.is_empty());
}

/// The join steps among every route, by an exhaustive match: a route added to `What` does not
/// compile here until it is placed.
fn join_step(what: What) -> Option<&'static str> {
    use What::*;
    match what {
        PostEntries | GetEntries | GetAccess | PostBlobs | GetBlobs | PostRemoved | GetRemoved
        | Socket | PostRecovery | GetRecovery => None,
        PostJoin => Some("open"),
        GetJoinList => Some("list"),
        GetJoin(_) => Some("poll"),
        PostChallenge(_) => Some("challenge"),
        PostReveal(_) => Some("reveal"),
        PostWelcome(_) => Some("welcome"),
        PostDone(_) => Some("done"),
        PostRefuse(_) => Some("refuse"),
        HoldJoin(_) => Some("hold"),
    }
}

/// Every route, as a request would name it, by the `route` the relay runs. `route` is `todo!` until
/// Task 5, so this pins the function and its place in the join steps; Task 5 sends a request per
/// route through it and asserts the `What` that comes back.
fn every_route_through(
    route: fn(&Request) -> std::result::Result<Route, Refused>,
) -> Vec<&'static str> {
    use What::*;
    let _ = route;
    [
        PostEntries,
        GetEntries,
        GetAccess,
        PostBlobs,
        GetBlobs,
        PostRemoved,
        GetRemoved,
        Socket,
        PostJoin,
        GetJoinList,
        GetJoin(1),
        PostChallenge(1),
        PostReveal(1),
        PostWelcome(1),
        PostDone(1),
        PostRefuse(1),
        HoldJoin(1),
        PostRecovery,
        GetRecovery,
    ]
    .into_iter()
    .filter_map(join_step)
    .collect()
}

#[test]
fn every_join_step_has_its_route() {
    assert_eq!(
        every_route_through(route),
        [
            "open",
            "list",
            "poll",
            "challenge",
            "reveal",
            "welcome",
            "done",
            "refuse",
            "hold"
        ]
    );
}

/// R2 holds a blob under its organisation and its hash, and the hash is made from the bytes, so a
/// key and bytes that disagree cannot be built. SHA-256 of "abc" is the FIPS 180 test value.
#[test]
fn a_blob_is_stored_under_its_organisation_and_the_hash_of_its_bytes() {
    let blob = Blob::new(Id([0xab; 16]), b"abc".to_vec());
    assert_eq!(
        blob.key(),
        format!(
            "o/{}/b/ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            "ab".repeat(16)
        )
    );
    assert_eq!(blob.bytes(), b"abc");
}
