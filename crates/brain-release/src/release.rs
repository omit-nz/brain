//! The signed manifest of a release, and the rules for taking one. The signature is over the
//! manifest's bytes as sent, so nothing is written out again before it is checked.

use std::collections::BTreeMap;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const FORMAT: u32 = 1;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub sha256: String,
    /// When the person first said yes to these bytes, in the unbroken run that holds them.
    pub approved_at: Timestamp,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format: u32,
    /// The one service this release is for.
    pub service: String,
    pub number: u64,
    /// The hash of the manifest before this one.
    pub previous: Option<String>,
    /// When the person said yes to this release.
    pub approved_at: Timestamp,
    /// Each note by its path in the published folder, `/`-separated.
    pub notes: BTreeMap<String, Entry>,
}

/// As sent: the manifest's own bytes, its signature, and each note's text by path.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub manifest: String,
    pub signature: String,
    pub notes: BTreeMap<String, String>,
}

/// A release that passed `check`; only `check` makes one.
pub struct Verified {
    release: Release,
    manifest: Manifest,
    hash: String,
    fingerprint: String,
}

impl Verified {
    pub fn release(&self) -> &Release {
        &self.release
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The SHA-256 of the manifest's bytes.
    pub fn hash(&self) -> &str {
        &self.hash
    }

    /// The SHA-256 of the public key that signed it.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }
}

/// The release a new one is signed on top of.
pub struct Last<'a> {
    pub manifest: &'a Manifest,
    pub hash: &'a str,
}

/// What taking a release comes to.
pub enum Accepted {
    /// It is the one already served.
    Current,
    Next(Box<Verified>),
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("the signature does not verify")]
    Signature,
    #[error("the manifest cannot be read")]
    Malformed,
    #[error("the release is in a format this version does not read")]
    Format,
    #[error("the release is for another service")]
    Service,
    #[error("a note's path is not one inside the published folder")]
    Path,
    #[error("the notes are not the ones the manifest names")]
    Notes,
    #[error("the release does not follow the one served")]
    Order,
    #[error("a note's approved time does not follow from the one served")]
    ApprovedAt,
}

/// A release of `notes` on top of `last`, approved at `now`.
pub fn sign(
    last: Option<Last<'_>>,
    service: &str,
    notes: BTreeMap<String, String>,
    now: Timestamp,
    key: &SigningKey,
) -> Release {
    let carried = last.as_ref().map(|l| carried(l.manifest));
    let entries = notes
        .iter()
        .map(|(path, text)| {
            let sha256 = sha256(text.as_bytes());
            let approved_at = carried
                .as_ref()
                .and_then(|c| c.get(sha256.as_str()).copied())
                .unwrap_or(now);
            let entry = Entry {
                sha256,
                approved_at,
            };
            (path.clone(), entry)
        })
        .collect();
    let manifest = Manifest {
        format: FORMAT,
        service: service.to_string(),
        number: last.as_ref().map_or(1, |l| l.manifest.number + 1),
        previous: last.map(|l| l.hash.to_string()),
        approved_at: now,
        notes: entries,
    };
    let manifest = serde_json::to_string(&manifest).expect("a manifest always serialises");
    let signature = URL_SAFE_NO_PAD.encode(key.sign(manifest.as_bytes()).to_bytes());
    Release {
        manifest,
        signature,
        notes,
    }
}

/// The signature, the format, the service, the paths and the notes' hashes; nothing about order.
/// What a service runs on the release it saved before serving it again.
pub fn check(release: Release, key: &VerifyingKey, service: &str) -> Result<Verified, Refused> {
    let signature = URL_SAFE_NO_PAD
        .decode(&release.signature)
        .ok()
        .and_then(|s| <[u8; 64]>::try_from(s).ok())
        .map(|s| Signature::from_bytes(&s))
        .ok_or(Refused::Signature)?;
    key.verify_strict(release.manifest.as_bytes(), &signature)
        .map_err(|_| Refused::Signature)?;
    let manifest: Manifest =
        serde_json::from_str(&release.manifest).map_err(|_| Refused::Malformed)?;
    if manifest.format != FORMAT {
        return Err(Refused::Format);
    }
    if manifest.service != service {
        return Err(Refused::Service);
    }
    if !manifest.notes.keys().all(|p| stays_inside(p)) {
        return Err(Refused::Path);
    }
    let same_paths = manifest.notes.keys().eq(release.notes.keys());
    let same_bytes = manifest
        .notes
        .values()
        .zip(release.notes.values())
        .all(|(entry, text)| entry.sha256 == sha256(text.as_bytes()));
    if !(same_paths && same_bytes) {
        return Err(Refused::Notes);
    }
    Ok(Verified {
        hash: sha256(release.manifest.as_bytes()),
        fingerprint: sha256(key.as_bytes()),
        release,
        manifest,
    })
}

/// `check`, then that the release follows `served`. One served for another service or under
/// another key counts as none, and with none any number and approved times are taken.
pub fn accept(
    release: Release,
    key: &VerifyingKey,
    service: &str,
    served: Option<&Verified>,
) -> Result<Accepted, Refused> {
    let new = check(release, key, service)?;
    let Some(served) =
        served.filter(|s| s.manifest.service == service && s.fingerprint == new.fingerprint)
    else {
        return Ok(Accepted::Next(Box::new(new)));
    };
    if new.hash == served.hash {
        return Ok(Accepted::Current);
    }
    let follows = served.manifest.number.checked_add(1) == Some(new.manifest.number)
        && new.manifest.previous.as_deref() == Some(served.hash.as_str());
    if !follows {
        return Err(Refused::Order);
    }
    let carried = carried(&served.manifest);
    let honest = new.manifest.notes.values().all(|e| {
        let approved = carried.get(e.sha256.as_str()).copied();
        e.approved_at == approved.unwrap_or(new.manifest.approved_at)
    });
    if !honest {
        return Err(Refused::ApprovedAt);
    }
    Ok(Accepted::Next(Box::new(new)))
}

/// The approved time of each note's bytes in `manifest`, which the next release keeps.
fn carried(manifest: &Manifest) -> BTreeMap<&str, Timestamp> {
    manifest
        .notes
        .values()
        .map(|e| (e.sha256.as_str(), e.approved_at))
        .collect()
}

/// Whether `path` names a note inside the folder it is relative to, with no hidden part.
fn stays_inside(path: &str) -> bool {
    path.ends_with(".md")
        && !path.contains(|c: char| c == '\\' || c.is_control())
        && path
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.'))
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
