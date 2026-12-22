//! What gates a window beyond the probe's own answers: the person's never list, the catalogue's
//! sensitive entries they turned on, and the client directory. Any of the three that cannot be
//! read gates every window until it reads again.

use std::path::{Component, Path};

use brain_hours::Directory;
use brain_note::{MAX_NOTE_BYTES, Split, floor, kept_from_ai};
use brain_platform::screen::{AppKind, Os, app_kind, domain_rule_matches, site_kind};

use crate::gate::Gated;
use crate::store::Store;
use crate::types::{Kind, Never};

/// What the rules read from the screen store.
pub trait Lists {
    fn never(&self) -> anyhow::Result<Vec<Never>>;
    /// The catalogue's sensitive entries the person turned on: [`Kind::App`] with an app id,
    /// [`Kind::Site`] with a host.
    fn sensitive_on(&self) -> anyhow::Result<Vec<(Kind, String)>>;
}

impl Lists for Store {
    fn never(&self) -> anyhow::Result<Vec<Never>> {
        Store::never(self)
    }

    fn sensitive_on(&self) -> anyhow::Result<Vec<(Kind, String)>> {
        Store::sensitive_on(self)
    }
}

/// The source that could not be read: `never`, `catalogue` or `directory`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unreadable {
    pub what: &'static str,
}

#[derive(Debug)]
pub struct Rules {
    apps: Vec<String>,
    sites: Vec<String>,
    folders: Vec<String>,
    /// Every never client's names, domains and contacts, from its row and the directory.
    clients: Vec<String>,
    apps_on: Vec<String>,
    sites_on: Vec<String>,
}

impl Rules {
    /// `directory` is the client directory as it was read, or why it could not be.
    pub fn load(
        store: &(impl Lists + ?Sized),
        directory: &anyhow::Result<Directory>,
    ) -> Result<Rules, Unreadable> {
        let never = store.never().map_err(|_| Unreadable { what: "never" })?;
        let on = (store.sensitive_on()).map_err(|_| Unreadable { what: "catalogue" })?;
        let directory = directory
            .as_ref()
            .map_err(|_| Unreadable { what: "directory" })?;
        let mut rules = Rules {
            apps: Vec::new(),
            sites: Vec::new(),
            folders: Vec::new(),
            clients: Vec::new(),
            apps_on: Vec::new(),
            sites_on: Vec::new(),
        };
        for row in never {
            match row.kind {
                Kind::App => rules.apps.push(row.key),
                Kind::Site => rules.sites.push(row.key),
                Kind::Folder => rules.folders.push(row.key),
                Kind::Client => {
                    if let Some(c) = directory.client(&row.key) {
                        let now = [&c.name].into_iter().chain(&c.domains).chain(&c.contacts);
                        rules.clients.extend(now.cloned());
                    }
                    rules.clients.extend(row.names);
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
        rules.clients.retain(|n| !n.trim().is_empty());
        rules.folders.retain(|n| !n.trim().is_empty());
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

    pub(crate) fn title(&self, title: &str) -> Option<Gated> {
        if self.clients.iter().any(|c| names(title, c)) {
            Some(Gated::Client)
        } else if self.folders.iter().any(|f| names(title, f)) {
            Some(Gated::Folder)
        } else {
            None
        }
    }

    /// A file under a folder named for a never client, under a private folder or one whose
    /// floor shuts out any seat, or a note tagged no-ai. A note that cannot be read is gated,
    /// since a missed tag lets it out.
    pub(crate) fn document(&self, doc: &Path) -> Option<Gated> {
        let folders = doc.parent().into_iter().flat_map(Path::components);
        let client = folders.into_iter().any(|c| match c {
            Component::Normal(name) => {
                // A slug folder writes a name's spaces as - or _, so both sides are read with
                // them as spaces, beside the names as written.
                let name = name.to_string_lossy();
                let slug = spaced(&name);
                (self.clients.iter())
                    .any(|client| names(&name, client) || names(&slug, &spaced(client)))
            }
            _ => false,
        });
        if client {
            return Some(Gated::Client);
        }
        let private = doc.components().any(|c| match c {
            Component::Normal(name) => {
                let name = name.to_string_lossy();
                self.folders
                    .iter()
                    .any(|f| f.trim().eq_ignore_ascii_case(&name))
            }
            _ => false,
        }) || self.folders.iter().any(|f| doc.starts_with(f));
        // Every floor counts here, whatever the floors' master gate says: a gated window costs
        // capture, never privacy.
        let floored = doc
            .ancestors()
            .skip(1)
            .any(|dir| !floor::read(dir).is_open());
        let note = doc
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("md"));
        (private || floored || (note && no_ai(doc))).then_some(Gated::Folder)
    }

    pub(crate) fn site(&self, host: &str, path: &str) -> Option<Gated> {
        let rule = |key: &String| domain_rule_matches(key.split('/').next().unwrap_or(key), host);
        if self.sites.iter().any(rule) {
            return Some(Gated::Never(Kind::Site));
        }
        if site_kind(host, path).is_some() && !self.sites_on.iter().any(rule) {
            return Some(Gated::Sensitive);
        }
        let domain = |c: &&String| !c.contains(|ch: char| ch.is_whitespace() || ch == '@');
        let client = self.clients.iter().filter(domain).any(rule);
        client.then_some(Gated::Client)
    }
}

fn no_ai(doc: &Path) -> bool {
    let small = std::fs::metadata(doc).is_ok_and(|m| m.len() <= MAX_NOTE_BYTES);
    match std::fs::read_to_string(doc) {
        Ok(text) if small => kept_from_ai(&Split::parse(&text)),
        _ => true,
    }
}

/// `text` with - and _ read as spaces.
fn spaced(text: &str) -> String {
    text.replace(['-', '_'], " ")
}

/// Whether `text` holds `name` whole, in any case: not as part of a longer word.
fn names(text: &str, name: &str) -> bool {
    let text = text.to_lowercase();
    let name = name.trim().to_lowercase();
    text.match_indices(&name).any(|(at, _)| {
        !text[..at].ends_with(char::is_alphanumeric)
            && !text[at + name.len()..].starts_with(char::is_alphanumeric)
    })
}
