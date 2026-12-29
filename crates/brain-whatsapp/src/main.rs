//! `brain-whatsapp --data-dir <dir>`, the helper brain runs. It exits 2 when another helper holds
//! the data directory, and 3 when WhatsApp did not take an unlink.

use brain_whatsapp::client::Client;
use brain_whatsapp::map::Incoming;
use brain_whatsapp::{
    Batch, Exit, claim, detached, end_session, forward, logging, map, run, run_to_end, store_path,
};
use brain_whatsapp_wire::spool::Spool;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;
use whatsapp_rust::bot::Bot;
use whatsapp_rust::types::durability_hook::{InboundDurabilityHook, InboundMessage};
use whatsapp_rust::wacore::types::events::ChannelEventHandler;
use whatsapp_rust_sqlite_storage::SqliteStore;

/// How long leaving waits for what still runs before an ended session is deleted anyway.
const LEAVE_WAIT: Duration = Duration::from_secs(5);
/// How long leaving waits for the client to say goodbye to WhatsApp.
const DISCONNECT_WAIT: Duration = Duration::from_secs(10);

fn main() -> ExitCode {
    logging::init();
    // A panic's own message could quote what it was handling, so only the fact is logged.
    std::panic::set_hook(Box::new(|_| log::error!("the helper panicked")));
    let mut args = std::env::args_os().skip(1);
    let data_dir = match (args.next(), args.next(), args.next()) {
        (Some(flag), Some(dir), None) if flag == "--data-dir" => PathBuf::from(dir),
        _ => {
            log::error!("usage: brain-whatsapp --data-dir <dir>");
            return ExitCode::from(64);
        }
    };
    let _held = match claim(&data_dir) {
        Ok(Some(f)) => f,
        Ok(None) => {
            log::warn!("another helper holds the data directory");
            return ExitCode::from(2);
        }
        Err(_) => {
            log::error!("the data directory could not be locked");
            return ExitCode::FAILURE;
        }
    };
    let ran = run_to_end(LEAVE_WAIT, helper(&data_dir))
        .map_err(Into::into)
        .and_then(|ran| ran);
    match ran {
        Ok(Exit::StdinClosed) => ExitCode::SUCCESS,
        Ok(Exit::UnlinkFailed) => ExitCode::from(3),
        Ok(Exit::SessionEnded) => match end_session(&data_dir) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => {
                log::error!("the ended session could not be deleted");
                ExitCode::FAILURE
            }
        },
        Err(_) => {
            log::error!("the helper stopped on an error");
            ExitCode::FAILURE
        }
    }
}

async fn helper(data_dir: &Path) -> whatsapp_rust::anyhow::Result<Exit> {
    let spool = Spool::open(&data_dir.join("whatsapp.spool"))?;
    let store = SqliteStore::new(&store_path(data_dir)?).await?;
    let (events, rx) = async_channel::unbounded();
    let bot = Bot::builder()
        .with_backend(store)
        .with_inbound_durability_hook(Durable(events.clone()))
        .build()
        .await?;
    let client = bot.client();
    let (handler, library) = ChannelEventHandler::new();
    let _subscribed = client.subscribe_handler(handler);
    let running = bot.spawn();
    let mapper = tokio::spawn({
        let client = client.clone();
        forward(library, running, events, move |e| {
            map::event(&e, client.pn().as_ref())
        })
    });
    let exit = run(
        Arc::new(Client(client.clone())),
        rx,
        tokio::io::BufReader::new(detached(std::io::stdin())),
        tokio::io::stdout(),
        spool,
        data_dir,
    )
    .await;
    // The library's own shutdown waits on its run loop with no time limit.
    if tokio::time::timeout(DISCONNECT_WAIT, client.disconnect())
        .await
        .is_err()
    {
        log::warn!("the client did not disconnect in time");
    }
    mapper.abort();
    Ok(exit?)
}

/// The library acks a message to WhatsApp only once this returns, so a message is spooled first
/// or arrives again on the next connection.
struct Durable(async_channel::Sender<Batch>);

#[whatsapp_rust::async_trait]
impl InboundDurabilityHook for Durable {
    async fn on_messages(
        &self,
        _client: Arc<whatsapp_rust::Client>,
        batch: &[InboundMessage],
    ) -> whatsapp_rust::anyhow::Result<()> {
        let events: Vec<_> = batch
            .iter()
            .flat_map(|m| map::message(&Incoming::live(&m.info, &m.message), false))
            .collect();
        if events.is_empty() {
            return Ok(());
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.0
            .send(Batch {
                events,
                stored: Some(tx),
            })
            .await?;
        rx.await?;
        Ok(())
    }
}
