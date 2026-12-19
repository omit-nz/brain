#![no_main]

use arbitrary::Arbitrary;
use brain_seal::testing;
use brain_seal::{BackCtx, EpochKey, Error, open_back_link, open_payload, pad};

#[path = "../mutated.rs"]
mod mutated;

const HEADER: &[u8] = b"an entry header";

#[derive(Debug, Arbitrary)]
struct Input {
    plain: Vec<u8>,
    /// A payload sealed as it is, with no pad of `pad`'s making.
    raw: bool,
    from_epoch: u32,
    payload: mutated::Mutated,
    link: mutated::Mutated,
}

libfuzzer_sys::fuzz_target!(|input: Input| {
    let key = EpochKey::from_bytes(&[1; 32]);
    let ctx = BackCtx {
        org: [2; 16],
        log: [3; 16],
        epoch: 7,
    };

    let sealed = if input.raw {
        testing::seal_payload_raw(&key, [5; 24], HEADER, &input.plain)
    } else {
        testing::seal_payload(&key, [5; 24], HEADER, &input.plain)
    };
    let bytes = input.payload.apply(&sealed);
    let opened = open_payload(&key, HEADER, &bytes);
    if bytes != sealed {
        // Any change is another value: it does not open.
        assert!(opened.is_err());
    } else if input.raw {
        // What opens is the one spelling of what it holds; anything else is a bad pad.
        match opened {
            Ok(plain) => assert_eq!(pad(&plain), input.plain),
            Err(e) => assert_eq!(e, Error::Malformed),
        }
    } else {
        assert_eq!(opened.as_deref(), Ok(&input.plain[..]));
    }

    let link = testing::seal_back_link(&key, [6; 24], &ctx, input.from_epoch, &[7; 32]);
    let bytes = input.link.apply(&link);
    let opened = open_back_link(&key, &ctx, &bytes);
    if bytes != link {
        assert!(opened.is_err());
    } else {
        let (from_epoch, old) = opened.unwrap();
        assert_eq!((from_epoch, *old.to_bytes()), (input.from_epoch, [7; 32]));
    }
});
