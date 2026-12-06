use std::fs::{read_dir, read_to_string};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::Context;
use brain_platform::fs::{Privacy, create_dir_private, remove_any, replace_file, write_atomic};
use brain_release::{Accepted, Manifest, Release, Verified, accept, check, cut};
use ed25519_dalek::VerifyingKey;
use jiff::Timestamp;
use jiff::civil::Date;

use crate::built::{Answer, Built, Models, Refused, build};

pub struct Settings {
    pub folder: PathBuf,
    pub service: String,
    pub key: VerifyingKey,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Taken {
    /// The release is the one served.
    Current,
    Switched(u64),
}

/// Why a release was not taken. `Busy { same }`: a build runs, and `same` says whether it is this
/// release, so a resend is told it is building and any other is told to wait.
#[derive(Debug, thiserror::Error)]
pub enum TakeError {
    #[error(transparent)]
    Refused(#[from] brain_release::Refused),
    #[error("a note of the release cannot be cut into passages that fit")]
    Cut,
    #[error("a release is being built")]
    Busy { same: bool },
    #[error("the release could not be built")]
    Failed(#[from] anyhow::Error),
}

/// The release being answered from, the bytes it was checked from, and the folder it is built in.
struct Active {
    release: Verified,
    built: Built,
    dir: PathBuf,
}

pub struct Service {
    settings: Settings,
    models: Models,
    active: Mutex<Option<Active>>,
    /// The hash of the release being built; one build at a time.
    building: Mutex<Option<String>>,
}

impl Service {
    /// Serves the saved release once its signature is checked again, built afresh from the bytes
    /// just checked. A saved release that does not verify under these settings is not served.
    /// Builds nothing pending: `finish` does.
    pub fn open(settings: Settings, models: Models, now: Timestamp) -> anyhow::Result<Service> {
        for dir in [&settings.folder, &builds(&settings), &manifests(&settings)] {
            create_dir_private(dir)?;
        }
        let saved = read_release(&settings.folder.join(SERVED))
            .and_then(|r| check(r, &settings.key, &settings.service).ok());
        let active = match saved {
            Some(release) => {
                let from = newest_build(&settings, &release);
                let dir = fresh_dir(&settings, &release, now);
                let built = build(
                    &dir,
                    &release,
                    &models,
                    from.as_deref().map(data_of).as_deref(),
                    now,
                )?;
                sweep(&settings, &[&dir])?;
                Some(Active {
                    release,
                    built,
                    dir,
                })
            }
            None => {
                sweep(&settings, &[])?;
                None
            }
        };
        Ok(Service {
            settings,
            models,
            active: Mutex::new(active),
            building: Mutex::new(None),
        })
    }

    /// Accepts and saves a release, so a restart finishes it, then builds it and switches.
    pub fn take(&self, release: Release, now: Timestamp) -> Result<Taken, TakeError> {
        let next = {
            let active = self.active.lock().unwrap();
            match accept(
                release,
                &self.settings.key,
                &self.settings.service,
                active.as_ref().map(|a| &a.release),
            )? {
                Accepted::Current => return Ok(Taken::Current),
                Accepted::Next(next) => *next,
            }
        };
        if next.manifest().number <= self.highest_kept() {
            return Err(brain_release::Refused::Order.into());
        }
        for (path, raw) in &next.release().notes {
            cut(path, raw, &*self.models.tokens).map_err(|_| TakeError::Cut)?;
        }
        {
            let mut building = self.building.lock().unwrap();
            if let Some(hash) = building.as_ref() {
                return Err(TakeError::Busy {
                    same: hash == next.hash(),
                });
            }
            *building = Some(next.hash().to_string());
        }
        let saved = save(&self.settings.folder.join(NEXT), next.release());
        let switched = saved.and_then(|()| self.switch(next, now));
        *self.building.lock().unwrap() = None;
        Ok(Taken::Switched(switched?))
    }

    /// Builds and switches to a saved release not yet served, if there is one.
    pub fn finish(&self, now: Timestamp) -> anyhow::Result<Option<u64>> {
        let path = self.settings.folder.join(NEXT);
        let Some(release) = read_release(&path) else {
            return Ok(None);
        };
        let next = check(release, &self.settings.key, &self.settings.service).ok();
        let served = self.serving();
        match next {
            Some(next) if served.is_none_or(|n| next.manifest().number > n) => {
                *self.building.lock().unwrap() = Some(next.hash().to_string());
                let switched = self.switch(next, now);
                *self.building.lock().unwrap() = None;
                switched.map(Some)
            }
            _ => {
                remove_any(&path)?;
                Ok(None)
            }
        }
    }

    pub fn serving(&self) -> Option<u64> {
        let active = self.active.lock().unwrap();
        active.as_ref().map(|a| a.release.manifest().number)
    }

    pub fn ask(&self, question: &str, limit: usize, today: Date) -> Result<Answer, Refused> {
        let active = self.active.lock().unwrap();
        let active = active.as_ref().ok_or(Refused::NoRelease)?;
        active.built.ask(&self.models, question, limit, today)
    }

    /// Builds `next` beside the served release, then writes, in this order, its manifest and the
    /// served file, swaps what answers, and removes every other build.
    fn switch(&self, next: Verified, now: Timestamp) -> anyhow::Result<u64> {
        let dir = fresh_dir(&self.settings, &next, now);
        let from = {
            let active = self.active.lock().unwrap();
            active.as_ref().map(|a| data_of(&a.dir))
        };
        let built = match build(&dir, &next, &self.models, from.as_deref(), now) {
            Ok(built) => built,
            Err(e) => {
                let _ = remove_any(&dir);
                return Err(e);
            }
        };
        let manifest = next.manifest();
        let kept = format!("{}-{}.json", manifest.number, next.hash());
        write_atomic(
            &manifests(&self.settings),
            Path::new(&kept),
            next.release().manifest.as_bytes(),
            Privacy::Private,
        )?;
        replace_file(
            &self.settings.folder.join(NEXT),
            &self.settings.folder.join(SERVED),
        )?;
        let number = manifest.number;
        *self.active.lock().unwrap() = Some(Active {
            release: next,
            built,
            dir: dir.clone(),
        });
        sweep(&self.settings, &[&dir])?;
        Ok(number)
    }

    /// The highest number among the manifests kept for this service: what a damaged served file
    /// cannot be used to replay.
    fn highest_kept(&self) -> u64 {
        let Ok(entries) = read_dir(manifests(&self.settings)) else {
            return 0;
        };
        entries
            .flatten()
            .filter_map(|e| read_to_string(e.path()).ok())
            .filter_map(|text| serde_json::from_str::<Manifest>(&text).ok())
            .filter(|m| m.service == self.settings.service)
            .map(|m| m.number)
            .max()
            .unwrap_or(0)
    }
}

const SERVED: &str = "served.json";
const NEXT: &str = "next.json";

fn builds(settings: &Settings) -> PathBuf {
    settings.folder.join("builds")
}

fn manifests(settings: &Settings) -> PathBuf {
    settings.folder.join("manifests")
}

fn data_of(dir: &Path) -> PathBuf {
    dir.join("data")
}

/// A folder no earlier build used, named by the release and the second it is built.
fn fresh_dir(settings: &Settings, release: &Verified, now: Timestamp) -> PathBuf {
    builds(settings).join(format!("{}-{}", release.hash(), now.as_second()))
}

/// The newest folder an earlier build of `release` left, whose vectors a new one takes over.
fn newest_build(settings: &Settings, release: &Verified) -> Option<PathBuf> {
    let prefix = format!("{}-", release.hash());
    read_dir(builds(settings))
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
        .map(|e| e.path())
        .max()
}

/// Removes every build folder but `keep`: what a switch, or a kill before one finished, left.
fn sweep(settings: &Settings, keep: &[&Path]) -> anyhow::Result<()> {
    for entry in read_dir(builds(settings))?.flatten() {
        if !keep.contains(&entry.path().as_path()) {
            remove_any(&entry.path())?;
        }
    }
    Ok(())
}

fn read_release(path: &Path) -> Option<Release> {
    serde_json::from_str(&read_to_string(path).ok()?).ok()
}

fn save(path: &Path, release: &Release) -> anyhow::Result<()> {
    let parent = path.parent().context("a saved release has a folder")?;
    let name = path.file_name().context("a saved release has a name")?;
    let bytes = serde_json::to_vec(release)?;
    write_atomic(parent, Path::new(name), &bytes, Privacy::Private)?;
    Ok(())
}
