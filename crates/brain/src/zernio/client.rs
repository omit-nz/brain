//! The Zernio calls brain makes, all reads (GET): the accounts a key sees, the posts booked
//! through Zernio, the posts an account published natively, and one post's numbers. This is the
//! one place the base urls and paths live. The network is behind `Transport`, which can only GET,
//! so tests answer from recorded replies and never reach it, and no write call can be made. The
//! key goes in the `Authorization` header and nowhere else: every text that comes back from
//! Zernio or the network has it taken out before brain keeps or shows it. Calls are paced under
//! Zernio's free tier limits, and a 429 is waited out and tried once more.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt;
use std::time::{Duration, Instant};

use brain_note::holds_secret;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::Key;
pub(crate) use super::types::{
    Account, Accounts, Analytics, ExternalPost, ExternalPosts, Numbers, PlatformNumbers, Post,
    Posts, Target,
};
use super::types::{Cursor, Pages};

/// Where Zernio's API is. API v1 is supported until 7 Mar 2027; native posts are read from v2.
#[derive(Clone, Copy)]
pub(crate) struct Api<'a> {
    pub v1: &'a str,
    pub v2: &'a str,
}

pub(crate) const ZERNIO: Api<'static> = Api {
    v1: "https://zernio.com/api/v1",
    v2: "https://api.zernio.com/v2",
};

fn accounts_path() -> String {
    "/accounts".into()
}
/// Hidden posts too: Zernio leaves them out unless asked, and one hidden there is still live on its
/// platform.
fn posts_path(page: u64) -> String {
    format!("/posts?limit={PAGE}&page={page}&includeHidden=true")
}
fn external_posts_path(account: &str, cursor: Option<&str>) -> String {
    let mut p = format!(
        "/external-posts?accountId={}&includeZernioPosts=true&limit={PAGE}",
        escaped(account)
    );
    if let Some(c) = cursor {
        p.push_str(&format!("&cursor={}", escaped(c)));
    }
    p
}
fn analytics_path(post: &str) -> String {
    format!("/analytics?postId={}", escaped(post))
}

/// How much of an error's body brain shows.
const BODY_SHOWN: usize = 300;
/// Items asked for in one page of a list.
const PAGE: usize = 100;
/// More pages than any account holds. A list still going after them is refused, not taken as
/// whole.
const MOST_PAGES: u64 = 200;
/// The most of one answer brain reads; Zernio's largest page is far under it.
pub(super) const BODY_MOST: usize = 16 << 20;
/// Calls in any minute, under the free tier's 60 (analytics share it, and their own 60 in ten
/// seconds is then never reached).
pub(crate) const PER_MINUTE: usize = 55;
const MINUTE_MS: u64 = 60_000;
/// How long a 429 with no time in it is waited out, and the longest any is.
const RETRY_DEFAULT_S: u64 = 10;
const RETRY_MOST_S: u64 = 60;

/// One HTTP answer.
pub(crate) struct Reply {
    pub status: u16,
    pub body: String,
    /// The `Retry-After` header, in seconds.
    pub retry_after: Option<u64>,
}

/// Why a call gave brain no answer to read.
#[derive(Debug)]
pub(crate) enum Fault {
    /// No answer came back, or it broke off or stalled while its body was arriving: Zernio was
    /// not reached, and asking for the next post would wait as long.
    Unreached(String),
    /// One came back whole enough to refuse and could not be read: too large.
    Unread(String),
}

/// A GET with the key as a bearer token, and nothing else: there is no other method.
pub(crate) trait Transport {
    fn get(&self, url: &str, key: &str) -> Result<Reply, Fault>;
}

/// The network, through the HTTP client brain already ships. Redirects are not followed, so the
/// key is never sent to another host.
pub(crate) struct Http(reqwest::blocking::Client);

impl Http {
    pub(crate) fn new() -> anyhow::Result<Http> {
        Ok(Http(
            reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(30))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
        ))
    }
}

impl Transport for Http {
    fn get(&self, url: &str, key: &str) -> Result<Reply, Fault> {
        let reply = self
            .0
            .get(url)
            .bearer_auth(key)
            .send()
            .map_err(|e| Fault::Unreached(e.without_url().to_string()))?;
        let status = reply.status().as_u16();
        let retry_after = reply
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok()?.trim().parse().ok());
        let body = body_of(reply)?;
        Ok(Reply {
            status,
            body,
            retry_after,
        })
    }
}

