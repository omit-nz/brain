//! Hours placed after the close: a turn read later, a client added later, hours turned on later,
//! the kinds of app that bring the rules for terminals and editors, and a delete that reaches the
//! daily copies and holds when the hours store is busy. Every client, app and title is made up.

use std::thread;
use std::time::Duration;

use brain_hours::{AppType, Client, SignKind, Signals, Switch};
use brain_index::files;
use brain_platform::screen::Os;
use brain_screen::{Older, ToHours, took_over};
use rusqlite::Connection;

use crate::hours::{MIN, World, forget_to, monday, now, older, seg, typed};

/// Each span: its key, client and rule.
fn placed(w: &World) -> Vec<(String, Option<String>, Option<String>)> {
    let conn = Connection::open(w.dirs.data.join(files::BRAIN)).unwrap();
    let mut stmt = conn
        .prepare("SELECT key, client_id, rule FROM hour_spans ORDER BY start_ms, key")
        .unwrap();
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap();
    rows.map(Result::unwrap).collect()
}

fn on(client: &str, rule: &str) -> (Option<String>, Option<String>) {
    (Some(client.into()), Some(rule.into()))
}

fn clients_and_rules(w: &World) -> Vec<(Option<String>, Option<String>)> {
    placed(w).into_iter().map(|(_, c, r)| (c, r)).collect()
}

#[test]
fn a_turn_read_after_the_close_still_places_its_segment() {
    let w = World::new();
    let id = w
        .store
        .open_segment(&seg("test.term", "zsh", "", monday()))
        .unwrap();
    let terminals = ["test.term".to_string()];
    let to = ToHours {
        terminals: &terminals,
        ..forget_to(&w.hours)
    };
    // A full placing first, so the reading again is the day's.
    w.store.place_again(&to, monday() * 1000).unwrap();
    w.store
        .close_segment(id, monday() + 3 * MIN, &to, now())
        .unwrap();
    assert_eq!(placed(&w), []);

    let turn = typed(Some(&w.repo), None);
    let read = move |_| Ok(turn.clone());
    let to = ToHours {
        signals: &read,
        ..to
    };
    let later = (monday() + 3 * MIN + 3_600) * 1000;
    assert_eq!(w.store.place_again(&to, later).unwrap(), 1);
    assert_eq!(clients_and_rules(&w), [on("c1", "repository")]);
}

/// An app its sign placed, which the person then names a terminal: read again, the piece is
/// undecided, and the span the app rule placed goes back to unassigned rather than being left.
#[test]
fn an_app_named_a_terminal_later_gives_back_its_time() {
    let w = World::new();
    let to = forget_to(&w.hours);
    w.closed(
        seg("test.lumenapp", "zsh", "", monday()),
        3,
        Signals::default(),
    );
    w.store.place_again(&to, now()).unwrap();
    assert_eq!(clients_and_rules(&w), [on("c1", "app")]);

    let terminals = ["test.lumenapp".to_string()];
    let to = ToHours {
        terminals: &terminals,
        ..to
    };
    w.store.place_again(&to, now()).unwrap();
    assert_eq!(clients_and_rules(&w), [(None, None)]);
}

#[test]
fn a_client_added_after_the_close_claims_its_time() {
    let w = World::new();
    w.closed(
        seg("test.notes", "Tidewater glaze notes", "", monday()),
        4,
        Signals::default(),
    );
    let to = forget_to(&w.hours);
    w.store.place_again(&to, now()).unwrap();
    assert_eq!(placed(&w), []);

    let client = Client {
        id: "c3".into(),
        name: "Tidewater Pottery".into(),
        active: true,
    };
    w.hours.client_add(&client).unwrap();
    w.hours.project_add("p3", "c3", "Glazes").unwrap();
    w.hours.sign_add("p3", SignKind::Word, "Tidewater").unwrap();
    assert_eq!(w.store.place_again(&to, now()).unwrap(), 1);
    assert_eq!(clients_and_rules(&w), [on("c3", "title")]);
}

#[test]
fn history_moved_in_while_hours_are_off_counts_once_they_are_on() {
    let w = World::new();
    let to = forget_to(&w.hours);
    // A full placing made while on, so only what turning hours off owes reads the older time.
    w.store.place_again(&to, now()).unwrap();
    w.hours.set_switch(Switch::Off).unwrap();
    let at = monday() - 10 * MIN;
    let row = seg("test.notes", "Moonbeam", "", at);
    assert!(
        w.store
            .move_in(&older(1, "row-1"), &row, at + 4 * MIN, &to, now())
            .unwrap()
    );
    w.closed(
        seg("test.notes", "Moonbeam", "", monday()),
        4,
        Signals::default(),
    );
    assert_eq!(placed(&w), []);
    assert_eq!(took_over(&w.hours).unwrap(), None);
    // The hourly placing runs while hours are off, and owes all of it still.
    assert_eq!(w.store.place_again(&to, now()).unwrap(), 0);

    w.hours.set_switch(Switch::On).unwrap();
    assert_eq!(w.store.place_again(&to, now()).unwrap(), 2);
    let keys: Vec<String> = placed(&w).into_iter().map(|(k, ..)| k).collect();
    let screen_key = format!("seg:screen:2:{}", monday() * 1000);
    assert_eq!(keys, [format!("seg:old:row-1:{}", at * 1000), screen_key]);
    assert_eq!(took_over(&w.hours).unwrap(), Some(monday() * 1000));
}

