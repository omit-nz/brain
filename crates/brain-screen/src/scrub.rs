//! Stand-in for Task 5a's scrub: a title is kept whole and an address keeps its host and path,
//! never its query.

use brain_platform::screen::split_web_url;

pub fn scrub_title(s: &str) -> String {
    s.trim().to_string()
}

pub fn scrub_url(url: &str) -> String {
    match split_web_url(url) {
        Some((host, path)) => format!("{host}{path}"),
        None => String::new(),
    }
}
