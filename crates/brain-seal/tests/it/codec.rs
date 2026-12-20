use brain_seal::{Canonical, Error, Reader, Result, Writer};

/// An item that takes no byte, which a hostile count could repeat without end.
struct Nothing;

impl Canonical for Nothing {
    fn write(&self, _: &mut Writer) {}

    fn read(_: &mut Reader) -> Result<Self> {
        Ok(Nothing)
    }
}

struct Items<T>(Vec<T>);

impl<T: Canonical> Canonical for Items<T> {
    fn write(&self, w: &mut Writer) {
        w.list(&self.0);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        r.list().map(Items)
    }
}

struct Byte;

impl Canonical for Byte {
    fn write(&self, w: &mut Writer) {
        w.u8(7);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        r.u8().map(|_| Byte)
    }
}

#[test]
fn a_count_larger_than_the_bytes_left_is_malformed_before_any_item_is_read() {
    // five items of no bytes each, with no byte left: only the count can tell it is untrue
    let count = 5u32.to_be_bytes();
    assert_eq!(
        Items::<Nothing>::from_bytes(&count).err(),
        Some(Error::Malformed)
    );
}

#[test]
fn a_count_equal_to_the_bytes_left_reads() {
    let mut bytes = 3u32.to_be_bytes().to_vec();
    bytes.extend([7, 7, 7]);
    assert_eq!(Items::<Byte>::from_bytes(&bytes).unwrap().0.len(), 3);
}
