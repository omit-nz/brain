//! A stand-in for omit's account service on a loopback address: the one thing mocked, since it is
//! another party's server. It speaks the contract of the spec's table and records every call.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

pub const TOKEN: &str = "tok-0123456789-secret";

#[derive(Debug, Clone)]
pub struct Call {
    pub method: String,
    pub path: String,
    pub auth: String,
    pub body: Value,
}

/// What the stand-in does; a test sets it before it signs in.
#[derive(Default)]
pub struct Service {
    pub pending_polls: usize,
    pub slow_down_once: bool,
    pub deny: bool,
    pub expire: bool,
    pub spaces: Vec<String>,
    pub held_by_other: bool,
    pub revoked: bool,
    pub calls: Vec<Call>,
}

impl Service {
    fn handle(&mut self, c: Call) -> (u16, Value) {
        self.calls.push(c.clone());
        let err = |status, code: &str| (status, json!({ "error": code }));
        let authed = c.auth == format!("Bearer {TOKEN}");
        match (c.method.as_str(), c.path.as_str()) {
            ("POST", "/v1/device") => (
                200,
                json!({"device_code": "dev-1", "user_code": "WDJB-MJHT",
                       "verify_url": "https://account.example/device", "interval": 5,
                       "expires_in": 600}),
            ),
            ("POST", "/v1/token") => {
                if self.expire {
                    err(400, "expired_token")
                } else if self.deny {
                    err(400, "access_denied")
                } else if self.slow_down_once {
                    self.slow_down_once = false;
                    err(400, "slow_down")
                } else if self.pending_polls > 0 {
                    self.pending_polls -= 1;
                    err(400, "authorization_pending")
                } else {
                    (200, json!({ "token": TOKEN }))
                }
            }
            _ if !authed => err(401, "bad_token"),
            ("GET", "/v1/spaces") => (
                200,
                json!({"spaces": self.spaces, "email": "a@example.com"}),
            ),
            ("POST", "/v1/spaces") if self.held_by_other => err(409, "space_taken"),
            ("POST", "/v1/spaces") => (200, json!({})),
            ("POST", "/v1/tickets") if self.revoked => err(403, "revoked"),
            ("POST", "/v1/tickets") => (200, json!({"ticket": "ticket-text"})),
            ("POST", "/v1/release") => (200, json!({})),
            ("DELETE", p) if p.starts_with("/v1/") => (200, json!({})),
            _ => err(404, "not_found"),
        }
    }
}

/// One HTTP request as it arrived.
pub struct Raw {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Raw {
    pub fn header(&self, name: &str) -> String {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    }
}

pub fn read_http(stream: &mut TcpStream) -> Raw {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let (head, mut body) = loop {
        let n = stream.read(&mut buf).unwrap_or(0);
        raw.extend_from_slice(&buf[..n]);
        if let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break (
                String::from_utf8_lossy(&raw[..i]).into_owned(),
                raw[i + 4..].to_vec(),
            );
        }
        if n == 0 {
            break (String::new(), Vec::new());
        }
    };
    let mut lines = head.lines();
    let mut first = lines.next().unwrap_or("").split(' ');
    let (method, path) = (
        first.next().unwrap_or("").to_string(),
        first.next().unwrap_or("").to_string(),
    );
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            Some((k.to_string(), v.trim().to_string()))
        })
        .collect();
    let mut r = Raw {
        method,
        path,
        headers,
        body: Vec::new(),
    };
    let want: usize = r.header("content-length").parse().unwrap_or(0);
    while body.len() < want {
        let n = stream.read(&mut buf).unwrap_or(0);
        if n == 0 {
            break;
        }
        body.extend_from_slice(&buf[..n]);
    }
    r.body = body;
    r
}

pub fn write_http(stream: &mut TcpStream, status: u16, body: &[u8]) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(body);
}

pub struct Stand {
    pub url: String,
    pub service: Arc<Mutex<Service>>,
}

impl Stand {
    pub fn start() -> Stand {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let service = Arc::new(Mutex::new(Service::default()));
        let shared = service.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let raw = read_http(&mut stream);
                let auth = raw.header("authorization");
                let call = Call {
                    method: raw.method,
                    path: raw.path,
                    auth,
                    body: serde_json::from_slice(&raw.body).unwrap_or(Value::Null),
                };
                let (status, reply) = shared.lock().unwrap().handle(call);
                write_http(&mut stream, status, reply.to_string().as_bytes());
            }
        });
        Stand { url, service }
    }

    pub fn calls(&self) -> Vec<Call> {
        self.service.lock().unwrap().calls.clone()
    }
}
