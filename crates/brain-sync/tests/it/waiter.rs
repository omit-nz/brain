//! The running waiter, and the fake whose time a test moves.

use std::sync::Arc;
use std::thread;
use std::time::Duration;

use brain_sync::testing::InjectedWaiter;
use brain_sync::{Timer, Waiter, Woken};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

#[test]
fn the_timer_keeps_a_wake_and_times_out() {
    let timer = Arc::new(Timer::default());
    timer.wake();
    assert_eq!(timer.wait(None), Woken::Signalled);
    assert_eq!(timer.wait(Some(Duration::from_millis(10))), Woken::TimedOut);
    let other = Arc::clone(&timer);
    let waker = thread::spawn(move || other.wake());
    assert_eq!(timer.wait(Some(DAY)), Woken::Signalled);
    waker.join().unwrap();
}

#[test]
fn the_injected_waiter_moves_only_when_told() {
    let waiter = Arc::new(InjectedWaiter::default());
    let waits = thread::spawn({
        let waiter = Arc::clone(&waiter);
        move || [waiter.wait(Some(DAY)), waiter.wait(Some(DAY))]
    });
    assert_eq!(waiter.await_wait(1), Some(DAY));
    waiter.advance(DAY);
    waiter.await_wait(2);
    waiter.wake();
    assert_eq!(waits.join().unwrap(), [Woken::TimedOut, Woken::Signalled]);
    assert_eq!(*waiter.wakes.lock().unwrap(), 1);
}
