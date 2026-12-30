//! The library's events into the spool's channel, until the client stops.

use crate::run::Batch;
use brain_whatsapp_wire::proto::Event;
use std::future::Future;

/// Maps and passes on what the library reports. Once the client has `stopped` and the last event
/// it left is through, `events` is closed, so `run` leaves with an error instead of waiting on a
/// client that will say nothing more.
pub async fn forward<E>(
    library: async_channel::Receiver<E>,
    stopped: impl Future<Output = ()>,
    events: async_channel::Sender<Batch>,
    mut map: impl FnMut(E) -> Vec<Event>,
) {
    tokio::pin!(stopped);
    loop {
        // Biased, so what the library left is taken before its stop is heard.
        let next = tokio::select! {
            biased;
            e = library.recv() => e.ok(),
            () = &mut stopped => None,
        };
        let Some(e) = next else { break };
        let out = map(e);
        if !out.is_empty() && events.send(out.into()).await.is_err() {
            break;
        }
    }
    events.close();
}
