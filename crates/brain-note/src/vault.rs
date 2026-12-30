//! A vault: the folder of notes and the walk over it. The walk never follows a link and says why
//! it skipped what it skipped, so a note that is not indexed is never a silent mystery.

use std::ffi::OsStr;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, bail};
use brain_platform::fs::is_link;
use unicode_normalization::UnicodeNormalization;

use crate::disclosure::{Place, holds_secret, is_withheld};

/// A note larger than this is skipped: it is almost certainly not a note someone wrote.
pub const MAX_NOTE_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skip {
    Link,
    TooLarge(u64),
    NotUtf8,
    Unreadable(String),
    /// A memory copy that looks like it holds a credential, or the note standing in for one.
    Credential,
    /// A room post brain copied to the room its addressee reads, or a reminder of an ask: the
    /// original is searched.
    RoomCopy,
    /// The memory of a project under a folder the person left out.
    LeftOut(PathBuf),
}

/// The frontmatter key naming the post a room copy was made of.
pub const COPY_OF: &str = "copy_of";

/// The frontmatter key naming the ask a room reminder was written for.
pub const SLIP_OF: &str = "slip_of";

/// The frontmatter key holding the moment a post was posted.
pub const POSTED: &str = "posted";

/// Whether the file at `rel` is a room post.
pub fn is_post(rel: &Path) -> bool {
    rel.starts_with("rooms")
}

/// Whether the file at `rel` is a room post brain wrote again from another: a copy to the room
/// its addressee reads, or a reminder of an ask nobody has answered.
pub fn is_room_copy(rel: &Path, raw: &str) -> bool {
    is_post(rel)
        && matches!(&crate::Split::parse(raw).fm,
            Ok(Some(fm)) if fm.get(COPY_OF).is_some() || fm.get(SLIP_OF).is_some())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Note { rel: PathBuf, place: Place },
    Skipped { rel: PathBuf, why: Skip },
}

/// The folders that mean something. learning-loop's numbered folders need no field: the walk
/// treats them like any other kept folder.
pub struct Layout {
    pub inbox: PathBuf,
    pub private: PathBuf,
    pub archive: PathBuf,
    pub memory: PathBuf,
}

impl Skip {
    /// `reason: detail`, so a report can count skips by the reason before the colon.
    pub fn describe(&self) -> String {
        match self {
            Skip::Link => "link: brain never follows links".into(),
            Skip::TooLarge(n) => {
                format!("too large: {n} bytes, over the {MAX_NOTE_BYTES} byte limit")
            }
            Skip::NotUtf8 => "not utf-8: the file is not UTF-8 text".into(),
            Skip::Unreadable(e) => format!("unreadable: {e}"),
            Skip::Credential => {
                "credential: looks like it holds a key or password, so it is not searched".into()
            }
            Skip::RoomCopy => {
                "room copy: a post copied to its addressee's room, or a reminder of an ask; the original is searched".into()
            }
            Skip::LeftOut(folder) => format!("left out: {}", folder.display()),
        }
    }
}

impl Default for Layout {
    fn default() -> Layout {
        Layout {
            inbox: "0-inbox".into(),
            private: "private".into(),
            archive: "_archive".into(),
            memory: "working-memory".into(),
        }
    }
}

impl Layout {
    /// Where `rel` sits. Folder names match in any case: macOS and Windows disks ignore case, so
    /// `Private/` is the private folder there, and folding everywhere errs towards private.
    pub fn place(&self, rel: &Path) -> Place {
        if under(rel, &self.inbox) {
            Place::Inbox
        } else if under(rel, &self.private) {
            Place::Private
        } else {
            Place::Kept
        }
    }

    /// Whether `rel` is a copy of an AI tool's own memory: kept, but not the person's writing.
    pub fn is_memory(&self, rel: &Path) -> bool {
        under(rel, &self.memory)
    }

    /// Where a memory copy at `rel` sits under the memory folder.
    pub fn in_memory<'a>(&self, rel: &'a Path) -> Option<&'a Path> {
        let mut parts = rel.components();
        parts.nth(self.memory.components().count().checked_sub(1)?)?;
        self.is_memory(rel).then_some(parts.as_path())
    }
}

/// A second name for a folder of notes not yet kept, private wherever it is.
pub const INBOX: &str = "inbox";

