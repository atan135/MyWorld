//! Single-writer world runner and private entity HTTP API.
#![forbid(unsafe_code)]
mod access;
mod history;
mod isles;
mod limits;
mod persist;
mod relay;
mod room;
#[cfg(test)]
mod tests;
mod workshop;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode, header},
    routing::{get, post},
};
pub use limits::Limits;
pub use persist::{CREATE_HISTORY, CREATE_RUNTIME, Runtime};
use room::Command;
pub use room::{Action, Conflict, Operation, Profile, Request};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::Path, sync::Arc, time::Duration};
use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot},
    time::{Instant, sleep_until},
};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Reply = (StatusCode, Json<Value>);

enum Task {
    Actor(String, Command),
    Watch(Option<i64>),
}
struct Envelope {
    task: Task,
    reply: oneshot::Sender<Reply>,
}

#[derive(Clone)]
struct Gateway {
    access: Arc<access::Access>,
    queue: mpsc::Sender<Envelope>,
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
            .and_then(|token| self.access.actors.get(token))
        else {
            return error(StatusCode::UNAUTHORIZED, "unauthorized");
        };
        let Some(command) = command else {
            return error(StatusCode::BAD_REQUEST, "invalid_body");
        };
        self.dispatch(Task::Actor(actor.clone(), command)).await
    }
    async fn dispatch(&self, task: Task) -> Reply {
        let (tx, rx) = oneshot::channel();
        if self.queue.try_send(Envelope { task, reply: tx }).is_err() {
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Confirm {
    tick: i64,
}

async fn spectator(
    State(g): State<Gateway>,
    axum::extract::Path(at): axum::extract::Path<String>,
    h: HeaderMap,
) -> Reply {
    if h.get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        != Some(&g.access.observer)
    {
        return error(StatusCode::UNAUTHORIZED, "observer_required");
    }
    let tick = match at.as_str() {
        "latest" => None,
        s => match s.parse() {
            Ok(t) => Some(t),
            Err(_) => return error(StatusCode::BAD_REQUEST, "invalid_tick"),
        },
    };
    let (code, Json(mut body)) = g.dispatch(Task::Watch(tick)).await;
    if code.is_success() {
        body["folder"] = json!(g.access.folder);
    }
    (code, Json(body))
}

fn routes(state: Gateway) -> Router {
    Router::new()
        .route(
            "/watch",
            get(|| async { axum::response::Html(include_str!("../ui/index.html")) }),
        )
        .route(
            "/watch.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
                    include_str!("../ui/watch.css"),
                )
            }),
        )
        .route(
            "/watch.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("../ui/watch.js"),
                )
            }),
        )
        .route("/watch/frames/{at}", get(spectator))
        .route(
            "/v1/ack",
            post(
                |State(g): State<Gateway>,
                 h: HeaderMap,
                 b: std::result::Result<Json<Confirm>, JsonRejection>| async move {
                    g.call(h, b.ok().map(|Json(r)| Command::Confirm(r.tick)))
                        .await
                },
            ),
        )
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
    let (actor, command) = match msg.task {
        Task::Actor(actor, cmd) => (actor, cmd),
        Task::Watch(at) => {
            let result = match runtime.watch(at).await {
                Ok(data) => (StatusCode::OK, Json(data)),
                Err(_) => error(StatusCode::NOT_FOUND, "frame_unavailable"),
            };
            let _ = msg.reply.send(result);
            return Ok(());
        }
    };
    let response = match runtime.room.handle(&actor, command) {
        Ok((mut value, dirty)) => {
            // No response escapes before the durable commit. A failed commit stops the writer.
            if dirty {
                runtime.commit(false).await?;
            }
            if runtime.room.state.pause.is_some() {
                value["paused"] = json!(true);
            }
            if runtime.room.waiting() {
                value["waiting_for_start"] = json!(true);
            }
            (StatusCode::OK, Json(value))
        }
        Err(code) => {
            let status = match code {
                "frequency" | "plan_edit_limit" | "view_limit" => StatusCode::TOO_MANY_REQUESTS,
                "world_paused" => StatusCode::SERVICE_UNAVAILABLE,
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
    // On restart retry the blocked tick before admitting new actor commands.
    if let Some(pause) = runtime.room.state.pause
        && runtime.room.limits.ceiling(pause.reason) > pause.limit
    {
        runtime.advance().await?;
    }
    // Reading the charter, inbox or spectator history must not spend play time.
    while runtime.room.waiting() {
        let Some(msg) = queue.recv().await else {
            return Ok(());
        };
        dispatch(&mut runtime, msg).await?;
    }
    let mut next = Instant::now() + period;
    loop {
        if runtime.room.state.pause.is_some() {
            let Some(msg) = queue.recv().await else {
                return Ok(());
            };
            dispatch(&mut runtime, msg).await?;
            continue;
        }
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
        runtime.advance().await?;
        next += period;
        // Skip wall-time deadlines missed during a slow commit.
        if next <= Instant::now() {
            next = Instant::now() + period;
        }
    }
}

pub async fn serve(listener: TcpListener, runtime: Runtime, key_dir: &Path) -> Result<()> {
    serve_with_limits(listener, runtime, key_dir, Limits::default()).await
}

pub async fn serve_with_limits(
    listener: TcpListener,
    mut runtime: Runtime,
    key_dir: &Path,
    limits: Limits,
) -> Result<()> {
    if !listener.local_addr()?.ip().is_loopback() {
        return Err("v1 requires loopback binding".into());
    }
    runtime.apply_limits(limits)?;
    let access = Arc::new(access::prepare(&runtime, key_dir, listener.local_addr()?)?);
    let folder = access.folder.clone();
    let (queue, rx) = mpsc::channel(256);
    let app = routes(Gateway { queue, access });
    println!(
        "listening http://{} world={} tick={}",
        listener.local_addr()?,
        runtime.store_id(),
        runtime.room.state.tick
    );
    println!("Observer and private invitations: {folder}");
    tokio::select! {
        result=writer(runtime,rx)=>result,
        result=axum::serve(listener,app)=>Ok(result?)
    }
}
