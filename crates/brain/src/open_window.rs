//! A yes or no window on a thread of its own. Its answer is taken in before anything that can
//! fail, so a window that was answered holds no other back while that answer waits to be kept.

use std::io;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use brain_platform::dialog::Answer;

pub struct OpenWindow {
    answer: Receiver<io::Result<Answer>>,
    /// What came of it, once it has closed: `None` within where its thread stopped.
    got: Option<Option<io::Result<Answer>>>,
}

impl OpenWindow {
    pub fn open(ask: impl FnOnce() -> io::Result<Answer> + Send + 'static) -> Self {
        let (tx, answer) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(ask());
        });
        Self { answer, got: None }
    }

    /// Takes in the answer if there is one. Never waits.
    fn look(&mut self) {
        if self.got.is_none() {
            match self.answer.try_recv() {
                Err(TryRecvError::Empty) => {}
                got => self.got = Some(got.ok()),
            }
        }
    }

    /// Whether it is still on screen. Never waits.
    pub fn is_open(&mut self) -> bool {
        self.look();
        self.got.is_none()
    }

    /// What it came to, once closed.
    pub fn take_answer(&mut self) -> Option<Option<io::Result<Answer>>> {
        self.look();
        self.got.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An answered window holds no other back, though its own turn has not come since.
    #[test]
    fn an_answered_window_is_not_open() {
        let (tx, answer) = mpsc::channel();
        tx.send(Ok(Answer::Yes)).unwrap();
        let mut window = OpenWindow { answer, got: None };
        assert!(!window.is_open());
        assert!(matches!(window.take_answer(), Some(Some(Ok(Answer::Yes)))));
    }
}
