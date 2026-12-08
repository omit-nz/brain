//! New notes: a capture lands in the inbox and a correction is a note that names the note it
//! corrects, under that note's title and kind. The CLI and the MCP server both write through here.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, ensure};
use brain_index::store::Store;
use brain_index::{Index, Noted, words_hash};
use brain_note::{Frontmatter, Kind, MAX_NOTE_BYTES, Note, Place, Split, Vault, owner, rel_key};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, create_new, replace_unchanged, wait_at_gate};
use jiff::Timestamp;
use jiff::ToSpan;
use jiff::civil::Date;
use sha2::{Digest, Sha256};

use crate::room;
use crate::save::{self, Fresh};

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
    /// Of the bytes written.
    pub hash: [u8; 32],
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
                    hash: Sha256::digest(note.as_bytes()).into(),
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

/// Writes a note correcting the indexed note `target` (an id or a vault path) with `text`;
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
    let noted = index
        .lookup(target)?
        .with_context(|| format!("no note is {target}"))?;
    let stem = Path::new(&noted.path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let corrects = noted
        .frontmatter_id
        .map_or_else(|| noted.path.clone(), |u| u.to_string());
    // Earlier releases began a correction's title with this.
    let title = noted.title.trim_start_matches("Correction: ");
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

/// Replaces the words of the note `target` names, which brain made and nobody has changed since.
/// Its id, path and frontmatter stay as they are, but for `title` when one is given and `date`,
/// which becomes today when the note has one: the words are today's.
pub fn update(
    dirs: &Dirs,
    vault: &Vault,
    target: &str,
    text: &str,
    title: Option<&str>,
    today: Date,
    now: Timestamp,
) -> anyhow::Result<(Written, Noted)> {
    ensure!(
        !text.trim().is_empty(),
        "an update needs the note's new words"
    );
    let Fresh { noted, bytes } = save::fresh(dirs, vault, target, now)?;
    let use_correct = "use correct, which writes a new note and marks this one overtaken";
    let made = Store::open(&dirs.data)?
        .made_hash(&noted.note)?
        .with_context(|| {
            format!(
                "brain did not make {}, so it never rewrites it; {use_correct}",
                noted.path
            )
        })?;
    let read: [u8; 32] = Sha256::digest(bytes.as_bytes()).into();
    ensure!(
        read == made,
        "{} has changed since brain wrote it; {use_correct}",
        noted.path
    );
    let split = Split::parse(&bytes);
    let Ok(Some(mut fm)) = split.fm else {
        anyhow::bail!("{}: its frontmatter cannot be read", noted.path);
    };
    let mut fields = Vec::new();
    if let Some(t) = title {
        fields.push(("title", t.to_string()));
    }
    if fm.get("date").is_some() {
        fields.push(("date", today.to_string()));
    }
    for (key, value) in fields {
        fm.set(key, &value)
            .map_err(|_| anyhow::anyhow!("{key} cannot hold a line break"))?;
    }
    let body = format!("{}\n", text.trim_end());
    let note = Split {
        bom: split.bom,
        fm: Ok(Some(fm)),
        body: &body,
    }
    .render();
    ensure!(
        note.len() as u64 <= MAX_NOTE_BYTES,
        "a note is at most 2 MiB"
    );
    wait_at_gate("BRAIN_TEST_UPDATE_GATE");
    let rel = Path::new(&noted.path);
    let changed = std::cell::Cell::new(false);
    replace_unchanged(
        &vault.root,
        rel,
        |now| {
            changed.set(now != Some(bytes.as_bytes()));
            !changed.get()
        },
        note.as_bytes(),
        Privacy::Normal,
    )
    .map_err(|e| match changed.get() {
        true => anyhow::anyhow!(
            "{} changed while brain was writing it; try again",
            noted.path
        ),
        false => anyhow::Error::new(e).context(format!("writing {}", noted.path)),
    })?;
    let title = Note::parse(rel, &note, vault.layout.place(rel)).title;
    Ok((
        Written {
            hash: Sha256::digest(note.as_bytes()).into(),
            indexed: (title.clone(), body),
            rel: noted.path.clone(),
            id: noted.note,
            title,
        },
        noted,
    ))
}

/// Records the person's word that the indexed note `target` (an id or a vault path) still holds:
/// when they said so, and a review `days` on. Only a kept note of theirs, or of nobody's, which
/// is what `due` lists. The record holds it and the file is left as it is. `shown` is the hash of
/// the words the person was shown; a note they were not shown is refused.
#[allow(clippy::too_many_arguments)]
pub fn confirm(
    dirs: &Dirs,
    vault: &Vault,
    me: &str,
    today: Date,
    days: i64,
    target: &str,
    shown: impl Fn(&Noted) -> Option<[u8; 32]>,
    now: Timestamp,
) -> anyhow::Result<(Noted, Date)> {
    let Fresh { noted, bytes } = save::fresh(dirs, vault, target, now)?;
    let rel = PathBuf::from(&noted.path);
    let place = vault.layout.place(&rel);
    ensure!(
        place == Place::Kept,
        "{} is not a kept note, so brain would never ask about it again",
        noted.path
    );
    ensure!(
        !rel.components()
            .next()
            .is_some_and(|c| c.as_os_str().eq_ignore_ascii_case(room::ROOMS)),
        "{} is a room post, another session's message",
        noted.path
    );
    let split = Split::parse(&bytes);
    ensure!(
        split.fm.is_ok(),
        "{}: its frontmatter cannot be read",
        noted.path
    );
    // As the index reads it, so what the tutorial offers is what this takes.
    let theirs = owner(&split);
    let mut store = Store::open(&dirs.data)?;
    let kept = store.owner_of(&noted.note)?;
    ensure!(
        theirs.as_deref().is_none_or(|name| name == me)
            && kept.as_deref().is_none_or(|name| name == me),
        "{}: it is another person's note, or its owner cannot be read",
        noted.path
    );
    let Some(seen) = shown(&noted) else {
        anyhow::bail!(
            "brain has not shown {} in this conversation; search for it first so they see its \
             words, then confirm",
            noted.path
        );
    };
    let note = Note::parse(&rel, &bytes, place);
    ensure!(
        seen == words_hash(&note),
        "{} has changed since brain showed it to you; search for it again, then confirm",
        noted.path
    );
    let review = today.checked_add(days.days())?;
    store.confirm(&noted.note, &note, me, today, review, now)?;
    Ok((noted, review))
}
