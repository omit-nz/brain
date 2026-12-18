//! The seams every sync thread goes through: what a thread waits on, what the socket pushes, and
//! what carries a request. A thread holds each as a trait object.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use brain_sync::{Offline, Pushes, Transport, Waiter, Woken};
use brain_wire::{Head, Id, Method, Prove, Request, Response, ServerMsg};

#[derive(Default)]
struct Counting {
    wakes: AtomicUsize,
    waits: Mutex<Vec<Option<Duration>>>,
}

impl Waiter for Counting {
    fn wait(&self, timeout: Option<Duration>) -> Woken {
        self.waits.lock().unwrap().push(timeout);
        if timeout.is_some() {
            Woken::TimedOut
        } else {
            Woken::Signalled
        }
    }

    fn wake(&self) {
        self.wakes.fetch_add(1, Ordering::SeqCst);
    }
}

struct Scripted;

impl Pushes for Scripted {
    fn prove(&self, _: Prove) -> Result<(), Offline> {
        Ok(())
    }

    fn next(&self) -> Result<ServerMsg, Offline> {
        Ok(ServerMsg::Head(
            Id([1; 16]),
            Head {
                seq: 1,
                hash: [2; 32],
            },
        ))
    }
}

struct Down;

impl Transport for Down {
    fn send(&self, _: Request) -> Result<Response, Offline> {
        Err(Offline)
    }
}

#[test]
fn a_waiter_is_shared_between_a_thread_that_waits_and_one_that_wakes() {
    let waiter = Arc::new(Counting::default());
    let shared: Arc<dyn Waiter> = waiter.clone();
    let woken = std::thread::spawn({
        let shared = shared.clone();
        move || (shared.wait(None), shared.wait(Some(Duration::from_secs(2))))
    })
    .join()
    .unwrap();
    shared.wake();
    assert_eq!(woken, (Woken::Signalled, Woken::TimedOut));
    assert_eq!(waiter.wakes.load(Ordering::SeqCst), 1);
    assert_eq!(
        *waiter.waits.lock().unwrap(),
        [None, Some(Duration::from_secs(2))]
    );
}

#[test]
fn a_socket_is_proven_to_and_then_read_through_a_trait_object() {
    let pushes: Box<dyn Pushes> = Box::new(Scripted);
    pushes
        .prove(Prove {
            key: [0; 32],
            signature: [0; 64],
        })
        .unwrap();
    assert!(matches!(pushes.next().unwrap(), ServerMsg::Head(..)));
}

#[test]
fn a_transport_that_cannot_reach_the_relay_says_offline() {
    let transport: &dyn Transport = &Down;
    let req = Request {
        method: Method::Get,
        path: "/v1".into(),
        headers: vec![],
        body: vec![],
    };
    assert_eq!(transport.send(req).unwrap_err(), Offline);
}
