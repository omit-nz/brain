//! Mints a ticket by hand until the account service does. The signing key, a 32 byte Ed25519 seed
//! in unpadded base64url, comes on standard input, never as an argument:
//! `mint_ticket <org, 32 hex> <not after, unix milliseconds>`.

use std::io::Read as _;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use brain_wire::{Id, Ticket};
use ed25519_dalek::SigningKey;
use zeroize::Zeroizing;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(org), Some(not_after_ms), None) = (args.next(), args.next(), args.next()) else {
        return Err("usage: mint_ticket <org> <not after ms> < seed".into());
    };
    // What this holds of the seed is cleared on the way out; standard input keeps its own buffer.
    // Room for more than the seed's 43 characters, so the string does not move.
    let mut text = Zeroizing::new(String::with_capacity(128));
    std::io::stdin().take(128).read_to_string(&mut text)?;
    // The decoder's own error would print a character of the seed.
    let bytes = Zeroizing::new(
        B64.decode(text.trim())
            .map_err(|_| "the seed is not base64url")?,
    );
    let seed: Zeroizing<[u8; 32]> = Zeroizing::new(
        bytes
            .as_slice()
            .try_into()
            .map_err(|_| "the seed is not 32 bytes")?,
    );
    let ticket = Ticket {
        org: Id::parse(&org)?,
        not_after_ms: not_after_ms.parse()?,
    };
    println!("{}", ticket.sign(&SigningKey::from_bytes(&seed)));
    Ok(())
}
