//! An address, cut before it is kept: its host and the path up to anything that reads as a token.

use std::collections::BTreeMap;
use std::ops::Range;

use super::{BLANK, LIMIT, SECRET, scan, starts_word};

/// The top level media types (RFC 6838), which a `data:` page may give without a subtype.
const MEDIA_TYPES: &[&str] = &[
    "application",
    "audio",
    "font",
    "image",
    "message",
    "model",
    "multipart",
    "text",
    "video",
];

const URL_KEYWORDS: &[&str] = &[
    "reset", "magic", "verify", "invite", "callback", "oauth", "confirm", "token", "login",
];

/// An address cut to its scheme, host and path: no userinfo, query or fragment, and the path ends
/// before a segment that reads as a token, or after one that names a reset, login or invite. A
/// `data:` or `javascript:` address is page content, not a place, so it keeps its scheme alone.
/// One longer than `LIMIT` is hidden whole.
pub fn scrub_url(url: &str) -> String {
    if url.len() > LIMIT {
        return SECRET.to_string();
    }
    // A space before the address is none of it, and `view-source:` may have spaces before a
    // `data:` or `javascript:` page; before any other address a space hides it.
    let url = url.trim_start();
    let lower = url.to_ascii_lowercase();
    let mut bare = lower.as_str();
    while let Some(rest) = bare.strip_prefix("view-source:") {
        bare = rest.trim_start();
    }
    for scheme in ["data:", "javascript:"] {
        if bare.starts_with(scheme) {
            return scheme.to_string();
        }
    }
    // Text before `://` that reads as a secret takes the address; a prefix with no path or query,
    // or with userinfo, as in `admin:hunter2@db://x`, is the scheme, dropped through its last `@`
    // and any byte a scheme or userinfo has no use for hides the address; the host is checked.
    let (scheme, rest) = match url.find("://") {
        Some(i) if !scan(&url[..i]).is_empty() => return SECRET.to_string(),
        Some(i) if url[..i].contains('@') || !url[..i].contains(['/', '?', '#']) => {
            if !url[..i]
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"+-._:@".contains(&c))
            {
                return SECRET.to_string();
            }
            let from = url[..i].rfind('@').map_or(0, |at| at + 1);
            (&url[from..i + 3], &url[i + 3..])
        }
        _ => ("", url),
    };
    let userinfo = userinfo_at(rest);
    // Two `@`s with a `/`, `?` or `#` between them, a `?` or `#` after a `/` before the `@`, or
    // what reads as a host before the first of them, a bracket or a name then digits or nothing
    // after its last `:`, whether a port or not: a password, or a path and query, and no telling.
    let unsure = |at: usize| {
        let before = &rest[..at];
        before
            .split_once('@')
            .is_some_and(|(_, between)| between.contains(['/', '?', '#']))
            || before
                .find(['?', '#'])
                .is_some_and(|q| before[..q].contains('/'))
            || before.find(['/', '?', '#']).is_some_and(|k| {
                let (name, port) = before[..k].rsplit_once(':').unwrap_or((&before[..k], ""));
                before.starts_with('[')
                    || (name.chars().all(name_char) && port.bytes().all(|c| c.is_ascii_digit()))
            })
    };
    if userinfo.is_some_and(unsure) {
        return SECRET.to_string();
    }
    let after = userinfo.map_or(rest, |at| &rest[at + 1..]);
    let (authority, tail) = after.split_at(after.find(['/', '?', '#']).unwrap_or(after.len()));
    let host = authority.rsplit('@').next().unwrap_or("");
    let checked = !scheme.is_empty() && (userinfo.is_some() || !authority.is_empty());
    // Behind a scheme the digits after the last `:` are a port, not a value the host's name assigns.
    let named = match host.rsplit_once(':') {
        Some((name, port)) if checked && is_port(port) => name,
        _ => host,
    };
    if (checked && !clean_host(host)) || !scan(named).is_empty() {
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
    // What is kept is read whole, as it is and decoded, as a code under its word, a key split over
    // segments, `+` and all, or a card written `4111%201111` reads as one there: the cut moves to
    // the segment the first one starts in. A long named path can read as a token and go whole,
    // and `/acme/code/pull/2957` loses its number: accepted costs.
    let raw = segments[..keep].join("/");
    let plain: Vec<String> = segments[..keep].iter().map(|s| decoded(s)).collect();
    let keep = [raw, plain.join("/")]
        .iter()
        .flat_map(|kept| {
            scan(kept)
                .into_iter()
                .map(|(r, _)| kept[..r.start].matches('/').count())
        })
        .fold(keep, usize::min);
    // Right after its host, the host's own name may announce a code, as `otp.` does.
    let before = format!("{host}/");
    let announced = plain.get(1).is_some_and(|first| {
        scan(&format!("{before}{first}"))
            .iter()
            .any(|(r, _)| r.start >= before.len())
    });
    let keep = if announced { keep.min(1) } else { keep };
    format!("{scheme}{host}{}", segments[..keep].join("/"))
}

