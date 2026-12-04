//! The one file that reaches WhatsApp itself: the real transport, HTTP client, Keychain and
//! clock. Everything else is handed its own. Repo rules hold that for the transport, the HTTP
//! client and the Keychain, and that only the daemon runs the client built here.

use std::path::PathBuf;
use std::sync::Arc;

use brain_platform::clock::SystemClock;
use brain_platform::keychain::MacKeychain;
use tokio::sync::mpsc::unbounded_channel;
use whatsapp_rust::handshake::NoiseCertPolicy;
use whatsapp_rust::http::UreqHttpClient;
use whatsapp_rust::transport::TokioWebSocketTransportFactory;

use crate::{Deps, Ended, Event, Stop};

/// Runs the account's client against WhatsApp, as `run` does.
pub fn run_live(data: PathBuf, stop: Stop) -> anyhow::Result<Ended> {
    let (events, mut told) = unbounded_channel();
    // Only a failure is said: nothing reads the rest yet. The thread ends with the client.
    std::thread::spawn(move || {
        while let Some(event) = told.blocking_recv() {
            if let Event::Failed(why) = event {
                eprintln!("whatsapp: {why}");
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
    crate::run(deps, stop)
}
