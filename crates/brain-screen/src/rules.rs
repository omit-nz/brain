//! What gates a window beyond the probe's own answers: the person's never list, the catalogue's
//! sensitive entries they turned on, and the client directory. Any of the three that cannot be
//! read gates every window until it reads again.

use std::collections::BTreeSet;
use std::path::{Component, Path};

use brain_hours::{Directory, fold, fold_letters};
use brain_note::norm::{self, normalise, within};
use brain_note::script::written_unspaced;
use brain_note::{MAX_NOTE_BYTES, Split, floor, kept_from_ai};
use brain_platform::screen::{
    AppKind, Os, app_kind, domain_rule_matches, host_in_letters, normalise_host, site_kind,
    split_web_url,
};
use unicode_general_category::{GeneralCategory, get_general_category};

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
    /// Private folders whose names fold to no word (symbols alone), as [`as_written`] gives them.
    marks: Vec<String>,
    /// Private folders given as a full path, as [`normalise`] gives them.
    folder_paths: Vec<String>,
    /// Every never client's names, domains and contacts, from its row and the directory, as
    /// [`words`] gives them.
    clients: Vec<String>,
    /// The never clients' names that fold to no word, as [`as_written`] gives them.
    client_marks: Vec<String>,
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
            client_marks: Vec::new(),
            domains: Vec::new(),
            apps_on: Vec::new(),
            sites_on: Vec::new(),
        };
        for row in never {
            match row.kind {
                Kind::App => rules.apps.push(row.key),
                Kind::Site => rules.sites.push(row.key),
                Kind::Folder => {
                    // A blank folder row, written past the store, names nothing: unreadable.
                    if row.key.trim().is_empty() {
                        return Err(Unreadable { what: "never" });
                    }
                    let folder = unstarred(&row.key);
                    if Path::new(folder).is_absolute() {
                        // A path with no comparable form would hold nothing, silently.
                        let path = normalise(Path::new(folder));
                        rules
                            .folder_paths
                            .push(path.ok_or(Unreadable { what: "never" })?);
                    }
                    // A folder given as a path is found by its own name too, as a title gives it.
                    let last = folder.trim_end_matches(['/', '\\']).rsplit(['/', '\\']);
                    for name in [row.key.as_str()].into_iter().chain(last.take(1)) {
                        found_by(name, &mut rules.folders, &mut rules.marks);
                    }
                }
                Kind::Client => {
                    let mut said = row.names;
                    if let Some(c) = directory.client(&row.key) {
                        let now = [&c.name].into_iter().chain(&c.domains).chain(&c.contacts);
                        said.extend(now.cloned());
                    }
                    let hosts: Vec<String> = said.iter().filter_map(|n| host(n)).collect();
                    let count = |r: &Rules| r.clients.len() + r.client_marks.len();
                    let before = count(&rules);
                    // A domain typed as an address or under www is found in a title by its host,
                    // in ASCII and in the letters it stands for.
                    let letters: Vec<String> = hosts.iter().map(|h| host_in_letters(h)).collect();
                    for name in said.iter().chain(&hosts).chain(&letters) {
                        found_by(name, &mut rules.clients, &mut rules.client_marks);
                    }
                    rules.domains.extend(hosts);
                    // A client row that names nothing would gate nothing, silently.
                    if count(&rules) == before {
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
        let folded = readings(text);
        let written = as_written(text);
        let any = |words: &[String], marks: &[String]| {
            words
                .iter()
                .any(|w| folded.iter().any(|f| f.contains(w.as_str())))
                || marks.iter().any(|m| written.contains(m.as_str()))
        };
        if any(&self.clients, &self.client_marks) {
            Some(Gated::Client)
        } else if any(&self.folders, &self.marks) {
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
        // A note by its name as written or as it resolves: a store may keep it under a hash.
        let md = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("md"));
        let note = md(doc) || md(&real);
        let no_ai = (note && no_ai(&real)).then_some(Gated::Folder);
        self.under(&real).or(no_ai)
    }

    fn under(&self, path: &Path) -> Option<Gated> {
        let named: Vec<Gated> = (own_parts(path).components())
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
        let inside = |f: &String| at.as_deref().is_some_and(|p| within(p, f));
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

/// `path` without the `/private` that resolving macOS's own links puts before `tmp`, `var` and
/// `etc`: no part of a name the person gave.
fn own_parts(path: &Path) -> &Path {
    let system = |rest: &&Path| ["tmp", "var", "etc"].iter().any(|d| rest.starts_with(d));
    let linked = path.strip_prefix("/private").ok().filter(system);
    linked.filter(|_| cfg!(target_os = "macos")).unwrap_or(path)
}

/// Whether a note is held back: tagged no-ai, too large to read, or unreadable. A large one is
/// not read at all.
fn no_ai(doc: &Path) -> bool {
    if !std::fs::metadata(doc).is_ok_and(|m| m.len() <= MAX_NOTE_BYTES) {
        return true;
    }
    std::fs::read_to_string(doc).map_or(true, |text| kept_from_ai(&Split::parse(&text)))
}

/// A folder key without a trailing `/*` or `/**`, which say what is under it. The separator stays,
/// so a root stays one.
fn unstarred(mut key: &str) -> &str {
    loop {
        let cut = key.trim_end_matches(['/', '\\']);
        let bare = cut.trim_end_matches('*');
        if bare.len() == cut.len() || !bare.ends_with(['/', '\\']) {
            return key;
        }
        key = bare;
    }
}

/// Every way `text` folds: a sign that decomposes to letters as a space or as those letters, and
/// a character that shows as nothing (a soft hyphen, a zero width space) as a space or not there.
fn readings(text: &str) -> BTreeSet<String> {
    let shown = text.replace(|c| get_general_category(c) == GeneralCategory::Format, "");
    [text, &shown]
        .iter()
        .flat_map(|t| [fold(t), fold_letters(t)])
        .map(|f| scripts_apart(&f))
        .collect()
}

/// `text` as a name with no word is compared: as written, in either Unicode form, without the
/// selectors that only choose how a symbol is drawn.
fn as_written(text: &str) -> String {
    norm::fold(text).replace(|c| matches!(c, '\u{fe00}'..='\u{fe0f}'), "")
}

/// A name as it is found in folded text: a reading of it, with a space on each side that a word
/// ends, and none beside a script written without spaces, so it is found whole. `None` for a
/// reading with no word.
fn words(folded: &str) -> Option<String> {
    let words = folded.trim();
    if words.is_empty() {
        return None;
    }
    let start = if words.starts_with(written_unspaced) {
        ""
    } else {
        " "
    };
    // A Korean particle is written against the name before it.
    let end = if words.ends_with(|c| written_unspaced(c) || hangul(c)) {
        ""
    } else {
        " "
    };
    Some(format!("{start}{words}{end}"))
}

/// The host a client's domain covers, however it was typed: an address, `*.` or `.` before
/// it, or `www.`. `None` for a name or a contact.
fn host(name: &str) -> Option<String> {
    let name = name.trim().trim_start_matches('@');
    let host = match split_web_url(name) {
        Some((host, _)) => host,
        None => normalise_host(name.split('/').next()?),
    };
    let host = host.trim_start_matches("*.").trim_start_matches('.');
    let host = host.strip_prefix("www.").unwrap_or(host);
    host.contains('.').then(|| host.to_string())
}

/// Folded text with a space wherever scripts written without spaces, Hangul and the rest meet, so
/// a name written against kana, Han or a Korean particle (`Kea Joineryの見積`) ends at a word as
/// it would at a space, and none between two letters of a script written without spaces, which
/// are written with a space or without.
fn scripts_apart(folded: &str) -> String {
    let mut out = String::with_capacity(folded.len());
    let mut was: Option<(bool, bool)> = None;
    let mut gap = false;
    for c in folded.chars() {
        if c == ' ' {
            gap = true;
            continue;
        }
        let now = (written_unspaced(c), hangul(c));
        let kept = gap && !(was.is_some_and(|w| w.0) && now.0);
        if kept || (!gap && was.is_some_and(|w| w != now)) {
            out.push(' ');
        }
        out.push(c);
        (was, gap) = (Some(now), false);
    }
    if gap {
        out.push(' ');
    }
    out
}

/// A name's words, or when it has none, its symbols as written. One Latin letter or digit of a
/// longer name (`C++`, `A+`) is no word of it, or it would gate every `main.c`.
fn found_by(name: &str, words_of: &mut Vec<String>, marks: &mut Vec<String>) {
    let written = as_written(name.trim());
    let lone = |w: &String| w.trim().len() == 1 && written.chars().count() > 1;
    let found: Vec<String> = (readings(name).iter())
        .filter_map(|f| words(f))
        .filter(|w| !lone(w))
        .collect();
    if found.is_empty() && !written.is_empty() {
        marks.push(written);
    }
    words_of.extend(found);
}

/// Hangul as it folds: a syllable decomposes to the jamo, and the extended jamo of Old Korean
/// have no decomposition.
fn hangul(c: char) -> bool {
    matches!(c as u32, 0x1100..=0x11FF | 0xA960..=0xA97F | 0xD7B0..=0xD7FF)
}
