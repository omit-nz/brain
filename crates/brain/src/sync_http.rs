//! The network side of team sync: requests over HTTPS and the one WebSocket to the team object,
//! with the TLS settings every other request of brain uses. `https` only (loopback `http` in a
//! debug build), no redirects, a 30 second timeout; the socket's TCP keepalive is the kernel's, so
//! a quiet socket wakes no thread. Neither goes through a proxy: the socket has no way to, and a
//! computer whose requests arrived while its socket never did would read as half working.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use brain_platform::clock::{Clock, SystemClock};
use brain_sync::{Access, Offline, Pushes, Transport};
use brain_wire::{
    Id, Method, Prove, Request, Response, SIGNATURE_HEADER, ServerMsg, TICKET_HEADER, Wire,
    sign_request,
};
use reqwest::Url;
use rustls::pki_types::ServerName;
use rustls_platform_verifier::BuilderVerifierExt;
use socket2::{SockRef, TcpKeepalive};
use tungstenite::client::IntoClientRequest;
use tungstenite::http::HeaderValue;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

const TIMEOUT: Duration = Duration::from_secs(30);
/// How long each of a relay's addresses is given to take the socket's connection.
const CONNECT_EACH: Duration = Duration::from_secs(10);
/// The most bytes taken of one reply; the relay's pages and blob batches are far under it.
const MOST_REPLY: u64 = 8 * 1024 * 1024;
/// The most bytes of one push: a head for each of thousands of logs.
const MOST_PUSH: usize = 1024 * 1024;
/// How long a quiet socket waits before the kernel asks the far end, and then between asks.
const KEEPALIVE_IDLE: Duration = Duration::from_secs(60);
const KEEPALIVE_EVERY: Duration = Duration::from_secs(10);

/// The relay's address as given: a scheme, a host and a port, and nothing more. `http` is for a
/// loopback relay in a debug build.
pub(crate) fn origin(relay: &str) -> Result<Url> {
    let url = Url::parse(relay).context("the relay address is not a URL")?;
    let host = url.host_str().context("the relay address names no host")?;
    let loopback = matches!(host, "127.0.0.1" | "[::1]");
    ensure!(
        url.scheme() == "https" || (cfg!(debug_assertions) && loopback && url.scheme() == "http"),
        "a relay is reached over https"
    );
    ensure!(
        url.username().is_empty()
            && url.password().is_none()
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none(),
        "a relay address is a host and nothing after it"
    );
    Ok(url)
}

/// A relay reached over HTTPS.
pub struct Https {
    base: String,
    client: reqwest::blocking::Client,
}

impl Https {
    pub fn new(relay: &str) -> Result<Https> {
        let url = origin(relay)?;
        Ok(Https {
            base: url.as_str().trim_end_matches('/').to_string(),
            client: reqwest::blocking::Client::builder()
                .timeout(TIMEOUT)
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
        })
    }
}

impl Transport for Https {
    fn send(&self, req: Request) -> Result<Response, Offline> {
        let method = match req.method {
            Method::Get => reqwest::Method::GET,
            Method::Post => reqwest::Method::POST,
            Method::Delete => reqwest::Method::DELETE,
        };
        // Anything else would change the host the signature and ticket are sent to.
        if !req.path.starts_with('/') {
            return Err(Offline);
        }
        let started = Instant::now();
        let mut out = self
            .client
            .request(method, format!("{}{}", self.base, req.path));
        for (name, value) in &req.headers {
            out = out.header(name, value);
        }
        let reply = out.body(req.body).send().map_err(|_| Offline)?;
        let status = reply.status().as_u16();
        // The client's timeout is for each read, so a reply sent in drips is ended here.
        let mut reply = reply.take(MOST_REPLY + 1);
        let mut body = Vec::new();
        let mut chunk = [0; 16 * 1024];
        loop {
            match reply.read(&mut chunk).map_err(|_| Offline)? {
                0 => break,
                n => body.extend_from_slice(&chunk[..n]),
            }
            if started.elapsed() > TIMEOUT {
                return Err(Offline);
            }
        }
        if body.len() as u64 > MOST_REPLY {
            return Err(Offline);
        }
        Ok(Response { status, body })
    }
}

/// The TLS the socket uses, which is what reqwest uses: the system's own trust and the
/// post-quantum hybrid offered first.
fn tls() -> Result<rustls::ClientConfig, rustls::Error> {
    // As reqwest picks it, so another crate turning on a second provider cannot panic this.
    let provider = rustls::crypto::CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| Arc::new(rustls::crypto::aws_lc_rs::default_provider()));
    Ok(rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_platform_verifier()?
        .with_no_client_auth())
}

