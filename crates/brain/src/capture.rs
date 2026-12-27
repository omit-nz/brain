//! New notes: a capture lands in the inbox and a correction is a note that names the note it
//! corrects, under that note's title and kind. The CLI and the MCP server both write through here.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, ensure};
use brain_index::people::acknowledge_loss;
use brain_index::store::Store;
use brain_index::{CORRECTION_LABEL, Index, Noted, Unresolved};
use brain_note::{
    Frontmatter, Kind, MAX_NOTE_BYTES, Note, Place, Skip, Split, Vault, owner, rel_key,
};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Lock, Privacy, create_new, set_modified};
use jiff::ToSpan;
use jiff::civil::Date;

use crate::import;
use crate::room;

pub struct Capture<'a> {
    pub text: &'a str,
    pub title: Option<&'a str>,
    pub kind: Option<Kind>,
    /// The id, or the path, of the note this one corrects.
    pub corrects: Option<&'a str>,
}

/// Lowercase words of `text` joined by `-`, at most 60 characters.
pub(crate) fn slug(text: &str) -> String {
    let mut s = String::new();
    for word in text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        if s.len() + word.len() > 60 {
            break;
        }
        if !s.is_empty() {
            s.push('-');
        }
        s.push_str(&word.to_lowercase());
    }
    if s.is_empty() { "note".into() } else { s }
}

/// A note just written: its vault path, id and title (empty when it was given none).
pub struct Written {
    pub rel: String,
    pub id: uuid::Uuid,
    pub title: String,
    /// The title and body as the index will read them.
    pub indexed: (String, String),
}

/// Writes `c` as a new inbox note owned by `me`. Its name is the slug of its title (or text),
/// then `-1`, `-2` and on, taking the first name no file holds, so two captures at one moment
/// never overwrite each other.
pub fn write(
    vault: &Vault,
    me: &str,
    today: Date,
    days: i64,
    c: &Capture<'_>,
) -> anyhow::Result<Written> {
    let review = today.checked_add(days.days())?;
    let id = uuid::Uuid::now_v7();
    let mut fm =
        Frontmatter::new_with("id", &id.to_string(), "\n").map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let mut fields = Vec::new();
    if let Some(t) = c.title {
        fields.push(("title", t.to_string()));
    }
    fields.push(("date", today.to_string()));
    fields.push(("owner", me.to_string()));
    fields.push(("review", review.to_string()));
    if let Some(k) = c.kind {
        fields.push(("kind", k.as_str().to_string()));
    }
    if let Some(target) = c.corrects {
        fields.push(("corrects", target.to_string()));
    }
    for (key, value) in fields {
        fm.set(key, &value)
            .map_err(|_| anyhow::anyhow!("{key} cannot hold a line break"))?;
    }
    let body = format!("{}\n", c.text.trim_end());
    let note = Split {
        bom: false,
        fm: Ok(Some(fm)),
        body: &body,
    }
    .render();
    // The vault walk skips a note this large, so it would never be found.
    anyhow::ensure!(
        note.len() as u64 <= MAX_NOTE_BYTES,
        "a capture is at most 2 MiB"
    );
    // A correction shares its target's title, so its file says which of the two it is.
    let named = c.title.unwrap_or(c.text);
    let base = match c.corrects {
        Some(_) => slug(&format!("correction {named}")),
        None => slug(named),
    };
    let inbox = &vault.layout.inbox;
    for n in 0.. {
        let name = match n {
            0 => format!("{base}.md"),
            n => format!("{base}-{n}.md"),
        };
        let rel = inbox.join(name);
        match create_new(&vault.root, &rel, note.as_bytes(), Privacy::Normal) {
            Ok(()) => {
                let title = Note::parse(&rel, &note, Place::Inbox).title;
                return Ok(Written {
                    indexed: (title, body.clone()),
                    rel: rel_key(&rel),
                    id,
                    title: c.title.unwrap_or_default().to_string(),
                });
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).with_context(|| format!("writing {}", rel_key(&rel))),
        }
    }
    unreachable!("a name is always free")
}

/// The note `target` names for a write (`Index::resolve_given`) and what its file gave: one whose
/// file the asker may not have is answered for as though it were not there. A model writes to none
/// where a note that goes by the name is there and cannot be read, since passing that one over
/// would hand its name to a note it may overtake.
fn written_to(
    vault: &Vault,
    index: &Index,
    target: &str,
    today: Date,
) -> anyhow::Result<(Noted, Result<String, Skip>)> {
    let read = |path: &str| index.given(vault.read(Path::new(path)));
    let found = index.resolve_given(target, today, read)?;
    // Nothing given of a file that did not read: only a model is refused one.
    let doubt = index.all_going_by(target)?.iter().any(|path| {
        let got = vault.read(Path::new(path));
        // A link is there whatever it leads to, the note's own or a folder's on the way to it.
        let gone = !matches!(got, Err(Skip::Link))
            && matches!(vault.root.join(path).try_exists(), Ok(false));
        !gone && got.is_err() && index.given(got).is_none()
    });
    if doubt {
        return Err(Unresolved {
            target: target.to_string(),
            same: Vec::new(),
            near: Vec::new(),
        }
        .into());
    }
    Ok(found)
}

