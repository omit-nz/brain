//! Mints a ticket by hand until the account service does. The signing key, a 32 byte Ed25519 seed
//! in unpadded base64url, comes on standard input, never as an argument:
//! `mint_ticket <org, 32 hex> <not after, unix milliseconds>`.

use std::io::Read as _;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use brain_wire::{Id, Ticket};
use ed25519_dalek::SigningKey;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(org), Some(not_after_ms), None) = (args.next(), args.next(), args.next()) else {
        return Err("usage: mint_ticket <org> <not after ms> < seed".into());
    };
    let mut seed = String::new();
    std::io::stdin().read_to_string(&mut seed)?;
    let seed: [u8; 32] = B64
        .decode(seed.trim())?
        .try_into()
        .map_err(|_| "the seed is not 32 bytes")?;
    let ticket = Ticket {
        org: Id::parse(&org)?,
        not_after_ms: not_after_ms.parse()?,
    };
    println!("{}", ticket.sign(&SigningKey::from_bytes(&seed)));
    Ok(())
}
