//! The sync threads, with no network and no timer: a test moves their time and counts their waits.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use brain_sync::pass::{Unsent, Work};
use brain_sync::testing::{FakePushes, InjectedWaiter};
use brain_sync::threads::{BACKOFF, Link, MOST_BACKOFF, Passes, RETRY, SETTLE, Threads, Waiters};
use brain_sync::{Offline, Pushes, Waiter};
use brain_wire::{Head, Id, Prove, ServerMsg};
use ed25519_dalek::SigningKey;

const HUNG: Duration = Duration::from_secs(10);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Hands each pass to the test and waits for its verdict.
struct Scripted {
    ran: Sender<Work>,
    verdict: Mutex<Receiver<Option<Result<(), Unsent>>>>,
}

impl Passes for Scripted {
    fn run(&self, work: &Work, _stop: &AtomicBool) -> Result<(), Unsent> {
        let _ = self.ran.send(work.clone());
        let verdict = self.verdict.lock().unwrap().recv();
        // A closed channel is the test ending; `None` is its asking for a panic.
        verdict
            .unwrap_or(Some(Ok(())))
            .expect("the pass panics, as the test asked")
    }
}

/// Gives out the sockets it was handed, in order, then refuses.
#[derive(Default)]
struct Sockets {
    ready: Mutex<Vec<Arc<FakePushes>>>,
    asked: AtomicUsize,
    unsteady: AtomicBool,
    /// When set, `connect` says it has begun and waits here before it answers.
    gate: Mutex<Option<(Sender<()>, Receiver<()>)>>,
}

impl Link for Sockets {
    fn connect(&self) -> Result<Arc<dyn Pushes>, Offline> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        if let Some((begun, release)) = self.gate.lock().unwrap().take() {
            begun.send(()).unwrap();
            release.recv().unwrap();
        }
        let mut ready = self.ready.lock().unwrap();
        if ready.is_empty() {
            return Err(Offline);
        }
        Ok(ready.remove(0))
    }

    fn prove(&self, challenge: [u8; 32]) -> Prove {
        Prove::sign(&SigningKey::from_bytes(&[7; 32]), challenge)
    }

    fn steady(&self) -> bool {
        !self.unsteady.load(Ordering::SeqCst)
    }
}

struct Run {
    threads: Threads,
    ran: Receiver<Work>,
    verdict: Sender<Option<Result<(), Unsent>>>,
    work: Arc<InjectedWaiter>,
    settle: Arc<InjectedWaiter>,
    backoff: Arc<InjectedWaiter>,
    link: Arc<Sockets>,
    /// How many waits the pass thread had begun when the last pass was answered.
    answered: Cell<usize>,
}

fn start(sockets: &[&Arc<FakePushes>]) -> Run {
    let link = Arc::new(Sockets::default());
    link.ready
        .lock()
        .unwrap()
        .extend(sockets.iter().map(|s| Arc::clone(s)));
    start_with(link)
}

fn start_with(link: Arc<Sockets>) -> Run {
    let (ran, got) = mpsc::channel();
    let (verdict, verdicts) = mpsc::channel();
    let work = Arc::new(InjectedWaiter::default());
    let settle = Arc::new(InjectedWaiter::default());
    let backoff = Arc::new(InjectedWaiter::default());
    let threads = Threads::start(
        Arc::new(Scripted {
            ran,
            verdict: Mutex::new(verdicts),
        }),
        Arc::clone(&link) as Arc<dyn Link>,
        Waiters {
            work: Arc::clone(&work) as Arc<dyn Waiter>,
            settle: Arc::clone(&settle) as Arc<dyn Waiter>,
            backoff: Arc::clone(&backoff) as Arc<dyn Waiter>,
        },
    )
    .unwrap();
    Run {
        threads,
        ran: got,
        verdict,
        work,
        settle,
        backoff,
        link,
        answered: Cell::new(0),
    }
}

impl Run {
    /// Answers any pass still waiting, then ends the threads.
    fn stop(self) {
        drop(self.verdict);
        self.threads.stop();
    }

