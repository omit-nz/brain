use std::cell::RefCell;
use std::collections::HashMap;

use brain_platform::keychain::{Item, Key, KeyError, Keychain, error_of};

/// A Keychain in memory, or one that refuses every read.
#[derive(Default)]
struct Fake {
    held: RefCell<HashMap<&'static str, Vec<u8>>>,
    refuses: Option<KeyError>,
}

impl Keychain for Fake {
    fn read(&self, item: Item) -> Result<Vec<u8>, KeyError> {
        if let Some(refusal) = &self.refuses {
            return Err(refusal.clone());
        }
        let held = self.held.borrow();
        held.get(item.service()).cloned().ok_or(KeyError::Missing)
    }

    fn write(&self, item: Item, bytes: &[u8]) -> Result<(), KeyError> {
        self.held
            .borrow_mut()
            .insert(item.service(), bytes.to_vec());
        Ok(())
    }

    fn delete(&self, item: Item) -> Result<(), KeyError> {
        self.held.borrow_mut().remove(item.service());
        Ok(())
    }
}

fn bytes(key: Result<Key, KeyError>) -> [u8; 32] {
    *key.expect("a key").bytes()
}

#[test]
fn get_of_a_missing_key_makes_none() {
    let fake = Fake::default();
    assert_eq!(fake.get(Item::Session).err(), Some(KeyError::Missing));
    assert!(fake.held.borrow().is_empty());
}

#[test]
fn make_keeps_the_key_that_is_there_and_each_item_has_its_own() {
    let fake = Fake::default();
    let session = bytes(fake.make(Item::Session));
    assert_eq!(bytes(fake.make(Item::Session)), session);
    assert_eq!(bytes(fake.get(Item::Session)), session);
    assert_ne!(bytes(fake.make(Item::Names)), session);
    fake.delete(Item::Session).unwrap();
    assert_eq!(fake.get(Item::Session).err(), Some(KeyError::Missing));
    assert!(
        fake.get(Item::Names).is_ok(),
        "holds still match after an unlink"
    );
}

#[test]
fn a_locked_or_denied_keychain_makes_nothing() {
    for refusal in [KeyError::Locked, KeyError::Denied] {
        let fake = Fake {
            refuses: Some(refusal.clone()),
            ..Fake::default()
        };
        assert_eq!(fake.make(Item::Session).err(), Some(refusal));
        assert!(fake.held.borrow().is_empty());
    }
}

#[test]
fn a_value_that_is_no_key_is_refused_and_kept() {
    let fake = Fake::default();
    fake.write(Item::Session, b"short").unwrap();
    assert!(matches!(fake.make(Item::Session), Err(KeyError::Other(_))));
    assert_eq!(fake.read(Item::Session).unwrap(), b"short");
}

#[test]
fn a_key_does_not_print_itself() {
    let key = Fake::default().make(Item::Session).unwrap();
    assert_eq!(format!("{key:?}"), "Key");
}

#[test]
fn apples_refusals_are_told_apart() {
    assert_eq!(error_of(-25300), KeyError::Missing);
    assert_eq!(error_of(-25308), KeyError::Locked);
    assert_eq!(error_of(-25293), KeyError::Denied);
    assert_eq!(error_of(-128), KeyError::Denied);
    assert_eq!(error_of(-1), KeyError::Other("Keychain error -1".into()));
}

#[cfg(not(target_os = "macos"))]
#[test]
fn another_system_answers_unsupported() {
    use brain_platform::keychain::MacKeychain;
    assert_eq!(
        MacKeychain.get(Item::Session).err(),
        Some(KeyError::Unsupported)
    );
    assert_eq!(
        MacKeychain.make(Item::Names).err(),
        Some(KeyError::Unsupported)
    );
}
