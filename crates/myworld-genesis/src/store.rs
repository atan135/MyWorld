use super::{Archive, Result, validate_id};
use myworld_core::rules::{Operators, RuleEngine};
use myworld_postgres::{load, save};
use sqlx::{Connection, PgConnection};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

#[cfg(test)]
mod tests;

pub const CREATE_GENESIS: &str = include_str!("../sql/002_genesis.sql");
const MAX_ARCHIVE: u64 = 16 * 1024 * 1024;

enum Backend {
    Disk { path: PathBuf, lock: File },
    Postgres(Box<PgConnection>),
}

/// Exclusive boot lock per world. The PostgreSQL connection is dedicated and never pooled.
pub struct Store {
    id: String,
    backend: Backend,
}

impl Store {
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Use the same dedicated, world-locked connection for runtime commits.
    pub fn postgres_connection(&mut self) -> Option<&mut PgConnection> {
        match &mut self.backend {
            Backend::Postgres(conn) => Some(conn),
            Backend::Disk { .. } => None,
        }
    }

    pub fn directory(root: &Path, id: &str) -> Result<Self> {
        validate_id(id)?;
        std::fs::create_dir_all(root)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join(format!("world-{id}.lock")))?;
        lock.try_lock()
            .map_err(|_| "world creation lock unavailable")?;
        Ok(Self {
            id: id.into(),
            backend: Backend::Disk {
                path: root.join(format!("world-{id}.json")),
                lock,
            },
        })
    }

    pub async fn postgres(mut conn: PgConnection, id: &str) -> Result<Self> {
        validate_id(id)?;
        let locked: bool = sqlx::query_scalar(
            "SELECT pg_try_advisory_lock(hashtextextended('myworld.genesis.' || $1::text, 0))",
        )
        .bind(id)
        .fetch_one(&mut conn)
        .await?;
        if !locked {
            return Err("world creation lock unavailable".into());
        }
        Ok(Self {
            id: id.into(),
            backend: Backend::Postgres(Box::new(conn)),
        })
    }

    pub async fn read(&mut self) -> Result<Option<Archive>> {
        let bytes = match &mut self.backend {
            Backend::Disk { path, lock } => {
                let file = match File::open(path) {
                    Ok(file) => file,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        if lock.metadata()?.len() > 0 {
                            return Err("previously initialized archive is missing".into());
                        }
                        return Ok(None);
                    }
                    Err(e) => return Err(e.into()),
                };
                let mut bytes = Vec::new();
                file.take(MAX_ARCHIVE + 1).read_to_end(&mut bytes)?;
                bytes
            }
            Backend::Postgres(conn) => {
                let record: Option<(Vec<u8>, bool)> = sqlx::query_as(
                    "SELECT archive, initial_tick IS NOT NULL FROM myworld_genesis WHERE world_id = $1"
                ).bind(&self.id).fetch_optional(&mut **conn).await?;
                let checkpoints: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM myworld_ecs_snapshots WHERE world_id = $1)",
                )
                .bind(&self.id)
                .fetch_one(&mut **conn)
                .await?;
                if record.as_ref().is_some_and(|(_, committed)| *committed) != checkpoints {
                    return Err("inconsistent archive and checkpoints; refusing to create".into());
                }
                let Some((bytes, committed)) = record else {
                    return Ok(None);
                };
                let archive = self.decode(&bytes)?;
                if archive.accepted() != committed {
                    return Err("inconsistent archive status".into());
                }
                return Ok(Some(archive));
            }
        };
        Ok(Some(self.decode(&bytes)?))
    }

    fn decode(&self, bytes: &[u8]) -> Result<Archive> {
        if bytes.len() as u64 > MAX_ARCHIVE {
            return Err("archive too large".into());
        }
        let a: Archive = serde_json::from_slice(bytes)?;
        a.verify(&self.id)?;
        Ok(a)
    }

    pub async fn verify(&mut self) -> Result<Archive> {
        let archive = self.read().await?.ok_or("missing genesis archive")?;
        if archive.accepted() {
            self.restore(&archive).await?;
        }
        Ok(archive)
    }

    pub(crate) async fn persist(&mut self, archive: &Archive, new: bool) -> Result<()> {
        let data = serde_json::to_vec(archive)?;
        if data.len() as u64 > MAX_ARCHIVE {
            return Err("archive too large".into());
        }
        match &mut self.backend {
            Backend::Disk { path, lock } => {
                let mut temp = NamedTempFile::new_in(path.parent().unwrap())?;
                temp.write_all(&data)?;
                temp.as_file().sync_all()?;
                if new {
                    temp.persist_noclobber(&*path)?;
                    // A missing archive should not silently turn a restart into a new world.
                    lock.write_all(b"initialized\n")?;
                    lock.sync_all()?;
                } else {
                    temp.persist(&*path)?;
                }
                #[cfg(unix)]
                File::open(path.parent().unwrap())?.sync_all()?;
            }
            Backend::Postgres(conn) => {
                let mut tx = conn.begin().await?;
                if new {
                    sqlx::query("INSERT INTO myworld_genesis(world_id, archive) VALUES ($1,$2)")
                        .bind(&self.id)
                        .bind(data)
                        .execute(&mut *tx)
                        .await?;
                } else {
                    let tick = if archive.accepted() {
                        let engine = archive.compile_accepted()?;
                        save(&mut tx, &self.id, engine.world()).await?;
                        Some(0_i64)
                    } else {
                        None
                    };
                    let updated = sqlx::query(
                        "UPDATE myworld_genesis SET archive=$2, initial_tick=$3
                         WHERE world_id=$1 AND initial_tick IS NULL",
                    )
                    .bind(&self.id)
                    .bind(data)
                    .bind(tick)
                    .execute(&mut *tx)
                    .await?;
                    if updated.rows_affected() != 1 {
                        return Err("genesis changed concurrently".into());
                    }
                }
                tx.commit().await?;
            }
        }
        Ok(())
    }

    pub(crate) async fn restore(&mut self, a: &Archive) -> Result<RuleEngine> {
        let initial = a.compile_accepted()?;
        let Backend::Postgres(conn) = &mut self.backend else {
            return Ok(initial);
        };
        let zero = load(conn, &self.id, 0)
            .await?
            .ok_or("missing initial checkpoint")?;
        if zero.snapshot() != initial.world().snapshot() {
            return Err("initial checkpoint differs from selected candidate".into());
        }
        let current = load(conn, &self.id, i64::MAX)
            .await?
            .ok_or("missing latest checkpoint")?;
        let engine = RuleEngine::resume(current, &Operators::default())?;
        // v1 only allows changing rule enable flags, never replacing the program.
        if engine.program_source() != initial.program_source() {
            return Err("checkpoint program differs from genesis".into());
        }
        Ok(engine)
    }
}
