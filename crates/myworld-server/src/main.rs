#![forbid(unsafe_code)]

use myworld_server::{Result, Runtime, serve};
use sqlx::{Connection, PgConnection};
use std::{env, path::Path};
use tokio::net::TcpListener;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let (runtime, keys, port) = match args.as_slice() {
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
        _ => return Err(
            "usage: myworld-server demo [PORT] | serve DIR|--postgres WORLD PROFILE KEY_DIR [PORT]"
                .into(),
        ),
    };
    let port = port.map(|s| s.parse::<u16>()).transpose()?.unwrap_or(7878);
    serve(
        TcpListener::bind(("127.0.0.1", port)).await?,
        runtime,
        &keys,
    )
    .await
}
