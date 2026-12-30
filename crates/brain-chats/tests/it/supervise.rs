use crate::{ME, PHONE, numbered, said};
use brain_chats::supervise::{Program, Reader, Run, Start, Unsent};
use brain_chats::{Request, Store};
use brain_platform::clock::Clock;
use brain_whatsapp_wire::proto::{Command, ConnState, Envelope, Event};
use brain_whatsapp_wire::spool::{self, Spool};
use jiff::Timestamp;
use jiff::civil::Date;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct World {
    there: bool,
    started: usize,
    says: VecDeque<(Vec<Envelope>, bool)>,
    told: Vec<Command>,
    unlink_fails: bool,
    start_fails: bool,
    /// What the person asks while the reader is leaving, through a connection of its own.
    asks_meanwhile: Option<(PathBuf, Request)>,
    /// A reader has made its spool and it has not been removed.
    spool: bool,
    /// What the reader's spool holds that brain has not been sent.
    spooled: Vec<Envelope>,
    forgotten: usize,
    /// How far into the run the clock is.
    elapsed: Duration,
    leave_takes: Duration,
    drop_takes: Duration,
    /// Another reader holds the spool.
    held: bool,
}

#[derive(Clone, Default)]
struct Fake(Rc<RefCell<World>>);

impl Start for Fake {
    fn there(&self) -> bool {
        self.0.borrow().there
    }

    fn start(&mut self) -> io::Result<Box<dyn Reader>> {
        let mut w = self.0.borrow_mut();
        w.started += 1;
        if w.start_fails {
            return Err(io::Error::other("no such program"));
        }
        w.spool = true;
        Ok(Box::new(Running(self.clone())))
    }

    fn has_spool(&self) -> io::Result<bool> {
        let w = self.0.borrow();
        Ok(w.spool || !w.spooled.is_empty())
    }

    fn unsent(&mut self, acked: u64) -> io::Result<Unsent> {
        let w = self.0.borrow();
        if w.held {
            return Ok(Unsent::Held);
        }
        if w.spooled.is_empty() {
            return Ok(Unsent::Nothing);
        }
        let events = w.spooled.iter().filter(|e| e.seq > acked).cloned();
        Ok(Unsent::Spool(events.collect(), None))
    }

    fn forget_unsent(&mut self) -> io::Result<()> {
        self.0.borrow_mut().spooled.clear();
        self.0.borrow_mut().spool = false;
        self.0.borrow_mut().forgotten += 1;
        Ok(())
    }
}

struct Running(Fake);

impl Drop for Running {
    fn drop(&mut self) {
        let mut w = self.0.0.borrow_mut();
        let takes = w.drop_takes;
        w.elapsed += takes;
    }
}

impl Reader for Running {
    fn tell(&mut self, command: &Command) {
        self.0.0.borrow_mut().told.push(command.clone());
    }

    fn hear(&mut self, _: Duration) -> (Vec<Envelope>, bool) {
        self.0.0.borrow_mut().says.pop_front().unwrap_or_default()
    }

    fn leave(&mut self) -> bool {
        if let Some((dir, request)) = self.0.0.borrow_mut().asks_meanwhile.take() {
            Store::open(&dir).unwrap().ask(Some(request)).unwrap();
        }
        let mut w = self.0.0.borrow_mut();
        let takes = w.leave_takes;
        w.elapsed += takes;
        !w.unlink_fails
    }
}

struct Settable(Mutex<Timestamp>);

impl Clock for Settable {
    fn now(&self) -> Timestamp {
        *self.0.lock().unwrap()
    }

    fn today(&self) -> Date {
        self.now().to_zoned(jiff::tz::TimeZone::UTC).date()
    }
}

struct Fx {
    dir: tempfile::TempDir,
    clock: Arc<Settable>,
    world: Fake,
    run: Run<Fake>,
    start: Instant,
}

impl Fx {
    fn new() -> Fx {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let world = Fake::default();
        world.0.borrow_mut().there = true;
        let clock = Arc::new(Settable(Mutex::new(
            "2026-01-01T00:00:00Z".parse().unwrap(),
        )));
        let run = Run::new(store.with_clock(clock.clone()), world.clone());
        Fx {
            dir,
            clock,
            world,
            run,
            start: Instant::now(),
        }
    }

