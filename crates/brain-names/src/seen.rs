//! What was seen of the names, so that one that goes is asked about. The file holds a random key,
//! a keyed fingerprint of each value, never a value, and a keyed hash of all that. Readers take no
//! lock: every write replaces the file whole.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;

use brain_platform::fs::{Lock, Privacy, create_dir_private, remove, write_atomic};
use brain_platform::input::read_regular;
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};

use crate::sources::Source;

/// The file of brain's data folder that holds what was seen.
pub const SEEN_FILE: &str = "names-seen";
const LOCK: &str = "names-seen.lock";
/// The refusal of a damaged file, which cannot hold its own.
const HELD: &str = "names-seen.held";
const HEADER: &str = "names-seen 1";

type Print = [u8; 32];

/// The values that were seen and are in no source now.
#[derive(Debug)]
pub struct Gone {
    pub count: usize,
    /// The numbers, from 1, of the sources that last held them.
    pub sources: BTreeSet<usize>,
    prints: Vec<Print>,
    /// The key of the memory they were read from.
    key: Print,
}

/// A file that is there and is not one this wrote, by the hash of its bytes.
#[derive(Debug)]
pub struct Damaged(Print);

/// What a person has to answer.
#[derive(Debug)]
pub enum Waiting {
    Nothing,
    Gone(Gone),
    Damaged(Damaged),
}

struct Memory {
    key: Print,
    /// The gone set a person has not said yes to.
    held: Option<Print>,
    /// Each fingerprint with the number of the source that last held it.
    seen: BTreeMap<Print, usize>,
}

enum Read {
    Nothing,
    Memory(Memory),
    Damaged(Print),
}

fn hex(print: &Print) -> String {
    print.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Option<Print> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut print = [0; 32];
    for (at, byte) in print.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * at..2 * at + 2], 16).ok()?;
    }
    Some(print)
}

fn keyed(key: &Print, value: &[u8]) -> Print {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("any length of key is one");
    mac.update(value);
    mac.finalize().into_bytes().into()
}

impl Memory {
    fn parse(bytes: &[u8]) -> Option<Memory> {
        let text = std::str::from_utf8(bytes).ok()?.strip_suffix('\n')?;
        // The last line is a hash of those before it, so a file cut short is not read as whole.
        let (body, sum) = text.rsplit_once("\nsum ")?;
        let mut lines = body.split('\n');
        if lines.next()? != HEADER {
            return None;
        }
        let key = unhex(lines.next()?.strip_prefix("key ")?)?;
        if unhex(sum)? != keyed(&key, body.as_bytes()) {
            return None;
        }
        let mut memory = Memory {
            key,
            held: None,
            seen: BTreeMap::new(),
        };
        for line in lines {
            let (first, print) = line.split_once(' ')?;
            let print = unhex(print)?;
            if first == "held" {
                memory.held = Some(print);
            } else {
                memory.seen.insert(print, first.parse().ok()?);
            }
        }
        Some(memory)
    }

    fn write(&self, data: &Path) -> io::Result<()> {
        let mut text = format!("{HEADER}\nkey {}\n", hex(&self.key));
        if let Some(held) = &self.held {
            text += &format!("held {}\n", hex(held));
        }
        for (print, source) in &self.seen {
            text += &format!("{source} {}\n", hex(print));
        }
        let sum = keyed(&self.key, text.trim_end().as_bytes());
        text += &format!("sum {}\n", hex(&sum));
        write_atomic(
            data,
            Path::new(SEEN_FILE),
            text.as_bytes(),
            Privacy::Private,
        )
    }

    /// A new one, which holds nothing.
    fn new() -> io::Result<Memory> {
        let mut key = [0; 32];
        getrandom::fill(&mut key).map_err(|_| io::Error::other("no random bytes"))?;
        Ok(Memory {
            key,
            held: None,
            seen: BTreeMap::new(),
        })
    }
}

fn read(data: &Path) -> io::Result<Read> {
    // Takes no link, so a dangling one is not no memory, and waits on no pipe.
    let bytes = match read_regular(&data.join(SEEN_FILE)) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Read::Nothing),
        read => read?,
    };
    Ok(match Memory::parse(&bytes) {
        Some(memory) => Read::Memory(memory),
        None => Read::Damaged(Sha256::digest(&bytes).into()),
    })
}

