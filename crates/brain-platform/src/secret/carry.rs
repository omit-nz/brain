//! An item a released brain kept under another account is still found, and moved to the account
//! used now. Whatever fails on the way, the old one stays and is used.

use std::io;

use zeroize::Zeroizing;

type Loaded = io::Result<Option<Zeroizing<Vec<u8>>>>;

/// The items of one service in a store, by account.
pub(super) trait Items {
    fn store(&self, account: &str, secret: &[u8]) -> io::Result<()>;
    fn load(&self, account: &str) -> Loaded;
    fn forget(&self, account: &str) -> io::Result<()>;
}

/// The item under `account`, else the one under `released`, which is moved: written, read back,
/// and only then removed from where it was.
pub(super) fn load(items: &dyn Items, account: &str, released: Option<&str>) -> Loaded {
    let held = items.load(account)?;
    let (None, Some(released)) = (&held, released) else {
        return Ok(held);
    };
    // Gone from there too: another brain may have moved it between the two looks.
    let Some(old) = items.load(released)? else {
        return items.load(account);
    };
    let back = items
        .store(account, &old)
        .and_then(|()| items.load(account));
    if matches!(back, Ok(Some(new)) if new == old) {
        // One that stays is not read again while the new one is there, and `forget` takes it.
        let _ = items.forget(released);
    }
    Ok(Some(old))
}

/// Both, the released one first: left behind, the next load would bring it back.
pub(super) fn forget(items: &dyn Items, account: &str, released: Option<&str>) -> io::Result<()> {
    if let Some(released) = released {
        items.forget(released)?;
    }
    items.forget(account)
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::io;

    use zeroize::Zeroizing;

    use super::{Items, Loaded, forget, load};

    #[derive(Default)]
    struct Fake {
        held: RefCell<HashMap<String, Vec<u8>>>,
        no_write: bool,
        no_read_back: bool,
        no_delete: bool,
        /// Another process moves the item between this one's two looks.
        moved_under_us: Cell<bool>,
    }

    impl Fake {
        fn holding(account: &str) -> Fake {
            let fake = Fake::default();
            fake.held
                .borrow_mut()
                .insert(account.into(), b"key".to_vec());
            fake
        }

        fn at(&self, account: &str) -> bool {
            self.held.borrow().contains_key(account)
        }
    }

    impl Items for Fake {
        fn store(&self, account: &str, secret: &[u8]) -> io::Result<()> {
            if self.no_write {
                return Err(io::Error::other("no write"));
            }
            self.held.borrow_mut().insert(account.into(), secret.into());
            Ok(())
        }

        fn load(&self, account: &str) -> Loaded {
            if self.no_read_back && account == "new" && self.at("new") {
                return Err(io::Error::other("no read"));
            }
            let held = self.held.borrow().get(account).cloned();
            if held.is_none() && self.moved_under_us.replace(false) {
                let moved = self.held.borrow_mut().remove("old").expect("an old item");
                self.held.borrow_mut().insert("new".into(), moved);
            }
            Ok(held.map(Zeroizing::new))
        }

        fn forget(&self, account: &str) -> io::Result<()> {
            if self.no_delete && self.at(account) {
                return Err(io::Error::other("no delete"));
            }
            self.held.borrow_mut().remove(account);
            Ok(())
        }
    }

    fn found(fake: &Fake) -> Option<Vec<u8>> {
        load(fake, "new", Some("old")).unwrap().map(|k| k.to_vec())
    }

    #[test]
    fn a_released_item_is_moved_and_then_read_where_it_now_is() {
        let fake = Fake::holding("old");
        assert_eq!(found(&fake).as_deref(), Some(&b"key"[..]));
        assert!(fake.at("new") && !fake.at("old"));
        assert_eq!(found(&fake).as_deref(), Some(&b"key"[..]));
    }

    #[test]
    fn the_item_used_now_wins_over_a_released_one() {
        let fake = Fake::holding("old");
        fake.store("new", b"newer").unwrap();
        assert_eq!(found(&fake).as_deref(), Some(&b"newer"[..]));
        assert!(
            fake.at("old"),
            "a load that found the new one moved nothing"
        );
    }

    #[test]
    fn a_move_that_fails_at_any_step_keeps_the_old_one_and_uses_it() {
        for step in ["write", "read back", "delete"] {
            let fake = Fake {
                no_write: step == "write",
                no_read_back: step == "read back",
                no_delete: step == "delete",
                ..Fake::holding("old")
            };
            assert_eq!(found(&fake).as_deref(), Some(&b"key"[..]), "{step}");
            assert!(fake.at("old"), "{step}");
        }
    }

    #[test]
    fn an_item_another_process_moved_meanwhile_is_not_read_as_missing() {
        let fake = Fake::holding("old");
        fake.moved_under_us.set(true);
        assert_eq!(found(&fake).as_deref(), Some(&b"key"[..]));
    }

    #[test]
    fn nothing_released_is_nothing_to_move() {
        let fake = Fake::holding("old");
        assert!(load(&fake, "new", None).unwrap().is_none());
        assert!(fake.at("old"));
        assert!(
            load(&Fake::default(), "new", Some("old"))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_forget_takes_both_so_nothing_comes_back() {
        let fake = Fake::holding("old");
        fake.store("new", b"newer").unwrap();
        forget(&fake, "new", Some("old")).unwrap();
        assert!(!fake.at("new") && !fake.at("old"));
    }

    #[test]
    fn a_forget_that_cannot_take_the_released_one_keeps_the_newer() {
        let fake = Fake {
            no_delete: true,
            ..Fake::holding("old")
        };
        fake.store("new", b"newer").unwrap();
        assert!(forget(&fake, "new", Some("old")).is_err());
        assert_eq!(found(&fake).as_deref(), Some(&b"newer"[..]));
    }
}
