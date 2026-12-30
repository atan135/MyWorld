use super::{Operators, RuleEngine, RuleError};
use crate::{Position, Record, Schema, World};
use serde::Deserialize;
use serde_json::value::RawValue;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scenario<'a> {
    width: i32,
    height: i32,
    cells: Vec<u8>,
    #[serde(default)]
    schemas: Vec<Schema>,
    #[serde(default)]
    entities: Vec<Entity>,
    #[serde(borrow)]
    program: &'a RawValue,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entity {
    position: Option<Position>,
    components: Vec<Attachment>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Attachment {
    name: String,
    version: u32,
    values: Record,
}

impl RuleEngine {
    /// Load an entire public sample or a private world definition without publishing partial state.
    pub fn from_json(input: &str, ops: &Operators) -> Result<Self, RuleError> {
        let scenario: Scenario<'_> = serde_json::from_str(input)?;
        let mut world = World::new(scenario.width, scenario.height, scenario.cells)?;
        for schema in scenario.schemas {
            world.register(schema)?;
        }
        for entity in scenario.entities {
            let id = world.spawn()?;
            if let Some(p) = entity.position {
                world.set_position(id, p)?;
            }
            for item in entity.components {
                if world
                    .table(&item.name)
                    .is_some_and(|t| t.rows.slots.contains_key(&id))
                {
                    return Err(RuleError::Invalid {
                        path: format!("entity[{}]", id.get()),
                        reason: format!("duplicate component {:?}", item.name),
                    });
                }
                world.write(id, &item.name, item.version, item.values)?;
            }
        }
        Self::install(world, scenario.program.get(), ops)
    }
}
