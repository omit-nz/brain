//! The handover from the bridge to brain's own capture: once brain's capture has closed a
//! segment the bridge reads nothing more, and the older capture's rows moved in are counted once.
//! Every file here is made by the test.

use std::io;

use brain_hours::{Hours, Signals};
use brain_platform::dirs::Dirs;
use brain_screen::{Keys, NewSegment, Store, ToHours};
use zeroize::Zeroizing;

use crate::hours_bridge::{Bridge, NOW, Seg, T, add, seg};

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

#[test]
fn the_bridge_stops_once_brain_capture_is_on() {
    let b = Bridge::with(&[on_site("a", T)]);
    assert!(b.pass(NOW).contains("segments 1"));

    // The older capture goes on until it is stopped, then brain's own capture closes a segment.
    let switch = NOW + 3_600;
    add(&b.capture(), &on_site("before", NOW + 600));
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
    assert!(said.contains("brain's own capture"), "{said}");
    let screen = format!("seg:screen:{id}:{}", switch * 1000);
    let first = |uid: &str, start: i64| format!("seg:old:{uid}:{}", start * 1000);
    assert_eq!(keys(&b), [first("a", T), screen.clone()]);

    // The older history moves in: what the bridge counted is counted once, what it missed
    // before the switch is counted, and what came after is not.
    for _ in 0..2 {
        let rows = [(1, "a", T), (2, "before", NOW + 600), (3, "after", switch)];
        for (source_id, uid, start) in rows {
            store
                .move_in(source_id, uid, &new(start), start + 120, &to, switch * 1000)
                .unwrap();
        }
    }
    assert_eq!(
        keys(&b),
        [first("a", T), first("before", NOW + 600), screen]
    );
}
