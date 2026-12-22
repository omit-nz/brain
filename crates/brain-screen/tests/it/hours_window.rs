//! What placing again reads: the day before the last placing however long ago that was, all of a
//! placing in one change of the hours store, and the edges of a delete and of the takeover.
//! Every client, app and title here is made up.

use std::cell::Cell;

use brain_hours::{Client, SignKind, Signals, Switch};
use brain_index::files;
use brain_platform::screen::Os;
use brain_screen::ToHours;
use rusqlite::Connection;

use crate::hours::{MIN, World, forget_to, monday, now, older, seg, typed};

/// Each span: its key, start and end in seconds, client and kind of app.
type Row = (String, i64, i64, Option<String>, String);

fn rows(w: &World) -> Vec<Row> {
    let conn = Connection::open(w.dirs.data.join(files::BRAIN)).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT key, start_ms / 1000, end_ms / 1000, client_id, app_type FROM hour_spans
             ORDER BY start_ms, key",
        )
        .unwrap();
    let rows = stmt
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap();
    rows.map(Result::unwrap).collect()
}

#[test]
fn a_turn_read_after_days_asleep_still_places_its_segment() {
    let w = World::new();
    let terminals = ["test.term".to_string()];
    let to = ToHours {
        terminals: &terminals,
        ..forget_to(&w.hours)
    };
    w.store.place_again(&to, now()).unwrap();
    // Closed just after that placing, before its turn was read; then the computer sleeps.
    let at = now() / 1000;
    let id = w
        .store
        .open_segment(&seg("test.term", "zsh", "", at))
        .unwrap();
    w.store.close_segment(id, at + 3 * MIN, &to, now()).unwrap();
    assert_eq!(rows(&w), []);

    let turn = typed(Some(&w.repo), None);
    let read = move |_| Ok(turn.clone());
    let to = ToHours {
        signals: &read,
        ..to
    };
    let days_later = now() + 72 * 3_600_000;
    assert_eq!(w.store.place_again(&to, days_later).unwrap(), 1);
    assert_eq!(rows(&w)[0].3.as_deref(), Some("c1"));
}

/// A client added while a placing runs, after its first segment was read: the placing keeps
/// what it read the directory as before it began, so the next placing reads every segment by the
/// client. (Another process waits for the placing to end, which holds the hours store.)
#[test]
fn a_client_added_during_a_placing_is_placed_by_the_next() {
    let w = World::new();
    w.closed(
        seg("test.notes", "Tidewater glaze notes", "", monday()),
        4,
        Signals::default(),
    );
    w.closed(
        seg("test.notes", "Moonbeam", "", monday() + 10 * MIN),
        4,
        Signals::default(),
    );
    let first = Cell::new(true);
    let signals = |_| {
        if first.replace(false) {
            let client = Client {
                id: "c3".into(),
                name: "Tidewater Pottery".into(),
                active: true,
            };
            w.hours.client_add(&client)?;
            w.hours.project_add("p3", "c3", "Glazes")?;
            w.hours.sign_add("p3", SignKind::Word, "Tidewater")?;
        }
        Ok(Signals::default())
    };
    let to = ToHours {
        signals: &signals,
        ..forget_to(&w.hours)
    };
    let on_it = || {
        let rows = rows(&w).into_iter();
        rows.filter(|row| row.3.as_deref() == Some("c3")).count()
    };
    w.store.place_again(&to, now()).unwrap();
    assert_eq!(on_it(), 0);

    w.store.place_again(&forget_to(&w.hours), now()).unwrap();
    assert_eq!(on_it(), 1);
}

#[test]
fn a_catalogued_browser_is_kept_as_a_browser() {
    let w = World::new();
    let browser = match Os::HERE {
        Os::Mac => "com.brave.Browser",
        Os::Windows => "brave.exe",
        Os::Linux => "brave-browser",
    };
    let page = seg(browser, "Home", "https://lumen.example.test/a", monday());
    w.closed(page, 3, Signals::default());
    let placed = rows(&w);
    assert_eq!(placed.len(), 1);
    assert_eq!(
        (placed[0].3.as_deref(), placed[0].4.as_str()),
        (Some("c1"), "browser")
    );
}

#[test]
fn a_row_moved_while_off_is_cut_at_the_takeover() {
    let w = World::new();
    let to = forget_to(&w.hours);
    w.hours.set_switch(Switch::Off).unwrap();
    let at = monday() - 10 * MIN;
    let row = seg("test.notes", "Moonbeam", "", at);
    w.store
        .move_in(&older(1, "row-1"), &row, monday() + MIN, &to, now())
        .unwrap();
    w.closed(
        seg("test.notes", "Moonbeam", "", monday()),
        4,
        Signals::default(),
    );
    w.hours.set_switch(Switch::On).unwrap();
    w.store.place_again(&to, now()).unwrap();

    let old_ends: Vec<i64> = rows(&w)
        .into_iter()
        .filter(|(key, ..)| key.starts_with("seg:old:"))
        .map(|(_, _, end, ..)| end)
        .collect();
    assert_eq!(old_ends.iter().max(), Some(&monday()));
}

#[test]
fn a_segment_of_no_length_at_the_start_goes() {
    let w = World::new();
    w.closed(
        seg("test.notes", "Moonbeam", "", monday()),
        0,
        Signals::default(),
    );
    let to = forget_to(&w.hours);
    let gone = w
        .store
        .forget(monday(), monday() + 5 * MIN, &to, now())
        .unwrap();
    assert_eq!(gone, 1);
}

#[test]
fn a_segment_deleted_during_a_placing_is_skipped() {
    let w = World::new();
    w.closed(
        seg("test.notes", "Moonbeam", "", monday()),
        4,
        Signals::default(),
    );
    let second = w.closed(
        seg("test.notes", "Moonbeam", "", monday() + 10 * MIN),
        4,
        Signals::default(),
    );
    let first_call = Cell::new(true);
    let signals = |_| {
        if first_call.replace(false) {
            w.drop_segment(second);
        }
        Ok(Signals::default())
    };
    let to = ToHours {
        signals: &signals,
        ..forget_to(&w.hours)
    };
    assert!(w.store.place_again(&to, now()).is_ok());
}
