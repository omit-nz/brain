//! The network side of team sync: requests over HTTPS and the one WebSocket to the team object,
//! with the TLS settings every other request of brain uses. `https` only (loopback `http` in a
//! debug build), no redirects, a 30 second timeout; the socket's TCP keepalive is the kernel's, so
//! a quiet socket wakes no thread.

use anyhow::Result;
use brain_sync::{Access, Offline, Pushes, Transport};
use brain_wire::{Id, Prove, Request, Response, ServerMsg};

/// A relay reached over HTTPS.
pub struct Https {
    _state: (),
}

impl Https {
    pub fn new(relay: &str) -> Result<Https> {
        let _ = relay;
        todo!("Task 11")
    }
}

impl Transport for Https {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        let _ = req;
        todo!("Task 11")
    }
}

/// The team object's socket.
pub struct Socket {
    _state: (),
}

impl Socket {
    /// Opens the socket of the team log of `org`, signed with `access`.
    pub fn connect(relay: &str, org: Id, access: &Access) -> Result<Socket, Offline> {
        let _ = (relay, org, access);
        todo!("Task 11")
    }
}

impl Pushes for Socket {
    fn prove(&self, proof: Prove) -> Result<(), Offline> {
        let _ = proof;
        todo!("Task 11")
    }

    fn next(&self) -> Result<ServerMsg, Offline> {
        todo!("Task 11")
    }

    fn close(&self) {
        todo!("Task 11")
    }
}

#[cfg(test)]
mod frozen {
    use super::*;

    #[test]
    fn the_client_is_a_transport_and_the_socket_pushes() {
        fn is_transport<T: Transport>() {}
        fn is_pushes<T: Pushes>() {}
        is_transport::<Https>();
        is_pushes::<Socket>();
        let _: fn(&str) -> Result<Https> = Https::new;
        let _: fn(&str, Id, &Access) -> Result<Socket, Offline> = Socket::connect;
        let _: fn(&Socket) = <Socket as Pushes>::close;
    }
}