    fn pass(&mut self, secs: u64) {
        self.try_pass(secs).unwrap();
    }

    fn try_pass(&mut self, secs: u64) -> anyhow::Result<Duration> {
        self.world.0.borrow_mut().elapsed = Duration::from_secs(secs);
        let (start, world) = (self.start, self.world.clone());
        self.run.pass(&move || start + world.0.borrow().elapsed)
    }

    fn started(&self) -> usize {
        self.world.0.borrow().started
    }

    fn says(&mut self, events: Vec<Event>, ended: bool) {
        let from = self.run.store().link().unwrap().cursor + 1;
        let batch = numbered(from, events);
        self.world.0.borrow_mut().says.push_back((batch, ended));
    }

    fn ask(&mut self, request: Request) {
        self.run.store().ask(Some(request)).unwrap();
    }
}

#[test]
fn the_reader_starts_only_when_linked_or_asked() {
    let mut f = Fx::new();
    f.pass(0);
    assert_eq!(f.started(), 0);
    f.ask(Request::Pair);
    f.pass(1);
    assert_eq!(f.started(), 1);
    assert_eq!(f.world.0.borrow().told, [Command::Hello { acked: 0 }]);
}

#[test]
fn a_reader_that_is_not_installed_is_never_started() {
    let mut f = Fx::new();
    f.world.0.borrow_mut().there = false;
    f.ask(Request::Pair);
    f.pass(0);
    assert_eq!(f.started(), 0);
}

#[test]
fn what_is_heard_is_stored_then_acked_and_a_pair_request_ends() {
    let mut f = Fx::new();
    f.ask(Request::Pair);
    f.says(
        vec![
            Event::Paired { jid: ME.into() },
            Event::State {
                state: ConnState::Connected,
            },
            said(PHONE, "a", "hello"),
        ],
        false,
    );
    f.pass(0);
    assert_eq!(
        f.world.0.borrow().told.last(),
        Some(&Command::Ack { seq: 3 })
    );
    assert_eq!(f.run.store().link().unwrap().request, None);
    assert_eq!(f.run.store().chats().unwrap().len(), 1);
}

#[test]
fn a_reader_that_ends_is_started_again_after_a_growing_wait() {
    let mut f = Fx::new();
    f.ask(Request::Pair);
    f.says(Vec::new(), true);
    f.pass(0);
    f.pass(1);
    assert_eq!(f.started(), 1, "too soon");
    f.says(Vec::new(), true);
    f.pass(2);
    assert_eq!(f.started(), 2);
    f.pass(5);
    assert_eq!(f.started(), 2, "the wait doubled");
    f.pass(6);
    assert_eq!(f.started(), 3);
}

#[test]
fn unlink_tells_the_reader_and_forgets_the_account() {
    let mut f = Fx::new();
    f.says(vec![Event::Paired { jid: ME.into() }], false);
    f.ask(Request::Pair);
    f.pass(0);
    f.ask(Request::Unlink);
    f.pass(1);
    assert_eq!(f.world.0.borrow().told.last(), Some(&Command::Unlink));
    let link = f.run.store().link().unwrap();
    assert!(!link.paired());
    assert_eq!(link.request, None);
    f.pass(2);
    assert_eq!(f.started(), 1);
}

#[test]
fn an_unlink_the_reader_did_not_do_is_asked_again() {
    for ended in [false, true] {
        let mut f = Fx::new();
        f.says(vec![Event::Paired { jid: ME.into() }], false);
        f.ask(Request::Pair);
        f.pass(0);
        f.world.0.borrow_mut().unlink_fails = !ended;
        f.says(Vec::new(), ended);
        f.ask(Request::Unlink);
        f.pass(1);
        let link = f.run.store().link().unwrap();
        assert!(link.paired(), "ended: {ended}");
        assert_eq!(link.request, Some(Request::Unlink));
        f.world.0.borrow_mut().unlink_fails = false;
        f.pass(10);
        assert_eq!(f.started(), 2);
        assert!(!f.run.store().link().unwrap().paired());
    }
}

