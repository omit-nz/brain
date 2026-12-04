//! The two keys brain keeps in the macOS Keychain for WhatsApp. They are made here, read here and
//! never written anywhere else. No other system keeps them yet.

use std::fmt;

/// `Session` encrypts the linked session and is deleted on logout. `Names` keys the hashes of chat
/// addresses and is kept, so a hold still matches after an unlink and a new link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Session,
    Names,
}

impl Item {
    /// The item's service name, as Keychain Access shows it.
    pub fn service(self) -> &'static str {
        match self {
            Item::Session => "brain whatsapp session",
            Item::Names => "brain whatsapp names",
        }
    }
}

/// A 32 byte key. It does not print itself.
pub struct Key([u8; 32]);

impl Key {
    pub fn bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyError {
    Missing,
    /// The Keychain is locked, or cannot ask the person now.
    Locked,
    /// The person or the system refused brain the item.
    Denied,
    Unsupported,
    Other(String),
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyError::Missing => f.write_str("brain has no key in the Keychain"),
            KeyError::Locked | KeyError::Denied => f.write_str("brain needs Keychain access"),
            KeyError::Unsupported => f.write_str("brain keeps keys on macOS only"),
            KeyError::Other(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for KeyError {}

/// What one of Apple's `OSStatus` codes means here.
pub fn error_of(code: i32) -> KeyError {
    match code {
        -25300 => KeyError::Missing,
        -25308 => KeyError::Locked,
        -25293 | -128 => KeyError::Denied,
        code => KeyError::Other(format!("Keychain error {code}")),
    }
}

pub trait Keychain {
    fn read(&self, item: Item) -> Result<Vec<u8>, KeyError>;
    fn write(&self, item: Item, bytes: &[u8]) -> Result<(), KeyError>;
    /// Deleting an item that is not there succeeds.
    fn delete(&self, item: Item) -> Result<(), KeyError>;

    /// The key of `item`. It never makes one.
    fn get(&self, item: Item) -> Result<Key, KeyError> {
        let bytes = self.read(item)?;
        bytes
            .try_into()
            .map(Key)
            .map_err(|_| KeyError::Other(format!("the Keychain item {} is no key", item.service())))
    }

    /// The key of `item`, made when there is none. Any other trouble reading it makes nothing,
    /// since a new key would lose what the old one opens.
    fn make(&self, item: Item) -> Result<Key, KeyError> {
        match self.get(item) {
            Err(KeyError::Missing) => {
                let mut key = [0; 32];
                getrandom::fill(&mut key).map_err(|e| KeyError::Other(e.to_string()))?;
                self.write(item, &key)?;
                Ok(Key(key))
            }
            held => held,
        }
    }
}

/// The login Keychain. Its items stay on this Mac, and take the default access of the program that
/// made them.
pub struct MacKeychain;

#[cfg(target_os = "macos")]
mod mac {
    use security_framework::base::Error;
    use security_framework::passwords::{
        delete_generic_password, get_generic_password, set_generic_password,
    };

    use super::{Item, KeyError, Keychain, MacKeychain, error_of};

    const ACCOUNT: &str = "brain";

    fn told(e: Error) -> KeyError {
        error_of(e.code())
    }

    impl Keychain for MacKeychain {
        fn read(&self, item: Item) -> Result<Vec<u8>, KeyError> {
            get_generic_password(item.service(), ACCOUNT).map_err(told)
        }

        fn write(&self, item: Item, bytes: &[u8]) -> Result<(), KeyError> {
            set_generic_password(item.service(), ACCOUNT, bytes).map_err(told)
        }

        fn delete(&self, item: Item) -> Result<(), KeyError> {
            match delete_generic_password(item.service(), ACCOUNT).map_err(told) {
                Err(KeyError::Missing) => Ok(()),
                done => done,
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
impl Keychain for MacKeychain {
    fn read(&self, _: Item) -> Result<Vec<u8>, KeyError> {
        Err(KeyError::Unsupported)
    }

    fn write(&self, _: Item, _: &[u8]) -> Result<(), KeyError> {
        Err(KeyError::Unsupported)
    }

    fn delete(&self, _: Item) -> Result<(), KeyError> {
        Err(KeyError::Unsupported)
    }
}
