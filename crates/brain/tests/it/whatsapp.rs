//! `brain whatsapp` and the `whatsapp` tool: what they ask the daemon for, and what is said of
//! the link. No daemon here ever has a request to act on that reaches a Keychain, a window or
//! WhatsApp.

use brain_index::store::Store;
use brain_index::whatsapp::{WaRequest, WaState};
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::dialog;
use brain_platform::fs::Lock;
use jiff::SignedDuration;
use serde_json::json;

use crate::Home;
use crate::daemon::{Daemon, until};
use crate::mcp::{Mcp, indexed};

const LOGGED_OUT: &str =
    "WhatsApp unlinked brain from your phone; chats stop here until you link again.";

fn home() -> Home {
    indexed(&[("a.md", "quokka\n")])
}

fn store(h: &Home) -> Store {
    Store::open(&h.home.path().join("data")).unwrap()
}

fn sql(h: &Home, sql: &str) {
    rusqlite::Connection::open(h.store_db())
        .unwrap()
        .execute_batch(sql)
        .unwrap();
}

/// An account of this home's notes, in `state`, as the daemon leaves one.
fn account(h: &Home, state: &str) {
    sql(
        h,
        &format!(
            "INSERT INTO wa_account(id, vault, state, number_tail)
             SELECT 1, id, '{state}', iif('{state}' = 'linked', '0001', NULL) FROM vaults"
        ),
    );
}

/// Holds the writer's lock, as a running daemon does.
fn writer(h: &Home) -> Lock {
    Lock::acquire(
        &h.home
            .path()
            .join("data")
            .join(brain_index::files::DAEMON_LOCK),
    )
    .unwrap()
}

fn tool(h: &Home, action: &str) -> (String, bool) {
    Mcp::start(h).text("whatsapp", json!({ "action": action }))
}

/// What a refused `brain whatsapp` said.
fn refused(h: &Home, action: &str) -> String {
    let out = h.brain().args(["whatsapp", action]).output().unwrap();
    let said = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(1), "{action}: {said}");
    said
}

fn request(h: &Home) -> Option<WaRequest> {
    store(h).wa_account().unwrap().and_then(|a| a.request)
}

/// A door only asks: the daemon links, after the person's yes in a window. With no daemon, or
/// where brain has no windows, nothing is asked.
#[test]
fn a_link_is_only_asked_of_a_running_daemon() {
    let h = home();
    let said = refused(&h, "link");
    let why = match dialog::supported() {
        true => "brain is not running",
        false => "windows are macOS only at first",
    };
    assert!(said.contains(why), "{said}");
    assert_eq!(store(&h).wa_account().unwrap(), None);

    // The lock of a daemon, with no daemon behind it to act.
    let _daemon = writer(&h);
    let (reply, err) = tool(&h, "link");

    assert_eq!(err, !dialog::supported(), "{reply}");
    assert_eq!(
        request(&h),
        dialog::supported().then_some(WaRequest::Link),
        "{reply}"
    );
    if !err {
        assert!(reply.starts_with("waiting for the window"), "{reply}");
    }
}

#[test]
fn unlink_with_nothing_linked_says_so_and_asks_for_nothing() {
    let h = home();
    assert_eq!(h.run(&["whatsapp", "unlink"]), "WhatsApp is not linked\n");
    assert_eq!(store(&h).wa_account().unwrap(), None);
    // A row an old link left is none either.
    account(&h, "unlinked");
    assert_eq!(tool(&h, "unlink"), ("WhatsApp is not linked".into(), false));
    assert_eq!(request(&h), None);
}

const UNLINKING: &str = "brain is unlinking WhatsApp. If it has stored your chats, a window on \
your screen then asks whether to delete them: they stay unless you say yes there";

/// The phone unlinked brain, or the person did and kept what brain stored: a later unlink is the
/// way to the window, so long as anything is stored, and not otherwise.
#[test]
fn unlink_of_an_unlinked_account_that_still_stores_chats_asks_the_daemon() {
    let h = home();
    account(&h, "unlinked");
    sql(
        &h,
        "INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
         SELECT 1, vault, X'0A', 'Zebra Person', 0 FROM wa_account",
    );
    let _daemon = writer(&h);

    assert_eq!(tool(&h, "unlink"), (UNLINKING.into(), false));

    assert_eq!(request(&h), Some(WaRequest::Unlink));
}

