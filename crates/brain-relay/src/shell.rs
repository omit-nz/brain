//! The Worker around the library: class `Log` (a SQLite Durable Object), the bindings `LOG` and
//! `BLOBS`, the rate limits `RELAY_LIMIT` and `JOIN_LIMIT` and the secret `TICKET_KEY`. It decides nothing: the
//! library judges each request inside one storage transaction, and this carries out the answer.

use std::cell::Cell;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use ed25519_dalek::VerifyingKey;
use futures_util::StreamExt;
use futures_util::future::try_join_all;
use wasm_bindgen::prelude::wasm_bindgen;
use wasm_bindgen::{JsCast, JsValue};
use worker::{
    Bucket, Context, Date, DurableObject, Env, Error, Method, Request, RequestInit, Response,
    Result, SqlStorage, SqlStorageValue, State, Stub, WebSocket, WebSocketIncomingMessage,
    WebSocketPair, durable_object, event, js_sys, worker_sys,
};

use brain_wire::{
    Cut, Head, Id, MOST_BLOB_BYTES, Prove, Report, Response as Reply, ServerMsg, Stored, Wire,
    verify_request,
};

use crate::carry::store as store_blobs;
use crate::carry::{AT_ONCE, approval, approved, fetch as fetch_blobs, read_within};
use crate::edge::{body_cap, changed, front, retry_after_ms, send_now};
use crate::route::{Route, What, object_name, route};
use crate::sql::{self, Row, Sql, StoreError, Value};
use crate::{Blob, Then, acked, cut, handle, is_admin, owner, pending, prove, record_blobs};
use crate::{take_report, visible};

#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    // A method the relay has no route for.
    let Ok(head) = head_of(&req) else {
        return refused(brain_wire::Refused::NotFound);
    };
    let address = req.headers().get("cf-connecting-ip")?.unwrap_or_default();
    let allow = async |limit: &'static str, key: String| -> Result<bool> {
        Ok(env.rate_limiter(limit)?.limit(key).await?.success)
    };
    let route = match front(&head, &address, &ticket_key(&env)?, now_ms(), allow).await? {
        Ok(route) => route,
        Err(why) => return refused(why),
    };
    let name = object_name(route.org, route.log);
    let stub = env.durable_object("LOG")?.id_from_name(&name)?.get_stub()?;
    match route.what {
        What::PostBlobs | What::GetBlobs => carried(req, &env, &route, stub).await,
        _ => stub.fetch_with_request(req).await,
    }
}

/// What ends a blob request early: a failure here, or a body that does not read.
struct Stop(Error);

impl From<brain_wire::Refused> for Stop {
    fn from(why: brain_wire::Refused) -> Stop {
        Stop(Error::RustError(format!("a body does not read: {why:?}")))
    }
}

impl From<Error> for Stop {
    fn from(error: Error) -> Stop {
        Stop(error)
    }
}

/// A blob request: the object is asked first with the signed request, and the bytes move here.
async fn carried(mut req: Request, env: &Env, route: &Route, stub: Stub) -> Result<Response> {
    let Some(body) = body_of(&mut req, body_cap(route.what)).await? else {
        return refused(brain_wire::Refused::TooLarge);
    };
    let url = req.url()?.to_string();
    let headers = req.headers().clone();
    let ask = async |body: &[u8]| -> std::result::Result<_, Stop> {
        let mut init = RequestInit::new();
        init.with_method(Method::Post)
            .with_headers(headers.clone())
            .with_body(Some(js_sys::Uint8Array::from(body).into()));
        let asked = Request::new_with_init(&url, &init)?;
        let mut answer = stub.fetch_with_request(asked).await?;
        let status = answer.status_code();
        let body = if status == 200 {
            answer.bytes().await?
        } else {
            Vec::new()
        };
        match approved(status, &body) {
            Some(approval) => Ok(Ok(approval?)),
            None => Ok(Err(answer)),
        }
    };
    let bucket = env.bucket("BLOBS")?;
    let out = if route.what == What::PostBlobs {
        let put = async |blobs: Vec<Blob>| -> std::result::Result<(), Stop> {
            let mut blobs = blobs.into_iter().peekable();
            while blobs.peek().is_some() {
                // R2 refuses bytes that do not match the hash they are filed under. Each blob
                // is handed over, so none is copied to be put.
                try_join_all(blobs.by_ref().take(AT_ONCE).map(|blob| {
                    let (key, sha256) = (blob.key(), blob.sha256().to_vec());
                    bucket.put(key, blob.into_bytes()).sha256(sha256).execute()
                }))
                .await?;
            }
            Ok(())
        };
        let record = async |stored: &Stored| -> std::result::Result<(), Stop> {
            let mut init = RequestInit::new();
            init.with_method(Method::Post).with_body(Some(
                js_sys::Uint8Array::from(stored.to_bytes().as_slice()).into(),
            ));
            let told = Request::new_with_init("https://log/_/record", &init)?;
            match stub.fetch_with_request(told).await?.status_code() {
                200 => Ok(()),
                _ => Err(Stop(Error::RustError("the blobs were not recorded".into()))),
            }
        };
        store_blobs(route.org, body, ask, put, record)
            .await
            .map(|out| out.map(|stored| ok(&stored)))
    } else {
        let read = async |keys: Vec<String>| read_blobs(&bucket, keys).await.map_err(Stop::from);
        fetch_blobs(route.org, &body, ask, read)
            .await
            .map(|out| out.map(|got| ok(&got)))
    };
    match out.map_err(|Stop(error)| error)? {
        Ok(reply) => reply,
        Err(refusal) => Ok(refusal),
    }
}

