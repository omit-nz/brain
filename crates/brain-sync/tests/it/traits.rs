//! The seams every sync thread goes through: what a thread waits on, what the socket pushes, and
//! what carries a request. A thread holds each as a trait object, so each stays one and keeps its
//! signatures. What a fake of each does is tested where the fakes are written (`testing`).

use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use brain_sync::testing::FakePushes;
use brain_sync::{Offline, Pushes, Transport, Waiter, Woken};
use brain_wire::{Prove, Request, Response, ServerMsg};

#[test]
fn a_waiter_is_shared_between_a_thread_that_waits_and_one_that_wakes() {
    fn shared<T: ?Sized + Send + Sync>() {}
    shared::<dyn Waiter>();
    let _ = |waiter: &dyn Waiter, timeout: Option<Duration>| -> Woken { waiter.wait(timeout) };
    let _ = |waiter: &dyn Waiter| waiter.wake();
}

#[test]
fn a_socket_is_proven_to_and_then_read_through_a_trait_object() {
    let _ = |pushes: &dyn Pushes, proof: Prove| -> Result<(), Offline> { pushes.prove(proof) };
    let _ = |pushes: &dyn Pushes| -> Result<ServerMsg, Offline> { pushes.next() };
}

#[test]
fn a_socket_can_be_closed_from_a_thread_that_does_not_hold_it_in_next() {
    fn shared<T: ?Sized + Send + Sync>() {}
    shared::<dyn Pushes>();
    let _ = |pushes: &dyn Pushes| pushes.close();
}

#[test]
fn a_close_ends_a_next_that_is_blocked() {
    let pushes = FakePushes::default();
    let (ended, ends) = mpsc::channel();
    let socket = &pushes;
    thread::scope(|scope| {
        scope.spawn(move || ended.send(socket.next().map(|_| ())).unwrap());
        while pushes.blocked.load(Ordering::SeqCst) == 0 {
            assert_eq!(
                ends.try_recv(),
                Err(TryRecvError::Empty),
                "next ended unblocked"
            );
            thread::yield_now();
        }
        pushes.close();
        let end = ends.recv_timeout(Duration::from_secs(10));
        // A close that did not wake the thread must fail here, not leave the scope waiting on it.
        pushes.push(Err(Offline));
        assert_eq!(end, Ok(Err(Offline)));
    });
}

/// The lock `close` takes is what a `next` between its check and its wait relies on. The hook runs
/// in that window and starts a closer; if `close` did not need the lock it would finish while the
/// hook waits and `next` would then wait for a wake that has already gone. The hook gives the
/// closer 200 ms to finish, which it only uses up when the lock holds it back.
#[test]
fn a_close_that_lands_between_the_check_and_the_wait_still_ends_next() {
    let pushes = FakePushes::default();
    let (ended, ends) = mpsc::channel();
    let (start, started) = mpsc::channel::<()>();
    *pushes.in_window.lock().unwrap() = Some(Box::new(move |fake| {
        let _ = start.send(());
        let until = Instant::now() + Duration::from_millis(200);
        while !fake.is_closed() && Instant::now() < until {
            thread::yield_now();
        }
    }));
    let socket = &pushes;
    thread::scope(|scope| {
        scope.spawn(move || ended.send(socket.next().map(|_| ())).unwrap());
        scope.spawn(move || {
            started.recv().unwrap();
            socket.close();
        });
        let end = ends.recv_timeout(Duration::from_secs(10));
        // A close that was lost must fail here, not leave the scope waiting on `next`.
        pushes.push(Err(Offline));
        assert_eq!(end, Ok(Err(Offline)));
    });
}

#[test]
fn a_next_after_a_close_is_offline_whatever_is_queued() {
    let pushes = FakePushes::default();
    pushes.push(Ok(ServerMsg::Challenge([7; 32])));
    assert!(matches!(pushes.next(), Ok(ServerMsg::Challenge(_))));
    pushes.push(Ok(ServerMsg::Challenge([8; 32])));
    pushes.close();
    assert_eq!(pushes.next().map(|_| ()), Err(Offline));
    assert_eq!(pushes.next().map(|_| ()), Err(Offline));
}

#[test]
fn a_transport_that_cannot_reach_the_relay_says_offline() {
    let _ = |transport: &dyn Transport, req: Request| -> Result<Response, Offline> {
        transport.send(req)
    };
    assert_eq!(Offline.to_string(), "the relay could not be reached");
}

/// The roster that enforces the cap of computers is brain-seal's and the relay seam's constant is
/// brain-wire's, and neither imports the other, so brain-sync, which sees both, holds them equal.
#[test]
fn the_cap_of_computers_is_the_same_number_to_the_roster_and_the_wire() {
    assert_eq!(brain_seal::MOST_DEVICES, brain_wire::MOST_DEVICES);
}
