//! An address, cut before it is kept: its host and the path up to anything that reads as a token.

use std::ops::Range;

use super::{SECRET, scan};

const URL_KEYWORDS: &[&str] = &[
    "reset", "magic", "verify", "invite", "callback", "oauth", "confirm", "token", "login",
];

/// An address cut to its scheme, host and path: no userinfo, query or fragment, and the path ends
/// before a segment that reads as a token, or after one that names a reset, login or invite. A
/// `data:` or `javascript:` address is page content, not a place, so it keeps its scheme alone.
pub fn scrub_url(url: &str) -> String {
    for scheme in ["data:", "javascript:"] {
        if url
            .get(..scheme.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(scheme))
        {
            return scheme.to_string();
        }
    }
    let (scheme, rest) = url.find("://").map_or(("", url), |i| url.split_at(i + 3));
    let userinfo = userinfo_at(rest);
    let after = userinfo.map_or(rest, |at| &rest[at + 1..]);
    let (authority, tail) = after.split_at(after.find(['/', '?', '#']).unwrap_or(after.len()));
    let host = authority.rsplit('@').next().unwrap_or("");
    let checked = !scheme.is_empty() && (userinfo.is_some() || !authority.is_empty());
    if checked && !clean_host(host) {
        return SECRET.to_string();
    }
    let routed_by_query = userinfo.is_some_and(|at| rest[..at].contains(['?', '#']));
    let path = if routed_by_query {
        ""
    } else {
        tail.split(['?', '#']).next().unwrap_or("")
    };
    let segments: Vec<&str> = path
        .split('/')
        .map(|s| s.split(';').next().unwrap_or(""))
        .collect();
    let keep = segments
        .iter()
        .enumerate()
        .skip(1)
        .filter_map(|(i, seg)| cut_keeping(seg).map(|o| i + o))
        .min()
        .unwrap_or(segments.len());
    format!("{scheme}{host}{}", segments[..keep].join("/"))
}

/// The `@` ending userinfo: the first `@` before any whitespace, when the run before it holds a
/// `:`. An `@` opening a path segment after a clean host (`localhost:5173/@vite/client`) is not one.
fn userinfo_at(rest: &str) -> Option<usize> {
    let run = &rest[..rest.find(char::is_whitespace).unwrap_or(rest.len())];
    run.find('@').filter(|&at| {
        let before = &run[..at];
        let first_slash = before.find('/').unwrap_or(before.len());
        let path_at = before.ends_with('/')
            && clean_host(&before[..first_slash])
            && !before[first_slash..].contains(['"', '\'', '<', '>']);
        before.contains(':') && !path_at
    })
}

fn clean_host(host: &str) -> bool {
    let digits = |p: &str| p.chars().all(|c| c.is_ascii_digit());
    if host.starts_with('[') {
        return host.ends_with(']') || host.rsplit_once("]:").is_some_and(|(_, p)| digits(p));
    }
    let (name, port) = host.rsplit_once(':').unwrap_or((host, "0"));
    !name.is_empty()
        && !port.is_empty()
        && digits(port)
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// How many segments survive when this one is the cut point: 1 keeps it, 0 drops it.
fn cut_keeping(segment: &str) -> Option<usize> {
    let keyword = segment
        .split(['-', '_'])
        .any(|w| URL_KEYWORDS.iter().any(|k| w.eq_ignore_ascii_case(k)));
    if keyword {
        Some(1)
    } else {
        (!scan(segment).is_empty()).then_some(0)
    }
}

fn url_stop(s: &str, from: usize) -> usize {
    s[from..]
        .find(|c: char| c.is_whitespace() || "\"'<>".contains(c))
        .map_or(s.len(), |k| from + k)
}

pub(super) fn find_urls(s: &str) -> Vec<Range<usize>> {
    let mut urls = Vec::new();
    let mut at = 0;
    while let Some(i) = s[at..].find("://") {
        let sep = at + i;
        let start = s[..sep]
            .trim_end_matches(|c: char| c.is_ascii_alphanumeric() || "+-.".contains(c))
            .len();
        let host = sep + 3 + userinfo_at(&s[sep + 3..]).map_or(0, |k| k + 1);
        let stop = url_stop(s, host);
        at = stop;
        let end = start
            + s[start..stop]
                .trim_end_matches(|c| ".,;:!?)]}".contains(c))
                .len();
        if start < sep && end > sep + 3 {
            urls.push(start..end);
        }
    }
    urls
}