async fn read_blobs(bucket: &Bucket, keys: Vec<String>) -> Result<Vec<(String, Vec<u8>)>> {
    read_within(
        keys,
        async |some: &[String]| {
            try_join_all(some.iter().map(|key| bucket.get(key).execute())).await
        },
        |object| object.size(),
        async |object| match object.body() {
            Some(body) => body.bytes().await.map(Some),
            None => Ok(None),
        },
    )
    .await
}

fn ticket_key(env: &Env) -> Result<VerifyingKey> {
    let text = env.secret("TICKET_KEY")?.to_string();
    B64.decode(text)
        .ok()
        .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
        .and_then(|bytes| VerifyingKey::from_bytes(&bytes).ok())
        .ok_or_else(|| Error::RustError("TICKET_KEY is not an Ed25519 key".into()))
}

fn now_ms() -> u64 {
    Date::now().as_millis()
}

/// The request without its body, as the library reads one.
fn head_of(req: &Request) -> Result<brain_wire::Request> {
    let method = match req.method() {
        Method::Get => brain_wire::Method::Get,
        Method::Post => brain_wire::Method::Post,
        Method::Delete => brain_wire::Method::Delete,
        _ => return Err(Error::RustError("no such method".into())),
    };
    let url = req.url()?;
    let path = match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_owned(),
    };
    Ok(brain_wire::Request {
        method,
        path,
        headers: req.headers().entries().collect(),
        body: Vec::new(),
    })
}

fn reply(reply: Reply) -> Result<Response> {
    Ok(Response::from_bytes(reply.body)?.with_status(reply.status))
}

fn ok(body: &impl Wire) -> Result<Response> {
    Response::from_bytes(body.to_bytes())
}

fn refused(why: brain_wire::Refused) -> Result<Response> {
    Ok(Response::from_bytes(why.code().to_bytes())?.with_status(why.status()))
}

/// The body, read no further than `cap`.
async fn body_of(req: &mut Request, cap: usize) -> Result<Option<Vec<u8>>> {
    // Sized once from what the request says, and never past `cap`.
    let said = req.headers().get("content-length")?;
    let said = said.and_then(|length| length.parse::<usize>().ok());
    let mut body = Vec::with_capacity(said.unwrap_or(0).min(cap));
    // A request with no body has no stream.
    if let Ok(mut stream) = req.stream() {
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            if body.len() + chunk.len() > cap {
                return Ok(None);
            }
            body.extend_from_slice(&chunk);
        }
    }
    Ok(Some(body))
}

#[wasm_bindgen]
extern "C" {
    type SyncStorage;

    /// `storage.transactionSync`, which `worker` does not bind: what the callback throws rolls
    /// every statement of it back.
    #[wasm_bindgen(method, catch, js_name = transactionSync)]
    fn transaction_sync(
        this: &SyncStorage,
        callback: &mut dyn FnMut() -> std::result::Result<(), JsValue>,
    ) -> std::result::Result<(), JsValue>;

    #[wasm_bindgen(js_namespace = crypto, js_name = getRandomValues)]
    fn random_values(into: &js_sys::Uint8Array);
}

