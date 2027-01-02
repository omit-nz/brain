use brain_note::{SecretKind, redact};
use brain_wire::{Id, Ticket};
use ed25519_dalek::SigningKey;

/// The detector knows a ticket by its size alone, so a change to what a ticket holds shows here.
#[test]
fn a_signed_ticket_is_found_with_no_marker() {
    let ticket = Ticket {
        org: Id([7; 16]),
        not_after_ms: u64::MAX,
    };
    let text = ticket.sign(&SigningKey::from_bytes(&[9; 32]));
    let found = redact(&text).expect("a ticket");
    assert_eq!(found.kinds, [SecretKind::Ticket]);
    assert!(!found.clean.contains(&text));
}
