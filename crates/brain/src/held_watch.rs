//! A file watch that may not be open: held as an option, and tried again at each call to
//! `ensure` until it opens, so a watch that will not start ends nothing and the clock carries on.

use std::fmt::Display;

pub(crate) struct Held<W> {
    watch: Option<W>,
    told: bool,
}

impl<W> Held<W> {
    pub(crate) fn new() -> Self {
        Held {
            watch: None,
            told: false,
        }
    }

    /// The open watch, or a new one from `open`. A failure is said once, until a watch opens.
    pub(crate) fn ensure<E: Display>(
        &mut self,
        open: impl FnOnce() -> Result<W, E>,
    ) -> Option<&mut W> {
        if self.watch.is_none() {
            match open() {
                Ok(w) => {
                    self.watch = Some(w);
                    self.told = false;
                }
                Err(e) => {
                    if !std::mem::replace(&mut self.told, true) {
                        eprintln!("could not open a watch, so the clock reads instead: {e}");
                    }
                }
            }
        }
        self.watch.as_mut()
    }

    /// Lets go of the watch, so the next `ensure` opens a new one.
    pub(crate) fn close(&mut self) {
        self.watch = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_watch_that_will_not_open_is_tried_at_each_call_and_kept_once_it_does() {
        let mut held: Held<u8> = Held::new();
        let mut tries = 0;
        for _ in 0..2 {
            assert!(
                held.ensure(|| {
                    tries += 1;
                    Err::<u8, _>("no")
                })
                .is_none()
            );
        }
        assert_eq!(held.ensure(|| Ok::<_, &str>(7)).copied(), Some(7));
        assert_eq!(held.ensure(|| Err::<u8, _>("not asked")).copied(), Some(7));
        assert_eq!(tries, 2);
        held.close();
        assert!(held.ensure(|| Err::<u8, _>("no")).is_none());
    }
}