struct DurableSql(SqlStorage);

impl Sql for DurableSql {
    fn exec(&self, sql: &str, args: &[Value]) -> sql::Result<Vec<Row>> {
        let failed = |e: Error| StoreError(e.to_string());
        let args: Vec<_> = args
            .iter()
            .map(|value| match value {
                Value::Null => SqlStorageValue::Null,
                Value::Integer(n) => SqlStorageValue::Integer(*n),
                Value::Text(text) => SqlStorageValue::String(text.clone()),
                Value::Blob(bytes) => SqlStorageValue::Blob(bytes.clone()),
            })
            .collect();
        let cursor = self.0.exec(sql, args).map_err(failed)?;
        cursor
            .raw()
            .map(|row| {
                row.map_err(failed)?
                    .into_iter()
                    .map(|value| {
                        Ok(match value {
                            SqlStorageValue::Null => Value::Null,
                            SqlStorageValue::Integer(n) => Value::Integer(n),
                            SqlStorageValue::String(text) => Value::Text(text),
                            SqlStorageValue::Blob(bytes) => Value::Blob(bytes),
                            _ => return Err(StoreError("a value of no kept kind".into())),
                        })
                    })
                    .collect()
            })
            .collect()
    }
}

/// What a socket's attachment holds: its challenge, then the key it proved. It outlives
/// hibernation.
fn proven(socket: &WebSocket) -> Result<(Vec<u8>, Option<[u8; 32]>)> {
    let mut held: Vec<u8> = socket.deserialize_attachment()?.unwrap_or_default();
    let key = held.split_off(held.len().min(32));
    Ok((held, key.try_into().ok()))
}

#[durable_object]
pub struct Log {
    state: State,
    env: Env,
    /// Deliveries that failed in a row. Lost on hibernation, which starts the delays over.
    failures: Cell<u32>,
}

impl DurableObject for Log {
    fn new(state: State, env: Env) -> Self {
        // A ping is answered without waking the object.
        if let Ok(pair) = worker_sys::WebSocketRequestResponsePair::new("ping", "pong") {
            state.set_websocket_auto_response(&pair);
        }
        Log {
            state,
            env,
            failures: Cell::new(0),
        }
    }

    async fn fetch(&self, req: Request) -> Result<Response> {
        // Only this Worker's own code reaches a path under `/_/`, another object or the front
        // Worker: the front forwards nothing a caller sends but the routes of `/v1/`.
        match req.path().strip_prefix("/_/") {
            Some(what) => {
                let what = what.to_owned();
                self.told(&what, req).await
            }
            None => self.asked(req).await,
        }
    }

    async fn alarm(&self) -> Result<Response> {
        // An error left to the runtime is retried a few times and then dropped, with no alarm
        // for what is still owed.
        if self.deliver().await.is_err() {
            self.retry().await?;
        }
        Response::empty()
    }

    async fn websocket_message(
        &self,
        socket: WebSocket,
        message: WebSocketIncomingMessage,
    ) -> Result<()> {
        let WebSocketIncomingMessage::Binary(bytes) = message else {
            return Ok(());
        };
        let (challenge, _) = proven(&socket)?;
        let key = <[u8; 32]>::try_from(challenge.as_slice())
            .ok()
            .zip(Prove::from_bytes(&bytes).ok())
            .and_then(|(challenge, proof)| prove(challenge, &proof));
        let Some(key) = key else {
            return socket.close(Some(1008), Some("refused"));
        };
        socket.serialize_attachment([challenge, key.to_vec()].concat())?;
        let heads = self.transaction(|db| visible(db, now_ms(), key))?;
        socket.send_with_bytes(ServerMsg::Heads(heads).to_bytes())
    }

    // Both of these must exist: the trait's own panic, which resets the whole Worker.
    async fn websocket_close(
        &self,
        socket: WebSocket,
        _code: usize,
        _reason: String,
        _was_clean: bool,
    ) -> Result<()> {
        // Already closed where the runtime answers a close itself.
        let _ = socket.close(None, None::<&str>);
        Ok(())
    }

    async fn websocket_error(&self, _socket: WebSocket, _error: Error) -> Result<()> {
        Ok(())
    }
}

