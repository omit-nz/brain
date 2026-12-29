//! A bound on a call that may never return, as one to a Secret Service that waits on a window
//! nobody answers.

use std::io;
use std::sync::mpsc;
use std::sync::{Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

/// The threads of the calls that were not answered in time. While one runs, no other call is
/// started: each would add one more waiter, and perhaps one more window.
pub(super) type Overdue = Mutex<Vec<JoinHandle<()>>>;

/// What `call` answers within `limit`, run on a thread of its own, or an error. A call given up on
/// goes on by itself and may still take effect.
pub(super) fn within<T: Send + 'static>(
    overdue: &Overdue,
    limit: Duration,
    call: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let held = || overdue.lock().unwrap_or_else(PoisonError::into_inner);
    let unanswered = || {
        io::Error::new(
            io::ErrorKind::TimedOut,
            "the secret store has not answered: a window may be waiting",
        )
    };
    {
        let mut waiting = held();
        waiting.retain(|thread| !thread.is_finished());
        if !waiting.is_empty() {
            return Err(unanswered());
        }
    }
    let (answer, answered) = mpsc::sync_channel(1);
    // Nothing receives the answer of a call given up on.
    let thread = std::thread::spawn(move || drop(answer.send(call())));
    match answered.recv_timeout(limit) {
        Ok(answer) => answer,
        Err(mpsc::RecvTimeoutError::Timeout) => {
            held().push(thread);
            Err(unanswered())
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            Err(io::Error::other("the call to the secret store stopped"))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::mpsc::{self, Sender};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::{Overdue, within};

    const LIMIT: Duration = Duration::from_millis(50);

    #[test]
    fn an_answer_in_time_is_passed_on() {
        let overdue = Overdue::default();
        let answer = within(&overdue, Duration::from_secs(10), || Ok(7));
        assert_eq!(answer.unwrap(), 7);
        let refused = within(&overdue, Duration::from_secs(10), || {
            Err::<(), _>(io::Error::other("locked"))
        });
        assert_eq!(refused.unwrap_err().to_string(), "locked");
    }

    #[test]
    fn a_call_that_stops_with_no_answer_is_an_error() {
        let stopped = within(&Overdue::default(), Duration::from_secs(10), || {
            // Unwinds as a panic does, and prints nothing.
            std::panic::resume_unwind(Box::new(()))
        });
        let stopped: io::Result<()> = stopped;
        assert_eq!(stopped.unwrap_err().kind(), io::ErrorKind::Other);
    }

    #[test]
    fn a_call_that_never_answers_is_given_up_on_and_no_other_is_started_behind_it() {
        let overdue = Overdue::default();
        let (release, held) = mpsc::channel::<()>();
        let (done, finished) = mpsc::channel::<()>();
        let begun = Instant::now();
        let first = within(&overdue, LIMIT, move || {
            let _ = held.recv_timeout(Duration::from_secs(20));
            let _ = done.send(());
            Ok(())
        });
        assert_eq!(first.unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert!(begun.elapsed() < Duration::from_secs(10));

        let (ran, second_ran) = mpsc::channel::<()>();
        let second = within(&overdue, Duration::from_secs(10), move || {
            let _ = ran.send(());
            Ok(())
        });
        assert_eq!(second.unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert!(second_ran.recv().is_err(), "a second call was started");

        release.send(()).unwrap();
        finished.recv().unwrap();
        while within(&overdue, LIMIT, || Ok(())).is_err() {
            assert!(begun.elapsed() < Duration::from_secs(30), "still refused");
            std::thread::yield_now();
        }
    }

    /// A call that answers once it is let go, given up on after `limit`. It says `started` once it
    /// runs and `ended` once it is over.
    fn hung(
        overdue: &Overdue,
        limit: Duration,
        started: &Sender<()>,
        ended: &Sender<()>,
        held: mpsc::Receiver<()>,
    ) -> io::Result<()> {
        let (started, ended) = (started.clone(), ended.clone());
        within(overdue, limit, move || {
            let _ = started.send(());
            let _ = held.recv_timeout(Duration::from_secs(30));
            let _ = ended.send(());
            Ok(())
        })
    }

    #[test]
    fn a_later_call_given_up_on_does_not_hide_an_earlier_one() {
        let overdue = Overdue::default();
        let (started, running) = mpsc::channel();
        let (ended, over) = mpsc::channel();
        let (release_first, first_held) = mpsc::channel();
        let (release_second, second_held) = mpsc::channel();
        thread::scope(|s| {
            // Both are let through before either is given up on, the second given up on last.
            // A machine too slow for that fails here and does not hang.
            let let_through = || running.recv_timeout(Duration::from_secs(30)).unwrap();
            let first = s.spawn(|| {
                hung(
                    &overdue,
                    Duration::from_secs(5),
                    &started,
                    &ended,
                    first_held,
                )
            });
            let_through();
            let second = s.spawn(|| {
                hung(
                    &overdue,
                    Duration::from_secs(6),
                    &started,
                    &ended,
                    second_held,
                )
            });
            let_through();
            assert!(first.join().unwrap().is_err());
            assert!(second.join().unwrap().is_err());
        });

        release_second.send(()).unwrap();
        over.recv().unwrap();
        // Once that thread has ended, the first is still hung.
        let begun = Instant::now();
        while !overdue.lock().unwrap().iter().any(|t| t.is_finished()) {
            assert!(begun.elapsed() < Duration::from_secs(30), "never ended");
            thread::yield_now();
        }
        assert!(within(&overdue, LIMIT, || Ok(())).is_err());
        release_first.send(()).unwrap();
        over.recv().unwrap();
        while within(&overdue, LIMIT, || Ok(())).is_err() {
            assert!(begun.elapsed() < Duration::from_secs(30), "still refused");
            thread::yield_now();
        }
    }
}
