#![forbid(unsafe_code)]

use myworld_server::{Limits, Result, Runtime, serve_with_limits};
use sqlx::{Connection, PgConnection};
use std::{env, path::Path};
use tokio::net::TcpListener;

const USAGE: &str = "usage: myworld-server [--limits FILE] \
    play|workshop|relay|lineage|growth [WORLD [COUNT [PORT]]] | demo [PORT] | serve DIR|--postgres WORLD PROFILE KEY_DIR [PORT]";

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let (limits, args) = match args.as_slice() {
        [flag, file, rest @ ..] if flag == "--limits" => {
            let source = std::fs::read_to_string(file)?;
            let limits = serde_json::from_str(source.trim_start_matches('\u{feff}'))?;
            (limits, rest)
        }
        [cmd, ..] if cmd == "workshop" => (
            serde_json::from_str(include_str!("../examples/workshop-limits.json"))?,
            args.as_slice(),
        ),
        [cmd, ..] if cmd == "growth" => (
            serde_json::from_str(include_str!("../examples/growth-limits.json"))?,
            args.as_slice(),
        ),
        [cmd, ..] if cmd == "lineage" => (
            serde_json::from_str(include_str!("../examples/lineage-limits.json"))?,
            args.as_slice(),
        ),
        [cmd, ..] if cmd == "relay" => (
            serde_json::from_str(include_str!("../examples/relay-limits.json"))?,
            args.as_slice(),
        ),
        _ => (Limits::default(), args.as_slice()),
    };
    limits.validate()?;
    let (default_id, default_port) = match args.first().map(String::as_str) {
        Some("growth") => ("growth-01", 7890),
        Some("lineage") => ("lineage-01", 7888),
        Some("relay") => ("relay-01", 7880),
        Some("workshop") => ("workshop-01", 7879),
        _ => ("isles-01", 7878),
    };
    let (runtime, keys, port) = match args {
        [cmd, extra @ ..]
            if matches!(
                cmd.as_str(),
                "play" | "workshop" | "relay" | "lineage" | "growth"
            ) && extra.len() <= 3 =>
        {
            let root = Path::new(".myworld");
            let id = extra.first().map(String::as_str).unwrap_or(default_id);
            let count = extra.get(1).map(|s| s.parse()).transpose()?.unwrap_or(4);
            let runtime = match cmd.as_str() {
                "growth" => Runtime::growth(root, id, count).await?,
                "lineage" => Runtime::lineage(root, id, count).await?,
                "relay" => Runtime::relay(root, id, count).await?,
                "workshop" => Runtime::workshop(root, id, count).await?,
                _ => Runtime::play(root, id, count).await?,
            };
            (runtime, root.join("keys"), extra.get(2))
        }
        [command, port @ ..] if command == "demo" && port.len() <= 1 => {
            let root = Path::new(".myworld");
            (Runtime::demo(root).await?, root.join("keys"), port.first())
        }
        [command, root, world, profile, keys, port @ ..]
            if command == "serve" && port.len() <= 1 =>
        {
            let profile = serde_json::from_slice(&std::fs::read(profile)?)?;
            let runtime = if root == "--postgres" {
                let conn = PgConnection::connect(&env::var("MYWORLD_DATABASE_URL")?).await?;
                Runtime::postgres(conn, world, profile).await?
            } else {
                Runtime::directory(Path::new(root), world, profile).await?
            };
            (runtime, Path::new(keys).to_owned(), port.first())
        }
        _ => return Err(USAGE.into()),
    };
    let port = port
        .map(|s| s.parse::<u16>())
        .transpose()?
        .unwrap_or(default_port);
    serve_with_limits(
        TcpListener::bind(("127.0.0.1", port)).await?,
        runtime,
        &keys,
        limits,
    )
    .await
}
