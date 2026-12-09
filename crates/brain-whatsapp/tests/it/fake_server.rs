//! A WhatsApp that lives in the test process: the server half of the Noise XX
//! handshake, answers to the queries a login makes, and a record of every
//! stanza the client sends. Adapted from the port's `bench_support`
//! (whatsapp-rust 0.8.0, MIT), which is not public.
//!
//! Every client here gets this transport, no HTTP, a fixed version and no
//! certificate check, so nothing reaches WhatsApp. A `Network` is the same for
//! a client that connects more than once.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use bytes::{Bytes, BytesMut};
use wacore_noise::test_util::build_cert_chain_bytes;
use whatsapp_rust::TokioRuntime;
use whatsapp_rust::client::{Client, ClientBuilder};
use whatsapp_rust::handshake::NoiseCertPolicy;
use whatsapp_rust::http::{HttpClient, HttpError, HttpRequest, HttpResponse};
use whatsapp_rust::store::commands::DeviceCommand;
use whatsapp_rust::store::persistence_manager::PersistenceManager;
use whatsapp_rust::transport::{Transport, TransportError, TransportEvent, TransportFactory};
use whatsapp_rust::wacore::handshake::{NoiseCipher, NoiseHandshake};
use whatsapp_rust::wacore::libsignal::protocol::KeyPair;
use whatsapp_rust::wacore::store::InMemoryBackend;
use whatsapp_rust::wacore::store::traits::Backend;
use whatsapp_rust::wacore_binary::consts::{NOISE_PATTERN_XX, WA_CONN_HEADER};
use whatsapp_rust::wacore_binary::{Node, OwnedNodeRef, marshal};
use whatsapp_rust::waproto;
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::{InboundDurabilityHook, Jid, NodeBuilder, Server};

pub const OWN_NUMBER: &str = "15550000001";
pub const DEADLINE: Duration = Duration::from_secs(30);

enum State {
    Hello,
    Finish(Box<NoiseHandshake>, KeyPair),
    Open {
        read: NoiseCipher,
        write: NoiseCipher,
        received: u32,
        sent: u32,
    },
    Closed,
}

/// What the server does once the handshake ends.
pub enum Meet {
    LogIn,
    /// Sends this instead of logging the client in.
    Say(Box<Node>),
    /// Sends nothing, as to a device not linked yet.
    Silent,
    /// The connection is never made.
    Refuse,
}

struct Wire {
    greeting: Meet,
    payload: Mutex<Vec<u8>>,
    closed: AtomicBool,
    keeps_device: AtomicBool,
    state: Mutex<State>,
    to_client: async_channel::Sender<TransportEvent>,
    from_server: async_channel::Receiver<TransportEvent>,
    sent: Mutex<Vec<Node>>,
}

#[derive(Clone)]
pub struct FakeServer(Arc<Wire>);

impl FakeServer {
    pub fn start() -> Self {
        Self::meeting(Meet::LogIn)
    }

    fn meeting(greeting: Meet) -> Self {
        let (to_client, from_server) = async_channel::unbounded();
        Self(Arc::new(Wire {
            greeting,
            payload: Mutex::new(Vec::new()),
            closed: AtomicBool::new(false),
            keeps_device: AtomicBool::new(false),
            state: Mutex::new(State::Hello),
            to_client,
            from_server,
            sent: Mutex::new(Vec::new()),
        }))
    }

    /// The login or registration payload the client's handshake carried.
    pub fn payload(&self) -> Vec<u8> {
        self.0.payload.lock().unwrap().clone()
    }

    fn refused(&self) -> bool {
        matches!(self.0.greeting, Meet::Refuse)
    }

    /// Whether the client closed this connection.
    pub fn closed(&self) -> bool {
        self.0.closed.load(Ordering::SeqCst)
    }

