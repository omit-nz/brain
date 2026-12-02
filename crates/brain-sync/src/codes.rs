//! The codes a person reads and types: the recovery code, and the two codes of a join. And the
//! names a computer and a person carry.

use std::fmt;
use std::str::FromStr;

use anyhow::{Result, bail};
use brain_log::{Key, WorkspaceId};
use data_encoding::BASE32_NOPAD;
use ed25519_dalek::SigningKey;
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey, StaticSecret};

/// Groups of four, joined by dashes.
fn grouped(text: &str) -> String {
    text.as_bytes()
        .chunks(4)
        .map(|c| std::str::from_utf8(c).unwrap_or(""))
        .collect::<Vec<_>>()
        .join("-")
}

fn ungrouped(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// The recovery code: the workspace and the seed its recovery keys come from, with a check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryCode {
    pub workspace: WorkspaceId,
    pub seed: [u8; 32],
}

pub struct RecoveryKeys {
    pub signing: SigningKey,
    pub wrapping: StaticSecret,
}

impl RecoveryCode {
    pub fn keys(&self) -> RecoveryKeys {
        let h = Hkdf::<Sha256>::new(Some(b"brain recovery v1"), &self.seed);
        let (mut s, mut w) = ([0u8; 32], [0u8; 32]);
        h.expand(b"signing", &mut s).expect("32 bytes");
        h.expand(b"wrapping", &mut w).expect("32 bytes");
        RecoveryKeys {
            signing: SigningKey::from_bytes(&s),
            wrapping: StaticSecret::from(w),
        }
    }
}

impl fmt::Display for RecoveryCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut bytes = self.workspace.0.to_vec();
        bytes.extend_from_slice(&self.seed);
        let check = Sha256::digest(&bytes);
        bytes.extend_from_slice(&check[..2]);
        f.write_str(&grouped(&BASE32_NOPAD.encode(&bytes)))
    }
}

impl FromStr for RecoveryCode {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<RecoveryCode> {
        let Ok(bytes) = BASE32_NOPAD.decode(ungrouped(s).as_bytes()) else {
            bail!("that is not a recovery code");
        };
        if bytes.len() != 16 + 32 + 2 {
            bail!("that is not a recovery code");
        }
        let (body, check) = bytes.split_at(48);
        if Sha256::digest(body)[..2] != *check {
            bail!("that recovery code has a mistake in it");
        }
        Ok(RecoveryCode {
            workspace: WorkspaceId(body[..16].try_into().unwrap()),
            seed: body[16..].try_into().unwrap(),
        })
    }
}

/// Eight characters one side shows and the other types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinCode(String);

impl JoinCode {
    /// Whether what a person typed is this code, ignoring case, spaces and dashes.
    pub fn matches(&self, typed: &str) -> bool {
        ungrouped(typed) == ungrouped(&self.0)
    }
}

impl fmt::Display for JoinCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn digest(domain: &str, parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update((domain.len() as u32).to_be_bytes());
    h.update(domain.as_bytes());
    for p in parts {
        h.update((p.len() as u32).to_be_bytes());
        h.update(p);
    }
    h.finalize().into()
}

/// What a joining computer commits to before it learns the approver's number.
pub fn commit(sign_pk: &Key, wrap_pk: &PublicKey, name: &str, nonce: &[u8; 16]) -> [u8; 32] {
    digest(
        "brain join commit v1",
        &[&sign_pk.0, wrap_pk.as_bytes(), name.as_bytes(), nonce],
    )
}

pub fn reveal_matches(
    committed: &[u8; 32],
    sign_pk: &Key,
    wrap_pk: &PublicKey,
    name: &str,
    nonce: &[u8; 16],
) -> bool {
    &commit(sign_pk, wrap_pk, name, nonce) == committed
}

/// The two codes of a join: the first is shown by the new computer and typed on the approving
/// one; the second is shown by the approver and typed on the new one. Each covers the workspace,
/// the new keys, the key the reveal was sealed to and both numbers.
pub fn join_codes(
    workspace: &WorkspaceId,
    sign_pk: &Key,
    wrap_pk: &PublicKey,
    reply_pk: &[u8; 32],
    nonce_new: &[u8; 16],
    nonce_approver: &[u8; 16],
) -> (JoinCode, JoinCode) {
    let parts: [&[u8]; 6] = [
        &workspace.0,
        &sign_pk.0,
        wrap_pk.as_bytes(),
        reply_pk,
        nonce_new,
        nonce_approver,
    ];
    let code = |domain: &str| {
        let d = digest(domain, &parts);
        let text = BASE32_NOPAD.encode(&d[..5]);
        JoinCode(grouped(&text))
    };
    (code("brain join approve v1"), code("brain join finish v1"))
}

/// A computer's name as the space holds it: lower-case letters, digits and dashes, at most 30,
/// made unique among `taken` with `-2` and on.
pub fn computer_name(raw: &str, taken: &[String]) -> String {
    let mut name: String = raw
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    while name.contains("--") {
        name = name.replace("--", "-");
    }
    let mut name = name.trim_matches('-').chars().take(30).collect::<String>();
    name = name.trim_end_matches('-').to_string();
    if name.is_empty() {
        name = "computer".into();
    }
    let mut candidate = name.clone();
    let mut n = 2;
    while taken.contains(&candidate) {
        let suffix = format!("-{n}");
        let keep: String = name.chars().take(30 - suffix.len()).collect();
        candidate = format!("{keep}{suffix}");
        n += 1;
    }
    candidate
}

/// A person's name: one clean line of 1 to 60 characters, as the rest of brain holds it.
pub fn check_name(name: &str) -> Result<()> {
    let n = name.trim().chars().count();
    if !(1..=60).contains(&n) || name.chars().any(char::is_control) {
        bail!("a name is 1 to 60 characters on one line");
    }
    Ok(())
}
