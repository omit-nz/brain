use crate::{ME, PHONE, numbered, said};
use brain_chats::supervise::{Reader, Run, Start};
use brain_chats::{Request, Store};
use brain_platform::clock::Clock;
use brain_whatsapp_wire::proto::{Command, ConnState, Envelope, Event};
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
        Ok(Box::new(self.clone()))
    }
}

impl Reader for Fake {
    fn tell(&mut self, command: &Command) {
        self.0.borrow_mut().told.push(command.clone());
    }

    fn hear(&mut self, _: Duration) -> (Vec<Envelope>, bool) {
        self.0.borrow_mut().says.pop_front().unwrap_or_default()
    }

    fn leave(&mut self) -> bool {
        if let Some((dir, request)) = self.0.borrow_mut().asks_meanwhile.take() {
            Store::open(&dir).unwrap().ask(Some(request)).unwrap();
        }
        !self.0.borrow().unlink_fails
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
        self.run
            .pass(self.start + Duration::from_secs(secs))
            .unwrap();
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
        assert!(f.run.pass(f.start + Duration::from_secs(secs)).is_err());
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
    assert!(f.run.pass(f.start).is_err());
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
fn an_unlink_with_no_reader_installed_is_not_asked_for_ever() {
    let mut f = Fx::new();
    f.world.0.borrow_mut().there = false;
    f.ask(Request::Unlink);
    f.pass(0);
    assert_eq!(f.run.store().link().unwrap().request, None);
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
        let kept = (request == Request::Pair).then_some(request);
        assert_eq!(link.request, kept);
    }
}
