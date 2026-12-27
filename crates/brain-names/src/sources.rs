//! Where the names come from: the sources `names.toml` configures and the lists of one call.
//! Every file of a source is in its one matcher. What is said of a source that cannot be used
//! holds the source as written, never a name, a folder a `*` stands for or a path found.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use anyhow::{anyhow, bail};
use serde::Deserialize;

use crate::git::{self, NoCommit};
use crate::list::{BREAKS, Names, Unusable, entry_form};
use crate::paths::expand;
use crate::records::{Record, Records, by_value, key, legal_alone, unnamed};

/// The file of brain's config folder that configures the sources.
pub const SOURCES_FILE: &str = "names.toml";

const NO_ENTRY: &str = "has a file that holds no name";
const NUL: &str = "has a file that holds a NUL byte";
const UNREADABLE: &str = "has a file that is missing or cannot be read as UTF-8";
const STAR: &str = "may hold one `*`, as a whole part that is not the last";
const NOTHING: &str = "matches no folder, or its folder cannot be listed";
const LINK: &str = "meets a link, a submodule or something that is not a plain file";
const RELATIVE: &str = "is not a full path";
const NO_COMMIT: &str = "has a ref that names no commit of a repo there";
const GIT_FAILED: &str = "cannot be read by git";
const AMBIGUOUS: &str = "has a ref or short id that more than one thing goes by";
const STAND_IN: &str = "has a file that is a Git LFS pointer or encrypted, not the list";
/// How a stored form that stands in for a file begins: a Git LFS pointer, then the encrypted
/// forms of transcrypt (`Salted__` in base64), Ansible Vault, age and PGP. git-crypt's holds a NUL.
const STAND_INS: [&str; 6] = [
    "version https://git-lfs.github.com/spec/",
    "U2FsdGVkX1",
    "$ANSIBLE_VAULT;",
    "-----BEGIN AGE ENCRYPTED FILE-----",
    "age-encryption.org/",
    "-----BEGIN PGP MESSAGE-----",
];

/// What one call asks for.
pub struct Wanted<'a> {
    /// brain's config folder, or None to read the lists alone.
    pub config: Option<&'a Path>,
    pub lists: &'a [PathBuf],
    /// One more rev every `git` source that has it is read at.
    pub rev: Option<&'a str>,
    /// Called only where a source is `records = true`.
    pub records: Records<'a>,
}

/// One configured source or `--list` path.
pub struct Source {
    /// As it is written.
    pub shown: String,
    /// Every name of every file of it, or why it cannot be used.
    pub names: Result<Names, &'static str>,
    /// Each configured value that gives an entry, before `except`, as the source holds it and
    /// trimmed. None for a `--list` path, and none from the rev `--ref` adds.
    pub values: Vec<String>,
    /// Contacts of client records that gave no name.
    pub(crate) unnamed: usize,
}

impl Source {
    fn new(shown: String, loaded: Loaded) -> Source {
        let (names, values) = match loaded {
            Ok((names, values)) => (Ok(names), values),
            Err(why) => (Err(why), Vec::new()),
        };
        Source {
            shown,
            names,
            values,
            unnamed: 0,
        }
    }

    /// What to say of the contacts that gave no name, without saying which.
    pub fn gap(&self) -> Option<String> {
        let count = self.unnamed;
        let contacts = if count == 1 { "contact" } else { "contacts" };
        (count > 0).then(|| {
            format!(
                "{}: {count} {contacts} gave no name; a name is read only from a contact written \
                 as Name <address>",
                self.shown
            )
        })
    }
}

/// Names and the values they came from.
type Loaded = Result<(Names, Vec<String>), &'static str>;

fn trimmed(value: &str) -> String {
    value
        .trim_matches(|c: char| c == '\u{feff}' || c.is_whitespace())
        .to_string()
}

fn values(names: &Names) -> Vec<String> {
    names.entries.iter().map(|entry| trimmed(entry)).collect()
}

/// `--ref` was asked and no `git` source is configured.
#[derive(Debug)]
pub struct NoGitSource;

impl fmt::Display for NoGitSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("--ref reads git sources, and none is configured")
    }
}

impl std::error::Error for NoGitSource {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    source: Vec<Written>,
    /// Entries of records that are not names.
    #[serde(default)]
    except: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    files: Option<String>,
    git: Option<String>,
    #[serde(rename = "ref")]
    rev: Option<String>,
    records: Option<bool>,
}

