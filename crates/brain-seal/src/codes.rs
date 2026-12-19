//! What a person reads and types: the recovery kit's text, the two codes of a join, and the names
//! a computer and a person carry. No secret here prints. `DESIGN.md` writes down every byte.

use std::fmt;

use data_encoding::BASE32_NOPAD;
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::codec::{Canonical, Reader, Writer};
use crate::keys::random;
use crate::{Device, DeviceSeed, Error, Id, Result, WrapPublic};

const COMMIT: &[u8] = b"brain join commit v1";
const APPROVE: &[u8] = b"brain join approve v1";
const FINISH: &[u8] = b"brain join finish v1";
const KIT: &[u8] = b"brain kit v1";

/// The version of the kit's layout, the only one there is.
const KIT_VERSION: u8 = 1;

/// The bytes of the kit's check.
const CHECK: usize = 4;

/// SHA-256 over the domain's length, the domain and the body, as an identity signature frames what
/// it signs.
fn framed(domain: &[u8], body: &[u8]) -> [u8; 32] {
    let len = u8::try_from(domain.len()).expect("a domain is under 256 bytes");
    Sha256::new()
        .chain_update([len])
        .chain_update(domain)
        .chain_update(body)
        .finalize()
        .into()
}

/// What was typed, with spaces, line ends and dashes gone and lower case read as upper case.
fn ungrouped(typed: &str) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(typed.len()));
    typed
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .for_each(|c| out.push(c.to_ascii_uppercase()));
    out
}

/// Groups of four with a dash between.
fn grouped(plain: &str) -> String {
    let mut out = String::with_capacity(plain.len() + plain.len() / 4);
    for (at, c) in plain.chars().enumerate() {
        if at > 0 && at % 4 == 0 {
            out.push('-');
        }
        out.push(c);
    }
    out
}

/// The recovery kit as a person holds it: the seed of the kit's computer, the organisation, the
/// genesis hash and the relay address and ticket the team was made with.
pub struct RecoveryCode {
    pub seed: DeviceSeed,
    pub org: Id,
    pub genesis: [u8; 32],
    pub relay: String,
    pub ticket: String,
}

impl RecoveryCode {
    /// The kit in groups of four, which a person writes down and types back.
    pub fn to_text(&self) -> String {
        let mut w = Writer::default();
        w.u8(KIT_VERSION)
            .raw(&*self.seed.to_bytes())
            .raw(&self.org)
            .raw(&self.genesis)
            .bytes(self.relay.as_bytes())
            .bytes(self.ticket.as_bytes());
        let mut bytes = Zeroizing::new(w.into_bytes());
        let check = framed(KIT, &bytes);
        bytes.extend_from_slice(&check[..CHECK]);
        let plain = Zeroizing::new(BASE32_NOPAD.encode(&bytes));
        grouped(&plain)
    }

    /// The kit from what was typed, ignoring case, spaces and dashes, or why it is not one.
    pub fn parse(typed: &str) -> Result<RecoveryCode> {
        let bytes = Zeroizing::new(
            BASE32_NOPAD
                .decode(ungrouped(typed).as_bytes())
                .map_err(|_| Error::Malformed)?,
        );
        let at = bytes.len().checked_sub(CHECK).ok_or(Error::Malformed)?;
        let (body, check) = bytes.split_at(at);
        if framed(KIT, body)[..CHECK] != *check {
            return Err(Error::Malformed);
        }
        let mut r = Reader::new(body);
        if r.u8()? != KIT_VERSION {
            return Err(Error::Suite);
        }
        let seed = Zeroizing::new(r.array::<32>()?);
        let kit = RecoveryCode {
            seed: DeviceSeed::from_bytes(&seed),
            org: r.array()?,
            genesis: r.array()?,
            relay: r.string()?,
            ticket: r.string()?,
        };
        r.end()?;
        if kit.relay.is_empty() {
            return Err(Error::Malformed);
        }
        Ok(kit)
    }
}

/// A code one side shows and the other types.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct JoinCode {
    text: String,
}

