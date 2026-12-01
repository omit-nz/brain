//! The person's own exclusions: apps and sites they switched off or back on. One plain file in
//! the screen folder, which the capture loop and the menu both read directly. It holds bundle ids
//! and domains the person chose, never anything captured, and no command prints it.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Context;
use brain_platform::fs::{Privacy, write_atomic};
use serde::{Deserialize, Serialize};

pub const FILE: &str = "never.json";

/// An override of the catalogue's default for an app or a domain: `false` is "do not record".
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Never {
    #[serde(default)]
    pub apps: BTreeMap<String, bool>,
    #[serde(default)]
    pub sites: BTreeMap<String, bool>,
}

impl Never {
    /// A missing file is no overrides; one that is there and cannot be read is an error, never
    /// "record everything".
    pub fn read(dir: &Path) -> anyhow::Result<Never> {
        let path = dir.join(FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text)
                .with_context(|| format!("{} is not a valid never list", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Never::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    pub fn write(&self, dir: &Path) -> anyhow::Result<()> {
        let mut text = serde_json::to_string_pretty(self)?;
        text.push('\n');
        write_atomic(dir, Path::new(FILE), text.as_bytes(), Privacy::Private)
            .with_context(|| format!("writing {FILE}"))
    }
}
