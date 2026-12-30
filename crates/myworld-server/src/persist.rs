use super::{
    Result,
    room::{Profile, Room, State},
};
use myworld_core::{
    Snapshot, World,
    rules::{Operators, RuleEngine},
};
use myworld_genesis::{Provider, Store, start};
use serde::{Deserialize, Serialize};
use sqlx::{Connection, PgConnection, types::Json};
use std::{
    fs::File,
    io::{BufReader, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

#[cfg(test)]
mod tests;

pub const CREATE_RUNTIME: &str = include_str!("../sql/003_runtime.sql");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Local {
    state: State,
    snapshot: Snapshot,
}

pub struct Runtime {
    pub(crate) room: Room,
    store: Store,
    path: Option<PathBuf>,
}

impl Runtime {
    pub fn store_id(&self) -> &str {
        self.store.id()
    }
    pub async fn directory(root: &Path, id: &str, profile: Profile) -> Result<Self> {
        Self::open(Store::directory(root, id)?, Some(root), profile, false).await
    }

    pub async fn demo(root: &Path) -> Result<Self> {
        let profile = serde_json::from_str(include_str!("../examples/profile.json"))?;
        Self::open(Store::directory(root, "demo")?, Some(root), profile, true).await
    }

    pub async fn postgres(conn: PgConnection, id: &str, profile: Profile) -> Result<Self> {
        Self::open(Store::postgres(conn, id).await?, None, profile, false).await
    }

    async fn open(
        mut store: Store,
        root: Option<&Path>,
        profile: Profile,
        demo: bool,
    ) -> Result<Self> {
        let id = store.id().to_owned();
        let engine = start(&mut store, || {
            if !demo {
                return Err("initialize this world with myworld-genesis first".into());
            }
            let policy = serde_json::from_str(include_str!("../examples/policy.json"))?;
            let source = include_str!("../examples/scenario.json");
            Ok((policy, Provider::replay(vec![source.to_owned()])))
        })
        .await?
        .engine;
        let path = root.map(|r| r.join(format!("runtime-{id}.json")));
        let (engine, saved) = if let Some(path) = &path {
            match File::open(path) {
                Ok(file) => {
                    let saved: Local = serde_json::from_reader(BufReader::new(file))?;
                    let restored =
                        RuleEngine::resume(World::restore(saved.snapshot)?, &Operators::default())?;
                    if engine.program_source() != restored.program_source()
                        || engine.world().dimensions() != restored.world().dimensions()
                    {
                        return Err("runtime does not match genesis".into());
                    }
                    (restored, Some(saved.state))
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    if path.with_extension("started").try_exists()? {
                        return Err("missing runtime checkpoint".into());
                    }
                    (engine, None)
                }
                Err(e) => return Err(e.into()),
            }
        } else {
            let conn = store.postgres_connection().unwrap();
            let saved: Option<(i64, i64, Json<State>)> =
                sqlx::query_as("SELECT tick,revision,state FROM myworld_runtime WHERE world_id=$1")
                    .bind(&id)
                    .fetch_optional(conn)
                    .await?;
            if let Some((tick, revision, Json(state))) = saved {
                if tick != state.tick || revision != state.revision {
                    return Err("inconsistent runtime metadata".into());
                }
                // The immutable tick-zero checkpoint precedes resident enrollment.
                let engine = if tick == 0 && engine.world().tick() == 0 {
                    Room::fresh(&id, engine, profile.clone())?.engine
                } else {
                    engine
                };
                (engine, Some(state))
            } else {
                (engine, None)
            }
        };
        let fresh = saved.is_none();
        let room = if let Some(state) = saved {
            Room::restore(&id, engine, &profile, state)?
        } else {
            Room::fresh(&id, engine, profile)?
        };
        let mut runtime = Self { room, store, path };
        if fresh {
            runtime.persist(false, true).await?;
        }
        Ok(runtime)
    }

    pub(crate) async fn commit(&mut self, step: bool) -> Result<()> {
        self.room.state.revision = self
            .room
            .state
            .revision
            .checked_add(1)
            .ok_or("revision overflow")?;
        self.persist(step, false).await
    }

    async fn persist(&mut self, step: bool, first: bool) -> Result<()> {
        let state = &self.room.state;
        if let Some(path) = &self.path {
            let parent = path.parent().unwrap();
            let mut temp = NamedTempFile::new_in(parent)?;
            #[derive(Serialize)]
            struct Checkpoint<'a> {
                state: &'a State,
                snapshot: Snapshot,
            }
            let body = serde_json::to_vec(&Checkpoint {
                state,
                snapshot: self.room.engine.world().snapshot(),
            })?;
            temp.write_all(&body)?;
            temp.as_file().sync_all()?;
            if first {
                temp.persist_noclobber(path)?;
            } else {
                temp.persist(path)?;
            }
            if first {
                File::create_new(path.with_extension("started"))?.sync_all()?;
            }
            #[cfg(unix)]
            File::open(parent)?.sync_all()?;
            return Ok(());
        }
        let id = self.store.id().to_owned();
        let conn = self.store.postgres_connection().unwrap();
        let mut tx = conn.begin().await?;
        if step {
            myworld_postgres::save(&mut tx, &id, self.room.engine.world()).await?;
        }
        let sql = if first {
            "INSERT INTO myworld_runtime(world_id,tick,revision,state) VALUES($1,$2,$3,$4)"
        } else {
            "UPDATE myworld_runtime SET tick=$2,revision=$3,state=$4
             WHERE world_id=$1 AND revision=($3::bigint - 1)"
        };
        let updated = sqlx::query(sql)
            .bind(&id)
            .bind(state.tick)
            .bind(state.revision)
            .bind(Json(state))
            .execute(&mut *tx)
            .await?;
        if updated.rows_affected() != 1 {
            return Err("concurrent runtime update".into());
        }
        tx.commit().await?;
        Ok(())
    }
}