#[test]
fn a_start_that_fails_is_counted_once() {
    let mut f = Fx::new();
    f.world.0.borrow_mut().start_fails = true;
    f.ask(Request::Pair);
    for (secs, started) in [(0, 1), (2, 2), (6, 3)] {
        assert!(f.try_pass(secs).is_err());
        assert_eq!(f.started(), started);
    }
}

#[test]
fn a_banned_account_is_not_started_until_the_ban_is_over() {
    let mut f = Fx::new();
    f.ask(Request::Pair);
    let ban = ConnState::Banned { for_ms: 60_000 };
    f.says(vec![Event::State { state: ban }], true);
    f.pass(0);
    f.pass(1000);
    assert_eq!(f.started(), 1);
}

#[test]
fn a_skipped_event_starts_the_reader_again() {
    let mut f = Fx::new();
    f.ask(Request::Pair);
    let late = numbered(3, vec![said(PHONE, "a", "late")]);
    f.world.0.borrow_mut().says.push_back((late, false));
    assert!(f.try_pass(0).is_err());
    f.pass(2);
    assert_eq!(f.started(), 2);
}

#[test]
fn an_unlink_does_not_wait_behind_a_reader_that_ended() {
    let mut f = Fx::new();
    f.says(vec![Event::Paired { jid: ME.into() }], true);
    f.ask(Request::Pair);
    f.pass(0);
    f.ask(Request::Unlink);
    f.pass(1);
    assert_eq!(f.started(), 2);
    assert!(!f.run.store().link().unwrap().paired());
}

#[test]
fn an_unlink_with_no_reader_installed_waits_for_one() {
    let mut f = Fx::new();
    f.world.0.borrow_mut().there = false;
    f.ask(Request::Unlink);
    f.pass(0);
    f.world.0.borrow_mut().there = true;
    f.pass(1);
    assert_eq!(f.started(), 1);
}

#[test]
fn a_pair_request_stands_until_the_account_is_known() {
    let mut f = Fx::new();
    f.ask(Request::Pair);
    let state = ConnState::Connected;
    f.says(vec![Event::State { state }], false);
    f.pass(0);
    assert_eq!(f.run.store().link().unwrap().request, Some(Request::Pair));
}

#[test]
fn the_ban_over_the_reader_starts_again() {
    let mut f = Fx::new();
    f.ask(Request::Pair);
    let ban = ConnState::Banned { for_ms: 60_000 };
    f.says(vec![Event::State { state: ban }], true);
    f.pass(0);
    *f.clock.0.lock().unwrap() = "2026-01-01T00:01:01Z".parse().unwrap();
    f.pass(61);
    assert_eq!(f.started(), 2);
}

#[test]
fn a_new_pair_request_does_not_wait_behind_the_last_reader() {
    let mut f = Fx::new();
    f.ask(Request::Pair);
    for secs in [0, 2, 6, 14, 30] {
        f.says(Vec::new(), true);
        f.pass(secs);
    }
    assert_eq!(f.started(), 5);
    f.run.store().ask(None).unwrap();
    f.pass(31);
    f.ask(Request::Pair);
    f.pass(32);
    assert_eq!(f.started(), 6);
}

#[test]
fn a_pair_asked_while_an_unlink_runs_is_kept() {
    let mut f = Fx::new();
    f.says(vec![Event::Paired { jid: ME.into() }], false);
    f.ask(Request::Pair);
    f.pass(0);
    f.ask(Request::Unlink);
    f.world.0.borrow_mut().asks_meanwhile = Some((f.dir.path().into(), Request::Pair));
    f.pass(1);
    let link = f.run.store().link().unwrap();
    assert!(!link.paired());
    assert_eq!(link.request, Some(Request::Pair));
}

#[test]
fn a_missing_reader_is_said_in_the_state() {
    for request in [Request::Pair, Request::Unlink] {
        let mut f = Fx::new();
        f.world.0.borrow_mut().there = false;
        f.ask(request);
        f.pass(0);
        let link = f.run.store().link().unwrap();
        assert_eq!(link.state, "no-reader", "{request:?}");
        assert_eq!(link.request, Some(request), "the ask waits for a reader");
    }
}