/// A path segment as it reads: `+` a space and each `%XX` its byte, but a `/`, so the segments
/// stay where they were. Bytes that make no character read as a replacement character.
fn decoded(segment: &str) -> String {
    let mut out = Vec::with_capacity(segment.len());
    let mut b = segment.bytes();
    while let Some(c) = b.next() {
        let hex = b.clone().take(2).collect::<Vec<_>>();
        let byte = std::str::from_utf8(&hex)
            .ok()
            // A sign is no hex digit, though `from_str_radix` takes one. One digit is left only at
            // the end, where reading it as a byte moves no cut.
            .filter(|h| h.bytes().all(|c| c.is_ascii_hexdigit()))
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (c, byte) {
            (b'+', _) => out.push(b' '),
            (b'%', Some(x)) if x != b'/' => {
                // A line break would part a code from its word.
                out.push(if x == b'\n' { b' ' } else { x });
                b.nth(1);
            }
            _ => out.push(c),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The `@` ending userinfo: the last `@` before any whitespace, when the run before the first
/// holds a `:`, since a password may hold an `@`. An `@` opening a path segment after a clean
/// host (`localhost:5173/@vite/client`) is not one, unless another `@` follows it: then the first
/// may end a password, so it is userinfo, and `/@fs/x/@scope/pkg` is hidden, an accepted cost.
fn userinfo_at(rest: &str) -> Option<usize> {
    let run = &rest[..rest.find(char::is_whitespace).unwrap_or(rest.len())];
    run.find('@')
        .filter(|&at| {
            let before = &run[..at];
            let first_slash = before.find('/').unwrap_or(before.len());
            let path_at = before.ends_with('/')
                && clean_host(&before[..first_slash])
                && !before[first_slash..].contains(['"', '\'', '<', '>'])
                && !run[at + 1..].contains('@');
            before.contains(':') && !path_at
        })
        .and_then(|_| run.rfind('@'))
}

/// A port: digits only, no leading zero but in `0` itself, and no more than 65535, so a password
/// or a code of digits is never one.
fn is_port(p: &str) -> bool {
    p.bytes().all(|c| c.is_ascii_digit())
        && (p == "0" || !p.starts_with('0'))
        && p.parse::<u16>().is_ok()
}

fn clean_host(host: &str) -> bool {
    // Brackets hold an IPv6 address, with a zone, and a port after them if any.
    if let Some(bracketed) = host.strip_prefix('[') {
        return bracketed.split_once(']').is_some_and(|(ip, port)| {
            // A zone is a name of letters, digits and `.-_`; the host's scan reads it for a secret.
            let (ip, zone) = ip.split_once('%').unwrap_or((ip, "a"));
            let zone_ok = zone
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-_".contains(&c));
            ip.parse::<std::net::Ipv6Addr>().is_ok()
                && !zone.is_empty()
                && zone_ok
                && (port.is_empty() || port.strip_prefix(':').is_some_and(is_port))
        });
    }
    let (name, port) = host.rsplit_once(':').unwrap_or((host, "0"));
    !name.is_empty() && is_port(port) && name.chars().all(name_char)
}

fn name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '.' | '-' | '_')
}

/// How many segments survive when this one is the cut point: 1 keeps it, 0 drops it. A page
/// written into a segment, `data:` or `javascript:` at a word's start, is dropped as a token is.
fn cut_keeping(segment: &str) -> Option<usize> {
    let keyword = segment
        .split(['-', '_'])
        .any(|w| URL_KEYWORDS.iter().any(|k| w.eq_ignore_ascii_case(k)));
    let lower = segment.to_ascii_lowercase();
    let page = ["data:", "javascript:"].iter().any(|p| {
        lower
            .match_indices(p)
            .any(|(i, _)| starts_word(lower.as_bytes(), i))
    });
    if page || !scan(segment).is_empty() {
        return Some(0);
    }
    keyword.then_some(1)
}

fn url_stop(s: &str, from: usize) -> usize {
    s[from..]
        .find(|c: char| c.is_whitespace() || "\"'<>".contains(c))
        .map_or(s.len(), |k| from + k)
}

fn scheme_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "+-.".contains(c)
}

/// The title with each address blanked, with a byte that is neither a space nor a word so a value
/// that was an address still ends where the address did.
pub(super) fn blanked(s: &str, urls: &[Range<usize>]) -> String {
    let mut out = s.to_string();
    for url in urls {
        out.replace_range(url.clone(), &BLANK.to_string().repeat(url.len()));
    }
    out
}

/// Schemes a word glued before reads into, as `see` does in `seehttps://`.
const SCHEMES: &[&str] = &[
    "http", "https", "ftp", "sftp", "ssh", "ws", "wss", "file", "git",
];

