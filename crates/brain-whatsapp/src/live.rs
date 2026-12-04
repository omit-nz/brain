//! The one file that reaches WhatsApp itself: the real transport, HTTP client, Keychain and
//! clock. Everything else is handed its own. Repo rules hold that for the transport, the HTTP
//! client, the Keychain and the windows, and that only the daemon runs what is built here.

use std::path::PathBuf;
use std::sync::Arc;

use brain_platform::clock::SystemClock;
use brain_platform::dialog::SystemWindows;
use brain_platform::keychain::MacKeychain;
use tokio::sync::mpsc::unbounded_channel;
use whatsapp_rust::handshake::NoiseCertPolicy;
use whatsapp_rust::http::UreqHttpClient;
use whatsapp_rust::transport::TokioWebSocketTransportFactory;

use crate::{Deps, Event, Stop};

/// Serves the link against WhatsApp, with this computer's windows, as `serve` does. `say` is
/// given what is worth a line of the daemon's log.
pub fn run_live(data: PathBuf, vault: PathBuf, stop: Stop, say: fn(&str)) -> anyhow::Result<()> {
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
        keychain: Arc::new(MacKeychain),
        transport: Arc::new(TokioWebSocketTransportFactory::new()),
        http: Arc::new(UreqHttpClient::new()),
        // The port asks WhatsApp which version is current.
        version: None,
        certificates: NoiseCertPolicy::Strict,
        clock: Arc::new(SystemClock),
        events,
    };
    crate::serve(deps, Arc::new(SystemWindows), vault, stop)
}