/// The second fingerprint of a value that gives more than its own text, as a legal name gives its
/// short form. It goes when the last source that gave more goes, also while the text stays.
fn marked(key: &Print, print: &Print) -> Print {
    keyed(key, &[&print[..], b"more"].concat())
}

/// The fingerprint of every value of `sources`, which must all be usable, or one of them would
/// read as gone.
fn current(sources: &[Source], key: &Print) -> io::Result<BTreeMap<Print, usize>> {
    let mut current = BTreeMap::new();
    for (number, source) in (1..).zip(sources) {
        if source.names.is_err() {
            return Err(io::Error::other("a source cannot be used"));
        }
        for value in &source.values {
            // No value holds a NUL, so one at the end is the mark.
            let print = match value.strip_suffix('\0') {
                Some(text) => marked(key, &keyed(key, text.as_bytes())),
                None => keyed(key, value.as_bytes()),
            };
            current.entry(print).or_insert(number);
        }
    }
    Ok(current)
}

/// What waits for an answer. Reads only; an error is a file that is there and cannot be read.
pub fn compare(data: &Path, sources: &[Source]) -> io::Result<Waiting> {
    let memory = match read(data)? {
        Read::Nothing => return Ok(Waiting::Nothing),
        Read::Damaged(hash) => return Ok(Waiting::Damaged(Damaged(hash))),
        Read::Memory(memory) => memory,
    };
    let current = current(sources, &memory.key)?;
    let (prints, from): (Vec<Print>, BTreeSet<usize>) = memory
        .seen
        .iter()
        .filter(|(print, _)| !current.contains_key(*print))
        .map(|(print, source)| (*print, *source))
        .unzip();
    // A value and its mark that go together are one name.
    let gone: BTreeSet<&Print> = prints.iter().collect();
    let both = prints
        .iter()
        .filter(|print| gone.contains(&marked(&memory.key, print)))
        .count();
    Ok(if prints.is_empty() {
        Waiting::Nothing
    } else {
        Waiting::Gone(Gone {
            count: prints.len() - both,
            sources: from,
            prints,
            key: memory.key,
        })
    })
}

/// Whether every value of `sources` is in the memory, so that one that goes is noticed.
pub fn holds_all(data: &Path, sources: &[Source]) -> io::Result<bool> {
    let Read::Memory(memory) = read(data)? else {
        return Ok(false);
    };
    let current = current(sources, &memory.key)?;
    Ok(current.keys().all(|print| memory.seen.contains_key(print)))
}

fn locked(data: &Path) -> io::Result<Lock> {
    if !data.is_dir() {
        create_dir_private(data)?;
    }
    Lock::acquire(&data.join(LOCK))
}

/// Takes into `memory` what `current` holds, while nothing waits: a value learned beside one that
/// is gone would itself read as gone once the list is put back. True when that changed it.
fn learn(memory: &mut Memory, current: BTreeMap<Print, usize>) -> bool {
    if !memory.seen.keys().all(|print| current.contains_key(print)) {
        return false;
    }
    // With every value back the set that was said no to is gone, and a later one is asked.
    let mut changed = memory.held.take().is_some();
    for (print, source) in current {
        changed |= memory.seen.insert(print, source) != Some(source);
    }
    changed
}

/// Whether `remember` has anything to write or remove.
fn unwritten(data: &Path, sources: &[Source]) -> io::Result<bool> {
    let held = fs::symlink_metadata(data.join(HELD)).is_ok();
    Ok(match read(data)? {
        Read::Nothing => held || sources.iter().any(|source| !source.values.is_empty()),
        Read::Damaged(_) => false,
        Read::Memory(mut memory) => {
            let current = current(sources, &memory.key)?;
            held || learn(&mut memory, current)
        }
    })
}

/// Adds the values not seen before, while nothing waits. One that cannot lock or write leaves it
/// to a later call.
pub fn remember(data: &Path, sources: &[Source]) {
    let write = || -> io::Result<()> {
        // Looked at without the lock first: a check with nothing to write writes nothing.
        if !unwritten(data, sources)? {
            return Ok(());
        }
        // One that is there keeps its mode: a check changes nothing it did not write.
        if !data.is_dir() {
            create_dir_private(data)?;
        }
        let Some(_lock) = Lock::try_acquire(&data.join(LOCK))? else {
            return Ok(());
        };
        let (mut memory, new) = match read(data)? {
            Read::Nothing => (Memory::new()?, true),
            Read::Damaged(_) => return Ok(()),
            Read::Memory(memory) => (memory, false),
        };
        // A no about a file that is gone or reads again is answered.
        remove(&data.join(HELD))?;
        let current = current(sources, &memory.key)?;
        // A memory of nothing is not made: one there is stops a machine with no `names.toml`.
        if new && current.is_empty() {
            return Ok(());
        }
        if learn(&mut memory, current) {
            memory.write(data)?;
        }
        Ok(())
    };
    let _ = write();
}