enum Configured {
    Records,
    Files(String),
    Git {
        repo: String,
        rev: String,
        files: String,
    },
}

/// The line a TOML error is on. The parser's own words quote the file, so only this is passed on.
/// A missing key is the whole file's fault and has no line.
pub fn error_line(text: &str, error: &toml::de::Error) -> Option<usize> {
    let span = error
        .span()
        .filter(|_| !error.message().starts_with("missing field"))?;
    Some(1 + text[..span.start].matches('\n').count())
}

fn configured(config: &Path) -> anyhow::Result<(Vec<Configured>, Vec<String>)> {
    let text = fs::read_to_string(config.join(SOURCES_FILE)).map_err(|e| {
        let why = if e.kind() == ErrorKind::NotFound {
            "is missing"
        } else {
            "cannot be read"
        };
        anyhow!("{SOURCES_FILE} {why}")
    })?;
    let file: File = toml::from_str(&text).map_err(|e| {
        let at = error_line(&text, &e).map_or(String::new(), |line| format!("line {line} of "));
        anyhow!("{at}{SOURCES_FILE} is not read: it holds [[source]] tables of files, of git, ref and files, or of records = true, and except")
    })?;
    if file.source.is_empty() {
        bail!("{SOURCES_FILE} holds no source");
    }
    let sources = file
        .source
        .into_iter()
        .map(|w| match (w.records, w.git, w.rev, w.files) {
            (None, None, None, Some(files)) => Ok(Configured::Files(files)),
            (None, Some(repo), Some(rev), Some(files)) => Ok(Configured::Git { repo, rev, files }),
            (Some(true), None, None, None) => Ok(Configured::Records),
            _ => bail!(
                "a source of {SOURCES_FILE} holds files alone, git, ref and files, or records = \
                 true alone"
            ),
        })
        .collect::<anyhow::Result<_>>()?;
    Ok((sources, file.except))
}

fn of_records(records: &[Record], except: &[String]) -> Loaded {
    // The values as stored: a contact that gives no entry must refuse as a list line does.
    let nul = records.iter().any(|r| {
        std::iter::once(&r.name)
            .chain(&r.domains)
            .chain(&r.contacts)
            .chain(&r.projects)
            .any(|value| value.contains('\0'))
    });
    if nul {
        return Err("holds a NUL byte");
    }
    let except: Vec<_> = except.iter().map(|name| key(name)).collect();
    let mut names = Names::empty();
    let mut values = Vec::new();
    let mut any = false;
    for (value, entries) in by_value(records) {
        let mut gives = false;
        for entry in entries {
            let excepted = except.contains(&key(&entry));
            for line in entry.split(BREAKS) {
                // A line cut from a longer value may be its "Ltd", found in half of all texts.
                if line != entry && legal_alone(line) {
                    continue;
                }
                if excepted || except.contains(&key(line)) {
                    gives |= entry_form(line).is_some();
                } else if names.add_entry(line) {
                    (any, gives) = (true, true);
                }
            }
        }
        if gives {
            values.push(trimmed(value));
        }
    }
    any.then_some((names, values)).ok_or("holds no name")
}

/// The sources of one call. The error is what belongs to no one source.
pub fn load(wanted: &Wanted) -> anyhow::Result<Vec<Source>> {
    let (configured, except) = wanted
        .config
        .map(configured)
        .transpose()?
        .unwrap_or_default();
    let has_git = configured
        .iter()
        .any(|c| matches!(c, Configured::Git { .. }));
    if wanted.rev.is_some() && !has_git {
        return Err(NoGitSource.into());
    }
    if wanted.rev.is_some_and(|rev| !full_id(rev)) {
        bail!("--ref takes a full commit id: --ref \"$(git rev-parse <branch>)\"");
    }
    let mut had_rev = false;
    let mut sources: Vec<Source> = Vec::new();
    for source in &configured {
        sources.push(match source {
            Configured::Records => {
                let records = (wanted.records)();
                let unnamed = records.as_deref().map_or(0, unnamed);
                let loaded = records.and_then(|records| of_records(&records, &except));
                Source {
                    unnamed,
                    ..Source::new("records = true".into(), loaded)
                }
            }
            Configured::Files(files) => Source::new(
                format!("files = \"{files}\""),
                of_files(Path::new(files)).map(|names| {
                    let values = values(&names);
                    (names, values)
                }),
            ),
            Configured::Git { repo, rev, files } => Source::new(
                format!("git = \"{repo}\""),
                of_git(Path::new(repo), rev, wanted.rev, files, &mut had_rev),
            ),
        });
    }
    // By its place, since the shell may have written the path out from a `*`.
    sources.extend((1..).zip(wanted.lists).map(|(number, list)| Source {
        shown: format!("--list number {number}"),
        names: of_files(list),
        values: Vec::new(),
        unnamed: 0,
    }));
    if sources.is_empty() {
        bail!("no source is given, so no name is known");
    }
    // A source that could not be read may be the one that has it, and says so itself.
    if wanted.rev.is_some() && !had_rev && sources.iter().all(|s| s.names.is_ok()) {
        bail!("no git source has the rev --ref names");
    }
    Ok(sources)
}

