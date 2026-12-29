//! What a person reads and types: the recovery kit's text, the two codes of a join, and the names
//! a computer and a person carry. No secret here prints. `DESIGN.md` writes down every byte.

use data_encoding::BASE32_NOPAD;
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use crate::codec::{Reader, Writer};
use crate::keys::framed;
use crate::{Device, DeviceSeed, Error, Id, Result, WrapPublic};

const KIT: &[u8] = b"brain kit v1";

/// The version of the kit's layout, the only one there is.
const KIT_VERSION: u8 = 1;

/// The bytes of the kit's check.
const CHECK: usize = 4;

/// The hash of a kit's body, which holds the seed.
fn digest(body: &[u8]) -> [u8; 32] {
    Sha256::digest(&*Zeroizing::new(framed(KIT, body))).into()
}

/// A dash as a keyboard types it, or as an editor rewrites it.
fn dash(c: char) -> bool {
    matches!(c, '-' | '\u{2010}'..='\u{2015}' | '\u{2212}')
}

/// What was typed, with whitespace and dashes gone and lower case read as upper case. 0, 1 and 8
/// are in no kit, so each reads as the letter it is mistaken for: O, I and B. L is in the
/// alphabet, so it reads as itself.
fn ungrouped(typed: &str) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(typed.len()));
    typed
        .chars()
        .filter(|c| !c.is_whitespace() && !dash(*c))
        .for_each(|c| {
            out.push(match c.to_ascii_uppercase() {
                '0' => 'O',
                '1' => 'I',
                '8' => 'B',
                c => c,
            })
        });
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

impl Drop for RecoveryCode {
    fn drop(&mut self) {
        self.relay.zeroize();
        self.ticket.zeroize();
    }
}

impl RecoveryCode {
    /// The kit in groups of four, which a person writes down and types back.
    pub fn to_text(&self) -> Zeroizing<String> {
        // The version, three fixed fields, two lengths and the check: no write moves the seed.
        let room = 1 + 32 + 16 + 32 + 4 + self.relay.len() + 4 + self.ticket.len() + CHECK;
        let mut w = Writer::with_capacity(room);
        w.u8(KIT_VERSION)
            .raw(&*self.seed.to_bytes())
            .raw(&self.org)
            .raw(&self.genesis)
            .bytes(self.relay.as_bytes())
            .bytes(self.ticket.as_bytes());
        let mut bytes = Zeroizing::new(w.into_bytes());
        let check = digest(&bytes);
        bytes.extend_from_slice(&check[..CHECK]);
        let plain = Zeroizing::new(BASE32_NOPAD.encode(&bytes));
        Zeroizing::new(grouped(&plain))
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
        if digest(body)[..CHECK] != *check {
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
pub struct JoinCode {
    _text: String,
}

impl JoinCode {
    pub fn text(&self) -> &str {
        todo!("Task 6")
    }

    /// Whether what a person typed is this code, ignoring case, spaces and dashes.
    pub fn matches(&self, typed: &str) -> bool {
        let _ = typed;
        todo!("Task 6")
    }
}

/// The two codes of a join: `approve` is shown by the new computer and typed on the approving
/// one, `finish` is shown by the approver and typed on the new one.
pub struct JoinCodes {
    pub approve: JoinCode,
    pub finish: JoinCode,
}

/// A number each side of a join picks. Its width and how it is made are Task 10's, so nothing
/// outside this crate can make or read one yet.
pub struct Number {
    _layout: (),
}

/// What a joining computer commits to before it learns the approver's number: the `Device` it
/// will reveal, the reply key its reveal is sealed to, the name the person went by before, if any,
/// and its own number.
pub fn commit(
    device: &Device,
    reply: &WrapPublic,
    old_name: Option<&str>,
    number: &Number,
) -> [u8; 32] {
    let _ = (device, reply, old_name, number);
    todo!("Task 6")
}

/// The two codes, each covering the organisation, the new computer's keys, the reply key and
/// both numbers.
pub fn join_codes(
    org: Id,
    joiner: &Device,
    reply: &WrapPublic,
    number_new: &Number,
    number_approver: &Number,
) -> JoinCodes {
    let _ = (org, joiner, reply, number_new, number_approver);
    todo!("Task 6")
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
        let keep = name[..name.len().min(30 - suffix.len())].trim_end_matches('-');
        candidate = format!("{keep}{suffix}");
        n += 1;
    }
    candidate
}

/// Whether a character can change how the line it sits in reads, or shows as nothing: a control,
/// a line or paragraph end, any format character but the two joiners, a variation selector, a
/// filler or the blank braille pattern.
pub fn hides(c: char) -> bool {
    c.is_control()
        || matches!(c,
            // Format characters (Unicode category Cf), without U+200C and U+200D.
            '\u{00ad}' | '\u{0600}'..='\u{0605}' | '\u{061c}' | '\u{06dd}' | '\u{070f}'
            | '\u{0890}'..='\u{0891}' | '\u{08e2}' | '\u{200b}' | '\u{200e}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
            | '\u{feff}' | '\u{fff0}'..='\u{fffb}' | '\u{110bd}' | '\u{110cd}'
            | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}'
            // Line and paragraph ends.
            | '\u{2028}'..='\u{2029}'
            // The combining grapheme joiner and the variation selectors.
            | '\u{034f}' | '\u{180b}'..='\u{180f}' | '\u{fe00}'..='\u{fe0f}'
            // The Khmer inherent vowels, which show as nothing.
            | '\u{17b4}'..='\u{17b5}'
            // The Hangul and Khitan fillers, the blank braille pattern and the null notehead.
            | '\u{115f}'..='\u{1160}' | '\u{3164}' | '\u{ffa0}' | '\u{16fe4}' | '\u{2800}'
            | '\u{1d159}')
}

/// Whether a joiner (U+200C or U+200D) sits where no script needs one: at an end, or beside
/// ASCII, a space or another joiner. After the Malayalam virama it may end a word, which is how
/// a chillu was once spelled.
fn stray_joiner(name: &str) -> bool {
    let joiner = |c: &char| matches!(c, '\u{200c}' | '\u{200d}');
    let chars: Vec<char> = name.chars().collect();
    let plain = |at: Option<usize>| {
        at.and_then(|at| chars.get(at))
            .is_none_or(|c| c.is_ascii() || c.is_whitespace() || joiner(c))
    };
    chars.iter().enumerate().any(|(at, c)| {
        let left = at.checked_sub(1);
        let ends_a_chillu = left.is_some_and(|left| chars[left] == '\u{d4d}')
            && chars.get(at + 1).is_none_or(|c| c.is_whitespace());
        joiner(c) && (plain(left) || (!ends_a_chillu && plain(Some(at + 1))))
    })
}

/// A person's name: one clean line of 1 to 60 characters with a letter or number in it and no
/// space at either end.
pub fn check_name(name: &str) -> Result<()> {
    let length = name.chars().count();
    if !(1..=60).contains(&length)
        || name.trim() != name
        || name.chars().any(hides)
        || !name.chars().any(char::is_alphanumeric)
        || stray_joiner(name)
    {
        return Err(Error::Malformed);
    }
    Ok(())
}
