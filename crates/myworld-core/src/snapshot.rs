//! Logical snapshots deliberately omit transient row indices and spare capacity.
use super::{EntityId, Error, Position, Record, Result, Schema, World};
use serde::{Deserialize, Serialize};

const FORMAT: i32 = 1;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntitySnapshot {
    pub id: EntityId,
    pub position: Option<Position>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentSnapshot {
    pub schema: Schema,
    pub rows: Vec<(EntityId, Record)>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub format: i32,
    pub tick: i64,
    pub next_id: i64,
    pub width: i32,
    pub height: i32,
    pub cells: Vec<u8>,
    pub entities: Vec<EntitySnapshot>,
    pub components: Vec<ComponentSnapshot>,
}

impl World {
    /// Stable ID order, independent of insertion order and swap-removal.
    pub fn snapshot(&self) -> Snapshot {
        let mut tables: Vec<_> = self.tables.values().collect();
        tables.sort_unstable_by_key(|table| &table.schema().name);
        Snapshot {
            format: FORMAT,
            tick: self.tick,
            next_id: self.next_id,
            width: self.width,
            height: self.height,
            cells: self.cells.clone(),
            entities: self
                .alive
                .iter()
                .map(|&id| EntitySnapshot {
                    id,
                    position: self.position(id),
                })
                .collect(),
            components: tables
                .into_iter()
                .map(|table| ComponentSnapshot {
                    schema: table.schema().clone(),
                    rows: table
                        .rows
                        .slots
                        .keys()
                        .map(|&id| (id, table.row(id).unwrap()))
                        .collect(),
                })
                .collect(),
        }
    }

    /// Rebuild every index in a fresh world. Nothing is published on validation failure.
    pub fn restore(snapshot: Snapshot) -> Result<Self> {
        if snapshot.format != FORMAT || snapshot.tick < 0 || snapshot.next_id <= 0 {
            return Err(Error::InvalidSnapshot("header"));
        }
        let mut world = Self::new(snapshot.width, snapshot.height, snapshot.cells)?;
        world.tick = snapshot.tick;
        world.next_id = snapshot.next_id;
        for entity in snapshot.entities {
            let id = entity.id;
            if id.0 <= 0 || id.0 >= world.next_id || !world.alive.insert(id) {
                return Err(Error::InvalidSnapshot("entity ID"));
            }
            if let Some(pos) = entity.position {
                world.set_position(id, pos)?;
            }
        }
        for component in snapshot.components {
            let name = component.schema.name.clone();
            let version = component.schema.version;
            world.register(component.schema)?;
            for (id, record) in component.rows {
                if world.tables[&name].rows.slots.contains_key(&id) {
                    return Err(Error::InvalidSnapshot("duplicate component row"));
                }
                world.write(id, &name, version, record)?;
            }
        }
        Ok(world)
    }
}
