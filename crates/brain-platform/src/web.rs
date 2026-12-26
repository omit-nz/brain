//! The web host's listener: loopback alone, on a port the system picks.

use std::io;
use std::net::{Ipv4Addr, TcpListener};

/// Listens on `127.0.0.1` at a port the system picks. Never `0.0.0.0`, `::` or a named interface:
/// loopback is the one address no other computer can reach and no firewall rule opens. A fixed
/// port could be taken, so the port is asked for each time.
pub fn listen() -> io::Result<TcpListener> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
}
