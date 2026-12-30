use super::{
    Limits, Result,
    history::{BLOCK, Frame},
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
pub const CREATE_HISTORY: &str = include_str!("../sql/004_history.sql");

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
    pub(crate) fn apply_limits(&mut self, limits: Limits) -> Result<()> {
        limits.validate()?;
        let world = self.room.engine.world();
        if world.cells().len() > limits.max_cells {
            return Err("world exceeds max_cells".into());
        }
        if world.entities().count() > limits.max_entities {
            return Err("world exceeds max_entities".into());
        }
        self.room.limits = limits;
        Ok(())
    }

    pub(crate) async fn advance(&mut self) -> Result<()> {
        let advanced = self.room.step()?;
        // On pause update runtime metadata at the current tick. Never create
        // a duplicate ECS snapshot or seal a new history segment for it.
        self.commit(advanced).await
    }

    /// The normal tick, enrollment and generation event form one durable commit.
    pub(crate) async fn handoff(&mut self, generation: u32) -> Result<bool> {
        self.room.check_handoff(generation)?;
        let advanced = self.room.step()?;
        if advanced {
            self.room.replace_residents(generation)?;
        }
        self.commit(advanced).await?;
        Ok(advanced)
    }

    pub async fn play(root: &Path, id: &str, count: usize) -> Result<Self> {
        let profile = crate::isles::profile(count)?;
        let mut store = Store::directory(root, id)?;
        // Use the regular screening and archival path. Never draw a new layout on recovery.
        let engine = start(&mut store, crate::isles::sample).await?.engine;
        Self::attach(store, Some(root), profile, engine).await
    }
    pub async fn workshop(root: &Path, id: &str, count: usize) -> Result<Self> {
        let profile = crate::workshop::profile(count)?;
        let mut store = Store::directory(root, id)?;
        let engine = start(&mut store, crate::workshop::sample).await?.engine;
        Self::attach(store, Some(root), profile, engine).await
    }
    pub async fn relay(root: &Path, id: &str, count: usize) -> Result<Self> {
        let profile = crate::relay::profile(count)?;
        let mut store = Store::directory(root, id)?;
        let engine = start(&mut store, crate::relay::sample).await?.engine;
        Self::attach(store, Some(root), profile, engine).await
    }
    pub async fn lineage(root: &Path, id: &str, count: usize) -> Result<Self> {
        let profile = crate::lineage::profile(count)?;
        let mut store = Store::directory(root, id)?;
        let engine = start(&mut store, crate::lineage::sample).await?.engine;
        Self::attach(store, Some(root), profile, engine).await
    }
    pub async fn growth(root: &Path, id: &str, count: usize) -> Result<Self> {
        let profile = crate::growth::profile(count)?;
        let mut store = Store::directory(root, id)?;
        let engine = start(&mut store, crate::growth::sample).await?.engine;
        Self::attach(store, Some(root), profile, engine).await
    }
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
        Self::attach(store, root, profile, engine).await
    }

    async fn attach(
        mut store: Store,
        root: Option<&Path>,
        profile: Profile,
        engine: RuleEngine,
    ) -> Result<Self> {
        let id = store.id().to_owned();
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
            sqlx::query("SELECT first_tick FROM myworld_history LIMIT 0")
                .execute(&mut *conn)
                .await?;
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
        let archive = self.room.state.history.seal();
        let state = &self.room.state;
        if let Some(path) = &self.path {
            let parent = path.parent().unwrap();
            if let Some(frames) = archive {
                // Only the committed runtime checkpoint decides which blocks can be read.
                // A crash before switching it leaves an unused, safely replaceable block.
                let dir = path.with_extension("history");
                std::fs::create_dir_all(&dir)?;
                let mut temp = NamedTempFile::new_in(&dir)?;
                temp.write_all(&serde_json::to_vec(&frames)?)?;
                temp.as_file().sync_all()?;
                temp.persist(dir.join(format!("{}.json", frames[0].tick)))?;
                #[cfg(unix)]
                File::open(&dir)?.sync_all()?;
            }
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
        if let Some(frames) = archive {
            sqlx::query("INSERT INTO myworld_history(world_id,first_tick,frames) VALUES($1,$2,$3)")
                .bind(&id)
                .bind(frames[0].tick)
                .bind(Json(frames))
                .execute(&mut *tx)
                .await?;
        }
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

    async fn past(&mut self, first: i64) -> Result<Vec<Frame>> {
        let frames: Vec<Frame> = if let Some(path) = &self.path {
            let file = File::open(path.with_extension("history").join(format!("{first}.json")))?;
            serde_json::from_reader(BufReader::new(file))?
        } else {
            let id = self.store.id().to_owned();
            sqlx::query_scalar::<_, Json<Vec<Frame>>>(
                "SELECT frames FROM myworld_history WHERE world_id=$1 AND first_tick=$2",
            )
            .bind(id)
            .bind(first)
            .fetch_one(self.store.postgres_connection().unwrap())
            .await?
            .0
        };
        if frames.len() != BLOCK
            || frames.iter().enumerate().any(|(i, f)| {
                f.tick != first + i as i64
                    || f.cells.len() != self.room.engine.world().cells().len()
            })
        {
            return Err("damaged history block".into());
        }
        Ok(frames)
    }

    /// Only this projection is returned to a spectator. Reading never drives the simulation.
    pub(crate) async fn watch(&mut self, at: Option<i64>) -> Result<serde_json::Value> {
        let now = self.room.state.tick;
        let tick = at.unwrap_or(now);
        let first = self.room.state.history.first;
        if !(first..=now).contains(&tick) {
            return Err("unavailable tick".into());
        }
        let size = BLOCK as i64;
        let base = first + ((tick - first) / size) * size;
        let active = self.room.state.history.frames[0].tick;
        let previous = if base > first {
            self.past(base - size).await?
        } else {
            vec![]
        };
        let closed;
        let frames = if base == active {
            &self.room.state.history.frames
        } else {
            closed = self.past(base).await?;
            &closed
        };
        let (width, height) = self.room.engine.world().dimensions();
        let recent = previous
            .iter()
            .chain(frames)
            .filter(|f| f.tick <= tick && f.tick > tick - size)
            .collect::<Vec<_>>();
        Ok(
            serde_json::json!({"world":self.store_id(),"first":first,"now":now,"tick":tick,"pause":self.room.state.pause,
            "waiting_for_start":self.room.waiting(),
            "generation":self.room.state.generation,"active_actors":self.room.actors().collect::<Vec<_>>(),
            "revision":self.room.state.revision,"width":width,"height":height,
            "tick_ms":self.room.state.profile.tick_ms,"frames":recent}),
        )
    }
}
