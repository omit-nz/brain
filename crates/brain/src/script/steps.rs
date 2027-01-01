//! Everything a run writes: the step it adds to the work list, and what it remembers of the notes
//! it has read and the steps it has added. The one place either is reached, so that both move
//! together.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use brain_index::records::{WriteError, Writer};
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, write_atomic};
use brain_work::{Work, verbs};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const STATE: &str = "state.json";
const VERSION: u32 = 1;
/// What a step's id is made under, from the plugin's name and its ref.
const NAMESPACE: Uuid = Uuid::from_u128(0x0f3a_6d1e_9b27_4c58_8a41_2d7c_5e90_b1f4);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    version: u32,
    /// The hash of each note as a run that ended well last read it, by the note's id.
    seen: BTreeMap<String, String>,
    /// The id of the step each ref added.
    refs: BTreeMap<String, String>,
}

/// A ref as the state file keeps it: a script makes one from a note's words, and no copy of
/// those is left behind here.
fn kept(reference: &str) -> String {
    Sha256::digest(reference)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub struct Steps {
    data: PathBuf,
    rel: PathBuf,
    plugin: String,
    work: Work,
    state: State,
}

impl Steps {
    pub fn open(dirs: &Dirs, plugin: &str) -> anyhow::Result<Steps> {
        let rel = Path::new("plugins").join(plugin).join(STATE);
        let path = dirs.data.join(&rel);
        let broken = || {
            format!(
                "the plugin's state file {} cannot be read; move it away to start again",
                path.display()
            )
        };
        let state = match fs::read(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => State {
                version: VERSION,
                seen: BTreeMap::new(),
                refs: BTreeMap::new(),
            },
            read => {
                let state: State =
                    serde_json::from_slice(&read.with_context(broken)?).with_context(broken)?;
                if state.version != VERSION {
                    bail!(broken());
                }
                state
            }
        };
        Ok(Steps {
            data: dirs.data.clone(),
            rel,
            plugin: plugin.to_string(),
            work: Work::open_in(&dirs.data)?,
            state,
        })
    }

    /// Whether a run that ended well has read the note `id` as it is now.
    pub fn seen(&self, id: &str, hash: &str) -> bool {
        self.state.seen.get(id).is_some_and(|held| held == hash)
    }

    pub fn added(&self, reference: &str) -> bool {
        self.state.refs.contains_key(&kept(reference))
    }

    /// Adds the step `title` under `reference`: its id, or none where that ref has added one. The
    /// id is made from the ref, so a stop between the add and the state file adds nothing twice.
    pub fn add(
        &mut self,
        now_ms: i64,
        reference: &str,
        title: &str,
    ) -> anyhow::Result<Option<String>> {
        if self.added(reference) {
            return Ok(None);
        }
        let named = format!("{}\0{reference}", self.plugin);
        let id = Uuid::new_v5(&NAMESPACE, named.as_bytes()).to_string();
        let writer = Writer::Bridge(format!("plugin.{}", self.plugin));
        let new = match verbs::add_as(self.work.conn(), writer, now_ms, &id, title) {
            Ok(_) => true,
            Err(WriteError::Stale { .. }) => false,
            Err(e) => return Err(e.into()),
        };
        self.state.refs.insert(kept(reference), id.clone());
        self.save()?;
        Ok(new.then_some(id))
    }

    /// Keeps the notes a run read, once it has ended well.
    pub fn finish(mut self, read: BTreeMap<String, String>) -> anyhow::Result<()> {
        self.state.seen.extend(read);
        self.save()
    }

    fn save(&self) -> anyhow::Result<()> {
        let raw = serde_json::to_vec(&self.state)?;
        write_atomic(&self.data, &self.rel, &raw, Privacy::Private)?;
        Ok(())
    }
}
