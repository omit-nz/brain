//! What gates a window beyond the probe's own answers: the person's never list, the catalogue's
//! sensitive entries they turned on, and the client directory. Any of the three that cannot be
//! read gates every window until it reads again.

use std::path::{Component, Path};

use brain_hours::{Directory, fold};
use brain_note::norm::normalise;
use brain_note::script::written_unspaced;
use brain_note::{MAX_NOTE_BYTES, Split, floor, kept_from_ai};
use brain_platform::screen::{
    AppKind, Os, app_kind, domain_rule_matches, normalise_host, site_kind, split_web_url,
};

use crate::gate::Gated;
use crate::store::Store;
use crate::types::Kind;

/// The source that could not be read: `never`, `catalogue` or `directory`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unreadable {
    pub what: &'static str,
}

#[derive(Debug)]
pub struct Rules {
    apps: Vec<String>,
    sites: Vec<String>,
    /// Private folders' names, as [`words`] gives them.
    folders: Vec<String>,
    /// Private folders whose names fold to no word (symbols alone), in lower case as written.
    marks: Vec<String>,
    /// Private folders given as a full path, as [`normalise`] gives them.
    folder_paths: Vec<String>,
    /// Every never client's names, domains and contacts, from its row and the directory, as
    /// [`words`] gives them.
    clients: Vec<String>,
    /// The never clients' domains, each as the host it covers.
    domains: Vec<String>,
    apps_on: Vec<String>,
    sites_on: Vec<String>,
}

impl Rules {
    /// `directory` is the client directory as it was read, or why it could not be.
    pub fn load(store: &Store, directory: &anyhow::Result<Directory>) -> Result<Rules, Unreadable> {
        let never = store.never().map_err(|_| Unreadable { what: "never" })?;
        let on = store
            .sensitive_on()
            .map_err(|_| Unreadable { what: "catalogue" })?;
        let unreadable = Unreadable { what: "directory" };
        let directory = directory.as_ref().map_err(|_| unreadable)?;
        let mut rules = Rules {
            apps: Vec::new(),
            sites: Vec::new(),
            folders: Vec::new(),
            marks: Vec::new(),
            folder_paths: Vec::new(),
            clients: Vec::new(),
            domains: Vec::new(),
            apps_on: Vec::new(),
            sites_on: Vec::new(),
        };
        for row in never {
            match row.kind {
                Kind::App => rules.apps.push(row.key),
                Kind::Site => rules.sites.push(row.key),
                Kind::Folder => {
                    if Path::new(&row.key).is_absolute() {
                        rules.folder_paths.extend(normalise(Path::new(&row.key)));
                    }
                    // A name with no word is found as it is written, never dropped.
                    match words(&row.key) {
                        Some(w) => rules.folders.push(w),
                        None if row.key.trim().is_empty() => {}
                        None => rules.marks.push(row.key.trim().to_lowercase()),
                    }
                }
                Kind::Client => {
                    let mut said = row.names;
                    if let Some(c) = directory.client(&row.key) {
                        let now = [&c.name].into_iter().chain(&c.domains).chain(&c.contacts);
                        said.extend(now.cloned());
                    }
                    let hosts: Vec<String> = said.iter().filter_map(|n| host(n)).collect();
                    let before = rules.clients.len();
                    // A domain typed as an address or under www is found in a title by its host.
                    let named = said.iter().chain(&hosts).filter_map(|n| words(n));
                    rules.clients.extend(named);
                    rules.domains.extend(hosts);
                    // A client row that names nothing would gate nothing, silently.
                    if rules.clients.len() == before {
                        return Err(unreadable);
                    }
                }
            }
        }
        for (kind, key) in on {
            match kind {
                Kind::App => rules.apps_on.push(key),
                Kind::Site => rules.sites_on.push(key),
                Kind::Client | Kind::Folder => {}
            }
        }
        Ok(rules)
    }

    /// Whether the app's windows hold web pages whose address is read.
    pub(crate) fn browser(&self, id: &str) -> bool {
        matches!(app_kind(Os::HERE, id), Some(AppKind::Browser(_)))
    }

    pub(crate) fn catalogued(&self, id: &str) -> bool {
        app_kind(Os::HERE, id).is_some()
    }

    pub(crate) fn app(&self, id: &str) -> Option<Gated> {
        if self.apps.iter().any(|a| a.eq_ignore_ascii_case(id)) {
            return Some(Gated::Never(Kind::App));
        }
        let sensitive = app_kind(Os::HERE, id).is_some_and(|k| !k.on_by_default());
        let on = self.apps_on.iter().any(|a| a.eq_ignore_ascii_case(id));
        (sensitive && !on).then_some(Gated::Sensitive)
    }

