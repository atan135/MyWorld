//! Versioned rule documents, bound to one world's immutable table layout.
mod compile;
mod operators;
mod run;
mod scenario;

use super::{Column, EntityId, Field, Kind, Position, Record, Schema, Value, World};
use compile::Program;
pub use operators::{Context, Evaluate, Operators};
pub use run::{BudgetKind, StepBudget, StepReport};
use std::collections::BTreeMap;

const BOOK: &str = "myworld.program";
const RULES: &str = "myworld.rule";
const ENABLED: usize = 1;

#[derive(Debug, thiserror::Error)]
pub enum RuleError {
    #[error("rule document: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{path}: {reason}")]
    Invalid { path: String, reason: String },
    #[error("invalid rule storage: {0}")]
    Storage(&'static str),
    #[error("tick {tick}: {kind} budget exceeded")]
    Budget { tick: i64, kind: BudgetKind },
    #[error("tick {tick}, rule {rule}, position {position:?}: {reason}")]
    Execution {
        tick: i64,
        rule: String,
        position: Position,
        reason: &'static str,
    },
    #[error("tick {0}: integer increment overflow")]
    Overflow(i64),
    #[error(transparent)]
    World(#[from] crate::Error),
}

fn schema(name: &str, fields: &[(&str, Kind)]) -> Schema {
    Schema {
        name: name.into(),
        version: 1,
        fields: fields
            .iter()
            .map(|(name, kind)| Field {
                name: (*name).into(),
                kind: *kind,
            })
            .collect(),
    }
}

fn book_schema() -> Schema {
    schema(BOOK, &[("source", Kind::Text)])
}

fn rule_schema() -> Schema {
    schema(RULES, &[("id", Kind::Text), ("enabled", Kind::Bool)])
}

/// Owns the world so a program cannot execute against unrelated numeric bindings.
/// Do not expose the internal ECS snapshot to user AI clients.
#[derive(Debug)]
pub struct RuleEngine {
    world: World,
    program: Program,
    control_table: usize,
    // Compiled rule index -> current ECS row. Physical slots are not persisted.
    controls: Vec<usize>,
}

impl RuleEngine {
    /// Attach the source and one control entity per rule. The engine never exposes a partial load.
    pub fn install(mut world: World, source: &str, ops: &Operators) -> Result<Self, RuleError> {
        let program = Program::compile(&world, source, ops)?;
        world.register(book_schema())?;
        world.register(rule_schema())?;
        let book = world.spawn()?;
        world.write(
            book,
            BOOK,
            1,
            Record::from([("source".into(), Value::Text(source.into()))]),
        )?;
        for rule in &program.rules {
            let id = world.spawn()?;
            world.write(
                id,
                RULES,
                1,
                Record::from([
                    ("id".into(), Value::Text(rule.id.clone())),
                    ("enabled".into(), Value::Bool(rule.initial)),
                ]),
            )?;
        }
        let control_table = world.tables.get_index_of(RULES).unwrap();
        let controls = (0..program.rules.len()).collect();
        Ok(Self {
            world,
            program,
            control_table,
            controls,
        })
    }

    /// The stored source is recompiled against the restored schemas. Retain live enable flags.
    pub fn resume(world: World, ops: &Operators) -> Result<Self, RuleError> {
        let book = world
            .table(BOOK)
            .filter(|t| t.schema() == &book_schema() && t.entities().len() == 1)
            .ok_or(RuleError::Storage("expected one program"))?;
        let Column::Text(source) = &book.columns[0] else {
            unreachable!()
        };
        let program = Program::compile(&world, &source[0], ops)?;
        let control_table = world
            .tables
            .get_index_of(RULES)
            .ok_or(RuleError::Storage("missing controls"))?;
        let table = &world.tables[control_table];
        if table.schema() != &rule_schema() || table.entities().len() != program.rules.len() {
            return Err(RuleError::Storage("control schema or count"));
        }
        let Column::Text(ids) = &table.columns[0] else {
            unreachable!()
        };
        let rows: BTreeMap<_, _> = ids.iter().enumerate().map(|(i, id)| (id, i)).collect();
        let controls = program
            .rules
            .iter()
            .map(|r| {
                rows.get(&r.id)
                    .copied()
                    .ok_or(RuleError::Storage("missing or duplicate rule id"))
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            world,
            program,
            control_table,
            controls,
        })
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    /// Exact installed JSON for trusted server-side checkpoint comparison.
    pub fn program_source(&self) -> &str {
        let Column::Text(source) = &self.world.tables[BOOK].columns[0] else {
            unreachable!("program schema validated on install or resume")
        };
        &source[0]
    }

    pub fn into_world(self) -> World {
        self.world
    }

    /// For the trusted host's already validated, pre-step actions.
    pub fn set_cell(&mut self, position: Position, value: u8) -> Result<(), RuleError> {
        Ok(self.world.set_cell(position, value)?)
    }

    /// Apply a validated host movement before the natural evolution phase.
    pub fn set_position(&mut self, id: EntityId, position: Position) -> Result<(), RuleError> {
        Ok(self.world.set_position(id, position)?)
    }

    fn enabled(&self, rule: usize) -> bool {
        let Column::Bool(flags) = &self.world.tables[self.control_table].columns[ENABLED] else {
            unreachable!()
        };
        flags[self.controls[rule]]
    }

    pub fn rules(&self) -> impl Iterator<Item = (&str, EntityId, bool)> {
        let ids = self.world.tables[self.control_table].entities();
        self.program
            .rules
            .iter()
            .enumerate()
            .map(move |(i, r)| (r.id.as_str(), ids[self.controls[i]], self.enabled(i)))
    }
}
