//! Single-writer world runner and private entity HTTP API.
#![forbid(unsafe_code)]
mod persist;
mod room;
#[cfg(test)]
mod tests;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode, header},
    routing::{get, post},
};
pub use persist::{CREATE_RUNTIME, Runtime};
use rand::{RngCore, rngs::OsRng};
use room::Command;
pub use room::{Action, Conflict, Operation, Profile, Request};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, io::Write, path::Path, sync::Arc, time::Duration};
use tempfile::NamedTempFile;
use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot},
    time::{Instant, sleep_until},
};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Reply = (StatusCode, Json<Value>);

struct Envelope {
    actor: String,
    command: Command,
    reply: oneshot::Sender<Reply>,
}

#[derive(Clone)]
struct Gateway {
    keys: Arc<BTreeMap<String, String>>,
    queue: mpsc::Sender<Envelope>,
}

fn credentials(runtime: &Runtime, dir: &Path) -> Result<BTreeMap<String, String>> {
    let dir = dir.join(format!("world-{}", runtime.store_id()));
    std::fs::create_dir_all(&dir)?;
    let mut keys = BTreeMap::new();
    for name in runtime.room.state.profile.residents.keys() {
        let path = dir.join(format!("actor-{name}.key"));
        if !path.try_exists()? {
            let mut bytes = [0u8; 32];
            OsRng.try_fill_bytes(&mut bytes)?;
            let mut temp = NamedTempFile::new_in(&dir)?;
            for byte in bytes {
                write!(temp, "{byte:02x}")?;
            }
            temp.as_file().sync_all()?;
            temp.persist_noclobber(&path)?;
        }
        let key = std::fs::read_to_string(path)?;
        if key.len() != 64
            || !key.bytes().all(|b| b.is_ascii_hexdigit())
            || keys.insert(key, name.clone()).is_some()
        {
            return Err("invalid or duplicate actor token".into());
        }
    }
    Ok(keys)
}

fn error(code: StatusCode, message: &str) -> Reply {
    (code, Json(json!({"error":message})))
}

impl Gateway {
    async fn call(&self, headers: HeaderMap, command: Option<Command>) -> Reply {
        let Some(actor) = headers
            .get(header::AUTHORIZATION)
            .and_then(|h| h.to_str().ok())
            .and_then(|h| h.strip_prefix("Bearer "))
            .and_then(|token| self.keys.get(token))
        else {
            return error(StatusCode::UNAUTHORIZED, "unauthorized");
        };
        let Some(command) = command else {
            return error(StatusCode::BAD_REQUEST, "invalid_body");
        };
        let (tx, rx) = oneshot::channel();
        if self
            .queue
            .try_send(Envelope {
                actor: actor.clone(),
                command,
                reply: tx,
            })
            .is_err()
        {
            return error(StatusCode::SERVICE_UNAVAILABLE, "busy");
        }
        rx.await
            .unwrap_or_else(|_| error(StatusCode::SERVICE_UNAVAILABLE, "unavailable"))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cancel {
    id: u64,
}

fn routes(state: Gateway) -> Router {
    Router::new()
        .route(
            "/v1/charter",
            get(|State(g): State<Gateway>, h: HeaderMap| async move {
                g.call(h, Some(Command::Charter)).await
            }),
        )
        .route(
            "/v1/observe",
            post(|State(g): State<Gateway>, h: HeaderMap| async move {
                g.call(h, Some(Command::Observe)).await
            }),
        )
        .route(
            "/v1/inbox",
            get(|State(g): State<Gateway>, h: HeaderMap| async move {
                g.call(h, Some(Command::Inbox)).await
            }),
        )
        .route(
            "/v1/actions",
            post(
                |State(g): State<Gateway>,
                 h: HeaderMap,
                 b: std::result::Result<Json<Request>, JsonRejection>| async move {
                    g.call(h, b.ok().map(|Json(r)| Command::Submit(r))).await
                },
            ),
        )
        .route(
            "/v1/cancel",
            post(
                |State(g): State<Gateway>,
                 h: HeaderMap,
                 b: std::result::Result<Json<Cancel>, JsonRejection>| async move {
                    g.call(h, b.ok().map(|Json(r)| Command::Cancel(r.id))).await
                },
            ),
        )
        .layer(DefaultBodyLimit::max(4096))
        .with_state(state)
}

async fn dispatch(runtime: &mut Runtime, msg: Envelope) -> Result<()> {
    let response = match runtime.room.handle(&msg.actor, msg.command) {
        Ok((value, dirty)) => {
            // No response escapes before the durable commit. A failed commit stops the writer.
            if dirty {
                runtime.commit(false).await?;
            }
            (StatusCode::OK, Json(value))
        }
        Err(code) => {
            let status = match code {
                "frequency" => StatusCode::TOO_MANY_REQUESTS,
                "invalid_action" => StatusCode::BAD_REQUEST,
                _ => StatusCode::CONFLICT,
            };
            error(status, code)
        }
    };
    let _ = msg.reply.send(response);
    Ok(())
}

async fn writer(mut runtime: Runtime, mut queue: mpsc::Receiver<Envelope>) -> Result<()> {
    let period = Duration::from_millis(runtime.room.state.profile.tick_ms);
    let mut next = Instant::now() + period;
    loop {
        if Instant::now() < next {
            tokio::select! {
                biased;
                _ = sleep_until(next) => {}
                msg = queue.recv() => {
                    let Some(msg) = msg else { return Ok(()) };
                    dispatch(&mut runtime, msg).await?;
                    continue;
                }
            }
        }
        runtime.room.step()?;
        runtime.commit(true).await?;
        next += period;
        // Skip wall-time deadlines missed during a slow commit.
        if next <= Instant::now() {
            next = Instant::now() + period;
        }
    }
}

pub async fn serve(listener: TcpListener, runtime: Runtime, key_dir: &Path) -> Result<()> {
    if !listener.local_addr()?.ip().is_loopback() {
        return Err("v1 requires loopback binding".into());
    }
    let keys = Arc::new(credentials(&runtime, key_dir)?);
    let (queue, rx) = mpsc::channel(256);
    let app = routes(Gateway { queue, keys });
    println!(
        "listening http://{} world={} tick={}",
        listener.local_addr()?,
        runtime.store_id(),
        runtime.room.state.tick
    );
    tokio::select! {
        result=writer(runtime,rx)=>result,
        result=axum::serve(listener,app)=>Ok(result?)
    }
}
