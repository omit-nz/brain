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
