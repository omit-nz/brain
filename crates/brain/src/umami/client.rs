//! The calls brain makes to a self hosted Umami through a share link: GET only, and only four. The
//! share answers a token; every later call carries it with the share context header. The link,
//! its code and the token are taken out of every error brain makes.

use std::fmt;

use serde_json::Value;
use zeroize::Zeroizing;

use super::Link;
use crate::feed::{Fault, body_of, unreached};

/// The most rows of a metric brain asks for.
pub(crate) const LIMIT: usize = 500;
/// The two metrics brain reads, and no other: Umami's share would answer them all.
pub(crate) const PATHS: &str = "path";
pub(crate) const SOURCES: &str = "referrer";

/// One HTTP answer.
pub(crate) struct Reply {
    pub status: u16,
    pub body: String,
}

/// A GET with the headers given, and nothing else: there is no other method.
pub(crate) trait Transport {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Reply, Fault>;
}

/// The network, through the HTTP client every feed uses.
pub(crate) struct Http(reqwest::blocking::Client);

impl Http {
    pub(crate) fn new() -> anyhow::Result<Http> {
        Ok(Http(crate::feed::http()?))
    }

    #[cfg(test)]
    pub(crate) fn waiting(timeout: std::time::Duration) -> anyhow::Result<Http> {
        Ok(Http(crate::feed::http_waiting(timeout)?))
    }
}

impl Transport for Http {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Reply, Fault> {
        let mut call = self.0.get(url);
        for (name, value) in headers {
            call = call.header(*name, *value);
        }
        let reply = call.send().map_err(unreached)?;
        let status = reply.status().as_u16();
        let body = body_of(reply).map_err(Fault::Unread)?;
        Ok(Reply { status, body })
    }
}

#[derive(Debug)]
pub(crate) enum Error {
    /// The share is gone (404).
    Gone,
    /// The share is not for one website.
    NotOneSite,
    /// The share does not say what it is for, as Umami before 3.1 does not.
    OldUmami,
    /// The share does not show the overview, so stats and metrics answer 401.
    NoOverview,
    /// Any other status than success.
    Status(u16),
    /// No answer.
    Unreached(String),
    /// An answer brain could not read.
    Shape(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Gone => write!(
                f,
                "Umami says this share link is gone: make a new share link in Umami and run brain \
                 feed umami connect again"
            ),
            Error::OldUmami => write!(
                f,
                "this Umami does not say what the share is for; brain needs Umami 3.1 or newer"
            ),
            Error::NotOneSite => write!(
                f,
                "this share link is not for one website; brain reads a website's share link"
            ),
            Error::NoOverview => write!(
                f,
                "this share does not show the overview; turn Overview on for this share in Umami"
            ),
            Error::Status(s) => write!(f, "Umami answered {s}"),
            Error::Unreached(why) => write!(f, "Umami could not be reached: {why}"),
            Error::Shape(why) => write!(f, "Umami's answer could not be read: {why}"),
        }
    }
}

/// What a share gives: the website it is for, and a token for this pull alone. The token is held
/// in memory only; it shows as `Share(..)`.
pub(crate) struct Share {
    website: String,
    token: Zeroizing<String>,
}

impl Share {
    pub(crate) fn website(&self) -> &str {
        &self.website
    }
}

impl fmt::Debug for Share {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Share(..)")
    }
}

/// A week's totals.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Stats {
    pub visits: u64,
    pub visitors: u64,
    pub views: u64,
}

/// One row of a metric: what Umami calls `x`, and its distinct visitors.
pub(crate) type Row = (String, u64);

pub(crate) struct Client<'a> {
    pub transport: &'a dyn Transport,
    pub link: &'a Link,
}

