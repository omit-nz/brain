//! `brain-whatsapp --data-dir <dir>`, the helper brain runs. It exits 2 when another helper holds
//! the data directory.

use brain_whatsapp::client::Client;
use brain_whatsapp::map::Incoming;
use brain_whatsapp::{Batch, Exit, end_session, lock, logging, map, run};
use brain_whatsapp_wire::spool::Spool;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use whatsapp_rust::bot::Bot;
use whatsapp_rust::types::durability_hook::{InboundDurabilityHook, InboundMessage};
use whatsapp_rust::wacore::types::events::ChannelEventHandler;
use whatsapp_rust_sqlite_storage::SqliteStore;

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
    // Owner only, so what the library writes inside is out of others' reach.
    if brain_platform::fs::create_dir_private(&data_dir).is_err() {
        log::error!("the data directory could not be made private");
        return ExitCode::FAILURE;
    }
    let _held = match lock(&data_dir) {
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
    let ran = tokio::runtime::Runtime::new()
        .map_err(Into::into)
        .and_then(|rt| rt.block_on(helper(&data_dir)));
    match ran {
        Ok(Exit::StdinClosed) => ExitCode::SUCCESS,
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
    let db = data_dir.join("whatsapp.db");
    let store = SqliteStore::new(&db.to_string_lossy()).await?;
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
        async move {
            while let Ok(e) = library.recv().await {
                let out = map::event(&e, client.pn().as_ref());
                if !out.is_empty() && events.send(out.into()).await.is_err() {
                    break;
                }
            }
        }
    });
    let exit = run(
        Arc::new(Client(client)),
        rx,
        tokio::io::BufReader::new(tokio::io::stdin()),
        tokio::io::stdout(),
        spool,
        data_dir,
    )
    .await;
    running.shutdown().await;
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
