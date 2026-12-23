//! A file watch that may not be open: held as an option, and tried again at each call to
//! `ensure` until it opens, so a watch that will not start ends nothing and the clock carries on.

use std::fmt::Display;
use std::sync::mpsc::{self, Receiver, Sender};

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

/// A held watch and the channel it feeds. A closed watcher's thread may still send, so closing the
/// watch replaces the channel too: what the watch had queued and what it sends later goes with the
/// old one, never to the next watch.
pub(crate) struct FedWatch<W, T> {
    // Kept here, so the channel never closes: with a watch that is missing or dead it only times
    // out, and the clock carries on.
    tx: Sender<T>,
    rx: Receiver<T>,
    // Last, as fields drop in order: a watch being let go has no one to send to.
    held: Held<W>,
}

impl<W, T> FedWatch<W, T> {
    pub(crate) fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        FedWatch {
            tx,
            rx,
            held: Held::new(),
        }
    }

    /// As `Held::ensure`, with the sender the new watch is to feed. What an `open` that fails sent
    /// goes with its channel.
    pub(crate) fn ensure<E: Display>(
        &mut self,
        open: impl FnOnce(Sender<T>) -> Result<W, E>,
    ) -> Option<&mut W> {
        let tx = &self.tx;
        if self.held.ensure(|| open(tx.clone())).is_none() {
            self.close();
        }
        self.held.watch.as_mut()
    }

    /// Lets go of the watch and of its channel, so the next `ensure` opens a new one on a new one.
    pub(crate) fn close(&mut self) {
        // The channel first, so what the watch sends as it goes is refused, not taken and lost.
        (self.tx, self.rx) = mpsc::channel();
        self.held.close();
    }

    /// What the open watch reports.
    pub(crate) fn reports(&self) -> &Receiver<T> {
        &self.rx
    }

    /// Queues `report` as if the watch had sent it, for a test's hook.
    pub(crate) fn send(&self, report: T) {
        // `rx` is held beside `tx`, so there is always someone to send to.
        let _ = self.tx.send(report);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::sync::mpsc::TryRecvError;

    use super::*;

    /// Neither what a closed watch had queued nor what its thread still sends reaches the next one.
    #[test]
    fn a_closed_watch_takes_its_channel_with_it() {
        let mut watch = FedWatch::new();
        // The watch is its own sender, and a clone of it is what the watcher's thread holds.
        let old = watch.ensure(Ok::<_, &str>).unwrap().clone();
        old.send(1).unwrap();
        watch.close();
        assert_eq!(watch.reports().try_recv(), Err(TryRecvError::Empty));
        assert!(old.send(2).is_err(), "what it sends later");
        let new = watch.ensure(Ok::<_, &str>).unwrap();
        new.send(3).unwrap();
        assert_eq!(watch.reports().try_recv(), Ok(3));
    }

    /// A watch that reports once more as it is let go, and keeps whether anyone was there to hear.
    struct Parting<'a>(Sender<u8>, &'a RefCell<Vec<bool>>);

    impl Drop for Parting<'_> {
        fn drop(&mut self) {
            self.1.borrow_mut().push(self.0.send(1).is_ok());
        }
    }

    #[test]
    fn a_watch_let_go_has_no_one_to_send_to() {
        let heard = RefCell::new(Vec::new());
        let mut closed = FedWatch::new();
        closed.ensure(|tx| Ok::<_, &str>(Parting(tx, &heard)));
        closed.close();
        let mut dropped = FedWatch::new();
        dropped.ensure(|tx| Ok::<_, &str>(Parting(tx, &heard)));
        drop(dropped);
        assert_eq!(*heard.borrow(), [false, false], "closed, then dropped");
    }

    #[test]
    fn an_open_that_fails_leaves_nothing_for_a_later_watch() {
        let mut watch = FedWatch::new();
        let fails = |tx: Sender<u8>| {
            tx.send(1).unwrap();
            Err::<(), _>("no")
        };
        assert!(watch.ensure(fails).is_none());
        assert_eq!(watch.reports().try_recv(), Err(TryRecvError::Empty));
    }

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