/// Each open socket with a proven key, and what it may be told now.
type Watched = Vec<(WebSocket, [u8; 32], Vec<(Id, Head)>)>;

impl Log {
    fn transaction<T>(&self, run: impl FnOnce(&dyn Sql) -> sql::Result<T>) -> Result<T> {
        let storage = self.state.storage();
        let db = DurableSql(storage.sql());
        let (mut run, mut out) = (Some(run), None);
        let sync: &SyncStorage = storage.as_raw().unchecked_ref();
        sync.transaction_sync(&mut || {
            let run = run.take().ok_or(JsValue::from_str("ran twice"))?;
            out = Some(run(&db).map_err(|e| JsValue::from_str(&e.to_string()))?);
            Ok(())
        })?;
        out.ok_or_else(|| Error::RustError("the transaction did not run".into()))
    }

    /// Runs a write and pushes each open socket the heads it moved.
    fn pushing<T>(&self, write: impl FnOnce(&dyn Sql) -> sql::Result<T>) -> Result<T> {
        let mut watched: Watched = Vec::new();
        for socket in self.state.get_websockets() {
            // A socket whose attachment does not read is told nothing and stops no write.
            if let Ok((_, Some(key))) = proven(&socket) {
                let before = self.transaction(|db| visible(db, now_ms(), key))?;
                watched.push((socket, key, before));
            }
        }
        let out = self.transaction(write)?;
        // The write stands from here, so a socket that cannot be told fails nothing.
        for (socket, key, before) in watched {
            let Ok(after) = self.transaction(|db| visible(db, now_ms(), key)) else {
                continue;
            };
            for (log, head) in changed(&before, &after) {
                // A socket that has gone is closed by the runtime; the others are still told.
                let _ = socket.send_with_bytes(ServerMsg::Head(log, head).to_bytes());
            }
        }
        Ok(out)
    }

    /// The newest queued message.
    fn newest_owed(&self) -> Result<Option<u64>> {
        Ok(self.transaction(pending)?.last().map(|(id, _, _)| *id))
    }

    /// Before a write that may owe a message: sets an alarm if none is, so what commits is sent
    /// even if nothing after the commit runs. Returns the newest message already owed.
    async fn arm(&self) -> Result<Option<u64>> {
        let storage = self.state.storage();
        if storage.get_alarm().await?.is_none() {
            storage.set_alarm(0).await?;
        }
        self.newest_owed()
    }

    /// Sets the alarm for what is owed, as `send_now` says, `before` being what `arm` returned.
    async fn schedule(&self, before: Option<u64>) -> Result<()> {
        let storage = self.state.storage();
        let set = storage.get_alarm().await?.is_some();
        if send_now(before, self.newest_owed()?, set) {
            storage.set_alarm(0).await?;
        }
        Ok(())
    }

    /// Tries again after the delay, unless new debt set an alarm while this run was on its way.
    async fn retry(&self) -> Result<()> {
        let failures = self.failures.get().saturating_add(1);
        self.failures.set(failures);
        let storage = self.state.storage();
        if storage.get_alarm().await?.is_none() {
            storage.set_alarm(retry_after_ms(failures) as i64).await?;
        }
        Ok(())
    }

    async fn asked(&self, mut req: Request) -> Result<Response> {
        let mut request = head_of(&req)?;
        let route = match route(&request) {
            Ok(route) => route,
            Err(why) => return refused(why),
        };
        let Some(body) = body_of(&mut req, body_cap(route.what)).await? else {
            return refused(brain_wire::Refused::TooLarge);
        };
        request.body = body;
        let upgrade = req.headers().get("upgrade")?;
        if route.what == What::Socket
            && !upgrade.is_some_and(|u| u.eq_ignore_ascii_case("websocket"))
        {
            return Ok(Response::empty()?.with_status(426));
        }
        let admin = self.creator_is_admin(&route, &request).await?;
        let run = |db: &dyn Sql| handle(db, now_ms(), &route, &request, admin);
        // Only a commit changes what a socket may be told.
        let then = match route.what {
            What::PostEntries => {
                let before = self.arm().await?;
                let then = self.pushing(run)?;
                self.schedule(before).await?;
                then
            }
            // No other route queues a message.
            _ => self.transaction(run)?,
        };
        // A blob request is answered with what is approved; the front Worker moves the bytes.
        if let Some(approved) = approval(&then) {
            return ok(&approved);
        }
        match then {
            Then::Reply(answer) => reply(answer),
            Then::Socket => self.accept(),
            Then::PutBlobs(_) | Then::GetBlobs(_) => {
                Err(Error::RustError("a blob request got no approval".into()))
            }
        }
    }

