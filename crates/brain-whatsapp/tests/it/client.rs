use crate::map::{ME, jid};
use brain_whatsapp::client::Client;
use brain_whatsapp::{Wa, store_path};
use whatsapp_rust::bot::Bot;
use whatsapp_rust::wacore::store::Device;
use whatsapp_rust::wacore::store::traits::DeviceStore;
use whatsapp_rust_sqlite_storage::SqliteStore;

/// The library's own client on a made up store, never run, so it never connects.
async fn unconnected(linked: bool) -> bool {
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::new(&store_path(dir.path()).unwrap())
        .await
        .unwrap();
    if linked {
        store.create().await.unwrap();
        let mut device = Device::new();
        device.pn = Some(jid(ME));
        store.save(&device).await.unwrap();
    }
    let bot = Bot::builder().with_backend(store).build().await.unwrap();
    Client(bot.client()).unlink().await
}

#[tokio::test(start_paused = true)]
async fn an_unlink_with_no_account_is_taken_without_a_connection() {
    assert!(unconnected(false).await);
}

#[tokio::test(start_paused = true)]
async fn an_unlink_of_a_linked_account_that_cannot_connect_is_not_taken() {
    assert!(!unconnected(true).await);
}