fn now_ms() -> Result<u64, Offline> {
    u64::try_from(SystemClock.now().as_millisecond()).map_err(|_| Offline)
}

enum Stream {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Stream::Plain(s) => s.read(buf),
            Stream::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Stream::Plain(s) => s.write(buf),
            Stream::Tls(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Stream::Plain(s) => s.flush(),
            Stream::Tls(s) => s.flush(),
        }
    }
}

/// A TCP connection to the relay, with the kernel's keepalive and a timeout for the handshakes.
fn dial(url: &Url) -> Result<TcpStream> {
    let port = url.port_or_known_default().context("no port")?;
    let host = url.host_str().context("no host")?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let mut last = None;
    for address in (host, port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&address, CONNECT_EACH) {
            Ok(tcp) => {
                SockRef::from(&tcp).set_tcp_keepalive(
                    &TcpKeepalive::new()
                        .with_time(KEEPALIVE_IDLE)
                        .with_interval(KEEPALIVE_EVERY),
                )?;
                tcp.set_read_timeout(Some(TIMEOUT))?;
                tcp.set_write_timeout(Some(TIMEOUT))?;
                return Ok(tcp);
            }
            Err(e) => last = Some(e),
        }
    }
    Err(last.map_or_else(|| anyhow::anyhow!("no address"), Into::into))
}

fn upgrade(relay: &str, org: Id, access: &Access) -> Result<(WebSocket<Stream>, TcpStream)> {
    let url = origin(relay)?;
    let request = Request {
        method: Method::Get,
        path: format!("/v1/o/{}/l/{}/socket", org.hex(), org.hex()),
        headers: Vec::new(),
        body: Vec::new(),
    };
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    let at = now_ms().context("a clock before 1970")?;
    let signature = sign_request(&access.key, &request, at, nonce);
    let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
    let authority = &url.as_str()[url.scheme().len()..].trim_end_matches('/');
    let mut ask = format!("{scheme}{authority}{}", request.path).into_client_request()?;
    let headers = ask.headers_mut();
    headers.insert(SIGNATURE_HEADER, HeaderValue::from_str(&signature)?);
    headers.insert(TICKET_HEADER, HeaderValue::from_str(&access.ticket)?);

    let tcp = dial(&url)?;
    let handle = tcp.try_clone()?;
    let stream = if scheme == "wss" {
        let host = url.host_str().context("no host")?;
        let host = host.trim_start_matches('[').trim_end_matches(']');
        let name = ServerName::try_from(host.to_string())?;
        let session = rustls::ClientConnection::new(Arc::new(tls()?), name)?;
        Stream::Tls(Box::new(rustls::StreamOwned::new(session, tcp)))
    } else {
        Stream::Plain(tcp)
    };
    let limits = WebSocketConfig::default()
        .max_message_size(Some(MOST_PUSH))
        .max_frame_size(Some(MOST_PUSH));
    // A redirect or a refusal is an error here: nothing is followed.
    let (socket, _) = tungstenite::client::client_with_config(ask, stream, Some(limits))
        .map_err(|e| anyhow::anyhow!("the relay did not take the socket: {e}"))?;
    // From here on the socket waits on no timer; the kernel's keepalive ends a dead one.
    handle.set_read_timeout(None)?;
    Ok((socket, handle))
}

/// The team object's socket. One thread reads it, and answers its challenge between reads; no
/// other can, since a read holds it for as long as the relay says nothing.
pub struct Socket {
    socket: Mutex<WebSocket<Stream>>,
    /// The connection under `socket`, so `close` needs no lock a blocked read holds.
    tcp: TcpStream,
    closed: AtomicBool,
}

impl Socket {
    /// Opens the socket of the team log of `org`, signed with `access`.
    pub fn connect(relay: &str, org: Id, access: &Access) -> Result<Socket, Offline> {
        let (socket, tcp) = upgrade(relay, org, access).map_err(|_| Offline)?;
        Ok(Socket {
            socket: Mutex::new(socket),
            tcp,
            closed: AtomicBool::new(false),
        })
    }
}

impl Pushes for Socket {
    /// `Offline` when another thread is blocked in `next`, which holds the socket.
    fn prove(&self, proof: Prove) -> Result<(), Offline> {
        let mut socket = match self.socket.try_lock() {
            Ok(socket) => socket,
            Err(TryLockError::WouldBlock | TryLockError::Poisoned(_)) => return Err(Offline),
        };
        socket
            .send(Message::binary(proof.to_bytes()))
            .map_err(|_| Offline)
    }