    /// The next pass, with no time moved.
    fn next(&self) -> Work {
        self.ran.recv_timeout(HUNG).expect("a pass")
    }

    /// The next pass, moving time past any settling until it starts.
    fn settled(&self) -> Work {
        let started = Instant::now();
        loop {
            assert!(started.elapsed() < HUNG, "no pass ran");
            match self.ran.recv_timeout(Duration::from_millis(5)) {
                Ok(work) => return work,
                Err(_) => self.settle.advance(SETTLE),
            }
        }
    }

    fn answer(&self, verdict: Option<Result<(), Unsent>>) {
        self.answered.set(self.work.waits.lock().unwrap().len());
        self.verdict.send(verdict).unwrap();
    }

    fn pass(&self, verdict: Result<(), Unsent>) -> Work {
        let work = self.settled();
        self.answer(Some(verdict));
        work
    }

    /// The timeout of the wait the pass thread began after the last answer.
    fn resting(&self) -> Option<Duration> {
        self.work.await_wait(self.answered.get() + 1)
    }
}

/// Waits for the thread reading `socket` to be blocked on it.
fn reading(socket: &FakePushes) {
    let started = Instant::now();
    while socket.blocked.load(Ordering::SeqCst) == 0 {
        assert!(started.elapsed() < HUNG, "nothing reads the socket");
        thread::yield_now();
    }
}

fn full() -> Work {
    Work {
        full: true,
        ..Work::default()
    }
}

fn moved(log: u8, seq: u64) -> (Id, Head) {
    let head = Head {
        seq,
        hash: [log; 32],
    };
    (Id([log; 16]), head)
}

fn open_socket() -> Arc<FakePushes> {
    Arc::new(FakePushes::default())
}

#[test]
fn an_idle_sync_makes_no_request_and_no_timer_wakeup() {
    let socket = open_socket();
    let run = start(&[&socket]);
    assert_eq!(run.pass(Ok(())), full());
    assert_eq!(run.resting(), None);
    reading(&socket);
    let counted = || {
        [&run.work, &run.settle, &run.backoff].map(|waiter| {
            let wakes = *waiter.wakes.lock().unwrap();
            (waiter.waits.lock().unwrap().len(), wakes)
        })
    };
    let before = counted();
    run.work.advance(DAY);
    run.settle.advance(DAY);
    run.backoff.advance(DAY);
    assert!(run.ran.recv_timeout(Duration::from_millis(50)).is_err());
    assert_eq!(counted(), before);
    assert!(run.backoff.waits.lock().unwrap().is_empty());
    run.stop();
}

#[test]
fn a_save_settles_before_it_is_read() {
    let run = start(&[&open_socket()]);
    run.pass(Ok(()));
    let settles = run.settle.waits.lock().unwrap().len();
    run.threads.saved();
    assert_eq!(run.settle.await_wait(settles + 1), Some(SETTLE));
    // Another save while the first settles starts it again.
    run.threads.saved();
    run.settle.advance(SETTLE);
    assert_eq!(run.settle.await_wait(settles + 2), Some(SETTLE));
    assert!(run.ran.try_recv().is_err());
    run.settle.advance(SETTLE);
    assert!(run.next().saved);
    run.answer(Some(Ok(())));
    run.stop();
}

#[test]
fn saves_that_never_pause_are_read_after_the_sixth_settle() {
    let run = start(&[&open_socket()]);
    run.pass(Ok(()));
    let settles = run.settle.waits.lock().unwrap().len();
    run.threads.saved();
    for n in 1..=6 {
        run.settle.await_wait(settles + n);
        run.threads.saved();
        run.settle.advance(SETTLE);
    }
    assert!(run.next().saved);
    run.answer(Some(Ok(())));
    run.stop();
}

