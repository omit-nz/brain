//! The sync threads, with no network and no timer: a test moves their time and counts their waits.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use brain_sync::testing::{FakePushes, InjectedWaiter};
use brain_sync::threads::{
    BACKOFF, Link, MOST_BACKOFF, Passes, RETRY, SETTLE, Threads, Unsent, Work,
};
use brain_sync::{Offline, Pushes, Timer, Waiter, Woken};
use brain_wire::{Head, Id, Prove, ServerMsg};
use ed25519_dalek::SigningKey;

const HUNG: Duration = Duration::from_secs(10);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Hands each pass to the test and waits for its verdict.
struct Scripted {
    ran: Sender<Work>,
    verdict: Mutex<Receiver<Result<(), Unsent>>>,
}

impl Passes for Scripted {
    fn run(&self, work: &Work) -> Result<(), Unsent> {
        let _ = self.ran.send(work.clone());
        self.verdict.lock().unwrap().recv().unwrap_or(Ok(()))
    }
}

/// Gives out the sockets it was handed, in order, then refuses.
#[derive(Default)]
struct Sockets {
    ready: Mutex<Vec<Arc<FakePushes>>>,
    asked: AtomicUsize,
}

impl Link for Sockets {
    fn connect(&self) -> Result<Arc<dyn Pushes>, Offline> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let mut ready = self.ready.lock().unwrap();
        if ready.is_empty() {
            return Err(Offline);
        }
        Ok(ready.remove(0))
    }

    fn prove(&self, challenge: [u8; 32]) -> Prove {
        Prove::sign(&SigningKey::from_bytes(&[7; 32]), challenge)
    }
}

struct Run {
    threads: Threads,
    ran: Receiver<Work>,
    verdict: Sender<Result<(), Unsent>>,
    work: Arc<InjectedWaiter>,
    backoff: Arc<InjectedWaiter>,
    link: Arc<Sockets>,
}

fn start(sockets: &[&Arc<FakePushes>]) -> Run {
    let (ran, got) = mpsc::channel();
    let (verdict, verdicts) = mpsc::channel();
    let link = Arc::new(Sockets::default());
    link.ready
        .lock()
        .unwrap()
        .extend(sockets.iter().map(|s| Arc::clone(s)));
    let work = Arc::new(InjectedWaiter::default());
    let backoff = Arc::new(InjectedWaiter::default());
    let threads = Threads::start(
        Arc::new(Scripted {
            ran,
            verdict: Mutex::new(verdicts),
        }),
        Arc::clone(&link) as Arc<dyn Link>,
        Arc::clone(&work) as Arc<dyn Waiter>,
        Arc::clone(&backoff) as Arc<dyn Waiter>,
    )
    .unwrap();
    Run {
        threads,
        ran: got,
        verdict,
        work,
        backoff,
        link,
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
    fn pass(&self, answer: Result<(), Unsent>) -> Work {
        let started = Instant::now();
        let work = loop {
            assert!(started.elapsed() < HUNG, "no pass ran");
            match self.ran.recv_timeout(Duration::from_millis(5)) {
                Ok(work) => break work,
                Err(_) => {
                    if self.work.waits.lock().unwrap().last() == Some(&Some(SETTLE)) {
                        self.work.advance(SETTLE);
                    }
                }
            }
        };
        self.verdict.send(answer).unwrap();
        work
    }

    /// The timeout of the wait the pass thread is in once it has nothing left to do.
    fn resting(&self) -> Option<Duration> {
        loop {
            let began = self.work.waits.lock().unwrap().len();
            thread::sleep(Duration::from_millis(20));
            let waits = self.work.waits.lock().unwrap();
            if waits.len() == began && waits.last() != Some(&Some(SETTLE)) {
                return *waits.last().unwrap();
            }
        }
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
    let run = start(&[&open_socket()]);
    assert_eq!(run.pass(Ok(())), full());
    assert_eq!(run.resting(), None);
    let waits = run.work.waits.lock().unwrap().len();
    run.work.advance(DAY);
    run.backoff.advance(DAY);
    assert_eq!(run.resting(), None);
    assert_eq!(run.work.waits.lock().unwrap().len(), waits);
    assert!(run.ran.try_recv().is_err());
    assert!(run.backoff.waits.lock().unwrap().is_empty());
    run.stop();
}

#[test]
fn a_save_settles_before_it_is_read() {
    let run = start(&[&open_socket()]);
    run.pass(Ok(()));
    run.resting();
    let waits = run.work.waits.lock().unwrap().len();
    run.threads.saved();
    assert_eq!(run.work.await_wait(waits + 1), Some(SETTLE));
    assert!(run.ran.try_recv().is_err());
    assert!(run.pass(Ok(())).saved);
    run.stop();
}

#[test]
fn a_save_is_not_held_by_a_slow_pass() {
    let run = start(&[&open_socket()]);
    run.work.await_wait(2);
    run.work.advance(SETTLE);
    run.next();
    // The first pass has no verdict yet.
    run.threads.saved();
    run.verdict.send(Ok(())).unwrap();
    assert!(run.pass(Ok(())).saved);
    run.stop();
}

#[test]
fn a_failed_pass_arms_one_retry_and_keeps_its_work() {
    let run = start(&[&open_socket()]);
    run.pass(Err(Unsent));
    assert_eq!(run.resting(), Some(RETRY));
    run.work.advance(RETRY);
    assert_eq!(run.pass(Err(Unsent)), full());
    assert_eq!(run.resting(), None);
    run.threads.saved();
    let sent = run.pass(Ok(()));
    assert!(sent.full && sent.saved);
    assert_eq!(run.resting(), None);
    // A failure after a good pass arms its retry again.
    run.threads.saved();
    run.pass(Err(Unsent));
    assert_eq!(run.resting(), Some(RETRY));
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
    run.verdict.send(Ok(())).unwrap();
    assert_eq!(work.moved.into_iter().collect::<Vec<_>>(), [(log, head)]);
    run.stop();
}

#[test]
fn the_challenge_is_answered_and_the_heads_are_pulled() {
    let socket = open_socket();
    socket.push(Ok(ServerMsg::Challenge([3; 32])));
    let run = start(&[&socket]);
    run.pass(Ok(()));
    socket.push(Ok(ServerMsg::Heads(vec![moved(1, 4)])));
    assert_eq!(run.next().moved.len(), 1);
    run.verdict.send(Ok(())).unwrap();
    let proved = socket.proved.lock().unwrap();
    assert_eq!(proved.len(), 1);
    proved[0].verify([3; 32]).unwrap();
    drop(proved);
    run.stop();
}

#[test]
fn a_dropped_socket_reconnects_and_catches_up() {
    let first = open_socket();
    let second = open_socket();
    let run = start(&[&first, &second]);
    run.pass(Ok(()));
    first.push(Err(Offline));
    assert_eq!(run.backoff.await_wait(1), Some(BACKOFF));
    run.backoff.advance(BACKOFF);
    assert_eq!(run.pass(Ok(())), full());
    run.stop();
    assert!(second.is_closed());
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
    let mut team = false;
    while !team {
        team = run.pass(Ok(())).team;
    }
    assert!(run.link.asked.load(Ordering::SeqCst) >= 12);
    run.stop();
}

#[test]
fn the_timer_keeps_a_wake_for_the_next_wait() {
    let timer = Timer::default();
    timer.wake();
    assert_eq!(timer.wait(None), Woken::Signalled);
    assert_eq!(timer.wait(Some(Duration::ZERO)), Woken::TimedOut);
}