    /// Waits until the handshake has ended, so the server can speak.
    pub async fn open(&self) {
        tokio::time::timeout(DEADLINE, async {
            while !matches!(*self.0.state.lock().unwrap(), State::Open { .. }) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the handshake never finished");
    }

    /// From now on a request to remove the device is refused.
    pub fn refuse_removal(&self) {
        self.0.keeps_device.store(true, Ordering::SeqCst);
    }

    /// The link is lost, with no word from the server.
    pub fn drop_link(&self) {
        self.0.to_client.close();
    }

    /// Every stanza the client has sent, in order.
    pub fn sent(&self) -> Vec<Node> {
        self.0.sent.lock().unwrap().clone()
    }

    /// Waits until the client has sent a stanza that matches.
    pub async fn wait_for(&self, what: &str, matches: impl Fn(&Node) -> bool) {
        tokio::time::timeout(DEADLINE, async {
            while !self.sent().iter().any(&matches) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("the client never sent {what}: {:?}", self.sent()));
    }

    /// Sends the client one stanza.
    pub fn deliver(&self, node: Node) {
        let mut state = self.0.state.lock().unwrap();
        let State::Open { write, sent, .. } = &mut *state else {
            panic!("the handshake has not finished");
        };
        let encrypted = write
            .encrypt_with_counter(*sent, &marshal(&node).unwrap())
            .unwrap();
        *sent += 1;
        let frame = whatsapp_rust::wacore::framing::encode_frame(&encrypted, None).unwrap();
        self.0
            .to_client
            .try_send(TransportEvent::DataReceived(frame.into()))
            .unwrap();
    }

    fn handshake_reply(&self, frame: Vec<u8>) {
        let frame = whatsapp_rust::wacore::framing::encode_frame(&frame, None).unwrap();
        self.0
            .to_client
            .try_send(TransportEvent::DataReceived(frame.into()))
            .unwrap();
    }

    /// One frame from the client. An open connection is changed in place, so a
    /// test that speaks meanwhile never finds it gone.
    fn take(&self, body: &[u8]) {
        let mut state = self.0.state.lock().unwrap();
        if let State::Open { read, received, .. } = &mut *state {
            let mut plain = BytesMut::from(body);
            read.decrypt_in_place_with_counter(*received, &mut plain)
                .unwrap();
            *received += 1;
            drop(state);
            let unpacked = whatsapp_rust::wacore_binary::util::unpack(&plain).unwrap();
            let node = OwnedNodeRef::new(unpacked.into_owned()).unwrap();
            let node = node.get().to_owned();
            self.answer(&node);
            self.0.sent.lock().unwrap().push(node);
            return;
        }
        let before = std::mem::replace(&mut *state, State::Closed);
        drop(state);
        let next = match before {
            State::Hello => self.hello(body),
            State::Finish(mut noise, ephemeral) => {
                let finish = waproto::codec::handshake_message_decode(body)
                    .unwrap()
                    .client_finish
                    .into_option()
                    .unwrap();
                let peer: [u8; 32] = noise
                    .decrypt(&finish.r#static.unwrap())
                    .unwrap()
                    .try_into()
                    .unwrap();
                noise
                    .mix_shared_secret(ephemeral.private_key.serialize(), &peer)
                    .unwrap();
                let payload = noise.decrypt(&finish.payload.unwrap()).unwrap();
                *self.0.payload.lock().unwrap() = payload.to_vec();
                let (read, write) = noise.finish().unwrap();
                *self.0.state.lock().unwrap() = State::Open {
                    read,
                    write,
                    received: 0,
                    sent: 0,
                };
                match &self.0.greeting {
                    Meet::LogIn => self.deliver(
                        NodeBuilder::new("success")
                            .attr("lid", "100000000000001:1@lid")
                            .build(),
                    ),
                    Meet::Say(node) => self.deliver((**node).clone()),
                    Meet::Silent | Meet::Refuse => {}
                }
                return;
            }
            State::Open { .. } | State::Closed => return,
        };
        *self.0.state.lock().unwrap() = next;
    }

    fn hello(&self, body: &[u8]) -> State {
        let hello = waproto::codec::handshake_message_decode(body).unwrap();
        let peer: [u8; 32] = hello
            .client_hello
            .into_option()
            .unwrap()
            .ephemeral
            .unwrap()
            .try_into()
            .unwrap();
        let identity = KeyPair::generate(&mut rand::rng());
        let ephemeral = KeyPair::generate(&mut rand::rng());
        let identity_public: [u8; 32] = *identity.public_key.public_key_bytes();
        let ephemeral_public = ephemeral.public_key.public_key_bytes().to_vec();
        let mut noise = NoiseHandshake::new(NOISE_PATTERN_XX, &WA_CONN_HEADER).unwrap();
        noise.authenticate(&peer);
        noise.authenticate(&ephemeral_public);
        noise
            .mix_shared_secret(ephemeral.private_key.serialize(), &peer)
            .unwrap();
        let encrypted_static = noise.encrypt(&identity_public).unwrap();
        noise
            .mix_shared_secret(identity.private_key.serialize(), &peer)
            .unwrap();
        let payload = noise
            .encrypt(&build_cert_chain_bytes(&identity_public))
            .unwrap();
        let mut server_hello = wa::handshake_message::ServerHello::default();
        server_hello.ephemeral = Some(ephemeral_public);
        server_hello.r#static = Some(encrypted_static);
        server_hello.payload = Some(payload);
        let mut response = wa::HandshakeMessage::default();
        response.server_hello = server_hello.into();
        self.handshake_reply(waproto::codec::handshake_message_to_vec(&response));
        State::Finish(Box::new(noise), ephemeral)
    }

    /// Queries are answered, so a login runs to its end: the active mark, the
    /// keepalive, a key upload and the removal of the device succeed, anything
    /// else is an error the port tolerates.
    fn answer(&self, node: &Node) {
        let node_ref = node.as_node_ref();
        let kind = node_ref.attrs().optional_string("type");
        let kind = kind.as_deref();
        // A result or an error is never answered.
        if node_ref.tag != "iq" || !matches!(kind, Some("get" | "set")) {
            return;
        }
        let Some(id) = node_ref.attrs().optional_string("id") else {
            return;
        };
        let namespace = node_ref.attrs().optional_string("xmlns");
        let namespace = namespace.as_deref();
        let upload = namespace == Some("encrypt") && kind == Some("set");
        let removal = node_ref
            .get_optional_child("remove-companion-device")
            .is_some()
            && !self.0.keeps_device.load(Ordering::SeqCst);
        let succeeds = node_ref.get_optional_child("active").is_some()
            || namespace == Some("w:p")
            || upload
            || removal;
        let mut reply = NodeBuilder::new("iq")
            .attr("id", id.as_ref())
            .attr("from", Jid::new("", Server::Pn))
            .attr("type", if succeeds { "result" } else { "error" });
        if !succeeds {
            reply = reply.children([NodeBuilder::new("error")
                .attr("code", "503")
                .attr("text", "the fake server does not do this")
                .build()]);
        }
        self.deliver(reply.build());
    }
}

#[async_trait]
impl Transport for FakeServer {
    async fn send(&self, data: Bytes) -> Result<(), TransportError> {
        let mut rest: &[u8] = &data;
        if matches!(*self.0.state.lock().unwrap(), State::Hello) {
            rest = rest.strip_prefix(&WA_CONN_HEADER[..]).unwrap();
        }
        while let [a, b, c, tail @ ..] = rest {
            let length = usize::from(*a) << 16 | usize::from(*b) << 8 | usize::from(*c);
            self.take(&tail[..length]);
            rest = &tail[length..];
        }
        Ok(())
    }

    async fn disconnect(&self) {
        self.0.closed.store(true, Ordering::SeqCst);
        self.0.to_client.close();
    }
}

#[async_trait]
impl TransportFactory for FakeServer {
    async fn create_transport(
        &self,
    ) -> Result<(Arc<dyn Transport>, async_channel::Receiver<TransportEvent>), TransportError> {
        Ok((Arc::new(self.clone()), self.0.from_server.clone()))
    }
}

/// A WhatsApp that takes one connection after another, each met as planned and
/// logged in once the plan runs out.
#[derive(Clone, Default)]
pub struct Network(Arc<Plan>);

#[derive(Default)]
struct Plan {
    next: Mutex<VecDeque<Meet>>,
    /// Each connection asked for, with how many before it were then still open.
    made: Mutex<Vec<(FakeServer, usize)>>,
}

impl Network {
    pub fn meeting(plan: impl IntoIterator<Item = Meet>) -> Self {
        Network(Arc::new(Plan {
            next: Mutex::new(plan.into_iter().collect()),
            made: Mutex::new(Vec::new()),
        }))
    }

    /// How many connections were asked for.
    pub fn count(&self) -> usize {
        self.0.made.lock().unwrap().len()
    }

    /// How many connections were still open when each one was asked for.
    pub fn open_beside(&self) -> Vec<usize> {
        self.0.made.lock().unwrap().iter().map(|m| m.1).collect()
    }

    /// Waits for the connection numbered `n`, from 0.
    pub async fn server(&self, n: usize) -> FakeServer {
        tokio::time::timeout(DEADLINE, async {
            loop {
                if let Some((server, _)) = self.0.made.lock().unwrap().get(n) {
                    return server.clone();
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("connection {n} was never asked for"))
    }
}

#[async_trait]
impl TransportFactory for Network {
    async fn create_transport(
        &self,
    ) -> Result<(Arc<dyn Transport>, async_channel::Receiver<TransportEvent>), TransportError> {
        let greeting = self.0.next.lock().unwrap().pop_front();
        let refused = matches!(greeting, Some(Meet::Refuse));
        let server = FakeServer::meeting(greeting.unwrap_or(Meet::LogIn));
        {
            let mut made = self.0.made.lock().unwrap();
            let open = made
                .iter()
                .filter(|m| !m.0.closed() && !m.0.refused())
                .count();
            made.push((server.clone(), open));
        }
        if refused {
            return Err(std::io::Error::other("the network is down").into());
        }
        server.create_transport().await
    }
}

pub struct NoHttp;

#[async_trait]
impl HttpClient for NoHttp {
    async fn execute(&self, _: HttpRequest) -> Result<HttpResponse, HttpError> {
        Err(std::io::Error::other("a test never speaks HTTP").into())
    }
}

/// A device that is already linked, with its keys in memory.
pub async fn linked_device(number: &str) -> Arc<PersistenceManager> {
    linked_device_on(Arc::new(InMemoryBackend::new()), number).await
}

/// A device that is already linked, with its keys in `backend`.
pub async fn linked_device_on(backend: Arc<dyn Backend>, number: &str) -> Arc<PersistenceManager> {
    let manager = Arc::new(PersistenceManager::new(backend).await.unwrap());
    let mut account = wa::ADVSignedDeviceIdentity::default();
    account.details = Some(vec![0; 32]);
    account.account_signature_key = Some(vec![0; 32]);
    account.account_signature = Some(vec![0; 64]);
    account.device_signature = Some(vec![0; 64]);
    for command in [
        DeviceCommand::SetId(Some(Jid::new(number, Server::Pn).with_device(1))),
        DeviceCommand::SetLid(Some(
            Jid::new("100000000000001", Server::Lid).with_device(1),
        )),
        DeviceCommand::SetPushName("Test Mac".into()),
        DeviceCommand::SetAccount(Some(account)),
    ] {
        manager.process_command(command).await;
    }
    manager
}

/// A client of the port that can only reach `server`.
pub async fn client(server: &FakeServer) -> Arc<Client> {
    client_of(server, linked_device(OWN_NUMBER).await, None).await
}

/// `client`, for `device`, committing each message to `hook` before it is acknowledged.
pub async fn client_of(
    server: &FakeServer,
    device: Arc<PersistenceManager>,
    hook: Option<Arc<dyn InboundDurabilityHook>>,
) -> Arc<Client> {
    let mut builder = ClientBuilder::new()
        .with_runtime(TokioRuntime)
        .with_persistence_manager(device)
        .with_transport_factory(server.clone())
        .with_http_client(NoHttp)
        .with_version_override((2, 3000, 0))
        .with_noise_cert_policy(NoiseCertPolicy::DangerSkipCertChainVerify);
    if let Some(hook) = hook {
        builder = builder.with_inbound_durability_hook_arc(hook);
    }
    builder.build().await.unwrap().into_client()
}
