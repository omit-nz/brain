//! The relay's interface as the plan freezes it. These pin names, signatures and the constants the
//! plan states; the behaviour comes with Tasks 5, 6, 10, 14 and 16, and nothing here calls it.

mod later;

use brain_relay::handle::access::get_access;
use brain_relay::handle::entries::{get_blobs, get_entries, post_blobs, post_entries};
use brain_relay::handle::removed::{get_receipts, note_refused, post_receipt};
use brain_relay::sql::Result;
use brain_relay::testing::{MemoryBlobs, SqliteSql};
use brain_relay::{
    Route, Sql, Then, acked, cut, handle, is_admin, object_name, pending, prove, record_blobs,
    route, take_report, visible,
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

#[test]
fn every_join_step_has_its_route() {
    use brain_relay::What::*;
    let routes = [
        PostJoin,
        GetJoinList,
        GetJoin(1),
        PostChallenge(1),
        PostReveal(1),
        PostWelcome(1),
        PostDone(1),
        PostRefuse(1),
        HoldJoin(1),
    ];
    assert_eq!(routes.len(), 9);
}
