//! The handover from the bridge to brain's own capture: once brain's capture has closed a
//! segment the bridge reads nothing more, and the older capture's rows moved in are counted once.
//! Every file here is made by the test.

use std::io;

use brain_hours::{AppType, Client, Hours, Signals};
use brain_platform::dirs::Dirs;
use brain_screen::{Keys, NewSegment, Older, Store, ToHours};
use zeroize::Zeroizing;

use crate::hours_bridge::{Bridge, NOW, Seg, T, add, pass_held, seg};

fn on_site(uid: &'static str, start: i64) -> Seg {
    Seg {
        url: "https://acme.example.test/invoices",
        ..seg(uid, "test.browser", "Invoices", start, 120)
    }
}

fn new(start: i64) -> NewSegment {
    NewSegment {
        bundle_id: "test.browser".into(),
        title: "Invoices".into(),
        url: "https://acme.example.test/invoices".into(),
        started_at: start,
        private: false,
        stretch_id: None,
    }
}

fn older(source_id: i64, uid: &str) -> Older<'_> {
    Older {
        source_id,
        uid,
        kind: AppType::Other,
    }
}

/// The screen store's key, held by the test.
struct TestKey;

impl Keys for TestKey {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        Ok(Some(Zeroizing::new(vec![7; 32])))
    }

    fn store(&self, _key: &[u8]) -> io::Result<()> {
        Ok(())
    }
}

