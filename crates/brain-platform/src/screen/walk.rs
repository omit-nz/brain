use super::LinkKind;
use std::time::Instant;

pub trait AxNode {
    fn role(&self) -> Option<String>;
    fn subrole(&self) -> Option<String>;
    fn text(&self) -> Option<String>;
    fn url(&self) -> Option<String>;
    fn children(&self) -> Option<Vec<Self>>
    where
        Self: Sized;
}

pub enum Search<N> {
    Found(N),
    Absent,
    Unknown,
}

pub fn find<N: AxNode>(root: N, role: &str, max_nodes: usize) -> Search<N> {
    let mut queue = std::collections::VecDeque::from([root]);
    let mut seen = 0;
    while let Some(node) = queue.pop_front() {
        seen += 1;
        if seen > max_nodes {
            return Search::Unknown;
        }
        match node.role() {
            None => return Search::Unknown,
            Some(r) if r == role => return Search::Found(node),
            Some(_) => match node.children() {
                Some(children) => queue.extend(children),
                None => return Search::Unknown,
            },
        }
    }
    Search::Absent
}

#[derive(Clone, Copy, Debug)]
pub struct WalkBudget {
    pub max_nodes: usize,
    pub deadline: Instant,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowText {
    pub text: String,
    pub links: Vec<(LinkKind, String)>,
    /// A text or password field has focus, so the pixels may show what the walk skipped.
    pub field_focused: bool,
}

const SECURE: &str = "AXSecureTextField";
pub(crate) const SKIPPED: &[&str] = &[SECURE, "AXTextField"];
const TEXT_ROLES: &[&str] = &["AXStaticText", "AXTextArea"];

pub fn walk<N: AxNode>(
    root: &N,
    budget: &WalkBudget,
    collect_links_for: Option<&str>,
) -> WindowText {
    let mut out = WindowText::default();
    let mut pieces: Vec<String> = Vec::new();
    let mut stack: Vec<N> = Vec::new();
    let mut visited = 0;
    let mut next = Some(root);
    let mut owned;

    while let Some(node) = next {
        if visited >= budget.max_nodes || Instant::now() >= budget.deadline {
            break;
        }
        visited += 1;

        let readable = node.role().filter(|r| !SKIPPED.contains(&r.as_str()));
        if let Some(role) = readable.filter(|_| node.subrole().as_deref() != Some(SECURE)) {
            let text = TEXT_ROLES
                .contains(&role.as_str())
                .then(|| node.text())
                .flatten()
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty());
            if let Some(domain) = collect_links_for.filter(|_| role == "AXLink") {
                if let Some(link) = node.url().and_then(|u| link_key(domain, &u)) {
                    if !out.links.contains(&link) {
                        out.links.push(link);
                    }
                }
            }
            let whole_area = role == "AXTextArea" && text.is_some();
            pieces.extend(text);
            if !whole_area {
                stack.extend(node.children().unwrap_or_default().into_iter().rev());
            }
        }

        owned = stack.pop();
        next = owned.as_ref();
    }

    out.text = pieces.join("\n");
    out
}

fn link_key(domain: &str, url: &str) -> Option<(LinkKind, String)> {
    let (host, path) = split_web_url(url)?;
    if !on_domain(&host, domain) {
        return None;
    }
    let mut parts = path.split('/').filter(|p| !p.is_empty());
    let section = parts.next()?.to_ascii_lowercase();
    let slug = parts.next()?;
    let kind = match section.as_str() {
        "in" => LinkKind::Profile,
        "company" | "school" | "showcase" => LinkKind::Company,
        _ => return None,
    };
    Some((
        kind,
        format!(
            "{domain}/{section}/{}",
            percent_decode(slug)?.to_lowercase()
        ),
    ))
}

#[cfg(target_os = "macos")]
pub(crate) fn url_on_domain(url: &str, domain: &str) -> bool {
    split_web_url(url).is_some_and(|(host, _)| on_domain(&host, domain))
}

fn on_domain(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{domain}"))
}

pub(crate) fn split_web_url(url: &str) -> Option<(String, &str)> {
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

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}