#[test]
fn a_linked_account_with_no_reader_says_so() {
    let mut f = Fx::new();
    f.says(vec![Event::Paired { jid: ME.into() }], false);
    f.ask(Request::Pair);
    f.pass(0);
    f.run.store().ask(None).unwrap();
    f.world.0.borrow_mut().there = false;
    f.pass(1);
    assert_eq!(f.run.store().link().unwrap().state, "no-reader");
}

#[test]
fn what_the_spool_still_holds_is_stored_before_the_account_goes() {
    let mut f = Fx::new();
    f.says(
        vec![Event::Paired { jid: ME.into() }, said(PHONE, "a", "words")],
        false,
    );
    f.ask(Request::Pair);
    f.pass(0);
    let more = (0..600).map(|n| said(PHONE, &format!("m{n}"), "late"));
    let delete = crate::revoke(PHONE, "a", PHONE);
    f.world.0.borrow_mut().spooled = numbered(3, more.chain([delete]).collect());
    f.ask(Request::Unlink);
    f.pass(1);
    let chat = f.run.store().chats().unwrap().remove(0);
    assert_eq!(f.run.store().messages(&chat.id).unwrap().len(), 600);
    assert_eq!(f.world.0.borrow().forgotten, 1);
    assert!(!f.run.store().link().unwrap().paired());
}

#[test]
fn a_reader_turned_away_for_good_is_not_started_again_until_asked() {
    let mut f = Fx::new();
    f.ask(Request::Pair);
    let refused = ConnState::Refused {
        reason: "outdated".into(),
    };
    f.says(vec![Event::State { state: refused }], true);
    f.pass(0);
    f.pass(1000);
    assert_eq!(f.started(), 1);
    f.ask(Request::Unlink);
    f.pass(1001);
    assert_eq!(f.started(), 2);
}

#[test]
fn a_failure_is_worth_saying_once() {
    let mut f = Fx::new();
    f.world.0.borrow_mut().start_fails = true;
    f.ask(Request::Pair);
    let mut said = 0;
    for secs in [0, 1, 2, 3, 6] {
        if f.try_pass(secs).is_err() {
            said += usize::from(f.run.worth_saying());
        }
    }
    assert_eq!(said, 1);
}

#[test]
fn a_log_left_marked_is_tried_again_only_now_and_then() {
    let mut f = Fx::new();
    let other = rusqlite::Connection::open(f.dir.path().join(brain_chats::FILE)).unwrap();
    let mark = || other.execute("UPDATE link SET scrub = 1", []).unwrap();
    let marked = || -> bool {
        other
            .query_row("SELECT scrub FROM link", [], |r| r.get(0))
            .unwrap()
    };
    mark();
    f.pass(0);
    assert!(!marked());
    mark();
    f.pass(1);
    assert!(marked(), "too soon");
    f.pass(60);
    assert!(!marked());
}

/// This test program stands in for a reader that did not unlink: it takes no `--data-dir`, so it
/// exits with a failure.
#[test]
fn a_reader_that_exits_with_a_failure_did_not_unlink() {
    let dir = tempfile::tempdir().unwrap();
    let mut program = Program {
        program: std::env::current_exe().unwrap(),
        dir: dir.path().join("whatsapp"),
        stopping: Arc::default(),
    };
    assert!(!program.start().unwrap().leave());
}

#[test]
fn a_scrub_that_does_not_finish_is_tried_ever_later() {
    let mut f = Fx::new();
    let file = f.dir.path().join(brain_chats::FILE);
    let other = rusqlite::Connection::open(&file).unwrap();
    let reader = rusqlite::Connection::open(&file).unwrap();
    let marked = || -> bool {
        other
            .query_row("SELECT scrub FROM link", [], |r| r.get(0))
            .unwrap()
    };
    other.execute("UPDATE link SET scrub = 1", []).unwrap();
    reader.execute_batch("BEGIN").unwrap();
    let _: i64 = reader
        .query_row("SELECT cursor FROM link", [], |r| r.get(0))
        .unwrap();
    f.pass(0);
    f.pass(30);
    reader.execute_batch("COMMIT").unwrap();
    f.pass(60);
    assert!(marked(), "the wait has doubled");
    f.pass(90);
    assert!(!marked());
}

