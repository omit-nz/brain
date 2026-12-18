//! The seams every sync thread goes through: what a thread waits on, what the socket pushes, and
//! what carries a request. A thread holds each as a trait object, so each stays one and keeps its
//! signatures. What a fake of each does is tested where the fakes are written (`testing`).

use std::time::Duration;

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
