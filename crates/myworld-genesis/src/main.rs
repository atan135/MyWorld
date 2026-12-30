#![forbid(unsafe_code)]
use myworld_genesis::{Provider, Result, Store, start};
use serde_json::json;
use sqlx::{Connection, PgConnection};
use std::{env, fs::File, io::Read, path::Path};

const USAGE: &str = "usage: myworld-genesis start DIR|--postgres WORLD [POLICY --chat|--stdio LABEL|--replay FILE] | verify DIR|--postgres WORLD | preview DIR|--postgres WORLD STEPS";

fn read(path: &str, limit: u64) -> Result<String> {
    let mut input = String::new();
    File::open(path)?
        .take(limit + 1)
        .read_to_string(&mut input)?;
    if input.len() as u64 > limit {
        return Err("input file too large".into());
    }
    Ok(input)
}

async fn run() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [command, root, id, extra @ ..] = &args[..] else {
        return Err(USAGE.into());
    };
    let mut store = if root == "--postgres" {
        let url = env::var("MYWORLD_DATABASE_URL")?;
        Store::postgres(PgConnection::connect(&url).await?, id).await?
    } else {
        Store::directory(Path::new(root), id)?
    };
    match (command.as_str(), extra) {
        ("verify", []) => {
            let a = store.verify().await?;
            println!(
                "{}",
                json!({"event":"verified","world":id,"attempts":a.attempts().len(),
                "accepted":a.accepted(),"pending":a.pending()})
            );
        }
        ("preview", [steps]) => {
            let count: u32 = steps.parse()?;
            if count > 256 {
                return Err("preview supports at most 256 steps".into());
            }
            let mut engine = start(&mut store, || Err("no approved world".into()))
                .await?
                .engine;
            for i in 0..=count {
                if i > 0 {
                    engine.step()?;
                }
                println!(
                    "{}",
                    json!({"tick":engine.world().tick(),"cells":engine.world().cells()})
                );
            }
        }
        ("start", _) => {
            let result = start(&mut store, || {
                let [path, mode, rest @ ..] = extra else {
                    return Err(USAGE.into());
                };
                let policy = serde_json::from_str(&read(path, 256 * 1024)?)?;
                let provider = match (mode.as_str(), rest) {
                    ("--stdio", [label]) => Provider::stdio(label.clone()),
                    ("--replay", [file]) => Provider::replay(
                        read(file, 4 * 1024 * 1024)?
                            .lines()
                            .map(str::to_owned)
                            .collect(),
                    ),
                    ("--chat", []) => Provider::chat(
                        &env::var("MYWORLD_CHAT_URL")?,
                        env::var("MYWORLD_CHAT_MODEL")?,
                        env::var("MYWORLD_CHAT_KEY").ok(),
                    )?,
                    _ => return Err(USAGE.into()),
                };
                Ok((policy, provider))
            })
            .await?;
            println!(
                "{}",
                json!({"event":if result.restored {"restored"} else {"created"},
                "world":id,"tick":result.engine.world().tick(),"attempts":result.attempts})
            );
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn main() -> Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(run())
}
