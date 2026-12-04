//! The gate for building on the port: it logs in to the harness and reads a
//! message encrypted to it. No brain code runs here.

use std::sync::Arc;

use whatsapp_rust::client::Client;
use whatsapp_rust::store::signal_adapter::SignalProtocolStoreAdapter;
use whatsapp_rust::store::signal_cache::SignalStoreCache;
use whatsapp_rust::types::events::{Event, EventHandler};
use whatsapp_rust::wacore::libsignal::protocol::{
    IdentityKey, PreKeyBundle, UsePQRatchet, message_encrypt, process_prekey_bundle,
};
use whatsapp_rust::wacore::store::Device;
use whatsapp_rust::wacore::types::jid::JidExt;
use whatsapp_rust::waproto;
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::{Jid, NodeBuilder, Server};

use crate::fake_server::{DEADLINE, FakeServer, client, linked_device};

pub fn read(client: &Arc<Client>) -> tokio::task::JoinHandle<()> {
    let client = client.clone();
    tokio::spawn(async move {
        client
            .connect()
            .await
            .unwrap()
            .read_until_disconnected()
            .await;
    })
}

struct Events(async_channel::Sender<Arc<Event>>);

impl EventHandler for Events {
    fn handle_event(&self, event: Arc<Event>) {
        let _ = self.0.try_send(event);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_harness_completes_the_ports_own_handshake() {
    let server = FakeServer::start();
    let client = client(&server).await;
    let reading = read(&client);
    server
        .wait_for("its active mark", |node| {
            node.as_node_ref().get_optional_child("active").is_some()
        })
        .await;
    assert!(client.is_logged_in());
    reading.abort();
}

/// A first message from `from`'s phone to `device`, saying `text`.
pub async fn first_message(
    device: &Device,
    from: &Jid,
    id: &str,
    text: &str,
) -> whatsapp_rust::wacore_binary::Node {
    let mut message = wa::Message::default();
    message.conversation = Some(text.to_owned());
    first_encrypted(device, from, id, &message).await
}

/// A first message from `from`'s phone to `device`, encrypted for real.
pub async fn first_encrypted(
    device: &Device,
    from: &Jid,
    id: &str,
    message: &wa::Message,
) -> whatsapp_rust::wacore_binary::Node {
    let own = device.pn.clone().unwrap();
    let address = own.to_protocol_address();
    let bundle = PreKeyBundle::new(
        device.registration_id,
        u32::from(own.device).into(),
        None,
        device.signed_pre_key_id.into(),
        device.signed_pre_key.public_key,
        device.signed_pre_key_signature,
        IdentityKey::new(device.identity_key.public_key),
    )
    .unwrap();
    let mut sender = SignalProtocolStoreAdapter::new(
        linked_device(&from.user).await,
        Arc::new(SignalStoreCache::new()),
    );
    process_prekey_bundle(
        &address,
        &mut sender.session_store,
        &mut sender.identity_store,
        &bundle,
        &mut rand::rng(),
        UsePQRatchet::No,
    )
    .await
    .unwrap();
    let mut plaintext = waproto::codec::message_to_vec(message);
    plaintext.push(1);
    let encrypted = message_encrypt(
        &plaintext,
        &address,
        &mut sender.session_store,
        &mut sender.identity_store,
    )
    .await
    .unwrap();
    NodeBuilder::new("message")
        .attr("from", from.clone())
        .attr("id", id)
        .attr("t", whatsapp_rust::time::now_secs().to_string())
        .attr("type", "text")
        .children([NodeBuilder::new("enc")
            .attr("type", "pkmsg")
            .attr("v", "2")
            .bytes(encrypted.serialize().to_vec())
            .build()])
        .build()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_decrypts_through_the_port_and_the_harness() {
    let server = FakeServer::start();
    let client = client(&server).await;
    let (sender, events) = async_channel::unbounded();
    let _subscription = client.subscribe_handler(Arc::new(Events(sender)));
    let reading = read(&client);
    server
        .wait_for("its active mark", |node| {
            node.as_node_ref().get_optional_child("active").is_some()
        })
        .await;
    server.deliver(
        NodeBuilder::new("ib")
            .children([NodeBuilder::new("offline").attr("count", "0").build()])
            .build(),
    );
    let from = Jid::new("15550000002", Server::Pn);
    let device = client.persistence_manager().get_device_snapshot();
    server.deliver(first_message(&device.core, &from, "FIRST", "see you at ten").await);

    let batch = tokio::time::timeout(DEADLINE, async {
        loop {
            if let Event::Messages(batch) = &*events.recv().await.unwrap() {
                return batch.clone();
            }
        }
    })
    .await
    .expect("the message never arrived");
    let [message] = &*batch.messages else {
        panic!("one message was sent");
    };
    assert_eq!(message.info.source.sender, from);
    assert_eq!(
        message.message.conversation.as_deref(),
        Some("see you at ten")
    );
    reading.abort();
}