/// The fingerprint of the set `gone` counts.
fn set_of(key: &Print, gone: &Gone) -> Print {
    keyed(key, gone.prints.as_flattened())
}

/// Whether that very set is kept as not said yes to. Reads only.
pub fn held(data: &Path, waiting: &Waiting) -> io::Result<bool> {
    Ok(match waiting {
        Waiting::Nothing => false,
        Waiting::Gone(gone) => match read(data)? {
            Read::Memory(memory) => memory.held == Some(set_of(&memory.key, gone)),
            _ => false,
        },
        Waiting::Damaged(Damaged(hash)) => {
            let hash = hex(hash);
            read_regular(&data.join(HELD)).is_ok_and(|held| held == hash.as_bytes())
        }
    })
}

/// Keeps what waits as not said yes to. False when that very set is kept already, or when the
/// memory no longer holds what `waiting` was read from.
pub fn hold(data: &Path, waiting: &Waiting) -> io::Result<bool> {
    if matches!(waiting, Waiting::Nothing) {
        return Ok(false);
    }
    let _lock = locked(data)?;
    if held(data, waiting)? {
        return Ok(false);
    }
    match waiting {
        Waiting::Nothing => Ok(false),
        Waiting::Gone(gone) => {
            let Read::Memory(mut memory) = read(data)? else {
                return Ok(false);
            };
            // Said yes to meanwhile, or a new file under a new key.
            if !gone.prints.iter().all(|p| memory.seen.contains_key(p)) {
                return Ok(false);
            }
            memory.held = Some(set_of(&memory.key, gone));
            memory.write(data)?;
            Ok(true)
        }
        Waiting::Damaged(Damaged(hash)) => {
            if !matches!(read(data)?, Read::Damaged(there) if there == *hash) {
                return Ok(false);
            }
            write_atomic(
                data,
                Path::new(HELD),
                hex(hash).as_bytes(),
                Privacy::Private,
            )?;
            Ok(true)
        }
    }
}

/// Drops what is held, so it is asked about again.
pub fn release(data: &Path) -> io::Result<()> {
    let _lock = locked(data)?;
    unhold(data)
}

/// `release`, for a caller that must not wait: an error while another holds the lock.
pub fn try_release(data: &Path) -> io::Result<()> {
    let Some(_lock) = Lock::try_acquire(&data.join(LOCK))? else {
        return Err(ErrorKind::WouldBlock.into());
    };
    unhold(data)
}

/// Only under the lock.
fn unhold(data: &Path) -> io::Result<()> {
    remove(&data.join(HELD))?;
    if let Read::Memory(mut memory) = read(data)?
        && memory.held.take().is_some()
    {
        memory.write(data)?;
    }
    Ok(())
}

/// A person's yes: forgets what `waiting` counted and no source holds now, and nothing else, or
/// starts a damaged file again with the values there are now.
pub fn accept(data: &Path, waiting: &Waiting, sources: &[Source]) -> io::Result<()> {
    let _lock = locked(data)?;
    match (waiting, read(data)?) {
        // Not a memory made new since: it may hold a no of its own.
        (Waiting::Gone(gone), Read::Memory(mut memory)) if memory.key == gone.key => {
            let current = current(sources, &memory.key)?;
            for print in gone.prints.iter().filter(|p| !current.contains_key(*p)) {
                memory.seen.remove(print);
            }
            memory.held = None;
            // What is there now is remembered too, or a name added with this change could go
            // unasked before the next check. Not while another is gone.
            learn(&mut memory, current);
            memory.write(data)
        }
        (Waiting::Damaged(Damaged(asked)), Read::Damaged(there)) if *asked == there => {
            let mut memory = Memory::new()?;
            memory.seen = current(sources, &memory.key)?;
            memory.write(data)?;
            remove(&data.join(HELD))
        }
        _ => Ok(()),
    }
}
