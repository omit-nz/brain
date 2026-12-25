//! Reading one request's line and headers, and nothing a request does not need: `GET` and `POST`
//! on a fixed path, a body only by `Content-Length`, one request a connection.

use std::io::{ErrorKind, Read};
use std::net::TcpStream;
use std::time::Instant;

#[derive(Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Options,
    Other,
}

/// What the request line and headers say. Every header the checks need is counted, so a second
/// one can be refused rather than read either way.
#[derive(Debug)]
pub struct Head {
    pub method: Method,
    /// The path, without any query.
    pub path: String,
    pub hosts: Vec<String>,
    pub origins: Vec<String>,
    /// Each `Content-Length`, or `None` for one that is not a number.
    pub lengths: Vec<Option<u64>>,
    pub transfer_encoding: bool,
    /// Each `Authorization` value.
    pub authorizations: Vec<String>,
}

impl Head {
    /// The token of the one `Authorization: Bearer` header, if that is what was sent.
    pub fn bearer(&self) -> Option<&str> {
        match self.authorizations.as_slice() {
            [one] => one.strip_prefix("Bearer "),
            _ => None,
        }
    }
}

/// Why no head was read: the connection is dropped with no answer, or answered with a status.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    Drop,
    Status(u16),
}

/// Reads up to the blank line that ends the headers, all of it before `deadline`: at most
/// `header_bytes` of it besides its `Cookie` lines, and at most `cookie_bytes` of those. Gives
/// the head and whatever bytes of the body came with it.
pub fn read_head(
    stream: &mut TcpStream,
    deadline: Instant,
    limits: &super::Limits,
) -> Result<(Head, Vec<u8>), Refusal> {
    let (cap, cookie_cap) = (limits.header_bytes, limits.cookie_bytes);
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut sizes = Sizes::default();
    let end = loop {
        // Only from three bytes before the new ones, where a blank line cut short can start.
        let from = sizes.read.saturating_sub(3);
        if let Some(at) = find(&buffer[from..], b"\r\n\r\n") {
            break from + at;
        }
        // With no blank line in it yet, a head this long cannot end within the caps.
        let (rest, cookies) = sizes.of(&buffer);
        if rest >= cap + 4 || cookies > cookie_cap {
            return Err(Refusal::Status(431));
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
            return Err(Refusal::Drop);
        }
        match stream.read(&mut chunk) {
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Ok(0) | Err(_) => return Err(Refusal::Drop),
            Ok(n) => buffer.extend_from_slice(&chunk[..n]),
        }
    };
    let (rest, cookies) = Sizes::default().of(&buffer[..end]);
    if rest > cap || cookies > cookie_cap {
        return Err(Refusal::Status(431));
    }
    let rest = buffer.split_off(end + 4);
    // A byte that is not UTF-8 in a header this server does not read, a cookie another local
    // server set, must not refuse the request. What it reads is compared exactly.
    let text = String::from_utf8_lossy(&buffer[..end]);
    parse(&text)
        .map(|head| (head, rest))
        .ok_or(Refusal::Status(400))
}

/// What was counted of a head that is still arriving, so the next count starts at the new bytes.
#[derive(Default)]
struct Sizes {
    /// The bytes counted so far.
    read: usize,
    /// Where the last line starts.
    line: usize,
    /// The bytes of the `Cookie` lines before it.
    cookies: usize,
}

impl Sizes {
    /// How many bytes of `head`, which starts with what was counted before, are not in `Cookie`
    /// lines, and how many are. A cookie line is counted without its line break, which goes with
    /// the rest: so the same line counts the same whether or not its break, or the blank line
    /// after it, has arrived. A last line still arriving counts as a cookie while it could still
    /// be one.
    fn of(&mut self, head: &[u8]) -> (usize, usize) {
        for (at, &byte) in head.iter().enumerate().skip(self.read) {
            if byte == b'\n' {
                self.cookies += cookie_bytes(&head[self.line..at], false);
                self.line = at + 1;
            }
        }
        self.read = head.len();
        let cookies = self.cookies + cookie_bytes(&head[self.line..], true);
        (head.len() - cookies, cookies)
    }
}