    /// A never client, else a private folder, named in `text`.
    pub(crate) fn title(&self, text: &str) -> Option<Gated> {
        let folded = scripts_apart(&fold(text));
        let any = |list: &[String]| list.iter().any(|w| folded.contains(w.as_str()));
        let written = text.to_lowercase();
        if any(&self.clients) {
            Some(Gated::Client)
        } else if any(&self.folders) || self.marks.iter().any(|m| written.contains(m.as_str())) {
            Some(Gated::Folder)
        } else {
            None
        }
    }

    /// A file or folder named for a never client or a private folder, or under one, or under a
    /// floor that shuts out any seat, or a note tagged no-ai. A link is followed: the path is
    /// checked as written and as it resolves, and one that does not resolve is gated, as is a
    /// note that cannot be read, since a missed tag lets it out.
    pub(crate) fn document(&self, doc: &Path) -> Option<Gated> {
        if let Some(gated) = self.under(doc) {
            return Some(gated);
        }
        let Ok(real) = doc.canonicalize() else {
            return Some(Gated::Folder);
        };
        let note = real
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("md"));
        let no_ai = (note && no_ai(&real)).then_some(Gated::Folder);
        self.under(&real).or(no_ai)
    }

    fn under(&self, path: &Path) -> Option<Gated> {
        let named: Vec<Gated> = (path.components())
            .filter_map(|c| match c {
                Component::Normal(name) => self.title(&name.to_string_lossy()),
                _ => None,
            })
            .collect();
        // A client gates before a folder, wherever each is on the path.
        if named.contains(&Gated::Client) {
            return Some(Gated::Client);
        }
        let at = normalise(path);
        let inside =
            |f: &String| (at.as_ref()).is_some_and(|p| p == f || p.starts_with(&format!("{f}/")));
        // Every floor counts here, whatever the floors' master gate says: a gated window costs
        // capture, never privacy. A folder's own floor counts; a file has none.
        let first = usize::from(!path.is_dir());
        let floored = (path.ancestors().skip(first)).any(|d| !floor::read(d).is_open());
        let private = !named.is_empty() || self.folder_paths.iter().any(inside);
        (private || floored).then_some(Gated::Folder)
    }

    pub(crate) fn site(&self, host: &str, path: &str) -> Option<Gated> {
        let rule = |key: &String| domain_rule_matches(key.split('/').next().unwrap_or(key), host);
        if self.sites.iter().any(rule) {
            return Some(Gated::Never(Kind::Site));
        }
        if site_kind(host, path).is_some() && !self.sites_on.iter().any(rule) {
            return Some(Gated::Sensitive);
        }
        let client = self.domains.iter().any(|d| domain_rule_matches(d, host));
        client.then_some(Gated::Client)
    }
}

/// Whether a note is held back: tagged no-ai, too large to read, or unreadable. A large one is
/// not read at all.
fn no_ai(doc: &Path) -> bool {
    if !std::fs::metadata(doc).is_ok_and(|m| m.len() <= MAX_NOTE_BYTES) {
        return true;
    }
    std::fs::read_to_string(doc).map_or(true, |text| kept_from_ai(&Split::parse(&text)))
}

/// A name as it is found in folded text: its words folded as hours folds a title, with a space
/// on each side that a word ends, and none beside a script written without spaces, so it is
/// found whole. `None` for a name that folds to no word.
fn words(name: &str) -> Option<String> {
    let folded = scripts_apart(&fold(name));
    let words = folded.trim();
    if words.is_empty() {
        return None;
    }
    let start = if words.starts_with(written_unspaced) {
        ""
    } else {
        " "
    };
    let end = if words.ends_with(written_unspaced) {
        ""
    } else {
        " "
    };
    Some(format!("{start}{words}{end}"))
}

/// The host a client's domain covers, however it was typed: an address, `*.` or `.` before
/// it, or `www.`. `None` for a name or a contact.
fn host(name: &str) -> Option<String> {
    let name = name.trim();
    if name.contains(char::is_whitespace) || name.contains('@') {
        return None;
    }
    let host = match split_web_url(name) {
        Some((host, _)) => host,
        None => normalise_host(name.split('/').next()?),
    };
    let host = host.trim_start_matches("*.").trim_start_matches('.');
    let host = host.strip_prefix("www.").unwrap_or(host);
    host.contains('.').then(|| host.to_string())
}

/// Folded text with a space wherever a script written without spaces meets another, so a name
/// written against kana or Han (`Kea Joineryの見積`) ends at a word as it would at a space.
fn scripts_apart(folded: &str) -> String {
    let mut out = String::with_capacity(folded.len());
    let mut was: Option<bool> = None;
    for c in folded.chars() {
        let now = (c != ' ').then(|| written_unspaced(c));
        if now.is_some() && was.is_some() && now != was {
            out.push(' ');
        }
        out.push(c);
        was = now;
    }
    out
}
