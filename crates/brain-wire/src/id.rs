use crate::{Reader, Refused, Wire};

/// An organisation, a log or a file blob: 16 random bytes, written as 32 lowercase hex.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(pub [u8; 16]);

impl Id {
    pub fn hex(&self) -> String {
        format!("{:032x}", u128::from_be_bytes(self.0))
    }

    pub fn parse(text: &str) -> Result<Id, Refused> {
        let lower = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
        if text.len() != 32 || !text.bytes().all(lower) {
            return Err(Refused::Malformed);
        }
        let n = u128::from_str_radix(text, 16).map_err(|_| Refused::Malformed)?;
        Ok(Id(n.to_be_bytes()))
    }
}

impl Wire for Id {
    fn put(&self, out: &mut Vec<u8>) {
        self.0.put(out);
    }

    fn take(r: &mut Reader<'_>) -> Result<Id, Refused> {
        Wire::take(r).map(Id)
    }
}
