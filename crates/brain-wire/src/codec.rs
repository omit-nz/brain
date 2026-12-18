//! The one byte encoding. Integers are big endian, a fixed array is its bytes, a list, a byte
//! string and a string are a u32 count and then the items, and an enum is its tag and then its
//! fields. A struct is its fields in declaration order.

use crate::Refused;

/// Bytes being read, front first.
pub struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], Refused> {
        let (part, rest) = self.0.split_at_checked(n).ok_or(Refused::Malformed)?;
        self.0 = rest;
        Ok(part)
    }
}

/// A value with one encoding.
pub trait Wire: Sized {
    fn put(&self, out: &mut Vec<u8>);

    fn take(r: &mut Reader<'_>) -> Result<Self, Refused>;

    /// The items of a list, after its count. Bytes override both to move a slice at once.
    fn put_items(items: &[Self], out: &mut Vec<u8>) {
        items.iter().for_each(|item| item.put(out));
    }

    fn take_items(r: &mut Reader<'_>, n: usize) -> Result<Vec<Self>, Refused> {
        // Collecting a `Result` reserves nothing for `n`, so a hostile count costs no memory.
        (0..n).map(|_| Self::take(r)).collect()
    }

    fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.put(&mut out);
        out
    }

    /// The value these bytes spell, with none left over.
    fn from_bytes(bytes: &[u8]) -> Result<Self, Refused> {
        let mut r = Reader(bytes);
        let value = Self::take(&mut r)?;
        r.0.is_empty().then_some(value).ok_or(Refused::Malformed)
    }
}

pub(crate) fn put_count(n: usize, out: &mut Vec<u8>) {
    u32::try_from(n).expect("under 4 GiB").put(out);
}

impl Wire for u8 {
    fn put(&self, out: &mut Vec<u8>) {
        out.push(*self);
    }

    fn take(r: &mut Reader<'_>) -> Result<u8, Refused> {
        Ok(r.bytes(1)?[0])
    }

    fn put_items(items: &[u8], out: &mut Vec<u8>) {
        out.extend_from_slice(items);
    }

    fn take_items(r: &mut Reader<'_>, n: usize) -> Result<Vec<u8>, Refused> {
        Ok(r.bytes(n)?.to_vec())
    }
}

macro_rules! integer {
    ($($t:ty),+) => {$(
        impl Wire for $t {
            fn put(&self, out: &mut Vec<u8>) {
                out.extend_from_slice(&self.to_be_bytes());
            }

            fn take(r: &mut Reader<'_>) -> Result<$t, Refused> {
                <[u8; size_of::<$t>()]>::take(r).map(<$t>::from_be_bytes)
            }
        }
    )+};
}
integer!(u32, u64);

impl<const N: usize> Wire for [u8; N] {
    fn put(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(self);
    }

    fn take(r: &mut Reader<'_>) -> Result<[u8; N], Refused> {
        Ok(r.bytes(N)?.try_into().expect("N bytes"))
    }
}

impl<T: Wire> Wire for Vec<T> {
    fn put(&self, out: &mut Vec<u8>) {
        put_count(self.len(), out);
        T::put_items(self, out);
    }

    fn take(r: &mut Reader<'_>) -> Result<Vec<T>, Refused> {
        let n = u32::take(r)? as usize;
        T::take_items(r, n)
    }
}

impl Wire for String {
    fn put(&self, out: &mut Vec<u8>) {
        put_count(self.len(), out);
        out.extend_from_slice(self.as_bytes());
    }

    fn take(r: &mut Reader<'_>) -> Result<String, Refused> {
        String::from_utf8(Vec::take(r)?).map_err(|_| Refused::Malformed)
    }
}

/// A flag is 0 or 1.
impl Wire for bool {
    fn put(&self, out: &mut Vec<u8>) {
        out.push(u8::from(*self));
    }

    fn take(r: &mut Reader<'_>) -> Result<bool, Refused> {
        match u8::take(r)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Refused::Malformed),
        }
    }
}

impl<T: Wire> Wire for Option<T> {
    fn put(&self, out: &mut Vec<u8>) {
        self.is_some().put(out);
        if let Some(value) = self {
            value.put(out);
        }
    }

    fn take(r: &mut Reader<'_>) -> Result<Option<T>, Refused> {
        bool::take(r)?.then(|| T::take(r)).transpose()
    }
}

impl<A: Wire, B: Wire> Wire for (A, B) {
    fn put(&self, out: &mut Vec<u8>) {
        self.0.put(out);
        self.1.put(out);
    }

    fn take(r: &mut Reader<'_>) -> Result<(A, B), Refused> {
        Ok((A::take(r)?, B::take(r)?))
    }
}

impl<A: Wire, B: Wire, C: Wire> Wire for (A, B, C) {
    fn put(&self, out: &mut Vec<u8>) {
        self.0.put(out);
        self.1.put(out);
        self.2.put(out);
    }

    fn take(r: &mut Reader<'_>) -> Result<(A, B, C), Refused> {
        Ok((A::take(r)?, B::take(r)?, C::take(r)?))
    }
}

/// A struct whose encoding is its fields in declaration order.
macro_rules! record {
    (
        $(#[$meta:meta])*
        pub struct $name:ident { $($(#[$field_meta:meta])* pub $field:ident: $t:ty),+ $(,)? }
    ) => {
        $(#[$meta])*
        pub struct $name { $($(#[$field_meta])* pub $field: $t),+ }

        impl $crate::Wire for $name {
            fn put(&self, out: &mut Vec<u8>) {
                $($crate::Wire::put(&self.$field, out);)+
            }

            fn take(r: &mut $crate::Reader<'_>) -> Result<Self, $crate::Refused> {
                Ok(Self { $($field: $crate::Wire::take(r)?),+ })
            }
        }
    };
}

/// An enum whose encoding is its written tag and then its fields.
macro_rules! tagged {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $($variant:ident $({ $($field:ident: $t:ty),+ })? = $tag:literal),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($variant $({ $($field: $t),+ })?),+ }

        impl $crate::Wire for $name {
            fn put(&self, out: &mut Vec<u8>) {
                match self {
                    $(Self::$variant $({ $($field),+ })? => {
                        out.push($tag);
                        $($($crate::Wire::put($field, out);)+)?
                    })+
                }
            }

            fn take(r: &mut $crate::Reader<'_>) -> Result<Self, $crate::Refused> {
                Ok(match <u8 as $crate::Wire>::take(r)? {
                    $($tag => Self::$variant $({ $($field: $crate::Wire::take(r)?),+ })?,)+
                    _ => return Err($crate::Refused::Malformed),
                })
            }
        }
    };
}