#[test]
fn unlink_leaves_a_request_for_a_running_daemon() {
    let h = home();
    account(&h, "linked");
    let said = refused(&h, "unlink");
    assert!(said.contains("brain is not running"), "{said}");
    assert_eq!(request(&h), None);

    let _daemon = writer(&h);
    assert_eq!(tool(&h, "unlink"), (UNLINKING.into(), false));
    assert_eq!(request(&h), Some(WaRequest::Unlink));
    assert_eq!(h.run(&["whatsapp", "unlink"]), format!("{UNLINKING}\n"));
    // Asking changes nothing of the account itself: the daemon does.
    let account = store(&h).wa_account().unwrap().unwrap();
    assert_eq!(account.state, WaState::Linked);
}

/// A question still open is called off by an unlink too.
#[test]
fn unlink_calls_off_a_link_that_was_only_asked_for() {
    let h = home();
    account(&h, "unlinked");
    sql(&h, "UPDATE wa_account SET request = 'linking'");
    let _daemon = writer(&h);
    h.run(&["whatsapp", "unlink"]);
    assert_eq!(request(&h), Some(WaRequest::Unlink));
}

#[test]
fn resume_has_nothing_to_resume_yet() {
    let h = home();
    let said = "no chat day is stopped, so there is nothing to resume";
    assert_eq!(h.run(&["whatsapp", "resume"]), format!("{said}\n"));
    assert_eq!(tool(&h, "resume"), (said.into(), false));
}

#[test]
fn status_says_where_the_link_stands() {
    let h = home();
    let none = "WhatsApp: not linked";
    assert_eq!(tool(&h, "status"), (none.into(), false));
    assert_eq!(h.run(&["whatsapp", "status"]), format!("{none}\n"));
    // Nothing of WhatsApp in `brain status` for a person who never asked for it.
    assert!(!h.run(&["status"]).contains("WhatsApp"));
    assert_eq!(h.json(&["status", "--json"])["whatsapp"], json!(null));

    account(&h, "linked");
    let unreviewed = "WhatsApp: linked (number ending 0001); nothing becomes a note until you \
                      choose which chats to keep out: ask to link WhatsApp again to open that \
                      window";
    for (set, line) in [
        ("reviewed = 0", unreviewed),
        ("reviewed = 1", "WhatsApp: linked (number ending 0001)"),
        (
            "state = 'attention', number_tail = NULL",
            "WhatsApp: stopped",
        ),
        (
            "state = 'linking'",
            // True too with no window up, as for a kept session that cannot log in yet.
            "WhatsApp: linking; if a window shows a code, scan it",
        ),
        ("state = 'unlinked'", "WhatsApp: not linked"),
        (
            "request = 'linking'",
            "WhatsApp: waiting for your answer in the window on your screen",
        ),
        ("request = 'unlink'", "WhatsApp: unlinking"),
        (
            "request = 'erase'",
            "WhatsApp: unlinked; waiting for your answer in the window on your screen about \
             deleting what brain stored of your chats",
        ),
        // A linked account asking for its chats is not waiting for a link.
        (
            "request = 'linking', state = 'linked', number_tail = '0001', reviewed = 0",
            unreviewed,
        ),
    ] {
        sql(&h, &format!("UPDATE wa_account SET {set}"));
        assert_eq!(tool(&h, "status"), (line.into(), false), "{set}");
        assert!(
            h.run(&["status"]).lines().any(|l| l == line),
            "{set}: {}",
            h.run(&["status"])
        );
        assert_eq!(h.json(&["status", "--json"])["whatsapp"], json!(line));
    }
}

