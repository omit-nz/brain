//! The token a printed room watch carries in place of a caller id. `room_join` mints one for each
//! command it prints; `brain room watch --follow <token>` is let in as the caller that joined, to
//! that room and that reader only, for as long as it keeps reading.

use std::path::Path;

use anyhow::Context;
use brain_index::{Asker, store::Store};
use jiff::Timestamp;
use sha2::{Digest, Sha256};

use crate::callers;

/// How long a token lasts with no read: each read pass starts the time again.
const IDLE: i64 = 24 * 60 * 60;

fn hash(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A token for `caller` to watch `room` as `reader`; the store keeps only its hash.
pub fn mint(
    data: &Path,
    caller: Option<&str>,
    room: &str,
    reader: &str,
    now: Timestamp,
) -> anyhow::Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no randomness for a token: {e}"))?;
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Store::open(data)?
        .add_watch_token(&hash(&token), caller, room, reader, now.as_second(), IDLE)
        .context("keeping the watch token")?;
    Ok(token)
}

/// Deletes the tokens `caller` holds for `reader` in `room`, and says how many.
pub fn revoke(
    data: &Path,
    caller: Option<&str>,
    room: &str,
    reader: &str,
) -> anyhow::Result<usize> {
    Store::open(data)?.delete_watch_tokens(caller, room, reader)
}

/// The caller `token` lets a watch of `rooms` as `reader` in as, asked again at each read pass:
/// an unknown or lapsed token, one for another room or reader, and one whose caller has since been
/// revoked watch nothing. A token minted for a caller brain could not place is let in as no one.
pub fn asker(
    data: &Path,
    token: &str,
    rooms: &[String],
    reader: &str,
    now: Timestamp,
) -> anyhow::Result<Asker> {
    let (store, hash) = (Store::open(data)?, hash(token));
    let Some(held) = store.watch_token(&hash, now.as_second())? else {
        anyhow::bail!("this watch's follow token is unknown or has expired; join the room again");
    };
    anyhow::ensure!(
        rooms == [held.room.as_str()] && reader == held.reader,
        "this follow token is not for that room and reader"
    );
    store.slide_watch_token(&hash, now.as_second(), IDLE)?;
    let Some(id) = held.caller else {
        return Ok(Asker::Unknown);
    };
    match callers::resolve(data, Some(&id), false) {
        Asker::Unknown => {
            anyhow::bail!("the tool that joined this room is no longer connected; this watch stops")
        }
        asker => Ok(asker),
    }
}
