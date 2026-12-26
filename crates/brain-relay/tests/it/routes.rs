//! Which log and operation a path names.

use brain_relay::{Route, What, object_name, route};
use brain_wire::{Method, Refused, Request};

use crate::support::{FOLDER, ORG};

fn at(method: Method, log: &str, tail: &str) -> Result<Route, Refused> {
    route(&Request {
        method,
        path: format!("/v1/o/{}/l/{log}{tail}", ORG.hex()),
        headers: Vec::new(),
        body: Vec::new(),
    })
}

#[test]
fn every_route_has_one_path() {
    use Method::{Get, Post};
    let team = ORG.hex();
    let cases = [
        (Post, "/entries", What::PostEntries),
        (Get, "/entries?after=0", What::GetEntries),
        (Get, "/access", What::GetAccess),
        (Post, "/b", What::PostBlobs),
        (Post, "/b/get", What::GetBlobs),
        (Post, "/removed", What::PostRemoved),
        (Get, "/removed", What::GetRemoved),
        (Get, "/socket", What::Socket),
        (Post, "/join", What::PostJoin),
        (Get, "/join", What::GetJoinList),
        (Get, "/join/7", What::GetJoin(7)),
        (Post, "/join/7/challenge", What::PostChallenge(7)),
        (Post, "/join/7/reveal", What::PostReveal(7)),
        (Post, "/join/7/welcome", What::PostWelcome(7)),
        (Post, "/join/7/done", What::PostDone(7)),
        (Post, "/join/7/refuse", What::PostRefuse(7)),
        (Post, "/join/7/hold", What::HoldJoin(7)),
        (Post, "/recovery", What::PostRecovery),
        (Get, "/recovery", What::GetRecovery),
    ];
    for (method, tail, what) in cases {
        let found = at(method, &team, tail).unwrap();
        assert_eq!(
            (found.org, found.log, found.what),
            (ORG, ORG, what),
            "{tail}"
        );
    }
}

#[test]
fn a_path_that_is_not_a_route_is_not_found() {
    use Method::{Delete, Get, Post};
    let team = ORG.hex();
    let folder = FOLDER.hex();
    for (method, log, tail) in [
        (Delete, &team, "/entries"),
        (Get, &team, "/entries"),
        (Get, &team, "/entries?after="),
        (Get, &team, "/entries?after=01"),
        (Get, &team, "/entries?after=-1"),
        (Get, &team, "/entries?after=1&x=2"),
        (Get, &team, "/access?x=1"),
        (Post, &team, "/entries/"),
        (Get, &team, "/join/07"),
        (Post, &team, "/join/7/open"),
        (Get, &folder, "/socket"),
        (Post, &folder, "/join"),
        (Get, &team, ""),
        (Get, &team, "/entries?after=+5"),
        (Get, &team, "/entries?after=18446744073709551616"),
        (Get, &team, "/join/+7"),
        (Get, &team, "/join/7/"),
        (Get, &team, "/socket?x=1"),
        (Get, &folder, "/join/7"),
        (Post, &folder, "/join/7/challenge"),
    ] {
        assert_eq!(at(method, log, tail), Err(Refused::NotFound), "{tail}");
    }
    let upper = "AB".repeat(16);
    assert_eq!(at(Post, &upper, "/entries"), Err(Refused::NotFound));
}

#[test]
fn a_folder_log_takes_the_recovery_routes() {
    let folder = FOLDER.hex();
    for (method, what) in [
        (Method::Post, What::PostRecovery),
        (Method::Get, What::GetRecovery),
    ] {
        assert_eq!(at(method, &folder, "/recovery").unwrap().what, what);
    }
}

#[test]
fn a_path_with_another_start_or_org_is_not_found() {
    let team = ORG.hex();
    for path in [
        format!("/v2/o/{team}/l/{team}/access"),
        format!("/v1/o/{}/l/{team}/access", "g".repeat(32)),
    ] {
        let request = Request {
            method: Method::Get,
            path,
            headers: Vec::new(),
            body: Vec::new(),
        };
        assert_eq!(route(&request), Err(Refused::NotFound));
    }
}

#[test]
fn an_object_is_named_by_both_ids() {
    let name = object_name(ORG, FOLDER);
    assert_eq!(
        name,
        "f03f702d6016a19c16ff011ea60a8f81081446624f4c1224de099030e36c1f7c"
    );
    assert_ne!(name, object_name(FOLDER, ORG));
    assert_ne!(name, object_name(ORG, ORG));
}