/// Whether an address may start here: at the start of the title, or after a space, with only
/// opening brackets and quotes between, and its scheme word not a word run into a scheme.
fn free_start(s: &str, start: usize) -> bool {
    let word = s[start..]
        .split("://")
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let run_in = SCHEMES.iter().any(|k| {
        word.strip_suffix(k)
            .is_some_and(|w| w.ends_with(|c: char| c.is_ascii_alphanumeric()))
            && !SCHEMES.contains(&word.as_str())
    });
    let head = s[..start].trim_end_matches(|c| "([{<\"'“‘«".contains(c));
    !run_in && (head.is_empty() || head.ends_with(char::is_whitespace))
}

/// The addresses in a title, or none when any is glued to text before it, as `password:https://`,
/// `admin:pw@jdbc:postgresql://` or `a/data:,x` are: then the title is hidden whole, whatever the
/// glued text holds, so `view-source:` and `URL:` titles go too, an accepted cost.
pub(super) fn find_urls(s: &str) -> Option<Vec<Range<usize>>> {
    let mut urls = Vec::new();
    let mut at = 0;
    while let Some(i) = s[at..].find("://") {
        let sep = at + i;
        let start = s[..sep].trim_end_matches(scheme_char).len();
        let host = sep + 3 + userinfo_at(&s[sep + 3..]).map_or(0, |k| k + 1);
        let stop = url_stop(s, host);
        // Userinfo right before an address is left to it, which takes it as glued, so a value
        // named before still reads past that address. A `://` with no name after it is none.
        let userinfo = host > sep + 3
            && !s[host..stop]
                .trim_start_matches(scheme_char)
                .strip_prefix("://")
                .is_some_and(|name| name.contains(char::is_alphanumeric));
        at = stop;
        // Trailing punctuation is the sentence's, and a `]` is the address's only when it closes
        // a `[` in it, as a bracketed IPv6 host does.
        let mut url = &s[start..stop];
        while let Some(c) = url.chars().next_back() {
            let stray = c == ']' && url.matches(']').count() > url.matches('[').count();
            if !(stray || ".,;:!?)}”’".contains(c)) {
                break;
            }
            url = &url[..url.len() - c.len_utf8()];
        }
        let end = start + url.len();
        // A `://` that is no address is read past, not the token it is in; userinfo can make one.
        if (start < sep || s[..sep].ends_with('@') || userinfo) && end > sep + 3 {
            if !free_start(s, start) {
                return None;
            }
            urls.push(start..end);
        } else {
            at = sep + 3;
        }
    }
    // A page written into its address has spaces in it, so it runs to the end of its line.
    let lower = s.to_ascii_lowercase();
    // By the end of its line, where a page starts: the first on a line holds those after it, and
    // each one more would have the line scanned again.
    let mut pages = BTreeMap::new();
    for scheme in ["data:", "javascript:"] {
        for (i, m) in lower.match_indices(scheme) {
            let line_end = s[i..].find('\n').map_or(s.len(), |k| i + k);
            let rest = &s[i + m.len()..line_end];
            let word = rest.split(char::is_whitespace).next().unwrap_or("");
            // Script glued to its scheme reads as one by a call, a statement or an assignment on
            // its line, or a property, an encoded call or a template in its first word, and a data:
            // page may start after a space.
            // Both err toward hiding, `JavaScript:The Good Parts (2nd edition)` and `Raw data:
            // video, 2024 totals` go; script after a space or a quote is kept. Accepted costs.
            let page = if scheme == "data:" {
                data_shaped(rest.trim_start())
            } else {
                !word.is_empty()
                    && (rest.contains(['(', ';', '=']) || word.contains(['.', '%', '`']))
            };
            if page && starts_word(s.as_bytes(), i) {
                if !free_start(s, i) {
                    return None;
                }
                let first = pages.entry(line_end).or_insert(i);
                *first = i.min(*first);
            }
        }
    }
    urls.extend(pages.into_iter().map(|(end, start)| start..end));
    Some(urls)
}

/// Whether the line after `data:` reads as a page: a media type such as `text/plain`, then any
/// `;` parameters, spaces allowed around each `;` and before the `,` that opens the data; or the
/// `,` alone.
fn data_shaped(line: &str) -> bool {
    let Some((head, _)) = line.split_once(',') else {
        return false;
    };
    let mut parts = head.split(';');
    let media = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    let parameters: Vec<&str> = parts.map(str::trim).collect();
    if media.contains(char::is_whitespace)
        || parameters.iter().any(|p| p.contains(char::is_whitespace))
    {
        return false;
    }
    media.is_empty()
        || media.contains('/')
        || MEDIA_TYPES.contains(&media.as_str())
        || parameters.iter().any(|p| p.eq_ignore_ascii_case("base64"))
}

#[cfg(test)]
mod tests {
    use super::find_urls;

    #[test]
    fn a_line_holds_one_page() {
        let title = "data:, data:, javascript:x() data:,\ndata:,";
        assert_eq!(find_urls(title), Some(vec![0..35, 36..42]));
    }
}
