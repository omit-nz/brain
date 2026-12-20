use std::fs::{read_dir, read_to_string};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use anyhow::Context;
use brain_platform::fs::{Privacy, create_dir_private, remove_any, replace_file, write_atomic};
use brain_release::{Accepted, Manifest, Release, TooLong, Verified, accept, check, cut};
use ed25519_dalek::VerifyingKey;
use jiff::Timestamp;
use jiff::civil::Date;

use crate::built::{Answer, Built, Models, Refused, build, data_of};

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
    #[error("a note of the release cannot be cut into passages that fit: {0}")]
    Cut(#[from] TooLong),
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
    /// The manifest of the release being taken; one at a time.
    building: Mutex<Option<String>>,
}

/// The claim on the build: held until the switch is done or
/// failed, and let go on a panic too.
struct Claim<'a>(&'a Mutex<Option<String>>);

impl Claim<'_> {
    /// Says which release the claim is for, once it is known.
    fn names(&self, manifest: &str) {
        *lock(self.0) = Some(manifest.to_string());
    }
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        *lock(self.0) = None;
    }
}

/// The value is replaced whole under every lock here, so a panic elsewhere leaves nothing torn.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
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

    /// Claims the build for the release with this manifest, or says what holds it.
    fn claim(&self, manifest: &str) -> Result<Claim<'_>, TakeError> {
        let mut building = lock(&self.building);
        if let Some(held) = building.as_ref() {
            return Err(TakeError::Busy {
                same: held == manifest,
            });
        }
        *building = Some(manifest.to_string());
        Ok(Claim(&self.building))
    }

    /// What the served release makes of `release`: the one served, the next, or a refusal.
    fn decide(&self, release: Release) -> Result<Accepted, TakeError> {
        let active = lock(&self.active);
        Ok(accept(
            release,
            &self.settings.key,
            &self.settings.service,
            active.as_ref().map(|a| &a.release),
        )?)
    }

    /// Accepts and saves a release, so a restart finishes it, then builds it and switches. The
    /// claim is tried before the one decision, so a next release is decided under it and what is
    /// decided holds until it is switched; the served release and a refusal of its signature or
    /// number are answered whether or not the claim was won.
    pub fn take(&self, release: Release, now: Timestamp) -> Result<Taken, TakeError> {
        let claim = self.claim(&release.manifest);
        let Accepted::Next(next) = self.decide(release)? else {
            return Ok(Taken::Current);
        };
        let _claim = claim?;
        let next = *next;
        if !self.keeps_floor(&next)? {
            return Err(brain_release::Refused::Order.into());
        }
        for (path, raw) in &next.release().notes {
            cut(path, raw, &*self.models.tokens)?;
        }
        save(&self.settings.folder.join(NEXT), next.release())?;
        Ok(Taken::Switched(self.switch(next, now)?))
    }

    /// Builds and switches to a saved release not yet served, if there is one and no release is
    /// being taken. Meant for a start, before takes are reachable: a take that arrives while it
    /// reads the saved release meets a claim not yet named and is told another release builds.
    /// `None` is also what a take in progress answers: ask again once it is done.
    pub fn finish(&self, now: Timestamp) -> anyhow::Result<Option<u64>> {
        let Ok(claim) = self.claim("") else {
            return Ok(None);
        };
        let path = self.settings.folder.join(NEXT);
        let Some(release) = read_release(&path) else {
            return Ok(None);
        };
        claim.names(&release.manifest);
        match check(release, &self.settings.key, &self.settings.service).ok() {
            Some(next) if self.serving().is_none_or(|n| next.manifest().number > n) => {
                self.switch(next, now).map(Some)
            }
            _ => {
                remove_any(&path)?;
                Ok(None)
            }
        }
    }

    pub fn serving(&self) -> Option<u64> {
        lock(&self.active)
            .as_ref()
            .map(|a| a.release.manifest().number)
    }

    pub fn ask(&self, question: &str, limit: usize, today: Date) -> Result<Answer, Refused> {
        let active = lock(&self.active);
        let active = active.as_ref().ok_or(Refused::NoRelease)?;
        active.built.ask(&self.models, question, limit, today)
    }

    /// Builds `next` beside the served release, then writes, in this order, its manifest and the
    /// served file, swaps what answers, and removes every other build.
    fn switch(&self, next: Verified, now: Timestamp) -> anyhow::Result<u64> {
        let dir = fresh_dir(&self.settings, &next, now);
        let from = lock(&self.active).as_ref().map(|a| data_of(&a.dir));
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
        *lock(&self.active) = Some(Active {
            release: next,
            built,
            dir: dir.clone(),
        });
        sweep(&self.settings, &[&dir])?;
        Ok(number)
    }

    /// Whether `next` may be taken against the manifests kept for this service: none of a higher
    /// number, and none of its own number but another release. What a damaged served file cannot
    /// be used to replay; the release a kill left kept but not served is still taken. A kept
    /// manifest that cannot be read counts by its name, and a folder that cannot be listed refuses.
    fn keeps_floor(&self, next: &Verified) -> anyhow::Result<bool> {
        let number = next.manifest().number;
        for entry in read_dir(manifests(&self.settings))?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some((kept, hash)) = name
                .strip_suffix(".json")
                .and_then(|n| n.split_once('-'))
                .and_then(|(n, hash)| Some((n.parse::<u64>().ok()?, hash)))
            else {
                continue;
            };
            let theirs = read_to_string(entry.path())
                .ok()
                .and_then(|text| serde_json::from_str::<Manifest>(&text).ok())
                .is_none_or(|m| m.service == self.settings.service);
            if theirs && (kept > number || (kept == number && hash != next.hash())) {
                return Ok(false);
            }
        }
        Ok(true)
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