/// Writes a note correcting the indexed note `target` names (`Index::resolve_given`) with `text`;
/// the target itself is never edited.
pub fn correct(
    vault: &Vault,
    index: &Index,
    me: &str,
    today: Date,
    days: i64,
    target: &str,
    text: &str,
) -> anyhow::Result<(Written, Noted)> {
    let (noted, _) = written_to(vault, index, target, today)?;
    let stem = Path::new(&noted.path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let corrects = noted
        .frontmatter_id
        .map_or_else(|| noted.path.clone(), |u| u.to_string());
    let title = noted.title.trim_start_matches(CORRECTION_LABEL);
    let written = write(
        vault,
        me,
        today,
        days,
        &Capture {
            text: &format!("{}\n\nCorrects [[{stem}]].", text.trim_end()),
            title: Some(title),
            kind: Some(noted.kind),
            corrects: Some(&corrects),
        },
    )?;
    Ok((written, noted))
}

/// Records the person's word that the indexed note `target` names still holds:
/// when they said so, and a review `days` on. Only a kept note of theirs, or of nobody's, which
/// is what `due` lists. A copy brain made stays one it follows: the record takes the new bytes
/// before the note does.
pub fn confirm(
    dirs: &Dirs,
    vault: &Vault,
    index: &Index,
    me: &str,
    today: Date,
    days: i64,
    target: &str,
) -> anyhow::Result<(Noted, Date)> {
    let _held = Lock::acquire(&dirs.data.join(import::LOCK))?;
    let (noted, read) = written_to(vault, index, target, today)?;
    let rel = PathBuf::from(&noted.path);
    let place = vault.layout.place(&rel);
    ensure!(
        place != Place::Inbox,
        "{} is not a kept note yet, so brain would not ask about it again; keep it first with \
         brain inbox keep",
        noted.path
    );
    ensure!(
        place == Place::Kept,
        "{} is not a kept note, so brain would never ask about it again until it is one",
        noted.path
    );
    ensure!(
        !rel.components()
            .next()
            .is_some_and(|c| c.as_os_str().eq_ignore_ascii_case(room::ROOMS)),
        "{} is a room post, another session's message",
        noted.path
    );
    let raw = read.map_err(|why| anyhow::anyhow!("{}: {}", noted.path, why.describe()))?;
    let review = today.checked_add(days.days())?;
    let text = confirmed(&raw, me, today, review).with_context(|| noted.path.clone())?;
    let changed = std::fs::metadata(vault.root.join(&rel))?.modified()?;
    import::rewrite_one(dirs, vault, rel.clone(), raw, text)?;
    // The new dates can be the size of the old, and the index tells a change by size and time.
    // Earlier, never later: a copy's time is when its words were last written.
    set_modified(&vault.root, &rel, changed - Duration::from_micros(1))
        .with_context(|| format!("dating {}", noted.path))?;
    Ok((noted, review))
}

/// The person's yes to the `fence_loss` notice, which is confirmed under that name.
pub fn accept_fence_loss(data: &Path) -> anyhow::Result<&'static str> {
    ensure!(
        acknowledge_loss(&Store::open(data)?)?,
        "no fence_loss notice is waiting for a yes"
    );
    Ok(
        "Noted: brain may record people again, apart from those it knows said no. \
        Past sessions stay as they are.",
    )
}

/// `raw` saying it was confirmed `today` and is to be asked about on `review`.
fn confirmed(raw: &str, me: &str, today: Date, review: Date) -> anyhow::Result<String> {
    let mut split = Split::parse(raw);
    ensure!(split.fm.is_ok(), "its frontmatter cannot be read");
    // As the index reads it, so what the tutorial offers is what this takes.
    let theirs = owner(&split);
    ensure!(
        theirs.as_deref().is_none_or(|name| name == me),
        "it is another person's note, or its owner cannot be read"
    );
    let mut fields = vec![
        ("confirmed", today.to_string()),
        ("review", review.to_string()),
    ];
    if theirs.is_none() {
        fields.insert(0, ("owner", me.to_string()));
    }
    let refused = || anyhow::anyhow!("its frontmatter cannot take the dates");
    if !matches!(split.fm, Ok(Some(_))) {
        let eol = if raw.contains("\r\n") { "\r\n" } else { "\n" };
        let (key, value) = fields.remove(0);
        split.fm = Ok(Some(
            Frontmatter::new_with(key, &value, eol).map_err(|_| refused())?,
        ));
    }
    let Ok(Some(fm)) = split.fm.as_mut() else {
        return Err(refused());
    };
    for (key, value) in fields {
        fm.set(key, &value).map_err(|_| refused())?;
    }
    Ok(split.render())
}
