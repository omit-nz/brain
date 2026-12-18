//! The three domains of joining, spelled as the plan spells them.

use brain_seal::join::{CHALLENGE, DONE, WELCOME};

#[test]
fn every_join_message_has_its_own_domain() {
    assert_eq!(CHALLENGE, b"brain challenge v1");
    assert_eq!(WELCOME, b"brain welcome v1");
    assert_eq!(DONE, b"brain done v1");
}