#[test]
fn a_spool_that_cannot_be_stored_keeps_the_unlink_and_its_lines() {
    let mut f = Fx::new();
    f.says(vec![Event::Paired { jid: ME.into() }], false);
    f.ask(Request::Pair);
    f.pass(0);
    let other = rusqlite::Connection::open(f.dir.path().join(brain_chats::FILE)).unwrap();
    let rename = |from: &str, to: &str| {
        let sql = format!("ALTER TABLE {from} RENAME TO {to}");
        other.execute_batch(&sql).unwrap();
    };
    rename("messages", "away");
    f.world.0.borrow_mut().spooled = numbered(2, vec![said(PHONE, "a", "words")]);
    f.ask(Request::Unlink);
    assert!(f.try_pass(1).is_err());
    let link = f.run.store().link().unwrap();
    assert!(link.paired());
    assert_eq!(link.request, Some(Request::Unlink));
    assert_eq!(f.world.0.borrow().spooled.len(), 1);
    rename("away", "messages");
    f.pass(10);
    assert!(!f.run.store().link().unwrap().paired());
    let chat = f.run.store().chats().unwrap().remove(0);
    assert_eq!(f.run.store().messages(&chat.id).unwrap().len(), 1);
}

#[test]
fn an_unlink_refused_before_it_is_told_is_tried_again() {
    let mut f = Fx::new();
    f.says(vec![Event::Paired { jid: ME.into() }], false);
    f.ask(Request::Pair);
    f.pass(0);
    let refused = || Event::State {
        state: ConnState::Refused {
            reason: "outdated".into(),
        },
    };
    f.says(vec![refused()], true);
    f.pass(1);
    f.ask(Request::Unlink);
    f.says(vec![refused()], true);
    f.pass(2);
    assert_eq!(f.started(), 2);
    f.pass(3);
    assert_eq!(f.started(), 2, "the wait still holds");
    f.pass(100);
    assert_eq!(f.started(), 3);
    assert!(!f.run.store().link().unwrap().paired());
}

/// The real spool, as the reader leaves it.
#[test]
fn the_spool_gives_what_brain_has_not_stored_and_a_new_one_numbers_above_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut program = Program {
        program: PathBuf::new(),
        dir: dir.path().to_path_buf(),
        stopping: Arc::default(),
    };
    let file = dir.path().join(spool::FILE);
    assert!(matches!(program.unsent(5).unwrap(), Unsent::Nothing));
    assert!(!file.exists(), "a missing spool is not made");
    let delete = crate::revoke(PHONE, "a", PHONE);
    Spool::open(&file)
        .unwrap()
        .append(&[said(PHONE, "a", "words"), delete.clone()])
        .unwrap();
    let Unsent::Spool(left, lock) = program.unsent(1).unwrap() else {
        panic!("the spool is not held");
    };
    assert_eq!(left, numbered(2, vec![delete]));
    drop(lock);
    program.forget_unsent().unwrap();
    let mut next = Spool::open(&file).unwrap();
    next.hello(603).unwrap();
    let new = next.append(&[said(PHONE, "b", "new")]).unwrap();
    assert_eq!(new[0].seq, 604);
}

/// A linked account whose phone ended the session: three events stored, and a delete left in the
/// spool with no ack.
fn logged_out(dir: &std::path::Path) -> (Run<Program>, PathBuf) {
    let data = dir.join("whatsapp");
    brain_platform::fs::create_dir_private(&data).unwrap();
    let mut store = Store::open(dir).unwrap();
    let logged_out = Event::State {
        state: ConnState::LoggedOut {
            reason: "removed".into(),
        },
    };
    let first = vec![
        Event::Paired { jid: ME.into() },
        said(PHONE, "a", "words"),
        logged_out,
    ];
    store.apply(&numbered(1, first)).unwrap();
    let mut left = Spool::open(&data.join(spool::FILE)).unwrap();
    left.hello(3).unwrap();
    left.append(&[crate::revoke(PHONE, "a", PHONE)]).unwrap();
    let program = Program {
        program: std::env::current_exe().unwrap(),
        dir: data.clone(),
        stopping: Arc::default(),
    };
    (Run::new(store, program), data)
}

