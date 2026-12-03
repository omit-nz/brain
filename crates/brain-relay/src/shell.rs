//! The Worker around the relay's rules: the front Worker rate-limits by address and by workspace
//! and hands a request to that workspace's Durable Object, which runs `handle` on its own SQLite.
//! The headers are `brain-ticket`, `brain-auth` and, when present, `brain-recovery`.

use ed25519_dalek::VerifyingKey;
use futures_util::StreamExt;
use worker::wasm_bindgen;
use worker::{
    Context, Date, DurableObject, Env, Request, Response, Result, SqlStorage, SqlStorageValue,
    State, durable_object, event,
};

use crate::{MAX_REQUEST, Param, Sql, limit_key};

struct Store(SqlStorage);

impl Sql for Store {
    fn run(&self, sql: &str, params: &[Param]) -> anyhow::Result<Vec<Vec<Param>>> {
        let binds = params
            .iter()
            .map(|p| match p {
                Param::Text(t) => SqlStorageValue::String(t.clone()),
                Param::Int(i) => SqlStorageValue::Integer(*i),
                Param::Blob(b) => SqlStorageValue::Blob(b.clone()),
                Param::Null => SqlStorageValue::Null,
            })
            .collect::<Vec<_>>();
        let cursor = self
            .0
            .exec(sql, binds)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        cursor
            .raw()
            .map(|row| {
                let row = row.map_err(|e| anyhow::anyhow!("{e}"))?;
                Ok(row
                    .into_iter()
                    .map(|v| match v {
                        SqlStorageValue::String(s) => Param::Text(s),
                        SqlStorageValue::Integer(i) => Param::Int(i),
                        SqlStorageValue::Blob(b) => Param::Blob(b),
                        _ => Param::Null,
                    })
                    .collect())
            })
            .collect()
    }
}

#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    let path = req.path();
    let id = match path
        .strip_prefix("/v1/w/")
        .and_then(|p| p.split('/').next())
    {
        Some(id) if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) => id.to_string(),
        _ => return Ok(Response::empty()?.with_status(404)),
    };
    let address = req.headers().get("cf-connecting-ip")?.unwrap_or_default();
    let by_address = env.rate_limiter("RELAY_ADDRESS_LIMIT")?;
    let by_workspace = env.rate_limiter("RELAY_WORKSPACE_LIMIT")?;
    if !by_address.limit(limit_key(&address)).await?.success
        || !by_workspace.limit(id.clone()).await?.success
    {
        return Ok(Response::empty()?.with_status(429));
    }
    let stub = env.durable_object("RELAY")?.id_from_name(&id)?.get_stub()?;
    stub.fetch_with_request(req).await
}

#[durable_object]
pub struct Relay {
    state: State,
    env: Env,
}

impl DurableObject for Relay {
    fn new(state: State, env: Env) -> Self {
        Relay { state, env }
    }

    async fn fetch(&self, mut req: Request) -> Result<Response> {
        let header = |name: &str| req.headers().get(name).map(|v| v.unwrap_or_default());
        let (ticket, auth, recovery) = (
            header("brain-ticket")?,
            header("brain-auth")?,
            header("brain-recovery")?,
        );
        let mut body = Vec::new();
        // One byte past the limit is enough for `handle` to refuse it.
        if let Ok(mut stream) = req.stream() {
            while let Some(chunk) = stream.next().await {
                body.extend_from_slice(&chunk?);
                if body.len() > MAX_REQUEST {
                    break;
                }
            }
        }
        let trusted = self.env.var("TICKET_KEY")?.to_string();
        let trusted = crate::unhex::<32>(&trusted)
            .and_then(|k| VerifyingKey::from_bytes(&k).ok())
            .ok_or_else(|| worker::Error::RustError("TICKET_KEY is not a public key".into()))?;
        // jiff's own clock panics on wasm32-unknown-unknown, so the time comes from the runtime.
        let now = jiff::Timestamp::from_millisecond(Date::now().as_millis() as i64)
            .map_err(|e| worker::Error::RustError(e.to_string()))?;
        let url = req.url()?;
        let path_and_query = match url.query() {
            Some(q) => format!("{}?{q}", url.path()),
            None => url.path().to_string(),
        };
        let method = req.method().to_string();
        let answer = crate::handle(
            &Store(self.state.storage().sql()),
            &crate::Request {
                method: &method,
                path_and_query: &path_and_query,
                ticket: &ticket,
                auth: &auth,
                recovery: (!recovery.is_empty()).then_some(recovery.as_str()),
                body: &body,
            },
            now,
            &trusted,
        );
        Ok(Response::from_bytes(answer.body)?.with_status(answer.status))
    }
}
