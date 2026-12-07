/// A host as it is compared: no port, no closing dot, lowercase.
pub fn normalise_host(host: &str) -> String {
    let host = match host.rsplit_once(':') {
        Some((h, port)) if !h.contains(':') && port.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => host,
    };
    host.trim_end_matches('.').to_ascii_lowercase()
}

/// Whether `host` is `rule` or a host under it.
pub fn domain_rule_matches(rule: &str, host: &str) -> bool {
    let rule = normalise_host(rule);
    let host = normalise_host(host);
    host.strip_suffix(&rule)
        .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}

/// The host and path of a web page's address, without its query; `None` for any other address.
pub fn split_web_url(url: &str) -> Option<(String, &str)> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://")?;
    if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") {
        return None;
    }
    let rest = &rest[..rest.find(['?', '#']).unwrap_or(rest.len())];
    let (authority, path) = rest.split_at(rest.find(['/', '\\']).unwrap_or(rest.len()));
    let host = authority.rsplit('@').next()?.split(':').next()?;
    Some((host.trim_end_matches('.').to_ascii_lowercase(), path))
}