    fn next(&self) -> Result<ServerMsg, Offline> {
        let mut socket = self.socket.lock().map_err(|_| Offline)?;
        loop {
            if self.closed.load(Ordering::SeqCst) {
                return Err(Offline);
            }
            match socket.read() {
                // One this release cannot read is passed over, so a newer relay's push does not
                // put the computer into a reconnect loop.
                Ok(Message::Binary(bytes)) => {
                    if let Ok(message) = ServerMsg::from_bytes(&bytes) {
                        return Ok(message);
                    }
                }
                Ok(Message::Close(_)) | Err(_) => return Err(Offline),
                Ok(_) => {}
            }
        }
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let _ = self.tcp.shutdown(Shutdown::Both);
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

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, mpsc};
    use std::thread;
    use std::time::Duration;

    use brain_sync::{Access, Offline, Pushes, Transport};
    use brain_wire::{
        Id, Method, Prove, Request, SIGNATURE_HEADER, ServerMsg, TICKET_HEADER, Wire,
        verify_request,
    };
    use ed25519_dalek::SigningKey;
    use tungstenite::Message;
    use tungstenite::handshake::server::{Request as Upgrade, Response as Switched};

    use super::*;

    fn access() -> Access {
        Access {
            key: SigningKey::from_bytes(&[7; 32]),
            ticket: "a-ticket".to_string(),
        }
    }