/// What the walk leaves out: dot folders and files, underscore folders and the archive.
fn hidden(layout: &Layout, rel: &Path, name: &str, is_dir: bool) -> bool {
    name.starts_with('.') || (is_dir && name.starts_with('_')) || rel == layout.archive
}

/// Whether `rel` is `folder` or inside it: by the one path normaliser while floors are on, a path
/// it cannot read taken to be inside so a match that guards something fails closed; without
/// floors, each component compared without ASCII case, as it always was.
pub fn under(rel: &Path, folder: &Path) -> bool {
    under_with(crate::floor::floors_enabled(), rel, folder)
}

/// `under` with the gate given, so both comparisons can be tried in one build.
pub fn under_with(floors: bool, rel: &Path, folder: &Path) -> bool {
    if !floors {
        let mut parts = rel.components();
        return folder.components().all(|f| {
            parts.next().is_some_and(|p| {
                p.as_os_str()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&f.as_os_str().to_string_lossy())
            })
        });
    }
    match (crate::norm::normalise(rel), crate::norm::normalise(folder)) {
        (Some(rel), Some(folder)) => crate::norm::within(&rel, &folder),
        _ => true,
    }
}

pub struct Vault {
    pub root: PathBuf,
    pub layout: Layout,
}

impl Vault {
    /// Opens the folder at `root`, refusing one that is itself a link: a vault is read where it
    /// lives, never through a pointer someone could swap.
    pub fn open(root: &Path) -> anyhow::Result<Vault> {
        if is_link(root) {
            bail!("{} is a link; open the folder it points to", root.display());
        }
        let root = root
            .canonicalize()
            .with_context(|| format!("no vault at {}", root.display()))?;
        if !root.is_dir() {
            bail!("{} is not a folder", root.display());
        }
        Ok(Vault {
            root,
            layout: Layout::default(),
        })
    }

    /// Every `.md` file, in a stable order, skipping dot folders and files, underscore folders
    /// and the archive.
    pub fn walk(&self) -> Walk<'_> {
        Walk {
            vault: self,
            inner: walkdir::WalkDir::new(&self.root)
                .follow_links(false)
                .sort_by_file_name()
                .into_iter(),
        }
    }

    /// Whether the walk would yield the file at `rel`, going by its path alone.
    pub fn walks(&self, rel: &Path) -> bool {
        let mut at = PathBuf::new();
        let mut parts = rel.components().peekable();
        while let Some(part) = parts.next() {
            at.push(part);
            let name = part.as_os_str().to_string_lossy();
            if hidden(&self.layout, &at, &name, parts.peek().is_some()) {
                return false;
            }
        }
        rel.extension().is_some_and(|e| e == "md")
    }

    /// Whether the walk gives a file at `rel` under this very name, each part spelled as its
    /// folder lists it.
    pub fn gives(&self, rel: &Path) -> bool {
        self.gives_by(rel, |listed, part| listed == part)
    }

    /// `gives` for a name as someone typed it: a composed name also finds the file its folder
    /// lists decomposed, which a Mac opens by either.
    // One way only: composing the asked name too would make a Kelvin sign a plain K.
    pub fn gives_asked(&self, rel: &Path) -> bool {
        self.gives_by(rel, |listed, part| {
            listed == part
                || (listed.to_str().zip(part.to_str()))
                    .is_some_and(|(listed, part)| listed.nfc().eq(part.chars()))
        })
    }

    fn gives_by(&self, rel: &Path, same: impl Fn(&OsStr, &OsStr) -> bool) -> bool {
        let mut at = self.root.clone();
        self.walks(rel)
            && look_under(&self.root, rel).is_ok_and(|(_, at)| at.is_file())
            && rel.components().all(|part| {
                let listed = fs::read_dir(&at).is_ok_and(|mut found| {
                    found.any(|e| e.is_ok_and(|e| same(&e.file_name(), part.as_os_str())))
                });
                at.push(part);
                listed
            })
    }

    /// Why a pass leaves `raw`, the words read at `rel`, out of search: a memory that holds a key
    /// or stands in for one, or a room copy.
    pub fn left_out(&self, rel: &Path, raw: &str) -> Option<Skip> {
        if self.layout.is_memory(rel) && (holds_secret(raw) || is_withheld(raw)) {
            Some(Skip::Credential)
        } else {
            is_room_copy(rel, raw).then_some(Skip::RoomCopy)
        }
    }

    /// Why the file at `rel` is there and cannot be read as a note; none where it can, or where
    /// nothing is there. A link is there whatever it leads to, the file's own or a folder's on
    /// the way to it.
    pub fn unreadable(&self, rel: &Path) -> Option<Skip> {
        let why = self.read(rel).err()?;
        let gone = why != Skip::Link && matches!(self.root.join(rel).try_exists(), Ok(false));
        (!gone).then_some(why)
    }

    /// The note's text, as `look_under` finds it and `read_file` reads it.
    pub fn read(&self, rel: &Path) -> Result<String, Skip> {
        read_file(&look_under(&self.root, rel)?.0)
    }
}

