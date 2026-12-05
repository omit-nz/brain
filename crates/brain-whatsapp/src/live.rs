//! The one file that reaches WhatsApp itself: the real transport, HTTP client, Keychain and
//! clock. Everything else is handed its own. Repo rules hold that for the transport, the HTTP
//! client, the Keychain and the windows, and that only the daemon runs what is built here.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use brain_platform::clock::SystemClock;
use brain_platform::dialog::SystemWindows;
use brain_platform::fs::{Privacy, create_dir_private, remove, write_atomic};
use brain_platform::keychain::{Item, KeyError, Keychain, MacKeychain};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use whatsapp_rust::async_channel::Receiver;
use whatsapp_rust::handshake::NoiseCertPolicy;
use whatsapp_rust::http::{HttpClient, HttpError, HttpRequest, HttpResponse, UreqHttpClient};
use whatsapp_rust::transport::{
    TokioWebSocketTransportFactory, Transport, TransportError, TransportEvent, TransportFactory,
};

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
    // Only what is a line of the log is passed on. The thread ends with the service.
    std::thread::spawn(move || {
        while let Some(event) = told.blocking_recv() {
            if let Event::Failed(line) | Event::Said(line) = event {
                say(&line);
            }
        }
    });
    let meet = Arc::new(Program(meet));
    crate::serve(
        live_deps(data, events),
        Arc::new(SystemWindows),
        meet,
        vault,
        stop,
    )
}

/// What the daemon's client reaches the world by.
fn live_deps(data: PathBuf, events: UnboundedSender<Event>) -> Deps {
    let (transport, http) = network(std::env::var_os(REAL_WHATSAPP).is_some());
    Deps {
        data,
        keychain: live_keychain(),
        transport,
        http,
        // The port asks WhatsApp which version is current.
        version: None,
        certificates: NoiseCertPolicy::Strict,
        clock: Arc::new(SystemClock),
        events,
    }
}

/// Set, a debug build reaches WhatsApp as a release does.
const REAL_WHATSAPP: &str = "BRAIN_DEBUG_REAL_WHATSAPP";

/// What reaches WhatsApp's servers.
type Network = (Arc<dyn TransportFactory>, Arc<dyn HttpClient>);

/// The real transport and HTTP client, which a release has. A debug build, which is what tests
/// spawn, has them only when `told`, and otherwise refuses every connection and request, whatever
/// its store holds. Such a daemon still opens its windows, takes holds and writes notes; a link it
/// is asked for does not finish, a linked account is tried again as after a lost connection, and
/// no voice note is fetched.
fn network(told: bool) -> Network {
    if cfg!(debug_assertions) && !told {
        return (Arc::new(Refused), Arc::new(Refused));
    }
    (
        Arc::new(TokioWebSocketTransportFactory::new()),
        Arc::new(UreqHttpClient::new()),
    )
}

/// No way out: what a debug build that was not told otherwise has.
struct Refused;

fn refused() -> String {
    format!("a debug build does not reach WhatsApp without {REAL_WHATSAPP}")
}

#[async_trait]
impl TransportFactory for Refused {
    async fn create_transport(
        &self,
    ) -> Result<(Arc<dyn Transport>, Receiver<TransportEvent>), TransportError> {
        Err(refused().into())
    }
}

#[async_trait]
impl HttpClient for Refused {
    async fn execute(&self, _: HttpRequest) -> Result<HttpResponse, HttpError> {
        Err(std::io::Error::other(refused()).into())
    }
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use brain_index::db::{self, Durability};
    use brain_index::files;
    use brain_index::store::{MIGRATIONS, Store};
    use brain_index::whatsapp::{WaRequest, WaState};
    use jiff::Timestamp;

    use super::*;
    use crate::{Ended, hold};

    fn block_on<T>(work: impl Future<Output = T>) -> T {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(work)
    }

    /// What `http` says when asked for a page of this computer's, which nothing serves: so that
    /// nothing leaves it, should the real client be handed out.
    fn asked(http: &dyn HttpClient) -> String {
        let said = block_on(http.execute(HttpRequest::get("http://127.0.0.1:1/")));
        said.expect_err("nothing listens there").to_string()
    }

    #[test]
    fn a_debug_build_reaches_nothing_unless_told() {
        let data = tempfile::tempdir().unwrap();
        let deps = live_deps(data.path().into(), unbounded_channel().0);

        let said = asked(&*deps.http);
        assert!(said.contains("a debug build does not reach"), "{said}");
        // Asked only now that what is handed out is known to refuse.
        let said = block_on(deps.transport.create_transport());
        let said = said.err().expect("it refuses").to_string();
        assert!(said.contains("a debug build does not reach"), "{said}");

        let said = asked(&*network(true).1);
        assert!(!said.contains("a debug build"), "{said}");
    }

    /// With nothing to reach, a link that was asked for ends as one that did not finish.
    #[test]
    fn a_link_does_not_finish_with_nothing_to_reach() {
        let data = tempfile::tempdir().unwrap();
        let at = data.path().join(files::STORE);
        drop(db::open(&at, MIGRATIONS, Durability::Full).unwrap());
        let store = Store::open(data.path()).unwrap();
        store.new_record(data.path()).unwrap();
        let vault = store.vault_id(data.path()).unwrap().unwrap();
        let now = Timestamp::UNIX_EPOCH;
        store.wa_request(&vault, WaRequest::Link, now).unwrap();
        store.wa_set_state(WaState::Linking).unwrap();
        let keychain = Arc::new(Folder(data.path().join("keys")));
        keychain.make(Item::Session).unwrap();
        hold::names_key(&*keychain, &store, true).unwrap();
        let deps = Deps {
            keychain,
            transport: Arc::new(Refused),
            http: Arc::new(Refused),
            ..live_deps(data.path().into(), unbounded_channel().0)
        };

        assert_eq!(crate::run(deps, Stop::default()).unwrap(), Ended::NotPaired);
    }
}