/// An answer's body, read up to `BODY_MOST` and refused past it, so a huge answer is never held.
/// Bytes that are not text become U+FFFD, so the status still decides what the answer is (a 429
/// whose body is not text is still waited for). A read that fails while the body arrives, broken
/// off or stalled to the time limit, is Zernio not reached, as a failed connect is; a body too
/// large is an answer that could not be read.
pub(super) fn body_of(from: impl std::io::Read) -> Result<String, Fault> {
    use std::io::Read;
    let mut bytes = Vec::new();
    from.take(BODY_MOST as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| Fault::Unreached(e.to_string()))?;
    if bytes.len() > BODY_MOST {
        return Err(Fault::Unread(format!(
            "it was too large to read (over {} MB)",
            BODY_MOST >> 20
        )));
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// What is said of a list that runs on past `MOST_PAGES`, or gives a cursor it gave before.
fn no_end(what: &str) -> Error {
    Error::Shape(format!(
        "Zernio's list of {what} did not end, so it was not read as whole"
    ))
}

/// Pages Zernio described in a way brain cannot follow.
fn unread_pages(what: &str) -> Error {
    Error::Shape(format!(
        "Zernio's pages of {what} could not be followed: it said there were more and gave no way \
         to them, or the reverse"
    ))
}

/// A full page that says nothing of whether more follow: brain cannot tell it is the last.
fn unsaid(what: &str) -> Error {
    Error::Shape(format!(
        "Zernio gave a full page of {what} and did not say whether more follow"
    ))
}

/// Time for the pacing: a clock that only goes forward, and a wait.
pub(crate) trait Pace {
    fn now_ms(&self) -> u64;
    fn wait_ms(&self, ms: u64);
}

pub(crate) struct RealPace(pub Instant);

impl Pace for RealPace {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.0.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
    fn wait_ms(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

/// What a call gave, when it is not an error.
#[derive(Debug, PartialEq)]
pub(crate) enum Answer<T> {
    Ready(T),
    /// Zernio is still collecting the numbers, or the post is still going out somewhere (202): not
    /// zero, not yet. With what the body held, when it could be read: a post's numbers can be in
    /// for one platform while another is waited for.
    Pending(Option<T>),
    /// The post failed to go out on every platform, so it has no numbers (424).
    Failed,
    /// The quota is used up until this time, as Zernio wrote it.
    Quota(String),
}

impl<T> Answer<T> {
    fn map<U>(self, f: impl FnOnce(T) -> U) -> Answer<U> {
        match self {
            Answer::Ready(v) => Answer::Ready(f(v)),
            Answer::Pending(v) => Answer::Pending(v.map(f)),
            Answer::Failed => Answer::Failed,
            Answer::Quota(at) => Answer::Quota(at),
        }
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum Error {
    /// Any other status than success, with the start of the body, and whether Zernio says it is
    /// the key it refuses: a 401 can also be one social account's login.
    Status {
        status: u16,
        body: String,
        key: bool,
    },
    /// A 429 twice in a row.
    Busy,
    /// No answer at all.
    Network(String),
    /// An answer brain could not read.
    Shape(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Status { status, body, .. } => write!(f, "Zernio answered {status}: {body}"),
            Error::Busy => write!(f, "Zernio is busy; try again later"),
            Error::Network(why) => write!(f, "Zernio could not be reached: {why}"),
            Error::Shape(why) => write!(f, "Zernio's answer could not be read: {why}"),
        }
    }
}

impl std::error::Error for Error {}

/// `text` with the key taken out, on one line.
fn one_line(text: &str, key: &Key) -> String {
    let text = redact(text, key);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Where `line` is cut to be at most `most` characters with the `...` that says so, or `None` when
/// it fits.
fn cut_at(line: &str, most: usize) -> Option<usize> {
    line.char_indices().nth(most)?;
    let (at, _) = line.char_indices().nth(most.saturating_sub(3))?;
    Some(at)
}

/// Text of Zernio's own as brain shows it: the key taken out first, then put on one line, then cut
/// to `most` characters. In this order alone no part of the key is left at the cut, and an answer
/// as long as its body, or holding line breaks, never reaches the terminal or a note whole.
pub(super) fn short(text: &str, most: usize, key: &Key) -> String {
    let line = one_line(text, key);
    match cut_at(&line, most) {
        Some(at) => format!("{}...", line[..at].trim_end()),
        None => line,
    }
}

/// What stands in place of a text of Zernio's that looks like it holds a key.
pub(super) const LEFT_OUT: &str = "left out, it looks like it holds a key";

/// `short`, for a text that can go into the note. The text as Zernio sent it, up to the end of the
/// word the cut falls in, is asked first whether it looks like it holds a key: a part of one, or one
/// the note's table has changed, may no longer.
pub(super) fn kept(text: &str, most: usize, key: &Key) -> String {
    let line = one_line(text, key);
    let end = cut_at(&line, most).map_or(line.len(), |at| {
        line[at..].find(' ').map_or(line.len(), |more| at + more)
    });
    if holds_secret(&line[..end]) {
        return LEFT_OUT.into();
    }
    short(text, most, key)
}

/// `text` with every copy of the key taken out.
pub(crate) fn redact(text: &str, key: &Key) -> String {
    let key = key.expose();
    if key.is_empty() {
        return text.to_string();
    }
    let mut text = text.replace(key, "[key]");
    // A JSON value turned back into text escapes a quote or backslash in the key, so the key
    // as typed is no longer in it; take that form out too.
    let json = serde_json::to_string(key).unwrap_or_default();
    // Only the two quotes JSON puts around it: a key ending in a quote ends in `\"` here.
    let json = json
        .strip_prefix('"')
        .and_then(|j| j.strip_suffix('"'))
        .unwrap_or_default();
    if json != key && !json.is_empty() {
        text = text.replace(json, "[key]");
    }
    text
}

/// A path or query value with everything but letters, digits and `-_.~` escaped.
fn escaped(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// `details` at the top of a body (v1) or under `error` (v2).
fn details(json: &Value) -> Option<&Value> {
    json.get("details")
        .or_else(|| json.get("error")?.get("details"))
}

pub(crate) struct Client<'a> {
    pub transport: &'a dyn Transport,
    pub api: Api<'a>,
    pub key: &'a Key,
    pub pace: &'a dyn Pace,
    /// When each call of the last minute was sent.
    pub sent: RefCell<VecDeque<u64>>,
}

impl<'a> Client<'a> {
    pub(crate) fn new(
        transport: &'a dyn Transport,
        api: Api<'a>,
        key: &'a Key,
        pace: &'a dyn Pace,
    ) -> Client<'a> {
        Client {
            transport,
            api,
            key,
            pace,
            sent: RefCell::new(VecDeque::new()),
        }
    }

    /// Waits until a call keeps the last minute at `PER_MINUTE`, and counts it.
    fn paced(&self) {
        let mut sent = self.sent.borrow_mut();
        let mut now = self.pace.now_ms();
        while sent
            .front()
            .is_some_and(|t| now.saturating_sub(*t) >= MINUTE_MS)
        {
            sent.pop_front();
        }
        if sent.len() >= PER_MINUTE
            && let Some(oldest) = sent.front()
        {
            self.pace.wait_ms(oldest + MINUTE_MS - now);
            now = self.pace.now_ms();
            sent.pop_front();
        }
        sent.push_back(now);
    }

    /// An answer brain could not read, bounded where the text is built: serde quotes the value it
    /// could not read, and that value can be anything Zernio sent, the key or a whole body.
    fn shape(&self, why: &str) -> Error {
        Error::Shape(kept(why, BODY_SHOWN, self.key))
    }

    /// The body at `base` + `path`, read as JSON, or why there is none.
    fn get(&self, base: &str, path: &str) -> Result<Answer<Value>, Error> {
        let url = format!("{}{path}", base.trim_end_matches('/'));
        let mut tries = 0;
        loop {
            self.paced();
            let reply = self
                .transport
                .get(&url, self.key.expose())
                .map_err(|f| match f {
                    Fault::Unreached(why) => Error::Network(redact(&why, self.key)),
                    Fault::Unread(why) => self.shape(&why),
                })?;
            let json: Option<Value> = serde_json::from_str(&reply.body).ok();
            let details = json.as_ref().and_then(details);
            let quota = details.and_then(|d| {
                d.get("quotaExhausted")?
                    .as_bool()?
                    .then(|| match d.get("resetsAt") {
                        Some(Value::String(s)) if !s.trim().is_empty() => {
                            kept(s, BODY_SHOWN, self.key)
                        }
                        Some(Value::String(_) | Value::Null) | None => {
                            "an unknown time".to_string()
                        }
                        Some(other) => kept(&other.to_string(), BODY_SHOWN, self.key),
                    })
            });
            if let Some(at) = quota {
                return Ok(Answer::Quota(at));
            }
            match reply.status {
                429 if tries == 0 => {
                    tries += 1;
                    let wait = reply
                        .retry_after
                        .or_else(|| details?.get("retryAfterSeconds")?.as_u64())
                        .unwrap_or(RETRY_DEFAULT_S)
                        .min(RETRY_MOST_S);
                    self.pace.wait_ms(wait * 1000);
                }
                429 => return Err(Error::Busy),
                202 => return Ok(Answer::Pending(json)),
                424 => return Ok(Answer::Failed),
                200..=299 => {
                    return json
                        .map(Answer::Ready)
                        .ok_or_else(|| self.shape(&format!("{path} did not answer JSON")));
                }
                status => {
                    let code = json.as_ref().and_then(|j| {
                        // Beside the message (v1), or under `error` with it (v2).
                        j.get("code").or_else(|| j.get("error")?.get("code"))
                    });
                    return Err(Error::Status {
                        status,
                        key: code.is_some_and(|c| c == "invalid_credentials"),
                        body: kept(&reply.body, BODY_SHOWN, self.key),
                    });
                }
            }
        }
    }

    fn read<T: DeserializeOwned>(&self, base: &str, path: &str) -> Result<Answer<T>, Error> {
        Ok(match self.get(base, path)? {
            Answer::Ready(v) => Answer::Ready(
                serde_json::from_value(v).map_err(|e| self.shape(&format!("{path}: {e}")))?,
            ),
            Answer::Pending(v) => Answer::Pending(v.and_then(|v| serde_json::from_value(v).ok())),
            Answer::Failed => Answer::Failed,
            Answer::Quota(at) => Answer::Quota(at),
        })
    }

    pub(crate) fn accounts(&self) -> Result<Answer<Vec<Account>>, Error> {
        let got = self.read::<Accounts>(self.api.v1, &accounts_path())?;
        Ok(got.map(|a| a.accounts))
    }

    /// Every post booked through Zernio, hidden ones too, page by page until Zernio says there
    /// are no more. A list that does not end, a pagination that gives no pages, or a full page
    /// that says nothing of more, is refused.
    pub(crate) fn posts(&self) -> Result<Answer<Vec<Post>>, Error> {
        let mut all = Vec::new();
        for page in 1..=MOST_PAGES {
            let got = match self.read::<Posts>(self.api.v1, &posts_path(page))? {
                Answer::Ready(p) => p,
                Answer::Pending(_) => return Ok(Answer::Pending(None)),
                Answer::Failed => return Ok(Answer::Failed),
                Answer::Quota(at) => return Ok(Answer::Quota(at)),
            };
            let full = got.posts.len() >= PAGE;
            all.extend(got.posts);
            match got.pagination {
                Some(Pages { pages: Some(pages) }) if page >= pages => {
                    return Ok(Answer::Ready(all));
                }
                Some(Pages { pages: Some(_) }) => {}
                // A pagination that gives no pages: brain cannot tell where the list ends, short
                // page or full.
                Some(Pages { pages: None }) => return Err(unread_pages("posts")),
                None if full => return Err(unsaid("posts")),
                None => return Ok(Answer::Ready(all)),
            }
        }
        Err(no_end("posts"))
    }

    /// Every post of `account` that Zernio's sync holds, cursor by cursor: the native ones, and the
    /// copies of booked ones, which `pull` leaves out by their id. A
    /// list that does not end, gives a cursor twice, or fills a page and says nothing of more is
    /// refused.
    pub(crate) fn external_posts(&self, account: &str) -> Result<Answer<Vec<ExternalPost>>, Error> {
        let mut all = Vec::new();
        let mut cursor: Option<String> = None;
        let mut followed = std::collections::BTreeSet::new();
        for _ in 0..MOST_PAGES {
            let path = external_posts_path(account, cursor.as_deref());
            let got = match self.read::<ExternalPosts>(self.api.v2, &path)? {
                Answer::Ready(p) => p,
                Answer::Pending(_) => return Ok(Answer::Pending(None)),
                Answer::Failed => return Ok(Answer::Failed),
                Answer::Quota(at) => return Ok(Answer::Quota(at)),
            };
            let full = got.data.len() >= PAGE;
            all.extend(got.data);
            match got.pagination {
                Some(Cursor {
                    next: Some(next),
                    more: Some(true),
                }) => {
                    if !followed.insert(next.clone()) {
                        return Err(no_end("native posts"));
                    }
                    cursor = Some(next);
                }
                Some(Cursor {
                    more: Some(false), ..
                }) => return Ok(Answer::Ready(all)),
                // A pagination that says neither that there is no more nor where to go on: brain
                // cannot tell where the list ends, short page or full.
                Some(_) => return Err(unread_pages("native posts")),
                None if full => return Err(unsaid("native posts")),
                None => return Ok(Answer::Ready(all)),
            }
        }
        Err(no_end("native posts"))
    }

    /// One post's numbers: a booked post's id or a native post's.
    pub(crate) fn analytics(&self, post: &str) -> Result<Answer<Vec<PlatformNumbers>>, Error> {
        let got = self.read::<Analytics>(self.api.v1, &analytics_path(post))?;
        Ok(got.map(|a| a.platforms))
    }
}
