//! The receipt of a wipe against the bytes DESIGN.md writes.

use brain_seal::{Canonical, Error, IdentitySignature, RECEIPT, Receipt};

use crate::control::assert_summary;

fn fake() -> IdentitySignature {
    let mut bytes = vec![1];
    bytes.extend([0x81; 64]);
    bytes.extend([0x82; 3309]);
    IdentitySignature::from_bytes(&bytes).unwrap()
}

fn receipt(accepted_ms: Option<u64>) -> Receipt {
    Receipt {
        device: [0x51; 16],
        log: [0x33; 16],
        removal_seq: 9,
        accepted_ms,
        deleted: 3,
        left: 2,
        waiting: 1,
        at_ms: 123_456,
        signature: fake(),
    }
}

#[test]
fn a_receipt_has_the_encoding_design_writes() {
    assert_summary("receipt", &receipt(Some(1000)).to_bytes());
    assert_summary("receipt.unaccepted", &receipt(None).to_bytes());
    assert_eq!(RECEIPT, b"brain receipt v1");
}

#[test]
fn a_receipt_reads_back_and_refuses_what_is_not_one() {
    for accepted in [Some(1000), None] {
        let bytes = receipt(accepted).to_bytes();
        assert_eq!(Receipt::from_bytes(&bytes), Ok(receipt(accepted)));
        assert_eq!(
            Receipt::from_bytes(&bytes[..bytes.len() - 1]),
            Err(Error::Malformed)
        );
        assert_eq!(
            Receipt::from_bytes(&[bytes.as_slice(), &[0]].concat()),
            Err(Error::Malformed)
        );
    }
    let mut bad_tag = receipt(None).to_bytes();
    bad_tag[40] = 2;
    assert_eq!(Receipt::from_bytes(&bad_tag), Err(Error::Malformed));
}
