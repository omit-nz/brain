//! The web host's listener, on the machine the tests run on.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};

use brain_platform::web::listen;

/// An address of this computer that is not loopback, if it has one: the one it would send from.
/// No packet is sent to find it.
fn outward_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

#[test]
fn the_web_host_listens_on_loopback_alone() {
    let listener = listen().unwrap();
    let address = listener.local_addr().unwrap();
    assert_eq!(address.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
    assert_ne!(address.port(), 0);
    TcpStream::connect(address).unwrap();
    // The same port on this computer's outward address is not this listener.
    if let Some(ip) = outward_address() {
        let outward = SocketAddr::from((ip, address.port()));
        assert!(
            TcpStream::connect(outward).is_err(),
            "the host answered on {outward}"
        );
    }
    // A second host gets a port of its own.
    assert_ne!(
        listen().unwrap().local_addr().unwrap().port(),
        address.port()
    );
}