#[test]
fn a_save_is_not_held_by_a_slow_pass() {
    let run = start(&[&open_socket()]);
    run.settled();
    // The first pass has no answer yet.
    let returned = thread::scope(|scope| {
        let (done, got) = mpsc::channel();
        let threads = &run.threads;
        scope.spawn(move || {
            threads.saved();
            done.send(()).unwrap();
        });
        let returned = got.recv_timeout(HUNG);
        run.answer(Some(Ok(())));
        returned
    });
    returned.expect("a save that returns");
    assert!(run.pass(Ok(())).saved);
    run.stop();
}

#[test]
fn each_failure_arms_one_retry_and_the_work_is_kept() {
    let run = start(&[&open_socket()]);
    run.pass(Err(Unsent));
    assert_eq!(run.resting(), Some(RETRY));
    run.work.advance(RETRY);
    assert_eq!(run.pass(Err(Unsent)), full());
    assert_eq!(run.resting(), None);
    // A new save that fails too is retried as well.
    run.threads.saved();
    let sent = run.pass(Err(Unsent));
    assert!(sent.full && sent.saved);
    assert_eq!(run.resting(), Some(RETRY));
    run.work.advance(RETRY);
    run.pass(Ok(()));
    assert_eq!(run.resting(), None);
    run.stop();
}

#[test]
fn a_pass_that_panics_is_retried() {
    let run = start(&[&open_socket()]);
    run.settled();
    run.answer(None);
    assert_eq!(run.resting(), Some(RETRY));
    run.work.advance(RETRY);
    assert_eq!(run.pass(Ok(())), full());
    run.stop();
}

#[test]
fn a_pushed_head_is_pulled_at_once() {
    let socket = open_socket();
    let run = start(&[&socket]);
    run.pass(Ok(()));
    let (log, head) = moved(2, 9);
    socket.push(Ok(ServerMsg::Head(log, head)));
    // No time is moved.
    let work = run.next();
    run.answer(Some(Ok(())));
    assert_eq!(work.moved.into_iter().collect::<Vec<_>>(), [(log, head)]);
    run.stop();
}

#[test]
fn a_relay_that_names_more_logs_than_a_pass_takes_gets_a_full_one() {
    let socket = open_socket();
    let run = start(&[&socket]);
    run.pass(Ok(()));
    let heads = (0..2000_u128)
        .map(|n| (Id(n.to_be_bytes()), Head::default()))
        .collect();
    socket.push(Ok(ServerMsg::Heads(heads)));
    let work = run.settled();
    run.answer(Some(Ok(())));
    assert_eq!(work.moved.len(), 1024);
    assert!(work.full);
    run.stop();
}

/// Has the relay challenge `socket` and take the proof, and answers the pull of the heads.
fn prove(run: &Run, socket: &FakePushes, challenge: [u8; 32]) {
    socket.push(Ok(ServerMsg::Challenge(challenge)));
    socket.push(Ok(ServerMsg::Heads(vec![moved(1, 4)])));
    while run.pass(Ok(())).moved.is_empty() {}
    let proved = socket.proved.lock().unwrap();
    assert_eq!(proved.len(), 1);
    proved[0].verify(challenge).unwrap();
}

#[test]
fn a_dropped_socket_reconnects_proves_again_and_catches_up() {
    let [first, second, third] = [open_socket(), open_socket(), open_socket()];
    let run = start(&[&first, &second, &third]);
    run.pass(Ok(()));
    prove(&run, &first, [3; 32]);
    first.push(Err(Offline));
    assert_eq!(run.backoff.await_wait(1), Some(BACKOFF));
    run.backoff.advance(BACKOFF);
    assert_eq!(run.pass(Ok(())), full());
    prove(&run, &second, [4; 32]);
    // A socket that stayed up starts the backoff over.
    second.push(Err(Offline));
    assert_eq!(run.backoff.await_wait(2), Some(BACKOFF));
    run.backoff.advance(BACKOFF);
    run.pass(Ok(()));
    // One dropped at once does not.
    run.link.unsteady.store(true, Ordering::SeqCst);
    prove(&run, &third, [5; 32]);
    third.push(Err(Offline));
    assert_eq!(run.backoff.await_wait(3), Some(BACKOFF * 2));
    run.stop();
}