    /// Before a folder log's first commit, asks the team object whether the signer is Admin on
    /// the team log now.
    async fn creator_is_admin(&self, route: &Route, req: &brain_wire::Request) -> Result<bool> {
        if route.log == route.org {
            return Ok(true);
        }
        if route.what != What::PostEntries || self.transaction(owner)?.is_some() {
            return Ok(false);
        }
        let Ok((key, _)) = verify_request(req, now_ms()) else {
            return Ok(false);
        };
        let mut answer = self
            .tell(route.org, route.org, "admin", key.to_vec())
            .await?;
        Ok(answer.status_code() == 200 && answer.bytes().await? == [1])
    }

    /// What this Worker's own code says: another object's report, cut or question above, or the
    /// front Worker's blobs to record.
    async fn told(&self, what: &str, mut req: Request) -> Result<Response> {
        let Some(body) = body_of(&mut req, MOST_BLOB_BYTES).await? else {
            return refused(brain_wire::Refused::TooLarge);
        };
        let bad = |_| Error::RustError("another object sent what does not read".into());
        let before;
        match what {
            "report" => {
                let report = Report::from_bytes(&body).map_err(bad)?;
                before = self.arm().await?;
                self.pushing(|db| take_report(db, &report))?;
            }
            "cut" => {
                let order = Cut::from_bytes(&body).map_err(bad)?;
                before = self.arm().await?;
                self.pushing(|db| cut(db, now_ms(), &order))?;
            }
            // The front Worker, once every put of an approved request has succeeded.
            "record" => {
                let stored = Stored::from_bytes(&body).map_err(bad)?;
                self.transaction(|db| record_blobs(db, &stored.hashes))?;
                return Response::empty();
            }
            "admin" => {
                let Ok(key) = <[u8; 32]>::try_from(body) else {
                    return refused(brain_wire::Refused::Malformed);
                };
                let admin = self.transaction(|db| is_admin(db, now_ms(), &key))?;
                return Response::from_bytes(vec![u8::from(admin)]);
            }
            _ => return refused(brain_wire::Refused::NotFound),
        }
        self.schedule(before).await?;
        Response::empty()
    }

    async fn tell(&self, org: Id, log: Id, what: &str, body: Vec<u8>) -> Result<Response> {
        let name = object_name(org, log);
        let stub = self
            .env
            .durable_object("LOG")?
            .id_from_name(&name)?
            .get_stub()?;
        let mut init = RequestInit::new();
        init.with_method(Method::Post)
            .with_body(Some(js_sys::Uint8Array::from(body.as_slice()).into()));
        let req = Request::new_with_init(&format!("https://log/_/{what}"), &init)?;
        stub.fetch_with_request(req).await
    }

    /// Sends what is owed. What is not taken stays, and is tried again on the alarm.
    async fn deliver(&self) -> Result<()> {
        let Some((org, _)) = self.transaction(owner)? else {
            return Ok(());
        };
        let mut failed = false;
        // The library owes the team object reports alone and every other log cuts alone.
        for (id, dest, body) in self.transaction(pending)? {
            let what = if dest == org { "report" } else { "cut" };
            match self.tell(org, dest, what, body).await {
                Ok(answer) if answer.status_code() == 200 => {
                    self.transaction(|db| acked(db, id))?;
                }
                _ => failed = true,
            }
        }
        // What was queued while these were on their way set its own alarm.
        if failed {
            return self.retry().await;
        }
        self.failures.set(0);
        Ok(())
    }

    /// Accepts the socket so the object may hibernate, and sends its challenge.
    fn accept(&self) -> Result<Response> {
        let pair = WebSocketPair::new()?;
        self.state.accept_web_socket(&pair.server);
        let random = js_sys::Uint8Array::new_with_length(32);
        random_values(&random);
        let mut challenge = [0; 32];
        random.copy_to(&mut challenge);
        pair.server.serialize_attachment(challenge.to_vec())?;
        pair.server
            .send_with_bytes(ServerMsg::Challenge(challenge).to_bytes())?;
        Response::from_websocket(pair.client)
    }
}
