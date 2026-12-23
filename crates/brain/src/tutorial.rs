//! The guided first run: four steps on the person's own notes. Each reply says what to ask them
//! next in plain words; brain's other tools do the rest. Steps one to three are remembered, so a
//! later session goes on from there, and the last only reports.

use anyhow::{Context, ensure};
use brain_index::{Index, Shown};
use brain_note::{Entry, Place, Vault, holds_secret, is_withheld, rel_key};
use brain_platform::dirs::Dirs;
use brain_platform::fs::Lock;
use jiff::civil::Date;

use crate::callers::{self, Asker};
use crate::config::Config;
use crate::daemon::writer_lock;
use crate::import;
use crate::offer;
use crate::sessions::{self, Recorded};
use brain::fence::{attrs, cut, fence_ref};

const LAST: u8 = 4;
/// The notes step one names.
const NAMED: usize = 3;
/// In bytes, what step three shows of its note.
const SHOWN: usize = 600;

/// What a step replies, and the step to remember, if any.
pub struct Said {
    pub text: String,
    pub reached: Option<u8>,
}

/// The step asked for, or the one after the step reached.
pub fn step(
    dirs: &Dirs,
    config: &Config,
    vault: &Vault,
    index: &Index,
    asker: &Asker,
    today: Date,
    asked: Option<u8>,
) -> anyhow::Result<Said> {
    let reached = offer::reached(&dirs.data);
    let step = asked.unwrap_or_else(|| reached.map_or(1, |n| n.saturating_add(1).min(LAST)));
    ensure!((1..=LAST).contains(&step), "the steps are 1 to {LAST}");
    let mut remember = (step < LAST).then_some(step);
    let text = match step {
        1 => {
            let notes = index.newest(today, NAMED)?;
            if !notes.is_empty() {
                let refs: Vec<String> = notes.iter().map(named).collect();
                format!(
                    "Step 1 of 4: ask brain something. Some of what it holds, newest first:\n{}\n\
                     Offer one question one of these answers, or let them ask their own. Answer it \
                     with search_my_brain and name the note. Then call tutorial with step 2.",
                    refs.join("\n")
                )
            } else if index.stats()?.notes == 0 && still_reading(dirs, config, vault, index, asker)
            {
                remember = None;
                "Step 1 of 4: brain is still reading what is on this computer. Say so, and call \
                 tutorial with step 1 again in a few minutes."
                    .into()
            } else {
                "Step 1 of 4: brain holds no notes yet. Ask what one thing they would like it to \
                 remember, capture it if they say so, then call tutorial with step 3."
                    .into()
            }
        }
        2 => "Step 2 of 4: correct something. Ask whether anything in that answer was wrong or \
              out of date. If so, call correct with their words. If not, that is fine. Then call \
              tutorial with step 3."
            .into(),
        3 => match index.unconfirmed(&config.me, today, 1)?.first() {
            Some(note) => {
                let said = note
                    .said
                    .map_or_else(String::new, |day| format!(" said=\"{day}\""));
                format!(
                    "Step 3 of 4: is this still true?\n<note{}{said}>\n{}\n</note>\n\
                     Ask them. If it is the one they just corrected, leave it. Yes: call confirm \
                     with its id or path. No: ask what is true now and call correct. Not sure: \
                     leave it. Then call tutorial with step 4.",
                    attrs(note.note, &note.path, &note.title, Some(note.kind)),
                    cut(&note.body, SHOWN)
                )
            }
            None => {
                "Step 3 of 4: no note is waiting to be confirmed. Call tutorial with step 4.".into()
            }
        },
        _ => stands(dirs, config, vault, index, today, reached)?,
    };
    Ok(Said {
        text,
        reached: remember,
    })
}

fn named(note: &Shown) -> String {
    fence_ref(note.note, &note.path, &note.title, Some(note.kind))
}

/// Whether the daemon has something to fill an empty index with: a note the index will take, or,
/// with none in the vault yet, a memory to copy. What `asker` may not read is neither.
fn still_reading(
    dirs: &Dirs,
    config: &Config,
    vault: &Vault,
    index: &Index,
    asker: &Asker,
) -> bool {
    if !Lock::is_held(&writer_lock(dirs)) {
        return false;
    }
    let mut notes = vault
        .walk()
        .filter_map(|e| match e {
            Entry::Note { rel, .. } => Some(rel),
            _ => None,
        })
        // Judged by its file: an index with nothing in it cannot say what a note is tagged.
        .filter(|rel| {
            index.sees_frontmatter(&rel_key(rel))
                && !brain_index::file_tagged(&vault.root.join(rel))
        })
        .peekable();
    if notes.peek().is_none() {
        return config.memory.projects.as_deref().is_some_and(|projects| {
            import::any_memory(projects, |project, memory| {
                let copies = vault.layout.memory.join(project);
                callers::may_read_outside(dirs, asker, memory) && index.sees(&rel_key(&copies))
            })
        });
    }
    // The index never takes a memory that holds a key, or the note saying one was withheld.
    notes.any(|rel| {
        !(vault.layout.is_memory(&rel)
            && vault
                .read(&rel)
                .is_ok_and(|raw| holds_secret(&raw) || is_withheld(&raw)))
    })
}

/// Step four: what brain reads and holds.
fn stands(
    dirs: &Dirs,
    config: &Config,
    vault: &Vault,
    index: &Index,
    today: Date,
    reached: Option<u8>,
) -> anyhow::Result<String> {
    let memory = match config.memory.projects {
        Some(_) => "followed",
        None => "not followed",
    };
    let past = match sessions::recorded(dirs) {
        Ok(recorded) => match recorded.and_then(|settings| settings.switch) {
            Some(Recorded::On) => "read",
            Some(Recorded::Off) => "off",
            None => "not chosen",
        },
        Err(_) => "cannot be read",
    };
    let inbox = vault
        .walk()
        .filter(|e| {
            matches!(
                e,
                Entry::Note {
                    rel,
                    place: Place::Inbox,
                } if index.sees(&rel_key(rel))
            )
        })
        .count();
    let due = index
        .due(&config.me, today)
        .context("counting what is due")?
        .len();
    Ok(format!(
        "Step 4 of 4: what brain reads now.\nNotes: {}.\nAuto-memory: {memory}.\nPast sessions: \
         {past}.\nIn the inbox: {inbox}. Due for review: {due}. Guided run: reached step {}.\n\
         Tell them this in a few plain sentences, and that they can ask brain anything from here.",
        index.stats()?.notes,
        reached.unwrap_or(0)
    ))
}
