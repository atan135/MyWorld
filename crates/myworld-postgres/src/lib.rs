//! PostgreSQL checkpoint storage for the hybrid ECS.
#![forbid(unsafe_code)]

use myworld_core::{ComponentSnapshot, EntitySnapshot, Snapshot, World};
use sqlx::{PgConnection, Row, types::Json};

pub const CREATE_TABLE: &str = include_str!("../sql/001_ecs_snapshots.sql");

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    InvalidState(#[from] myworld_core::Error),
}

/// Insert one immutable checkpoint. The caller owns the connection or transaction.
pub async fn save(conn: &mut PgConnection, world_id: &str, world: &World) -> Result<(), Error> {
    let state = world.snapshot();
    sqlx::query(
        "INSERT INTO myworld_ecs_snapshots
         (world_id, tick, format_version, next_entity_id, width, height, cells, entities, components)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)"
    )
    .bind(world_id)
    .bind(state.tick)
    .bind(state.format)
    .bind(state.next_id)
    .bind(state.width)
    .bind(state.height)
    .bind(state.cells)
    .bind(Json(state.entities))
    .bind(Json(state.components))
    .execute(conn).await?;
    Ok(())
}

/// Return the newest checkpoint at or before the requested tick. No implicit replay.
pub async fn load(
    conn: &mut PgConnection,
    world_id: &str,
    through: i64,
) -> Result<Option<World>, Error> {
    let row = sqlx::query(
        "SELECT tick, format_version, next_entity_id, width, height, cells, entities, components
         FROM myworld_ecs_snapshots
         WHERE world_id = $1 AND tick <= $2
         ORDER BY tick DESC LIMIT 1",
    )
    .bind(world_id)
    .bind(through)
    .fetch_optional(conn)
    .await?;
    let Some(row) = row else { return Ok(None) };
    let snapshot = Snapshot {
        format: row.try_get("format_version")?,
        tick: row.try_get("tick")?,
        next_id: row.try_get("next_entity_id")?,
        width: row.try_get("width")?,
        height: row.try_get("height")?,
        cells: row.try_get("cells")?,
        entities: row.try_get::<Json<Vec<EntitySnapshot>>, _>("entities")?.0,
        components: row
            .try_get::<Json<Vec<ComponentSnapshot>>, _>("components")?
            .0,
    };
    Ok(Some(World::restore(snapshot)?))
}
