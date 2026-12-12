//! This brain's machine id: a random id made once in the data folder, written into every post so
//! a post synced in from another machine can be told apart from one written here.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::Context;
use brain_platform::fs::{Privacy, create_dir_private, create_new};

const FILE: &str = "machine-id";

pub fn id(data: &Path) -> anyhow::Result<String> {
    let at = data.join(FILE);
    match fs::read_to_string(&at) {
        Ok(id) => return Ok(id.trim().to_string()),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("reading {}", at.display())),
    }
    create_dir_private(data)?;
    let made = uuid::Uuid::now_v7().to_string();
    match create_new(data, Path::new(FILE), made.as_bytes(), Privacy::Private) {
        Ok(()) => Ok(made),
        // Another process made it first: its id is the one.
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            Ok(fs::read_to_string(&at)?.trim().to_string())
        }
        Err(e) => Err(e).with_context(|| format!("writing {}", at.display())),
    }
}
