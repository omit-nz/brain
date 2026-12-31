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
    pub fn look(&mut self) {
        if self.got.is_none() {
            match self.answer.try_recv() {
                Err(TryRecvError::Empty) => {}
                got => self.got = Some(got.ok()),
            }
        }
    }

    /// Whether it was still on screen at the last look.
    pub fn is_open(&self) -> bool {
        self.got.is_none()
    }

    /// What it came to, once closed.
    pub fn take_answer(&mut self) -> Option<Option<io::Result<Answer>>> {
        self.got.take()
    }
}
