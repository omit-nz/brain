//! One canonical encoding for everything signed or sealed: integers big endian, fixed size fields
//! raw, every other field a u32 length or count and then its bytes, enum variants a tag byte. A
//! reader refuses a length that runs past its bytes, an unknown tag and any trailing byte, so one
//! value has one spelling.

use crate::{Error, IdentityPublic, IdentitySignature, Result, WrapPublic};

#[derive(Default)]
pub struct Writer(Vec<u8>);

impl Writer {
    /// Room for `bytes`, so that writing that many never moves a secret.
    pub(crate) fn with_capacity(bytes: usize) -> Writer {
        Writer(Vec::with_capacity(bytes))
    }

    pub fn raw(&mut self, bytes: &[u8]) -> &mut Self {
        self.0.extend_from_slice(bytes);
        self
    }

    pub fn u8(&mut self, n: u8) -> &mut Self {
        self.raw(&[n])
    }

    pub fn u32(&mut self, n: u32) -> &mut Self {
        self.raw(&n.to_be_bytes())
    }

    pub fn u64(&mut self, n: u64) -> &mut Self {
        self.raw(&n.to_be_bytes())
    }

    /// A u32 length, then the bytes. It panics on 4 GiB or more, which no entry holds.
    pub fn bytes(&mut self, bytes: &[u8]) -> &mut Self {
        self.u32(u32::try_from(bytes.len()).expect("under 4 GiB"));
        self.raw(bytes)
    }

    /// A u32 count, then each item.
    pub fn list<T: Canonical>(&mut self, items: &[T]) -> &mut Self {
        self.u32(u32::try_from(items.len()).expect("under 4 GiB"));
        items.iter().for_each(|item| item.write(self));
        self
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.0
    }

    /// 0, or 1 and the value.
    pub fn option<T>(&mut self, value: Option<&T>, write: fn(&mut Self, &T)) -> &mut Self {
        match value {
            None => self.u8(0),
            Some(value) => {
                self.u8(1);
                write(self, value);
                self
            }
        }
    }
}

pub struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Reader(bytes)
    }

    /// Holds only when every byte was read.
    pub(crate) fn end(&self) -> Result<()> {
        if !self.0.is_empty() {
            return Err(Error::Malformed);
        }
        Ok(())
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n).ok_or(Error::Malformed)?;
        self.0 = rest;
        Ok(head)
    }

    pub fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.take(N)?.try_into().expect("N bytes"))
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.array()?))
    }

    pub fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_be_bytes(self.array()?))
    }

    pub fn bytes(&mut self) -> Result<Vec<u8>> {
        let len = self.u32()? as usize;
        Ok(self.take(len)?.to_vec())
    }

    pub fn string(&mut self) -> Result<String> {
        String::from_utf8(self.bytes()?).map_err(|_| Error::Malformed)
    }

    /// A count of items of at least one byte each, so a count past the bytes left cannot be true.
    pub fn count(&mut self) -> Result<usize> {
        let n = self.u32()? as usize;
        if n > self.0.len() {
            return Err(Error::Malformed);
        }
        Ok(n)
    }

    pub fn list<T: Canonical>(&mut self) -> Result<Vec<T>> {
        (0..self.count()?).map(|_| T::read(self)).collect()
    }

    pub fn option<T>(&mut self, read: fn(&mut Self) -> Result<T>) -> Result<Option<T>> {
        match self.u8()? {
            0 => Ok(None),
            1 => read(self).map(Some),
            _ => Err(Error::Malformed),
        }
    }
}

/// A value with one encoding. `from_bytes` refuses a trailing byte.
pub trait Canonical: Sized {
    fn write(&self, w: &mut Writer);

    fn read(r: &mut Reader) -> Result<Self>;

    fn to_bytes(&self) -> Vec<u8> {
        let mut w = Writer::default();
        self.write(&mut w);
        w.0
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader::new(bytes);
        let value = Self::read(&mut r)?;
        r.end()?;
        Ok(value)
    }
}

impl Canonical for IdentityPublic {
    fn write(&self, w: &mut Writer) {
        w.raw(&IdentityPublic::to_bytes(self));
    }

    fn read(r: &mut Reader) -> Result<Self> {
        IdentityPublic::from_bytes(r.take(1984)?)
    }
}

impl Canonical for IdentitySignature {
    fn write(&self, w: &mut Writer) {
        w.raw(&IdentitySignature::to_bytes(self));
    }

    fn read(r: &mut Reader) -> Result<Self> {
        IdentitySignature::from_bytes(r.take(3374)?)
    }
}

impl Canonical for WrapPublic {
    fn write(&self, w: &mut Writer) {
        w.raw(&*self.0);
    }

    fn read(r: &mut Reader) -> Result<Self> {
        Ok(WrapPublic(Box::new(r.array()?)))
    }
}
