mod answers;
mod switch;

use std::collections::BTreeMap;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};

use brain_release::{Last, Release, Verified, check, sign};
use brain_serve::Models;
use ed25519_dalek::SigningKey;
use jiff::Timestamp;
use jiff::civil::Date;
use ll_core::embed::{EmbeddingProvider, ModelConfig};

pub const SERVICE: &str = "svc";

pub fn key() -> SigningKey {
    SigningKey::from_bytes(&[7; 32])
}

pub fn at(n: i64) -> Timestamp {
    Timestamp::from_second(n).unwrap()
}

pub fn today() -> Date {
    Date::constant(2026, 12, 6)
}

/// Counts each word as two tokens, so no count here can pass as a word count.
pub fn models() -> Models {
    Models {
        embedder: Box::new(brain_index::HashEmbedder::new(64)),
        reranker: Box::new(brain_index::rerank::WordOverlap),
        tokens: Box::new(|text| 2 * text.split_whitespace().count()),
    }
}

pub fn release(pairs: &[(&str, &str)]) -> Verified {
    let notes: BTreeMap<String, String> = pairs
        .iter()
        .map(|(p, t)| (p.to_string(), t.to_string()))
        .collect();
    let signed = sign(None, SERVICE, notes, at(1000), &key());
    check(signed, &key().verifying_key(), SERVICE).unwrap()
}

/// Signed on top of `last`, for service `SERVICE`.
pub fn follow(last: &Verified, pairs: &[(&str, &str)], when: i64) -> Release {
    let notes = pairs
        .iter()
        .map(|(p, t)| (p.to_string(), t.to_string()))
        .collect();
    let last = Last {
        manifest: last.manifest(),
        hash: last.hash(),
    };
    sign(Some(last), SERVICE, notes, at(when), &key())
}

/// While set, an embedding waits.
#[derive(Default)]
pub struct Hold(Mutex<bool>, Condvar);

impl Hold {
    pub fn set(&self, held: bool) {
        *self.0.lock().unwrap() = held;
        self.1.notify_all();
    }

    fn pass(&self) {
        let held = self.0.lock().unwrap();
        drop(self.1.wait_while(held, |held| *held).unwrap());
    }
}

/// Records every text it is asked to embed, and fails every batch while `broken` is set.
pub struct Watching {
    inner: brain_index::HashEmbedder,
    pub seen: Arc<Mutex<Vec<String>>>,
    pub broken: Arc<AtomicBool>,
    pub hold: Arc<Hold>,
    entered: Sender<()>,
}

impl Watching {
    pub fn models() -> (Models, Arc<Mutex<Vec<String>>>, Arc<AtomicBool>) {
        let (models, seen, broken, _) = Watching::gated();
        (models, seen, broken)
    }

    /// Also a `(hold, entered)` pair: while `hold` is set an embedding waits, and `entered` hears of each
    /// one that begins.
    #[allow(clippy::type_complexity)]
    pub fn gated() -> (
        Models,
        Arc<Mutex<Vec<String>>>,
        Arc<AtomicBool>,
        (Arc<Hold>, Receiver<()>),
    ) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let broken = Arc::new(AtomicBool::new(false));
        let (says, entered) = mpsc::channel();
        let embedder = Watching {
            inner: brain_index::HashEmbedder::new(64),
            seen: seen.clone(),
            broken: broken.clone(),
            hold: Arc::default(),
            entered: says,
        };
        let gate = (embedder.hold.clone(), entered);
        let models = Models {
            embedder: Box::new(embedder),
            reranker: Box::new(brain_index::rerank::WordOverlap),
            tokens: Box::new(|text| 2 * text.split_whitespace().count()),
        };
        (models, seen, broken, gate)
    }
}

impl EmbeddingProvider for Watching {
    fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        anyhow::ensure!(!self.broken.load(Ordering::SeqCst), "the embedder is down");
        // Only a test that holds embeddings listens.
        let _ = self.entered.send(());
        self.hold.pass();
        self.seen.lock().unwrap().extend(texts.iter().cloned());
        self.inner.embed_batch(texts)
    }

    fn config(&self) -> &ModelConfig {
        self.inner.config()
    }
}