fn words_of(run: &mut Run<Program>) -> usize {
    let chat = run.store().chats().unwrap().remove(0);
    run.store().messages(&chat.id).unwrap().len()
}

/// The phone ended the session: the reader left its last events in the spool with no ack. They
/// are stored and the file goes, also by a daemon started since.
#[test]
fn a_spool_left_with_no_account_is_stored_and_removed() {
    let dir = tempfile::tempdir().unwrap();
    let (mut run, data) = logged_out(dir.path());

    run.pass(&Instant::now).unwrap();

    assert!(!data.join(spool::FILE).exists());
    assert_eq!(words_of(&mut run), 0);
}

#[test]
fn a_spool_a_reader_still_holds_is_left_whole() {
    let dir = tempfile::tempdir().unwrap();
    let (mut run, data) = logged_out(dir.path());
    let held = brain_platform::fs::Lock::try_acquire(&data.join(spool::LOCK))
        .unwrap()
        .unwrap();

    run.pass(&Instant::now).unwrap();
    assert!(data.join(spool::FILE).exists());
    assert_eq!(words_of(&mut run), 1);

    drop(held);
    run.pass(&Instant::now).unwrap();
    assert!(!data.join(spool::FILE).exists());
    assert_eq!(words_of(&mut run), 0);
}

/// The next spool numbers from the start, and a new reader may have written to it before it has
/// heard how far brain is.
#[test]
fn a_new_link_after_a_logout_loses_none_of_its_first_events() {
    let dir = tempfile::tempdir().unwrap();
    let (mut run, data) = logged_out(dir.path());
    run.pass(&Instant::now).unwrap();
    run.store().ask(Some(Request::Pair)).unwrap();
    run.pass(&Instant::now).unwrap();

    // More than brain had counted: fewer would be renumbered above it.
    let events: Vec<Event> = (0..6)
        .map(|n| said(PHONE, &format!("n{n}"), "new"))
        .collect();
    let mut next = Spool::open(&data.join(spool::FILE)).unwrap();
    next.append(&events).unwrap();
    let sent = next.hello(run.store().link().unwrap().cursor).unwrap();

    assert_eq!(sent.len(), 6);
}

#[test]
fn a_new_ask_starts_the_growing_wait_over() {
    let mut f = Fx::new();
    f.ask(Request::Pair);
    for secs in [0, 2, 6, 14, 30] {
        f.says(Vec::new(), true);
        f.pass(secs);
    }
    f.run.store().ask(None).unwrap();
    f.pass(31);
    f.ask(Request::Pair);
    f.says(Vec::new(), true);
    f.pass(32);
    f.pass(34);
    assert_eq!(f.started(), 7);
}

#[test]
fn a_missing_reader_leaves_no_link_code_behind() {
    let mut f = Fx::new();
    f.ask(Request::Pair);
    let state = ConnState::Qr {
        code: "made up".into(),
    };
    f.says(vec![Event::State { state }], false);
    f.pass(0);
    assert!(f.run.store().link().unwrap().qr.is_some());
    f.world.0.borrow_mut().there = false;
    f.pass(1);
    let link = f.run.store().link().unwrap();
    assert_eq!((link.qr, link.progress), (None, None));
}

#[test]
fn the_growing_wait_counts_from_when_a_slow_unlink_gave_up() {
    let mut f = Fx::new();
    f.says(vec![Event::Paired { jid: ME.into() }], false);
    f.ask(Request::Pair);
    f.pass(0);
    f.world.0.borrow_mut().unlink_fails = true;
    f.world.0.borrow_mut().leave_takes = Duration::from_secs(30);
    f.ask(Request::Unlink);
    f.pass(1);
    f.pass(32);
    assert_eq!(f.started(), 1, "the wait runs from second 31");
    f.pass(33);
    assert_eq!(f.started(), 2);
}