/// Whether `rev` is a whole commit id. A source is read in the folder `names.toml` gives, so any
/// other word could name something else there than where the caller stands.
pub fn full_id(rev: &str) -> bool {
    matches!(rev.len(), 40 | 64) && rev.bytes().all(|b| b.is_ascii_hexdigit())
}

fn add(names: &mut Names, bytes: Vec<u8>) -> Result<(), &'static str> {
    let text = String::from_utf8(bytes).map_err(|_| UNREADABLE)?;
    // Its own three lines would be read as names, and none of the list's.
    not_a_stand_in(&text)?;
    names.add_list(&text).map_err(|why| match why {
        Unusable::NoEntry => NO_ENTRY,
        Unusable::Nul => NUL,
    })
}

/// Refuses a stored form that stands in for a list, also behind a byte order mark.
pub(crate) fn not_a_stand_in(text: &str) -> Result<(), &'static str> {
    let text = text.trim_start_matches('\u{feff}');
    if STAND_INS.iter().any(|start| text.starts_with(start)) {
        return Err(STAND_IN);
    }
    Ok(())
}

/// Where the `*` part of `parts` is, if it has one.
fn star(parts: &[&str]) -> Result<Option<usize>, &'static str> {
    let mut stars = parts.iter().enumerate().filter(|(_, p)| p.contains('*'));
    let Some((at, part)) = stars.next() else {
        return Ok(None);
    };
    if *part != "*" || stars.next().is_some() || at + 1 == parts.len() {
        return Err(STAR);
    }
    Ok(Some(at))
}

/// Whether nothing from the `*` part of `file` on is a link: `under` parts, counted from its end.
fn unlinked(file: &Path, under: usize) -> bool {
    file.ancestors()
        .take(under)
        .all(|at| !fs::symlink_metadata(at).is_ok_and(|m| m.file_type().is_symlink()))
}

fn of_files(pattern: &Path) -> Result<Names, &'static str> {
    if !pattern.is_absolute() {
        return Err(RELATIVE);
    }
    let parts: Vec<&str> = pattern
        .components()
        .map(|c: Component| c.as_os_str().to_str().unwrap_or_default())
        .collect();
    let under = star(&parts)?.map(|at| parts.len() - at);
    let mut names = Names::empty();
    for file in expand(pattern).map_err(|_| NOTHING)? {
        if under.is_some_and(|under| !unlinked(&file, under)) {
            return Err(LINK);
        }
        // A pipe or a device would hold the check up for ever.
        if !fs::metadata(&file).is_ok_and(|m| m.is_file()) {
            return Err(UNREADABLE);
        }
        add(&mut names, fs::read(&file).map_err(|_| UNREADABLE)?)?;
    }
    Ok(names)
}

fn of_git(repo: &Path, rev: &str, also: Option<&str>, files: &str, had_also: &mut bool) -> Loaded {
    if !repo.is_absolute() {
        return Err(RELATIVE);
    }
    let parts: Vec<&str> = files.split('/').collect();
    if parts.iter().any(|p| matches!(*p, "" | "." | "..")) {
        return Err("names files that are not a path under the repo root");
    }
    let star = star(&parts)?;
    let mut commits = vec![git::commit(repo, rev).map_err(|why| match why {
        NoCommit::Missing => NO_COMMIT,
        NoCommit::Ambiguous => AMBIGUOUS,
        NoCommit::Failed => GIT_FAILED,
    })?];
    match also.map(|id| (id, git::commit(repo, id))) {
        // git takes the id of a tag, or of a ref by that name, to another commit.
        Some((id, Ok(also))) if !also.eq_ignore_ascii_case(id) => return Err(GIT_FAILED),
        Some((_, Ok(also))) => {
            *had_also = true;
            if !commits.contains(&also) {
                commits.push(also);
            }
        }
        Some((_, Err(NoCommit::Ambiguous))) => return Err(AMBIGUOUS),
        Some((_, Err(NoCommit::Failed))) => return Err(GIT_FAILED),
        Some((_, Err(NoCommit::Missing))) | None => {}
    }
    let mut names = Names::empty();
    // The configured rev is first, and its values alone are remembered.
    let mut configured = Vec::new();
    for (place, commit) in commits.iter().enumerate() {
        let tree = git::tree(repo, commit).ok_or(GIT_FAILED)?;
        for oid in matched(&tree, &parts, star)? {
            add(&mut names, git::blob(repo, oid).ok_or(GIT_FAILED)?)?;
        }
        if place == 0 {
            configured = values(&names);
        }
    }
    Ok((names, configured))
}