/// What is at `rel` under `root`, looked at through no link: a path that leaves `root`, passes
/// through a link or names nothing is refused.
pub fn look_under(root: &Path, rel: &Path) -> Result<(PathBuf, fs::Metadata), Skip> {
    let leaves = || Skip::Unreadable(format!("{} leaves the vault", rel.display()));
    let mut at = root.to_path_buf();
    let mut found = None;
    for c in rel.components() {
        let Component::Normal(part) = c else {
            return Err(leaves());
        };
        at.push(part);
        let meta = fs::symlink_metadata(&at).map_err(|e| Skip::Unreadable(e.to_string()))?;
        if meta.is_symlink() {
            return Err(Skip::Link);
        }
        found = Some(meta);
    }
    found.map(|meta| (at, meta)).ok_or_else(leaves)
}

/// The text of the file at `at`, refusing what is not a file, unread, since a pipe would be waited
/// on; a file over `MAX_NOTE_BYTES`, of which no more than that is read; and bytes that are not
/// UTF-8.
pub fn read_file(at: &Path) -> Result<String, Skip> {
    let unreadable = |e: std::io::Error| Skip::Unreadable(e.to_string());
    let meta = fs::metadata(at).map_err(unreadable)?;
    if !meta.is_file() {
        return Err(Skip::Unreadable("not a file".into()));
    }
    if meta.len() > MAX_NOTE_BYTES {
        return Err(Skip::TooLarge(meta.len()));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    // One byte past the most, which tells a file that grew since it was looked at.
    fs::File::open(at)
        .and_then(|file| file.take(MAX_NOTE_BYTES + 1).read_to_end(&mut bytes))
        .map_err(unreadable)?;
    if bytes.len() as u64 > MAX_NOTE_BYTES {
        return Err(Skip::TooLarge(bytes.len() as u64));
    }
    String::from_utf8(bytes).map_err(|_| Skip::NotUtf8)
}

pub struct Walk<'v> {
    vault: &'v Vault,
    inner: walkdir::IntoIter,
}

impl Walk<'_> {
    fn rel(&self, path: &Path) -> PathBuf {
        path.strip_prefix(&self.vault.root)
            .unwrap_or(path)
            .to_path_buf()
    }
}

impl Iterator for Walk<'_> {
    type Item = Entry;

    fn next(&mut self) -> Option<Entry> {
        loop {
            let entry = match self.inner.next()? {
                Ok(entry) => entry,
                Err(e) => {
                    let rel = e.path().map(|p| self.rel(p)).unwrap_or_default();
                    let why = Skip::Unreadable(e.to_string());
                    return Some(Entry::Skipped { rel, why });
                }
            };
            if entry.depth() == 0 {
                continue;
            }
            let rel = self.rel(entry.path());
            let name = entry.file_name().to_string_lossy();
            let ft = entry.file_type();
            if hidden(&self.vault.layout, &rel, &name, ft.is_dir()) {
                if ft.is_dir() {
                    self.inner.skip_current_dir();
                }
                continue;
            }
            if ft.is_symlink() {
                return Some(Entry::Skipped {
                    rel,
                    why: Skip::Link,
                });
            }
            if !ft.is_file() || entry.path().extension().is_none_or(|e| e != "md") {
                continue;
            }
            let why = match entry.metadata() {
                Ok(m) if m.len() > MAX_NOTE_BYTES => Skip::TooLarge(m.len()),
                Ok(_) => {
                    let place = self.vault.layout.place(&rel);
                    return Some(Entry::Note { rel, place });
                }
                Err(e) => Skip::Unreadable(e.to_string()),
            };
            return Some(Entry::Skipped { rel, why });
        }
    }
}