#[test]
fn a_refused_proof_pulls_the_team_log() {
    let socket = open_socket();
    socket.push(Ok(ServerMsg::Challenge([3; 32])));
    socket.push(Err(Offline));
    let run = start(&[&socket]);
    while !run.pass(Ok(())).team {}
    run.stop();
}

#[test]
fn a_failed_connect_pulls_the_team_log_and_the_backoff_stops_growing() {
    let run = start(&[]);
    let mut delay = BACKOFF;
    for n in 1..=12 {
        assert_eq!(run.backoff.await_wait(n), Some(delay));
        run.backoff.advance(delay);
        delay = (delay * 2).min(MOST_BACKOFF);
    }
    assert_eq!(delay, MOST_BACKOFF);
    while !run.pass(Ok(())).team {}
    assert!(run.link.asked.load(Ordering::SeqCst) >= 12);
    run.stop();
}

#[test]
fn a_stop_closes_a_socket_still_being_opened() {
    let socket = open_socket();
    let link = Arc::new(Sockets::default());
    link.ready.lock().unwrap().push(Arc::clone(&socket));
    let (begun, connecting) = mpsc::channel();
    let (release, held) = mpsc::channel();
    *link.gate.lock().unwrap() = Some((begun, held));
    let run = start_with(link);
    connecting.recv_timeout(HUNG).unwrap();
    // It returns though the connect has not.
    run.stop();
    release.send(()).unwrap();
    let started = Instant::now();
    while !socket.is_closed() {
        assert!(started.elapsed() < HUNG, "the socket was left open");
        thread::yield_now();
    }
}

#[test]
fn a_stop_closes_the_open_socket() {
    let socket = open_socket();
    let run = start(&[&socket]);
    run.pass(Ok(()));
    reading(&socket);
    run.stop();
    assert!(socket.is_closed());
}

#[test]
fn a_stop_while_a_save_settles_runs_no_pass() {
    let run = start(&[&open_socket()]);
    run.pass(Ok(()));
    let settles = run.settle.waits.lock().unwrap().len();
    run.threads.saved();
    run.settle.await_wait(settles + 1);
    // Answers any pass that runs all the same, so that the stop returns.
    drop(run.verdict);
    run.threads.stop();
    assert!(run.ran.try_recv().is_err(), "a pass ran");
}

/// A pass still at work for a moment after it is told to end, as one with a request out is.
struct Busy {
    begun: Sender<()>,
    ended: AtomicBool,
}

impl Passes for Busy {
    fn run(&self, _work: &Work, stop: &AtomicBool) -> Result<(), Unsent> {
        let _ = self.begun.send(());
        let started = Instant::now();
        while !stop.load(Ordering::SeqCst) {
            assert!(started.elapsed() < HUNG, "never told to end");
            thread::yield_now();
        }
        // What `stop` is to wait for. No channel can stand for it: the test is inside `stop`.
        thread::sleep(Duration::from_millis(200));
        self.ended.store(true, Ordering::SeqCst);
        Err(Unsent)
    }
}

#[test]
fn no_pass_runs_once_stop_returns() {
    let (begun, running) = mpsc::channel();
    let passes = Arc::new(Busy {
        begun,
        ended: AtomicBool::new(false),
    });
    let settle = Arc::new(InjectedWaiter::default());
    let waiters = Waiters {
        settle: Arc::clone(&settle) as Arc<dyn Waiter>,
        ..Waiters::default()
    };
    let link = Arc::new(Sockets::default());
    let threads = Threads::start(Arc::clone(&passes) as Arc<dyn Passes>, link, waiters).unwrap();
    // The first pass reads, so it lets its files settle.
    let started = Instant::now();
    while running.recv_timeout(Duration::from_millis(5)).is_err() {
        assert!(started.elapsed() < HUNG, "no pass ran");
        settle.advance(SETTLE);
    }
    threads.stop();
    assert!(passes.ended.load(Ordering::SeqCst));
}
