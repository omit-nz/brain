//! `brain import <provider>`: read the export and the pasted memory, write the notes, say what
//! happened, and have the index read them.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, bail};
use brain_note::Vault;
use brain_platform::clock::{Clock, SystemClock};
use brain_platform::dirs::Dirs;
use brain_platform::fs::Lock;

use crate::cli::plural;
use crate::config::Config;
use crate::daemon::{self, writer_lock};
use crate::out::terminal;

use super::{Conversation, Outcome, Provider, Rendered, conversation, memory, parse_export, write};

/// Every note an export and a pasted memory file make, with how many conversations the export
/// held. A conversation in two files of one export is written once, as its later copy has it.
pub fn notes(
    provider: Provider,
    file: Option<&Path>,
    pasted: Option<&Path>,
    me: &str,
) -> anyhow::Result<(Vec<Rendered>, usize)> {
    let mut out = Vec::new();
    let mut count = 0;
    if let Some(file) = file {
        let mut by_id: BTreeMap<String, Conversation> = BTreeMap::new();
        let export = parse_export(provider, file)?;
        // What the person pasted is the memory note; the export's own only fills in when they
        // pasted none.
        if pasted.is_none()
            && let Some(text) = &export.memory
        {
            out.push(memory(provider, text, me)?);
        }
        for c in export.conversations {
            match by_id.get(&c.id) {
                Some(have) if have.updated >= c.updated => {}
                _ => {
                    by_id.insert(c.id.clone(), c);
                }
            }
        }
        count = by_id.len();
        for c in by_id.values() {
            out.extend(conversation(provider, c, me)?);
        }
    }
    if let Some(pasted) = pasted {
        let bytes =
            std::fs::read(pasted).with_context(|| format!("reading {}", pasted.display()))?;
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
        let Ok(text) = std::str::from_utf8(bytes) else {
            bail!(
                "{} is not UTF-8 text; save it again as plain text (UTF-8)",
                pasted.display()
            );
        };
        if text.trim().is_empty() {
            bail!("{} is empty", pasted.display());
        }
        out.push(memory(provider, text, me)?);
    }
    Ok((out, count))
}

pub fn summary(provider: Provider, conversations: usize, o: &Outcome) -> String {
    let mut lines = vec![format!(
        "{provider}: {} read; {} new, {} updated, {} unchanged",
        plural(conversations, "conversation"),
        o.new.len(),
        o.updated.len(),
        o.unchanged
    )];
    for (heading, list) in [
        ("left as you changed them:", &o.kept),
        (
            "not copied, they look like they hold a key or password:",
            &o.withheld,
        ),
    ] {
        if !list.is_empty() {
            lines.push(heading.into());
            lines.extend(list.iter().map(|p| format!("  {p}")));
        }
    }
    lines.join("\n")
}

pub fn run(
    dirs: &Dirs,
    provider: Provider,
    file: Option<&Path>,
    pasted: Option<&Path>,
) -> anyhow::Result<()> {
    let config = Config::load(dirs)?;
    let vault = Vault::open(&config.vault)?;
    let (notes, conversations) = notes(provider, file, pasted, &config.me)?;
    let lock = Lock::try_acquire(&writer_lock(dirs))?;
    let outcome = write(&vault.root, &notes)?;
    println!(
        "{}\n",
        terminal(&summary(provider, conversations, &outcome))
    );
    let now = SystemClock.now();
    match lock {
        Some(_) => {
            let r = daemon::writer_index(dirs, &vault, now)
                .and_then(|mut ix| ix.reindex(&vault, now))?;
            daemon::forget(dirs, &r, now);
        }
        None => println!("brain's daemon will index them"),
    }
    Ok(())
}
