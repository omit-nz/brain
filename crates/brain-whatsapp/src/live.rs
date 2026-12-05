//! The one file that reaches WhatsApp itself: the real transport, HTTP client, Keychain and
//! clock. Everything else is handed its own. Repo rules hold that for the transport, the HTTP
//! client, the Keychain and the windows, and that only the daemon runs what is built here.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use brain_platform::clock::SystemClock;
use brain_platform::dialog::SystemWindows;
use brain_platform::fs::{Privacy, create_dir_private, remove, write_atomic};
use brain_platform::keychain::{Item, KeyError, Keychain, MacKeychain};
use tokio::sync::mpsc::unbounded_channel;
use whatsapp_rust::handshake::NoiseCertPolicy;
use whatsapp_rust::http::UreqHttpClient;
use whatsapp_rust::transport::TokioWebSocketTransportFactory;

use crate::voice::Program;
use crate::{Deps, Event, Stop};

/// This computer's Keychain. A debug build given `BRAIN_TEST_KEYCHAIN=<folder>` keeps the items
/// as files there instead, so no test reaches the real one.
pub fn live_keychain() -> Arc<dyn Keychain + Send + Sync> {
    let folder = cfg!(debug_assertions)
        .then(|| std::env::var_os("BRAIN_TEST_KEYCHAIN"))
        .flatten();
    match folder {
        Some(folder) => Arc::new(Folder(folder.into())),
        None => Arc::new(MacKeychain),
    }
}

/// A test's Keychain.
struct Folder(PathBuf);

impl Keychain for Folder {
    fn read(&self, item: Item) -> Result<Vec<u8>, KeyError> {
        fs::read(self.0.join(item.service())).map_err(|e| match e.kind() {
            ErrorKind::NotFound => KeyError::Missing,
            _ => KeyError::Other(e.to_string()),
        })
    }

    fn write(&self, item: Item, bytes: &[u8]) -> Result<(), KeyError> {
        let name = Path::new(item.service());
        create_dir_private(&self.0)
            .and_then(|()| write_atomic(&self.0, name, bytes, Privacy::Private))
            .map_err(|e| KeyError::Other(e.to_string()))
    }

    fn delete(&self, item: Item) -> Result<(), KeyError> {
        remove(&self.0.join(item.service())).map_err(|e| KeyError::Other(e.to_string()))
    }
}

/// Serves the link against WhatsApp, with this computer's windows, as `serve` does. `say` is
/// given what is worth a line of the daemon's log, and `meet` finds `brain meet`, which hears
/// voice notes.
pub fn run_live(
    data: PathBuf,
    vault: PathBuf,
    stop: Stop,
    say: fn(&str),
    meet: impl Fn() -> Option<PathBuf> + Send + Sync + 'static,
) -> anyhow::Result<()> {
    let (events, mut told) = unbounded_channel();
    // Nothing reads the rest yet. The thread ends with the service.
    std::thread::spawn(move || {
        while let Some(event) = told.blocking_recv() {
            if let Event::Failed(line) | Event::Said(line) = event {
                say(&line);
            }
        }
    });
    let deps = Deps {
        data,
        keychain: live_keychain(),
        transport: Arc::new(TokioWebSocketTransportFactory::new()),
        http: Arc::new(UreqHttpClient::new()),
        // The port asks WhatsApp which version is current.
        version: None,
        certificates: NoiseCertPolicy::Strict,
        clock: Arc::new(SystemClock),
        events,
    };
    let meet = Arc::new(Program(meet));
    crate::serve(deps, Arc::new(SystemWindows), meet, vault, stop)
}
