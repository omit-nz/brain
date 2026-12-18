use brain_seal::{Error, pad, padded_len, unpad};

#[test]
fn padding_follows_padme_with_a_floor() {
    assert_eq!(padded_len(0), 4096);
    assert_eq!(padded_len(1), 4096);
    assert_eq!(padded_len(4096), 4096);
    assert_eq!(padded_len(4097), 4352);
    assert_eq!(padded_len(1_000_000), 1_015_808);
}

#[test]
fn padded_bytes_have_one_spelling() {
    let padded = pad(b"note");
    assert_eq!(padded.len(), 4096);
    assert_eq!(padded[..8], [0, 0, 0, 4, b'n', b'o', b't', b'e']);
    assert_eq!(unpad(&padded).unwrap(), b"note");
    // 4093 bytes and the length prefix pass the floor.
    assert_eq!(pad(&[1; 4093]).len(), 4352);
    assert_eq!(unpad(&pad(&[1; 4093])).unwrap(), [1; 4093]);

    let mut dirty = padded.clone();
    dirty[4095] = 1;
    let mut past_the_end = padded.clone();
    past_the_end[..4].copy_from_slice(&u32::MAX.to_be_bytes());
    let mut long = padded.clone();
    long.push(0);
    for bad in [&dirty, &past_the_end, &long, &padded[..4095].to_vec()] {
        assert_eq!(unpad(bad), Err(Error::Malformed));
    }
    assert_eq!(unpad(&[0, 0]), Err(Error::Malformed));
}