/// Every span's key, in time order.
fn keys(b: &Bridge) -> Vec<String> {
    let conn = b.hours();
    let mut stmt = conn
        .prepare("SELECT key FROM hour_spans ORDER BY start_ms, key")
        .unwrap();
    let rows = stmt.query_map([], |r| r.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

/// The bridge's gap, as a pass that read nothing keeps it.
fn gap(b: &Bridge) -> Option<String> {
    let conn = b.hours();
    let gap = conn.query_row(
        "SELECT value FROM settings WHERE key = 'bridge_gap'",
        [],
        |r| r.get(0),
    );
    gap.ok()
}

/// brain's own capture closing one segment at `at`, through the store's door.
fn brain_closes(b: &Bridge, at: i64) -> String {
    let dirs = Dirs::from_home(b.h.home.path());
    let hours = Hours::open(&dirs.data).unwrap();
    let store = Store::open(&dirs, &TestKey).unwrap();
    let signals = |_| Ok(Signals::default());
    let to = ToHours {
        hours: &hours,
        terminals: &[],
        signals: &signals,
    };
    let id = store.open_segment(&new(at)).unwrap();
    store.close_segment(id, at + 120, &to, at * 1000).unwrap();
    format!("seg:screen:{id}:{}", at * 1000)
}

const RETIRED: &str =
    "hours: brain's own capture counts them; the older capture's file is not read";

#[test]
fn a_takeover_while_a_pass_reads_writes_nothing() {
    let b = Bridge::with(&[on_site("a", T)]);
    let mut screen = String::new();
    let said = pass_held(&b, NOW, || screen = brain_closes(&b, NOW));
    assert_eq!(said, RETIRED);
    assert_eq!(keys(&b), [screen]);
}

#[test]
fn the_bridge_stops_once_brain_capture_is_on() {
    let b = Bridge::with(&[on_site("a", T)]);
    assert!(b.pass(NOW).contains("segments 1"));

    // The older capture goes on until it is stopped, then brain's own capture closes a segment.
    let switch = NOW + 3_600;
    add(&b.capture(), &on_site("before", NOW + 600));
    // A gap an earlier pass kept goes with the bridge, or hours would say it for ever.
    b.hours()
        .execute(
            "INSERT INTO settings(key, value) VALUES ('bridge_gap', 'locked')",
            [],
        )
        .unwrap();
    let dirs = Dirs::from_home(b.h.home.path());
    let hours = Hours::open(&dirs.data).unwrap();
    let store = Store::open(&dirs, &TestKey).unwrap();
    let signals = |_| Ok(Signals::default());
    let to = ToHours {
        hours: &hours,
        terminals: &[],
        signals: &signals,
    };
    let id = store.open_segment(&new(switch)).unwrap();
    assert_eq!(
        store
            .close_segment(id, switch + 120, &to, switch * 1000)
            .unwrap(),
        1
    );
    // A row the older capture wrote over brain's own time, had it not been stopped.
    add(&b.capture(), &on_site("after", switch));

    let said = b.pass(switch + 3_600);
    assert_eq!(said, RETIRED);
    assert_eq!(gap(&b), None);
    let screen = format!("seg:screen:{id}:{}", switch * 1000);
    let first = |uid: &str, start: i64| format!("seg:old:{uid}:{}", start * 1000);
    assert_eq!(keys(&b), [first("a", T), screen.clone()]);

    // The older history moves in: what the bridge counted is counted once, what it missed
    // before the switch is counted, and what came after is not.
    let later = (switch + 3_600) * 1000;
    for _ in 0..2 {
        let rows = [(1, "a", T), (2, "before", NOW + 600), (3, "after", switch)];
        for (source_id, uid, start) in rows {
            store
                .move_in(&older(source_id, uid), &new(start), start + 120, &to, later)
                .unwrap();
        }
    }
    assert_eq!(
        keys(&b),
        [first("a", T), first("before", NOW + 600), screen]
    );
}

#[test]
fn a_delete_before_the_first_close_is_not_counted_again() {
    let b = Bridge::with(&[on_site("a", T)]);
    assert!(b.pass(NOW).contains("segments 1"));
    assert_eq!(keys(&b).len(), 1);

    let dirs = Dirs::from_home(b.h.home.path());
    let hours = Hours::open(&dirs.data).unwrap();
    let store = Store::open(&dirs, &TestKey).unwrap();
    let signals = |_| Ok(Signals::default());
    let to = ToHours {
        hours: &hours,
        terminals: &[],
        signals: &signals,
    };
    store.forget(T, T + 120, &to, NOW * 1000).unwrap();
    assert_eq!(keys(&b), Vec::<String>::new());

    // A client added: the bridge reads from the oldest row again.
    let client = Client {
        id: "c9".into(),
        name: "Fernbrook Bakery".into(),
        active: true,
    };
    hours.client_add(&client).unwrap();
    assert!(b.pass(NOW + 600).contains("segments 1"));
    assert_eq!(keys(&b), Vec::<String>::new());
}

/// A delete through brain's own screen store, as the person makes it.
fn forget(b: &Bridge, from: i64, to: i64) {
    let dirs = Dirs::from_home(b.h.home.path());
    let hours = Hours::open(&dirs.data).unwrap();
    let store = Store::open(&dirs, &TestKey).unwrap();
    let signals = |_| Ok(Signals::default());
    let to_hours = ToHours {
        hours: &hours,
        terminals: &[],
        signals: &signals,
    };
    store.forget(from, to, &to_hours, NOW * 1000).unwrap();
}

/// A row its app sign placed, cut by a delete at its start and then in its middle; the app is
/// then named a terminal. Read again, each part left is written under the name the delete gave
/// it, so no older row keeps the time on the client.
#[test]
fn a_span_cut_by_a_delete_is_still_read_again() {
    // Two five minute pieces, each under its own key.
    let key = format!("seg:old:chat:{}", T * 1000);
    let next = format!("seg:old:chat:{}", (T + 300) * 1000);
    let after = format!("{key}:after");
    let ms = |s: i64| s * 1000;
    let second = (next, ms(T + 300), ms(T + 600));
    let cases = [
        (
            (T, T + 120),
            vec![(key.clone(), ms(T + 120), ms(T + 300)), second.clone()],
        ),
        (
            (T + 120, T + 240),
            vec![
                (key.clone(), ms(T), ms(T + 120)),
                (after, ms(T + 240), ms(T + 300)),
                second,
            ],
        ),
    ];
    for ((from, to), parts) in cases {
        let b = Bridge::with(&[seg("chat", "test.chat", "inbox", T, 600)]);
        b.h.run(&["clients", "project", "p2", "c2", "Borealis chat"]);
        b.h.run(&["clients", "sign", "p2", "app", "test.chat"]);
        b.pass(NOW);
        forget(&b, from, to);
        let path = b.h.home.path().join("config/config.toml");
        let config = std::fs::read_to_string(&path).unwrap();
        let named = config.replace(
            r#"terminals = ["test.mux"]"#,
            r#"terminals = ["test.mux", "test.chat"]"#,
        );
        std::fs::write(&path, named).unwrap();
        b.pass(NOW + 60);

        let conn = b.hours();
        let mut stmt = conn
            .prepare("SELECT key, start_ms, end_ms, client_id FROM hour_spans ORDER BY start_ms")
            .unwrap();
        let rows: Vec<(String, i64, i64, Option<String>)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let want: Vec<_> = parts.into_iter().map(|(k, s, e)| (k, s, e, None)).collect();
        assert_eq!(rows, want, "deleted {from}..{to}");
    }
}