#[test]
fn the_growing_wait_counts_from_when_a_slow_reader_was_gone() {
    let mut f = Fx::new();
    f.world.0.borrow_mut().drop_takes = Duration::from_secs(20);
    f.ask(Request::Pair);
    f.says(Vec::new(), true);
    f.pass(0);
    f.pass(21);
    assert_eq!(f.started(), 1, "the wait runs from second 20");
    f.pass(22);
    assert_eq!(f.started(), 2);
}

#[test]
fn an_unlink_stays_asked_while_another_reader_holds_the_spool() {
    let mut f = Fx::new();
    f.says(vec![Event::Paired { jid: ME.into() }], false);
    f.ask(Request::Pair);
    f.pass(0);
    f.world.0.borrow_mut().held = true;
    f.ask(Request::Unlink);
    f.pass(1);
    let link = f.run.store().link().unwrap();
    assert!(link.paired());
    assert_eq!(link.request, Some(Request::Unlink));
    f.world.0.borrow_mut().held = false;
    f.pass(100);
    assert!(!f.run.store().link().unwrap().paired());
}

/// "refused" left in the store by an earlier run says nothing about this one.
#[test]
fn a_failed_start_over_an_old_refusal_is_tried_again() {
    let mut f = Fx::new();
    let refused = ConnState::Refused {
        reason: "outdated".into(),
    };
    let old = vec![Event::State { state: refused }];
    f.run.store().apply(&numbered(1, old)).unwrap();
    f.ask(Request::Pair);
    f.world.0.borrow_mut().start_fails = true;
    assert!(f.try_pass(0).is_err());
    f.world.0.borrow_mut().start_fails = false;
    f.pass(2);
    assert_eq!(f.started(), 2);
}

/// A refusal left in the spool is sent again ahead of what came after it.
#[test]
fn a_refusal_that_a_later_state_overtook_does_not_stop_the_reader() {
    let mut f = Fx::new();
    f.ask(Request::Pair);
    let refused = ConnState::Refused {
        reason: "outdated".into(),
    };
    let connected = ConnState::Connected;
    f.says(
        vec![
            Event::State { state: refused },
            Event::State { state: connected },
        ],
        true,
    );
    f.pass(0);
    f.pass(2);
    assert_eq!(f.started(), 2);
}

#[test]
fn a_pass_with_nothing_to_drain_takes_no_write_lock() {
    let dir = tempfile::tempdir().unwrap();
    let program = Program {
        program: std::env::current_exe().unwrap(),
        dir: dir.path().join("whatsapp"),
        stopping: Arc::default(),
    };
    let mut run = Run::new(Store::open(dir.path()).unwrap(), program);
    let other = rusqlite::Connection::open(dir.path().join(brain_chats::FILE)).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();

    run.pass(&Instant::now).unwrap();
}

/// A crash between the removal of the spool and the count going back, with a link asked at once.
#[test]
fn a_new_link_is_not_told_a_count_left_over_with_no_spool() {
    let mut f = Fx::new();
    let state = ConnState::Offline;
    let old = vec![Event::State { state }];
    f.run.store().apply(&numbered(1, old)).unwrap();
    f.ask(Request::Pair);
    f.pass(0);
    assert_eq!(f.world.0.borrow().told, [Command::Hello { acked: 0 }]);
}

/// A spool that was drained took its numbering with it, whether or not the account stayed.
#[test]
fn a_linked_reader_with_no_spool_is_told_to_count_from_nothing() {
    let mut f = Fx::new();
    let paired = vec![Event::Paired { jid: ME.into() }];
    f.run.store().apply(&numbered(1, paired)).unwrap();
    let first = numbered(1, vec![said(PHONE, "a", "first")]);
    f.world.0.borrow_mut().says.push_back((first, false));
    f.pass(0);
    assert_eq!(
        f.world.0.borrow().told,
        [Command::Hello { acked: 0 }, Command::Ack { seq: 1 }]
    );
    assert_eq!(f.run.store().chats().unwrap().len(), 1);
}

