//! Example system. Only this example knows what a threshold or state 9 means.
use myworld_core::{Column, Position, Record, Schema, World};
use serde::Deserialize;
use std::{env, error::Error, fs};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    schema: Schema,
    values: Record,
}

fn main() -> Result<(), Box<dyn Error>> {
    let input = match env::args_os().nth(1) {
        Some(path) => fs::read_to_string(path)?,
        None => include_str!("hybrid.json").to_owned(),
    };
    let Config { schema, values } = serde_json::from_str(&input)?;
    let name = schema.name.clone();
    let version = schema.version;
    let mut world = World::new(3, 1, vec![9, 4, 9])?;
    let entity = world.spawn()?;
    world.set_position(entity, Position { x: 1, y: 0 })?;
    world.register(schema)?;
    world.write(entity, &name, version, values)?;

    let table = world.table(&name).unwrap();
    let Some(Column::Int(thresholds)) = table.column("threshold") else {
        return Err("example requires an integer threshold".into());
    };
    let Some(Column::Bool(enabled)) = table.column("enabled") else {
        return Err("example requires a boolean enabled field".into());
    };
    let before = world.cells().to_vec();
    // Resolve the sparse component into the grid's coordinates once before the pass.
    let mut triggers = vec![None; before.len()];
    for (i, &id) in table.entities().iter().enumerate() {
        if enabled[i]
            && let Some(pos) = world.position(id)
        {
            triggers[pos.x as usize] = Some(thresholds[i]);
        }
    }
    world.advance_grid(|world, pos, state| {
        let neighbors = [pos.x - 1, pos.x + 1]
            .into_iter()
            .filter(|&x| world.cell(Position { x, y: pos.y }) == Some(9))
            .count() as i64;
        match state {
            9 => 2,
            2 => 4,
            4 if triggers[pos.x as usize] == Some(neighbors) => 9,
            _ => state,
        }
    })?;

    let snapshot = world.snapshot();
    let restored = World::restore(serde_json::from_slice(&serde_json::to_vec(&snapshot)?)?)?;
    assert_eq!(restored.snapshot(), snapshot);
    println!(
        "component={name}@{version} entity={} tick={} {before:?} -> {:?} snapshot=ok",
        entity.get(),
        restored.tick(),
        restored.cells()
    );
    Ok(())
}
