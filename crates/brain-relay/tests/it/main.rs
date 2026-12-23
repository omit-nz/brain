//! The relay's interface as the plan freezes it. These pin names, signatures and the constants the
//! plan states; the behaviour comes with Tasks 5, 6, 10, 14 and 16, and nothing here calls it.

mod access;
mod arrivals;
mod commits;
mod cuts;
mod joins;
mod later;
mod older;
mod owners;
mod reads;
mod receipts;
mod recovery;
mod routes;
mod support;

use brain_relay::handle::access::get_access;
use brain_relay::handle::entries::{get_blobs, get_entries, post_blobs, post_entries};
use brain_relay::handle::removed::{get_receipts, note_refused, post_receipt};
use brain_relay::sql::Result;
use brain_relay::testing::{MemoryBlobs, SqliteSql};
use brain_relay::{
    Blob, Route, Sql, Then, What, acked, cut, handle, is_admin, object_name, pending, prove,
    record_blobs, route, take_report, visible,
};
use brain_wire::{Cut, Head, Id, Prove, Refused, Report, Request, TeamKeys};

type Judge = fn(&dyn Sql, u64, &Route, &Request, Option<&TeamKeys>) -> Result<Then>;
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
        PostEntries | GetEntries | GetArrivals | GetAccess | PostBlobs | GetBlobs | PostRemoved
        | GetRemoved | Socket | PostOwners | PostRecovery | GetRecovery => None,
        PostJoin => Some("open"),
        GetJoinList => Some("list"),
        GetJoin(_) => Some("poll"),
        PostChallenge(_) => Some("challenge"),
        PostReveal(_) => Some("reveal"),
        PostWelcome(_) => Some("welcome"),
        PostDone(_) => Some("done"),
        PostRefuse(_) => Some("refuse"),
    }
}

/// A compile check of the join steps: a route added to `What` does not compile in `join_step`
/// until it is placed, and this list is the routes that are join steps, in the order the protocol
/// runs them. `route` is `todo!` until Task 5, which sends a request per route through it.
#[test]
fn a_route_added_to_what_does_not_compile_until_it_is_placed_among_the_join_steps() {
    use What::*;
    let steps: Vec<_> = [
        PostEntries,
        GetEntries,
        GetArrivals,
        PostOwners,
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
        PostRecovery,
        GetRecovery,
    ]
    .into_iter()
    .filter_map(join_step)
    .collect();
    assert_eq!(
        steps,
        [
            "open",
            "list",
            "poll",
            "challenge",
            "reveal",
            "welcome",
            "done",
            "refuse"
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
    assert_eq!(blob.org(), Id([0xab; 16]));
    assert_eq!(
        blob.sha256(),
        [
            0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae,
            0x22, 0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61,
            0xf2, 0x00, 0x15, 0xad,
        ]
    );
    assert_eq!(blob.bytes(), b"abc");
}