/// The blobs `parts` names in `tree`.
fn matched<'a>(
    tree: &'a [git::Entry],
    parts: &[&str],
    star: Option<usize>,
) -> Result<Vec<&'a str>, &'static str> {
    let modes: HashMap<&[u8], &git::Entry> = tree.iter().map(|e| (&e.path[..], e)).collect();
    let folders: Vec<Vec<u8>> = match star {
        None => vec![parts.join("/").into_bytes()],
        Some(at) => {
            let mut prefix = parts[..at].join("/").into_bytes();
            if !prefix.is_empty() {
                prefix.push(b'/');
            }
            let mut found = Vec::new();
            for entry in tree {
                let child = entry.path.strip_prefix(&prefix[..]);
                if child.is_none_or(|name| name.contains(&b'/')) {
                    continue;
                }
                match &entry.mode[..] {
                    b"040000" => {
                        let mut file = entry.path.clone();
                        file.push(b'/');
                        file.extend_from_slice(parts[at + 1..].join("/").as_bytes());
                        found.push(file);
                    }
                    b"100644" | b"100755" => {}
                    _ => return Err(LINK),
                }
            }
            found
        }
    };
    if folders.is_empty() {
        return Err(NOTHING);
    }
    folders
        .iter()
        .map(|path| {
            // A link or a submodule part way has nothing under it, so it reads as missing.
            let entry = modes.get(&path[..]).ok_or(UNREADABLE)?;
            match &entry.mode[..] {
                b"100644" | b"100755" => Ok(entry.oid.as_str()),
                _ => Err(LINK),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::find::Edge;

    /// A contact with a NUL gives no name, so only the raw value can tell.
    #[test]
    fn a_nul_in_any_value_of_a_record_refuses_the_records() {
        let given = |contact: &str| {
            let record = Record {
                name: "Zorblat".into(),
                contacts: vec![contact.into()],
                ..Record::default()
            };
            of_records(&[record], &[]).err()
        };
        assert_eq!(
            given("Quill\0 Vantor <quill@vantor.example>"),
            Some("holds a NUL byte")
        );
        assert_eq!(given("021 555\0"), Some("holds a NUL byte"));
        assert_eq!(given("Quill Vantor <quill@vantor.example>"), None);
    }

    fn refused(contact: &str, text: &str) -> bool {
        let record = Record {
            name: "Zorblat".into(),
            contacts: vec![contact.into()],
            ..Record::default()
        };
        let (names, _) = of_records(&[record], &[]).unwrap();
        !names.find(text.as_bytes(), Edge::Word).unwrap().is_empty()
    }

    /// The listed entries are only as good as the texts they refuse.
    #[test]
    fn an_unseen_sign_in_a_contact_lets_no_text_through() {
        for (contact, text) in [
            (
                "quill@vantor.example\u{200b}mobile 021",
                "write to quill@vantor.example",
            ),
            (
                "quill@vantor.example\u{200b}mobile 021",
                "see vantor.example",
            ),
            (
                "quill@vantor.example\u{feff}mo@ysolde.example",
                "quill@vantor.example",
            ),
            ("quill@vantor.example\u{ad}Mobile", "see vantor.example"),
            ("quill@vantor.example\u{2060}CEO", "see vantor.example"),
            ("Email\u{200b}mo@gmail.com", "mo@gmail.com"),
            ("mo@gmail.com\u{200b}quill@gmail.com", "quill@gmail.com"),
            ("Ysolde\u{200b}Marr <ym@gmail.com>", "ask Ysolde Marr"),
            ("Ysolde\u{200b}Marr <ym@gmail.com>", "ask YsoldeMarr"),
        ] {
            assert!(refused(contact, text), "{contact:?}: {text}");
        }
    }
}