impl Client<'_> {
    /// `text` with the link, `token` and the link's code taken out, the token before the code,
    /// so a token that holds the code is still found whole.
    pub(crate) fn hide(&self, text: &str, token: Option<&str>) -> String {
        let mut text = text.replace(self.link.text(), "[link]");
        if let Some(t) = token.filter(|t| !t.is_empty()) {
            text = text.replace(t, "[token]");
        }
        text.replace(self.link.code(), "[code]")
    }

    fn call(&self, url: &str, share: Option<&Share>) -> Result<Value, Error> {
        let token = share.map(|s| s.token.as_str());
        let headers: Vec<(&str, &str)> = match token {
            Some(t) => vec![("x-umami-share-token", t), ("x-umami-share-context", "1")],
            None => Vec::new(),
        };
        let reply = self.transport.get(url, &headers).map_err(|f| match f {
            Fault::Unreached(why) => Error::Unreached(self.hide(&why, token)),
            Fault::Unread(why) => Error::Shape(self.hide(&why, token)),
        })?;
        match reply.status {
            200..=299 => {}
            404 if share.is_none() => return Err(Error::Gone),
            401 if share.is_some() => return Err(Error::NoOverview),
            s => return Err(Error::Status(s)),
        }
        serde_json::from_str(&reply.body).map_err(|_| Error::Shape("not JSON".into()))
    }

    /// The share behind the link: its website and a fresh token.
    pub(crate) fn share(&self) -> Result<Share, Error> {
        let url = format!("{}/api/share/{}", self.link.base(), self.link.code());
        let v = self.call(&url, None)?;
        let text = |k: &str| v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
        // A share for a link, a pixel or a board is not a website's, though the first two name one.
        // An answer with neither a website nor a token is not a share brain can read, old or new.
        if text("websiteId").is_none() && text("token").is_none() {
            return Err(Error::Shape("it gave neither a website nor a token".into()));
        }
        let kind = v.get("shareType").ok_or(Error::OldUmami)?;
        let site = kind.as_u64() == Some(1);
        let website = text("websiteId")
            .filter(|_| site)
            .ok_or(Error::NotOneSite)?;
        // It goes into a path: anything but an id's letters is refused, not escaped.
        if !website
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(Error::Shape("the website id is not an id".into()));
        }
        let token = text("token").ok_or(Error::Shape("the share gave no token".into()))?;
        Ok(Share {
            website: website.to_string(),
            token: Zeroizing::new(token.to_string()),
        })
    }

    fn website(&self, share: &Share, what: &str, (start, end): (i64, i64)) -> String {
        format!(
            "{}/api/websites/{}/{what}startAt={start}&endAt={end}",
            self.link.base(),
            share.website
        )
    }

    pub(crate) fn stats(&self, share: &Share, span: (i64, i64)) -> Result<Stats, Error> {
        let v = self.call(&self.website(share, "stats?", span), Some(share))?;
        let field = |k: &str| {
            v.get(k)
                .and_then(count)
                .ok_or_else(|| Error::Shape(format!("the stats gave no {k}")))
        };
        Ok(Stats {
            visits: field("visits")?,
            visitors: field("visitors")?,
            views: field("pageviews")?,
        })
    }

    /// The rows of metric `kind`, most visitors first, as many as `LIMIT`.
    pub(crate) fn metrics(
        &self,
        share: &Share,
        kind: &str,
        span: (i64, i64),
    ) -> Result<Vec<Row>, Error> {
        let what = format!("metrics?type={kind}&limit={LIMIT}&");
        let v = self.call(&self.website(share, &what, span), Some(share))?;
        let rows = v
            .as_array()
            .ok_or(Error::Shape("a metric is not a list".into()))?;
        // Never more than asked for, whatever the server sends.
        rows.iter()
            .take(LIMIT)
            .map(|r| {
                // Umami leaves empty values out of both lists, so a row with no name is a shape
                // brain does not know.
                let x = r.get("x").and_then(Value::as_str).filter(|x| !x.is_empty());
                let x = x.ok_or(Error::Shape("a metric row has no name".into()))?;
                let y = r.get("y").and_then(count);
                y.map(|y| (self.hide(x, Some(&share.token)), y))
                    .ok_or(Error::Shape("a metric row has no count".into()))
            })
            .collect()
    }
}

/// A count as Umami sends it: from a bigint column, so a number or a string of digits.
pub(crate) fn count(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_u64(),
        Value::String(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => {
            s.parse().ok()
        }
        _ => None,
    }
}

/// Whether the host reqwest's own `Url` reads in `text` is `host` as typed, in lower case, a port
/// after it allowed: a host written as a number, in hex, in brackets that hold no address, or with
/// a name and password before it, is read as another and refused.
pub(super) fn host_as_typed(text: &str, host: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(text) else {
        return false;
    };
    let typed = match host.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    };
    !typed.is_empty() && url.host_str() == Some(typed.to_ascii_lowercase().as_str())
}
