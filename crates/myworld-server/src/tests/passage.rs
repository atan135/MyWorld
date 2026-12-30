//! Isolated rules experiment. No resident components are added to live presets.
use super::{Action, Operators, Result, Room, RuleEngine, Value, action, inbox, operate, view};
use crate::isles;
use myworld_core::{Record, Value::Int};
use serde_json::json;

fn experiment(connected: bool) -> Result<Room> {
    let profile = isles::profile_for(2, 500, &[("walker", 0, 0), ("reader", 12, 1)])?;
    let mut cells = vec![0; 26];
    cells[13..].fill(4);
    if !connected {
        cells[13 + 6] = 0;
    }
    let mut rules = isles::wave_rules("count8");
    let target = json!({"scope":"entities","component":"previous","version":1});
    rules.push(json!({
        "id":"enter","target":target,
        "when":[
            {"op":"eq","args":[{"op":"cell"},4]},
            {"op":"not","args":[{"op":"and","args":[
                {"op":"eq","args":[{"op":"x"},{"field":"last_x"}]},
                {"op":"eq","args":[{"op":"y"},{"field":"last_y"}]}
            ]}]}
        ],
        "effects":[{"op":"set_cell","value":9}]
    }));
    // Remember every move, even when the destination cannot emit a pulse.
    rules.push(json!({
        "id":"remember","target":target,"when":[],
        "effects":[
            {"op":"set_field","field":"last_x","value":{"op":"x"}},
            {"op":"set_field","field":"last_y","value":{"op":"y"}}
        ]
    }));
    let scenario = json!({
        "width":13,"height":2,"cells":cells,
        "schemas":[{"name":"previous","version":1,"fields":[
            {"name":"last_x","kind":"int"},{"name":"last_y","kind":"int"}
        ]}],
        "program":{"version":1,"rules":rules}
    });
    let ops = Operators::default();
    let engine = RuleEngine::from_json(&scenario.to_string(), &ops)?;
    let mut room = Room::fresh("passage", engine, profile)?;
    // Only this fixture attaches a component to the two newly spawned residents.
    let mut world = room.engine.into_world();
    for (id, pos) in world.positions().collect::<Vec<_>>() {
        let previous = Record::from([
            ("last_x".into(), Int(pos.x.into())),
            ("last_y".into(), Int(pos.y.into())),
        ]);
        world.write(id, "previous", 1, previous)?;
    }
    room.engine = RuleEngine::resume(world, &ops)?;
    Ok(room)
}

fn observations(connected: bool, commands: Vec<super::Command>) -> Result<Vec<Value>> {
    let mut room = experiment(connected)?;
    for command in commands {
        room.handle("walker", command)?;
    }
    let mut frames = Vec::new();
    for _ in 0..32 {
        assert!(room.step()?);
        let frame = view(&mut room, "reader");
        assert_eq!(frame["nearby"], json!([]));
        assert!(!frame.to_string().contains("walker"));
        frames.push(frame);
    }
    assert_eq!(inbox(&mut room, "reader")["messages"], json!([]));
    Ok(frames)
}

fn pulses(frames: &[Value]) -> Vec<i64> {
    frames
        .iter()
        .filter_map(|frame| {
            let end = frame["cells"]
                .as_array()
                .unwrap()
                .iter()
                .find(|cell| cell["x"] == 12 && cell["y"] == 1)
                .unwrap();
            (end["state"] == 9).then(|| frame["tick"].as_i64().unwrap())
        })
        .collect()
}

#[test]
fn passive_passage_requires_a_path_but_does_not_prove_origin() -> Result<()> {
    let enter = || action(1, 1, Action::Move { dx: 0, dy: 1 });
    let quiet = observations(true, vec![])?;
    assert!(pulses(&quiet).is_empty());
    assert_eq!(observations(false, vec![])?, quiet);
    assert_eq!(observations(false, vec![enter()])?, quiet);

    let passage = observations(true, vec![enter()])?;
    assert_eq!(pulses(&passage), [13]);
    // A direct operation precedes evolution, whereas entry is a rule in that phase.
    assert_eq!(observations(true, vec![operate(1, 2, 0)])?, passage);

    let leave = action(2, 16, Action::Move { dx: 0, dy: -1 });
    let return_to_wire = action(3, 17, Action::Move { dx: 0, dy: 1 });
    let twice = observations(true, vec![enter(), leave, return_to_wire])?;
    assert_eq!(pulses(&twice), [13, 29]);
    Ok(())
}