impl JoinCode {
    fn of(domain: &[u8], body: &[u8]) -> JoinCode {
        let hash = framed(domain, body);
        JoinCode {
            text: grouped(&BASE32_NOPAD.encode(&hash[..5])),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The one spelling a `done` signs: the eight characters with no dash.
    pub(crate) fn normalised(&self) -> Zeroizing<String> {
        ungrouped(&self.text)
    }

    /// Whether what a person typed is this code, ignoring case, spaces and dashes.
    pub fn matches(&self, typed: &str) -> bool {
        ungrouped(typed) == self.normalised()
    }
}

/// The two codes of a join: `approve` is shown by the new computer and typed on the approving
/// one, `finish` is shown by the approver and typed on the new one.
pub struct JoinCodes {
    pub approve: JoinCode,
    pub finish: JoinCode,
}

/// A number each side of a join picks: 32 bytes. It is secret until the two codes are typed.
#[derive(Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct Number([u8; 32]);

impl fmt::Debug for Number {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Number(..)")
    }
}

impl Number {
    pub fn random() -> Number {
        Number(random())
    }

    /// The approver's number for request `request`, which it makes again after a restart from the
    /// one seed it keeps.
    pub fn for_request(approver: &DeviceSeed, org: Id, request: u64) -> Number {
        Number(*approver.join_number(org, request))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Number> {
        Ok(Number(bytes.try_into().map_err(|_| Error::Malformed)?))
    }

    pub fn to_bytes(&self) -> [u8; 32] {
        self.0
    }
}

impl Canonical for Number {
    fn write(&self, w: &mut Writer) {
        w.raw(&self.0);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(Number(r.array()?))
    }
}

/// What a joining computer commits to before it learns the approver's number: the `Device` it
/// will reveal, the reply key its challenge is sealed to, the name the person went by before, if
/// any, and its own number.
pub fn commit(
    device: &Device,
    reply: &WrapPublic,
    old_name: Option<&str>,
    number: &Number,
) -> [u8; 32] {
    let mut w = Writer::default();
    device.write(&mut w);
    reply.write(&mut w);
    w.option(old_name.as_ref(), |w, name| {
        w.bytes(name.as_bytes());
    });
    number.write(&mut w);
    framed(COMMIT, &Zeroizing::new(w.into_bytes()))
}

/// The two codes, each covering the organisation, the new computer's keys, the reply key its
/// challenge is sealed to and both numbers.
pub fn join_codes(
    org: Id,
    joiner: &Device,
    reply: &WrapPublic,
    number_new: &Number,
    number_approver: &Number,
) -> JoinCodes {
    let mut w = Writer::default();
    w.raw(&org);
    joiner.write(&mut w);
    reply.write(&mut w);
    number_new.write(&mut w);
    number_approver.write(&mut w);
    let body = Zeroizing::new(w.into_bytes());
    JoinCodes {
        approve: JoinCode::of(APPROVE, &body),
        finish: JoinCode::of(FINISH, &body),
    }
}

/// A computer's name as the team holds it: lower case letters, digits and dashes, at most 30,
/// made unique among `taken` with `-2` and on.
pub fn computer_name(raw: &str, taken: &[String]) -> String {
    let mut name = String::new();
    for c in raw.chars().flat_map(char::to_lowercase) {
        let c = if c.is_ascii_alphanumeric() { c } else { '-' };
        if c != '-' || !(name.is_empty() || name.ends_with('-')) {
            name.push(c);
        }
    }
    name.truncate(30);
    name.truncate(name.trim_end_matches('-').len());
    if name.is_empty() {
        name.push_str("computer");
    }
    let mut candidate = name.clone();
    let mut n = 2u64;
    while taken.contains(&candidate) {
        let suffix = format!("-{n}");
        let keep = &name[..name.len().min(30 - suffix.len())];
        candidate = format!("{keep}{suffix}");
        n += 1;
    }
    candidate
}

/// Whether a character can change how the line it sits in reads: a control, a line or paragraph
/// end, a direction mark or override, or one that takes no width. The joiners U+200C and U+200D
/// are kept, since names in several scripts are spelled with them.
fn hides(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{00ad}' | '\u{061c}' | '\u{180e}' | '\u{200b}' | '\u{200e}' | '\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}'
            | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
}

/// A person's name: one clean line of 1 to 60 characters, with no space at either end.
pub fn check_name(name: &str) -> Result<()> {
    let length = name.chars().count();
    if !(1..=60).contains(&length) || name.trim() != name || name.chars().any(hides) {
        return Err(Error::Malformed);
    }
    Ok(())
}