#[test]
fn a_moved_terminal_keeps_its_kind() {
    let w = World::new();
    let to = forget_to(&w.hours);
    let at = monday() - 10 * MIN;
    let row = seg("test.lumenapp", "zsh", "", at);
    let terminal = Older {
        kind: AppType::Terminal,
        ..older(1, "term-1")
    };
    w.store
        .move_in(&terminal, &row, at + 4 * MIN, &to, now())
        .unwrap();
    assert_eq!(placed(&w), []);
}

#[test]
fn a_catalogued_terminal_and_editor_are_placed_by_the_repository() {
    let w = World::new();
    let (terminal, editor) = match Os::HERE {
        Os::Mac => ("com.apple.Terminal", "com.microsoft.VSCode"),
        Os::Windows => ("WindowsTerminal.exe", "Code.exe"),
        Os::Linux => ("org.gnome.Terminal", "code"),
    };
    let turn = typed(Some(&w.repo), None);
    let read = move |_| Ok(turn.clone());
    let to = ToHours {
        signals: &read,
        ..forget_to(&w.hours)
    };
    for (n, app) in [terminal, editor].into_iter().enumerate() {
        let at = monday() + n as i64 * 5 * MIN;
        let id = w.store.open_segment(&seg(app, "work", "", at)).unwrap();
        w.store.close_segment(id, at + 3 * MIN, &to, now()).unwrap();
    }
    let repository = on("c1", "repository");
    assert_eq!(clients_and_rules(&w), [repository.clone(), repository]);
}

#[test]
fn a_segment_that_began_first_moves_the_takeover_back() {
    let w = World::new();
    let to = forget_to(&w.hours);
    let later = w
        .store
        .open_segment(&seg("test.notes", "a", "", monday() + 3_600))
        .unwrap();
    let first = w
        .store
        .open_segment(&seg("test.notes", "b", "", monday()))
        .unwrap();
    w.store
        .close_segment(later, monday() + 3_660, &to, now())
        .unwrap();
    w.store
        .close_segment(first, monday() + 60, &to, now())
        .unwrap();
    assert_eq!(took_over(&w.hours).unwrap(), Some(monday() * 1000));
}

#[test]
fn a_screen_delete_reaches_the_daily_copies() {
    let w = World::new();
    w.closed(
        seg("test.notes", "Moonbeam", "", monday()),
        4,
        Signals::default(),
    );
    let today = "2027-01-06".parse().unwrap();
    assert!(brain_index::store::copy_today(&w.dirs.data, today).unwrap());
    let to = forget_to(&w.hours);
    w.store
        .forget(monday(), monday() + 5 * MIN, &to, now())
        .unwrap();

    let copies = w.dirs.data.join(files::BRAIN_COPIES);
    let copy = std::fs::read_dir(copies).unwrap().next().unwrap().unwrap();
    let conn = Connection::open(copy.path()).unwrap();
    let held: i64 = conn
        .query_row("SELECT count(*) FROM hour_spans", [], |r| r.get(0))
        .unwrap();
    assert_eq!(held, 0);
    // The range too, so a copy brought back does not let a reading place in it again.
    let kept: i64 = conn
        .query_row("SELECT count(*) FROM forgotten", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, 1);
}

#[test]
fn a_delete_whose_hours_fail_keeps_the_segments() {
    let w = World::new();
    w.closed(
        seg("test.notes", "Moonbeam", "", monday()),
        4,
        Signals::default(),
    );
    let other = Connection::open(w.dirs.data.join(files::BRAIN)).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let to = forget_to(&w.hours);
    let failed = w.store.forget(monday(), monday() + 5 * MIN, &to, now());
    assert!(failed.is_err());
    other.execute_batch("ROLLBACK").unwrap();
    assert_eq!(w.ends().len(), 1);
    assert_eq!(placed(&w).len(), 1);
}

/// Another writer of the hours store holds it as the delete starts, and lets go: the delete waits
/// for it rather than failing on what it read before.
#[test]
fn a_delete_waits_for_another_writer_of_the_hours() {
    let w = World::new();
    w.closed(
        seg("test.notes", "Moonbeam", "", monday()),
        4,
        Signals::default(),
    );
    let other = Connection::open(w.dirs.data.join(files::BRAIN)).unwrap();
    other
        .execute_batch("BEGIN IMMEDIATE; UPDATE settings SET value = value WHERE key = 'switch'")
        .unwrap();
    let letting_go = thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        other.execute_batch("COMMIT").unwrap();
    });
    let to = forget_to(&w.hours);
    let gone = w.store.forget(monday(), monday() + 5 * MIN, &to, now());
    letting_go.join().unwrap();
    assert_eq!(gone.unwrap(), 1);
    assert_eq!(placed(&w), []);
}