    /// Answers one HTTP request with `reply` and hands back what was asked.
    fn answer_once(reply: &'static str) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let relay = format!("http://{}", listener.local_addr().unwrap());
        let (asked, got) = mpsc::channel();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut read = Vec::new();
            let mut chunk = [0; 1024];
            while !String::from_utf8_lossy(&read).ends_with("the body") {
                let n = stream.read(&mut chunk).unwrap();
                assert_ne!(n, 0, "the client closed early");
                read.extend_from_slice(&chunk[..n]);
            }
            stream.write_all(reply.as_bytes()).unwrap();
            asked.send(String::from_utf8(read).unwrap()).unwrap();
        });
        (relay, got)
    }

    fn post() -> Request {
        Request {
            method: Method::Post,
            path: "/v1/o/aa/l/bb/entries?after=3".to_string(),
            headers: vec![("brain-ticket".to_string(), "a-ticket".to_string())],
            body: b"the body".to_vec(),
        }
    }

    #[test]
    fn a_request_goes_as_it_was_made_and_a_refusal_is_an_answer() {
        let (relay, asked) = answer_once("HTTP/1.1 409 Conflict\r\ncontent-length: 4\r\n\r\nhead");
        let reply = Https::new(&relay).unwrap().send(post()).unwrap();
        assert_eq!((reply.status, reply.body.as_slice()), (409, &b"head"[..]));
        let asked = asked.recv().unwrap();
        assert!(
            asked.starts_with("POST /v1/o/aa/l/bb/entries?after=3 HTTP/1.1\r\n"),
            "{asked}"
        );
        assert!(asked.contains("brain-ticket: a-ticket\r\n"), "{asked}");
    }

    #[test]
    fn a_redirect_is_not_followed() {
        let (relay, _asked) = answer_once(
            "HTTP/1.1 307 Temporary Redirect\r\nlocation: http://127.0.0.1:1/x\r\n\
             content-length: 0\r\n\r\n",
        );
        let reply = Https::new(&relay).unwrap().send(post()).unwrap();
        assert_eq!(reply.status, 307);
    }

    #[test]
    fn nothing_listening_is_offline() {
        // Port 1 is privileged and unused, so no other test can take it.
        let https = Https::new("http://127.0.0.1:1").unwrap();
        assert_eq!(https.send(post()), Err(Offline));
    }

    #[test]
    fn a_relay_address_is_https_and_only_a_host() {
        for good in ["https://relay.example", "https://relay.example:8443/"] {
            assert!(Https::new(good).is_ok(), "{good}");
        }
        for bad in [
            "http://relay.example",
            "http://localhost:8787",
            "ftp://relay.example",
            "relay.example",
            "https://user:word@relay.example",
            "https://relay.example/v2",
            "https://relay.example?x=1",
        ] {
            assert!(Https::new(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_path_that_would_change_the_host_is_not_sent() {
        let https = Https::new("http://127.0.0.1:1").unwrap();
        let mut req = post();
        req.path = "@relay.example/v1".to_string();
        assert_eq!(https.send(req), Err(Offline));
    }

    #[test]
    fn an_https_relay_gets_tls_on_the_socket() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let relay = format!("https://{}", listener.local_addr().unwrap());
        let (sent, first) = mpsc::channel();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut byte = [0];
            stream.read_exact(&mut byte).unwrap();
            sent.send(byte[0]).unwrap();
        });
        let refused = Socket::connect(&relay, Id([1; 16]), &access());
        assert!(matches!(refused, Err(Offline)));
        // A TLS handshake record, so nothing of the request went in the clear.
        assert_eq!(first.recv().unwrap(), 0x16);
    }

    #[test]
    fn the_socket_uses_the_shared_tls_settings() {
        let offered = tls().unwrap().crypto_provider().kx_groups[0].name();
        assert_eq!(offered, rustls::NamedGroup::X25519MLKEM768);
    }

    /// A relay's socket that challenges, checks the answer, pushes `Heads` and then waits for the
    /// client to leave.
    /// Dropping the returned sender lets the stub close its end.
    fn team_object() -> (String, mpsc::Receiver<Request>, mpsc::Sender<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let relay = format!("http://{}", listener.local_addr().unwrap());
        let (asked, got) = mpsc::channel();
        let (held, release) = mpsc::channel::<()>();
        thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut seen = None;
            #[allow(clippy::result_large_err)]
            let keep = |req: &Upgrade, reply: Switched| {
                let header = |name: &str| req.headers()[name].to_str().unwrap().to_string();
                seen = Some(Request {
                    method: Method::Get,
                    path: req.uri().path().to_string(),
                    headers: [SIGNATURE_HEADER, TICKET_HEADER]
                        .map(|name| (name.to_string(), header(name)))
                        .to_vec(),
                    body: Vec::new(),
                });
                Ok(reply)
            };
            let mut socket = tungstenite::accept_hdr(stream, keep).unwrap();
            asked.send(seen.unwrap()).unwrap();
            let challenge = [3; 32];
            socket
                .send(Message::binary(ServerMsg::Challenge(challenge).to_bytes()))
                .unwrap();
            let proof = Prove::from_bytes(&socket.read().unwrap().into_data()).unwrap();
            proof.verify(challenge).unwrap();
            socket.send(Message::binary(vec![200, 1, 2])).unwrap();
            socket
                .send(Message::binary(ServerMsg::Heads(Vec::new()).to_bytes()))
                .unwrap();
            // Reads nothing more and keeps the connection, so only the client can end its read.
            let _ = release.recv();
            drop(socket);
        });
        (relay, got, held)
    }

    #[test]
    fn the_socket_is_signed_proven_pushed_to_and_closed_from_another_thread() {
        let (relay, asked, held) = team_object();
        let org = Id([1; 16]);
        let access = access();
        let socket = Arc::new(Socket::connect(&relay, org, &access).unwrap());
        let upgrade = asked.recv().unwrap();
        assert_eq!(
            upgrade.path,
            format!("/v1/o/{}/l/{}/socket", org.hex(), org.hex())
        );
        assert_eq!(upgrade.headers[1].1, "a-ticket");
        let now = now_ms().unwrap();
        verify_request(&upgrade, now).unwrap();
        // Left set, the handshake's timeout would end a quiet socket every half minute.
        assert_eq!(socket.tcp.read_timeout().unwrap(), None);
        let ServerMsg::Challenge(challenge) = socket.next().unwrap() else {
            panic!("no challenge first");
        };
        socket.prove(Prove::sign(&access.key, challenge)).unwrap();
        // A message this release cannot read is passed over.
        assert_eq!(socket.next().unwrap(), ServerMsg::Heads(Vec::new()));
        let reader = thread::spawn({
            let socket = Arc::clone(&socket);
            move || socket.next()
        });
        // Long enough for the reader to be blocked; closing earlier must end it too.
        thread::sleep(Duration::from_millis(100));
        socket.close();
        assert_eq!(reader.join().unwrap(), Err(Offline));
        assert_eq!(socket.next(), Err(Offline));
        drop(held);
    }

    #[test]
    fn a_refused_upgrade_is_offline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let relay = format!("http://{}", listener.local_addr().unwrap());
        thread::spawn(move || {
            let (mut stream, _): (TcpStream, _) = listener.accept().unwrap();
            let mut chunk = [0; 4096];
            let _ = stream.read(&mut chunk).unwrap();
            stream
                .write_all(b"HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\n\r\n")
                .unwrap();
        });
        let refused = Socket::connect(&relay, Id([1; 16]), &access());
        assert!(matches!(refused, Err(Offline)));
    }
}