/// The bytes of `line` without its line break if it is a `Cookie` line, or is the last and could
/// still be one, else 0.
fn cookie_bytes(line: &[u8], last: bool) -> usize {
    const NAME: &[u8] = b"cookie:";
    let start = &line[..line.len().min(NAME.len())];
    let name = if last { &NAME[..start.len()] } else { NAME };
    if name.eq_ignore_ascii_case(start) {
        line.strip_suffix(b"\r").unwrap_or(line).len()
    } else {
        0
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// The head in `text`, the request line and header lines without the blank line, or `None` if it
/// is not one this server reads.
fn parse(text: &str) -> Option<Head> {
    let mut lines = text.split("\r\n");
    let request = lines.next()?;
    // A bare CR or LF, or another control character, ends a line for some servers and not for
    // others; left in after the split on CRLF it is refused rather than read either way.
    if request.chars().any(char::is_control) {
        return None;
    }
    let mut line = request.split(' ');
    let (method, target, version) = (line.next()?, line.next()?, line.next()?);
    if line.next().is_some() || !matches!(version, "HTTP/1.1" | "HTTP/1.0") {
        return None;
    }
    if !target.starts_with('/') {
        return None;
    }
    let mut head = Head {
        method: match method {
            "GET" => Method::Get,
            "POST" => Method::Post,
            "OPTIONS" => Method::Options,
            _ => Method::Other,
        },
        path: target.split('?').next().unwrap_or_default().to_string(),
        hosts: Vec::new(),
        origins: Vec::new(),
        lengths: Vec::new(),
        transfer_encoding: false,
        authorizations: Vec::new(),
    };
    for line in lines {
        let (name, value) = line.split_once(':')?;
        // A name with space in or before it, or a folded line, is read by no two servers alike.
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_graphic()) {
            return None;
        }
        // Only the ASCII ones, which can end a line or a value: another local server's cookie may
        // hold U+0080 to U+009F, and must not refuse the request.
        if value.chars().any(|c| c.is_ascii_control() && c != '\t') {
            return None;
        }
        let value = value.trim_matches([' ', '\t']).to_string();
        match name.to_ascii_lowercase().as_str() {
            "host" => head.hosts.push(value),
            "origin" => head.origins.push(value),
            "content-length" => head.lengths.push(
                (!value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| value.parse().ok())
                    .flatten(),
            ),
            "transfer-encoding" => head.transfer_encoding = true,
            "authorization" => head.authorizations.push(value),
            _ => {}
        }
    }
    Some(head)
}

/// Reads the rest of a body of `length` bytes after `already`, never `idle` without a byte and,
/// when `until` is given, all of it before then. `None` when the client stalls or leaves.
pub fn read_body(
    stream: &mut TcpStream,
    mut already: Vec<u8>,
    length: u64,
    until: Option<Instant>,
    idle: std::time::Duration,
) -> Option<Vec<u8>> {
    let length = usize::try_from(length).ok()?;
    already.truncate(length);
    let mut chunk = [0u8; 16 * 1024];
    let mut stalled = Instant::now() + idle;
    while already.len() < length {
        let ends = until.map_or(stalled, |until| until.min(stalled));
        let wait = ends.saturating_duration_since(Instant::now());
        if wait.is_zero() || stream.set_read_timeout(Some(wait)).is_err() {
            return None;
        }
        let want = chunk.len().min(length - already.len());
        match stream.read(&mut chunk[..want]) {
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Ok(0) | Err(_) => return None,
            Ok(n) => {
                already.extend_from_slice(&chunk[..n]);
                stalled = Instant::now() + idle;
            }
        }
    }
    Some(already)
}

#[cfg(test)]
mod tests {
    use super::{Method, Sizes, parse};

    #[test]
    fn a_head_is_counted_the_same_however_it_arrives() {
        for (head, cookies) in [
            (
                "GET / HTTP/1.1\r\nCookie: a=1\r\nX-A: 1\r\ncOOKIE: b\r\n",
                20,
            ),
            ("GET / HTTP/1.1\r\nCook\r\nCookie\r\nX-Cookie: a\r\n\r\n", 0),
            // The last line may still become a cookie.
            ("GET / HTTP/1.1\r\nCoo", 3),
            ("GET / HTTP/1.1\r\nCookie: a=1\r", 11),
        ] {
            let head = head.as_bytes();
            let want = (head.len() - cookies, cookies);
            assert_eq!(Sizes::default().of(head), want);
            let mut slow = Sizes::default();
            for n in 0..head.len() {
                slow.of(&head[..n]);
                let mut twice = Sizes::default();
                twice.of(&head[..n]);
                assert_eq!(twice.of(head), want, "cut at {n}");
            }
            assert_eq!(slow.of(head), want, "a byte at a time");
        }
    }

    #[test]
    fn a_head_is_read_as_this_server_needs() {
        let head = parse(
            "POST /a?b=c HTTP/1.1\r\nHost: 127.0.0.1:9\r\ncontent-length: 12\r\n\
             Authorization: Bearer t\r\nOrigin: http://127.0.0.1:9",
        )
        .unwrap();
        assert_eq!(head.method, Method::Post);
        assert_eq!(head.path, "/a");
        assert_eq!(head.hosts, ["127.0.0.1:9"]);
        assert_eq!(head.lengths, [Some(12)]);
        assert_eq!(head.bearer(), Some("t"));
        // A tab in a value is read, around it or in it.
        assert_eq!(
            parse("GET / HTTP/1.1\r\nHost:\t127.0.0.1:9\t")
                .unwrap()
                .hosts,
            ["127.0.0.1:9"]
        );
        assert!(parse("GET / HTTP/1.1\r\nX-A: 1\t2").is_some());
        // A control character that is not ASCII, as another server's cookie may hold.
        assert!(parse("GET / HTTP/1.1\r\nCookie: a=\u{85}").is_some());
        assert_eq!(
            parse("GET / HTTP/1.1\r\nContent-Length: +1")
                .unwrap()
                .lengths,
            [None]
        );
        for bad in [
            "GET / HTTP/2",
            "GET  / HTTP/1.1",
            "GET http://x/ HTTP/1.1",
            "GET / HTTP/1.1\r\nHost : x",
            "GET / HTTP/1.1\r\n folded",
            "GET / HTTP/1.1\r\nno colon",
            // A bare LF, CR or other control character left in a line after the split on CRLF.
            "GET /a?x\ny HTTP/1.1",
            "GET /a\r HTTP/1.1",
            "GET /a\t HTTP/1.1",
            "GET /a\u{85} HTTP/1.1",
            "GET / HTTP/1.1\r\nX-A: 1\nOrigin: http://evil.example",
            "GET / HTTP/1.1\r\nX-A: 1\rOrigin: http://evil.example",
            "GET / HTTP/1.1\r\nX-A: 1\u{0}",
            "GET / HTTP/1.1\r\nX-A: 1\u{7f}",
        ] {
            assert!(parse(bad).is_none(), "{bad}");
        }
    }
}
