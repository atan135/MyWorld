//! Hybrid ECS state for a single world.
#![forbid(unsafe_code)]

mod components;
pub mod rules;
mod snapshot;

use components::Rows;
pub use components::{Column, Field, Kind, Record, Schema, Table, Value};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
pub use snapshot::{ComponentSnapshot, EntitySnapshot, Snapshot};
use std::collections::BTreeSet;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("grid dimensions must be positive and match the cell buffer")]
    GridSize,
    #[error("position {0:?} outside the grid")]
    OutOfBounds(Position),
    #[error("entity {0:?} does not exist")]
    UnknownEntity(EntityId),
    #[error("component {0:?} does not exist")]
    UnknownComponent(String),
    #[error("component {0:?} already registered")]
    DuplicateComponent(String),
    #[error("invalid schema name or version for {0:?}")]
    InvalidSchema(String),
    #[error("invalid field {0}.{1}")]
    InvalidField(String, String),
    #[error("component {name} requires version {expected}, got {got}")]
    WrongVersion {
        name: String,
        expected: u32,
        got: u32,
    },
    #[error("invalid snapshot: {0}")]
    InvalidSnapshot(&'static str),
    #[error("counter exhausted")]
    Overflow,
}

pub type Result<T> = std::result::Result<T, Error>;

/// Scoped to one world. Never recycled after deletion.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EntityId(i64);

impl EntityId {
    pub fn get(self) -> i64 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Position {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug)]
pub struct World {
    tick: i64,
    width: i32,
    height: i32,
    cells: Vec<u8>,
    next_id: i64,
    alive: BTreeSet<EntityId>,
    located: Rows,
    positions: Vec<Position>,
    // Tables are append-only. Compiled rules can bind a stable numeric slot.
    tables: IndexMap<String, Table>,
}

impl World {
    /// Row-major grid. State codes have no built-in meaning.
    pub fn new(width: i32, height: i32, cells: Vec<u8>) -> Result<Self> {
        if width <= 0
            || height <= 0
            || (width as usize).checked_mul(height as usize) != Some(cells.len())
        {
            return Err(Error::GridSize);
        }
        Ok(Self {
            tick: 0,
            width,
            height,
            cells,
            next_id: 1,
            alive: BTreeSet::new(),
            located: Rows::default(),
            positions: Vec::new(),
            tables: IndexMap::new(),
        })
    }

    pub fn tick(&self) -> i64 {
        self.tick
    }

    pub fn dimensions(&self) -> (i32, i32) {
        (self.width, self.height)
    }

    pub fn cells(&self) -> &[u8] {
        &self.cells
    }

    fn index(&self, pos: Position) -> Option<usize> {
        if pos.x < 0 || pos.x >= self.width || pos.y < 0 || pos.y >= self.height {
            return None;
        }
        Some(pos.y as usize * self.width as usize + pos.x as usize)
    }

    pub fn cell(&self, pos: Position) -> Option<u8> {
        self.index(pos).map(|index| self.cells[index])
    }

    pub fn set_cell(&mut self, pos: Position, value: u8) -> Result<()> {
        let index = self.index(pos).ok_or(Error::OutOfBounds(pos))?;
        self.cells[index] = value;
        Ok(())
    }

    /// One synchronous grid pass. Every computation reads the same pre-step world.
    pub fn advance_grid(&mut self, update: impl Fn(&World, Position, u8) -> u8) -> Result<()> {
        let tick = self.tick.checked_add(1).ok_or(Error::Overflow)?;
        let width = self.width as usize;
        let next = self
            .cells
            .iter()
            .enumerate()
            .map(|(i, &state)| {
                let pos = Position {
                    x: (i % width) as i32,
                    y: (i / width) as i32,
                };
                update(self, pos, state)
            })
            .collect();
        self.cells = next;
        self.tick = tick;
        Ok(())
    }

    pub fn spawn(&mut self) -> Result<EntityId> {
        let id = EntityId(self.next_id);
        self.next_id = self.next_id.checked_add(1).ok_or(Error::Overflow)?;
        self.alive.insert(id);
        Ok(id)
    }

    pub fn entities(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.alive.iter().copied()
    }

    fn require(&self, id: EntityId) -> Result<()> {
        if self.alive.contains(&id) {
            Ok(())
        } else {
            Err(Error::UnknownEntity(id))
        }
    }

    pub fn despawn(&mut self, id: EntityId) -> Result<()> {
        self.require(id)?;
        self.remove_position(id)?;
        for table in self.tables.values_mut() {
            table.remove(id);
        }
        self.alive.remove(&id);
        Ok(())
    }

    pub fn set_position(&mut self, id: EntityId, pos: Position) -> Result<()> {
        self.require(id)?;
        self.index(pos).ok_or(Error::OutOfBounds(pos))?;
        let slot = self.located.slot_or_append(id);
        if slot == self.positions.len() {
            self.positions.push(pos);
        } else {
            self.positions[slot] = pos;
        }
        Ok(())
    }

    pub fn remove_position(&mut self, id: EntityId) -> Result<Option<Position>> {
        self.require(id)?;
        Ok(self
            .located
            .remove(id)
            .map(|slot| self.positions.swap_remove(slot)))
    }

    pub fn position(&self, id: EntityId) -> Option<Position> {
        self.located.slots.get(&id).map(|&i| self.positions[i])
    }

    pub fn positions(&self) -> impl Iterator<Item = (EntityId, Position)> + '_ {
        self.located
            .ids
            .iter()
            .copied()
            .zip(self.positions.iter().copied())
    }

    pub fn register(&mut self, schema: Schema) -> Result<()> {
        if self.tables.contains_key(&schema.name) {
            return Err(Error::DuplicateComponent(schema.name));
        }
        self.tables.insert(schema.name.clone(), Table::new(schema)?);
        Ok(())
    }

    pub fn table(&self, name: &str) -> Option<&Table> {
        self.tables.get(name)
    }

    fn table_mut(&mut self, name: &str) -> Result<&mut Table> {
        self.tables
            .get_mut(name)
            .ok_or_else(|| Error::UnknownComponent(name.to_owned()))
    }

    /// Attach or replace one complete component. Partial records are rejected.
    pub fn write(&mut self, id: EntityId, name: &str, version: u32, values: Record) -> Result<()> {
        self.require(id)?;
        self.table_mut(name)?.write(id, version, values)
    }

    pub fn detach(&mut self, id: EntityId, name: &str) -> Result<bool> {
        self.require(id)?;
        Ok(self.table_mut(name)?.remove(id))
    }
}