#[test]
fn status_adds_what_went_wrong_and_how_long_a_ban_lasts() {
    let h = home();
    account(&h, "linked");
    sql(&h, "UPDATE wa_account SET reviewed = 1");
    store(&h).wa_say("brain needs Keychain access").unwrap();
    let until = SystemClock.now() + SignedDuration::from_hours(5);
    sql(&h, &format!("UPDATE wa_account SET ban_until = '{until}'"));
    let (said, _) = tool(&h, "status");
    assert_eq!(
        said,
        format!(
            "WhatsApp: linked (number ending 0001)\nbrain needs Keychain access\n\
             waiting until {until}, as WhatsApp asked"
        )
    );
    // A ban that is over is not mentioned.
    sql(
        &h,
        "UPDATE wa_account SET ban_until = '2000-01-01T00:00:00Z'",
    );
    let (said, _) = tool(&h, "status");
    assert!(!said.contains("waiting until"), "{said}");
}

#[test]
fn status_counts_the_messages_that_could_not_be_read() {
    let h = home();
    account(&h, "linked");
    sql(
        &h,
        "UPDATE wa_account SET reviewed = 1;
         INSERT INTO wa_chats(id, vault, jid_hash, name, is_group)
             SELECT 1, id, X'0A', 'Ana', 0 FROM vaults;
         INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind)
             VALUES (1, X'0A', 'm1', 0, '2026-12-04', 'text');",
    );
    let stands = "WhatsApp: linked (number ending 0001)";
    assert_eq!(tool(&h, "status"), (stands.into(), false));
    for (id, counted) in [
        ("m2", "1 message could not be read"),
        ("m3", "2 messages could not be read"),
    ] {
        sql(
            &h,
            &format!(
                "INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind)
                 VALUES (1, X'0A', '{id}', 0, '2026-12-04', 'unreadable')"
            ),
        );
        assert_eq!(tool(&h, "status"), (format!("{stands}\n{counted}"), false));
    }
}

#[test]
fn due_tells_what_happened_to_the_link_once() {
    for cli in [true, false] {
        let h = home();
        account(&h, "unlinked");
        store(&h).wa_say(LOGGED_OUT).unwrap();
        let due = || match cli {
            true => h.run(&["due"]),
            false => Mcp::start(&h).text("due", json!({})).0,
        };
        let first = due();
        assert!(first.lines().any(|l| l == LOGGED_OUT), "{cli}: {first}");
        let second = due();
        assert!(!second.contains(LOGGED_OUT), "{cli}: {second}");
        // `status` goes on saying it.
        assert!(h.run(&["status"]).contains(LOGGED_OUT));
    }
}

#[test]
fn due_as_json_carries_it_once() {
    let h = home();
    account(&h, "unlinked");
    store(&h).wa_say(LOGGED_OUT).unwrap();
    assert_eq!(h.json(&["due", "--json"])["whatsapp"], json!(LOGGED_OUT));
    assert_eq!(h.json(&["due", "--json"])["whatsapp"], json!(null));
}

#[test]
fn the_tool_takes_only_its_own_actions() {
    let h = home();
    let reply = Mcp::start(&h).call("whatsapp", json!({ "action": "send" }));
    assert!(
        reply["error"].is_object() || reply["result"]["isError"] == true,
        "{reply}"
    );
    let out = h.brain().args(["whatsapp", "send"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}

/// The daemon serves the link: a request too old for a window is the one it can act on with no
/// Keychain, window or connection.
#[test]
fn the_daemon_acts_on_what_a_door_left() {
    let h = home();
    account(&h, "unlinked");
    let old = SystemClock.now() - SignedDuration::from_hours(1);
    sql(
        &h,
        &format!("UPDATE wa_account SET request = 'linking', asked_at = '{old}'"),
    );
    // Were the age ignored, the window would be this program, which says no.
    let daemon = Daemon::start_with(&h, &[("BRAIN_TEST_DIALOG", "false")]);
    until(
        "the old request going",
        || request(&h).is_none(),
        || daemon.stderr(),
    );
    until(
        "it being said",
        || {
            daemon
                .stderr()
                .contains("whatsapp: a request to link was too old")
        },
        || daemon.stderr(),
    );
}
