//! The vectors DESIGN.md writes, and the hex they are written in.

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
        .collect()
}

/// The value written in DESIGN.md, one `name = hex` to a line.
pub fn vector(name: &str) -> Vec<u8> {
    let hex = include_str!("../../DESIGN.md")
        .lines()
        .find_map(|line| line.strip_prefix(name)?.trim_start().strip_prefix("= "))
        .unwrap_or_else(|| panic!("DESIGN.md names no {name}"));
    unhex(hex)
}

pub fn array<const N: usize>(name: &str) -> [u8; N] {
    vector(name).try_into().unwrap()
}

/// The bytes of `value` before and after it is dropped in place and read back from where it was.
pub fn bytes_around_drop<T>(value: T) -> (Vec<u8>, Vec<u8>) {
    let mut slot = std::mem::ManuallyDrop::new(value);
    let at = std::ptr::from_ref::<T>(&slot).cast::<u8>();
    let read = || -> Vec<u8> {
        // SAFETY: `slot` owns these bytes until the test ends.
        (0..size_of::<T>())
            .map(|i| unsafe { at.add(i).read_volatile() })
            .collect()
    };
    let before = read();
    // SAFETY: the value is dropped once and not used again.
    unsafe { std::mem::ManuallyDrop::drop(&mut slot) };
    (before, read())
}

/// The u-coordinates of Curve25519 that give an X25519 shared secret of all zeros, as bytes: 0, 1,
/// the two of order 8, p - 1, and 0 and 1 spelled as p and p + 1. Each is checked with an X25519
/// ladder of its own, and with the top bit set it is the same point, so every one has two spellings.
pub fn small_order_points() -> Vec<[u8; 32]> {
    let one_in = |first: u8, rest: u8, last: u8| -> [u8; 32] {
        let mut point = [rest; 32];
        (point[0], point[31]) = (first, last);
        point
    };
    let order_8 = [
        "e0eb7a7c3b41b8ae1656e3faf19fc46ada098deb9c32b1fd866205165f49b800",
        "5f9c95bca3508c24b1d0b1559c83ef5b04445cc4581c8e86d8224eddd09f1157",
    ];
    let plain = [
        one_in(0, 0, 0),
        one_in(1, 0, 0),
        unhex(order_8[0]).try_into().unwrap(),
        unhex(order_8[1]).try_into().unwrap(),
        one_in(0xec, 0xff, 0x7f),
        one_in(0xed, 0xff, 0x7f),
        one_in(0xee, 0xff, 0x7f),
    ];
    plain
        .into_iter()
        .flat_map(|point| {
            let mut high = point;
            high[31] |= 0x80;
            [point, high]
        })
        .collect()
}