fn refused() -> Event {
    Event::State {
        state: ConnState::Refused {
            reason: "outdated".into(),
        },
    }
}

#[test]
fn a_refusal_only_the_spool_heard_stops_the_reader() {
    let mut f = Fx::new();
    f.ask(Request::Pair);
    f.says(Vec::new(), true);
    f.pass(0);
    f.world.0.borrow_mut().spooled = numbered(1, vec![refused()]);
    f.pass(1000);
    assert_eq!(f.started(), 1);
}

#[test]
fn an_old_refusal_in_the_spool_does_not_block_a_new_ask() {
    let mut f = Fx::new();
    f.world.0.borrow_mut().spooled = numbered(1, vec![refused()]);
    f.ask(Request::Pair);
    f.pass(0);
    assert_eq!(f.started(), 1);
}

#[test]
fn a_batch_that_fails_each_time_is_worth_saying_once() {
    let mut f = Fx::new();
    f.ask(Request::Pair);
    let other = rusqlite::Connection::open(f.dir.path().join(brain_chats::FILE)).unwrap();
    other
        .execute_batch("ALTER TABLE messages RENAME TO away")
        .unwrap();
    let mut said = 0;
    for secs in [0, 2, 6] {
        f.says(vec![crate::said(PHONE, "a", "words")], false);
        assert!(f.try_pass(secs).is_err());
        said += usize::from(f.run.worth_saying());
    }
    assert_eq!(said, 1);
}

#[test]
fn a_cancel_is_heard_even_when_the_drain_fails() {
    let mut f = Fx::new();
    f.ask(Request::Pair);
    f.says(vec![refused()], true);
    f.pass(0);
    let other = rusqlite::Connection::open(f.dir.path().join(brain_chats::FILE)).unwrap();
    let rename = |from: &str, to: &str| {
        let sql = format!("ALTER TABLE {from} RENAME TO {to}");
        other.execute_batch(&sql).unwrap();
    };
    rename("messages", "away");
    f.world.0.borrow_mut().spooled = numbered(2, vec![said(PHONE, "a", "words")]);
    f.run.store().ask(None).unwrap();
    assert!(f.try_pass(1).is_err());
    rename("away", "messages");
    f.ask(Request::Pair);
    f.pass(2);
    assert_eq!(f.started(), 2);
}

#[test]
fn a_batch_past_a_gap_is_worth_saying_once() {
    let mut f = Fx::new();
    f.ask(Request::Pair);
    let mut times = 0;
    for secs in [0, 2, 6] {
        let late = numbered(3, vec![said(PHONE, "a", "late")]);
        f.world.0.borrow_mut().says.push_back((late, false));
        assert!(f.try_pass(secs).is_err());
        times += usize::from(f.run.worth_saying());
    }
    assert_eq!(times, 1);
}

#[test]
fn an_ask_made_while_the_spool_is_held_is_still_new_once_it_is_free() {
    let mut f = Fx::new();
    f.ask(Request::Pair);
    f.says(vec![refused()], true);
    f.pass(0);
    f.world.0.borrow_mut().held = true;
    f.run.store().ask(None).unwrap();
    f.pass(1);
    f.ask(Request::Pair);
    f.pass(2);
    f.world.0.borrow_mut().held = false;
    f.pass(3);
    assert_eq!(f.started(), 2);
}

/// A kill in the middle of a rewrite of the spool leaves a copy of its words beside it.
#[test]
fn a_copy_a_killed_rewrite_left_goes_with_the_spool() {
    let dir = tempfile::tempdir().unwrap();
    let (mut run, data) = logged_out(dir.path());
    let copy = data.join(".brain-killed");
    brain_platform::fs::write_atomic(
        &data,
        std::path::Path::new(".brain-killed"),
        b"words",
        brain_platform::fs::Privacy::Private,
    )
    .unwrap();
    let held = brain_platform::fs::Lock::try_acquire(&data.join(spool::LOCK))
        .unwrap()
        .unwrap();

    run.pass(&Instant::now).unwrap();
    assert!(copy.exists(), "a reader may be writing it");

    drop(held);
    run.pass(&Instant::now).unwrap();
    assert!(!copy.exists());
}
