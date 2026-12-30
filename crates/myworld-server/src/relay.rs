//! Public interaction experiment. Only the rule program knows what the cells do.
use crate::{Profile, Result, isles};
use myworld_genesis::{Policy, Provider};
use rand::Rng;
use serde_json::{Value, json};

const WIDTH: usize = 41;
const HEIGHT: usize = 27;
const SLOTS: &[(&str, i32, i32)] = &[
    ("aster", 16, 10),
    ("birch", 24, 10),
    ("coral", 24, 16),
    ("dune", 16, 16),
    ("elm", 8, 7),
    ("flint", 32, 7),
    ("grove", 32, 19),
    ("haze", 8, 19),
];

pub fn profile(count: usize) -> Result<Profile> {
    profile_for(count, SLOTS)
}

pub(crate) fn profile_for(count: usize, slots: &[(&str, i32, i32)]) -> Result<Profile> {
    let mut p = isles::profile_for(count, 500, slots)?;
    p.spawn_position = Some("previous".into());
    p.blocked_states.insert(13);
    p.start_on_contact = true;
    // A neighbor can always change an obstruction, including during a countdown.
    let op = p
        .operations
        .iter_mut()
        .find(|op| op.code == 81)
        .ok_or("missing operation")?;
    op.transitions.push([0, 13]);
    op.transitions.extend((14..=20).map(|state| [state, 4]));
    Ok(p)
}

pub(crate) fn scenario(width: usize, height: usize, cells: Vec<u8>, duration: u8) -> Value {
    with_materials(
        width,
        height,
        cells,
        duration,
        isles::wave_rules("count8"),
        json!({"op":"count8","args":[9]}),
    )
}

pub(crate) fn with_materials(
    width: usize,
    height: usize,
    cells: Vec<u8>,
    duration: u8,
    mut rules: Vec<Value>,
    pulses: Value,
) -> Value {
    let residents = json!({"scope":"entities","component":"previous","version":1});
    let moved = json!({"op":"not","args":[{"op":"and","args":[
        {"op":"eq","args":[{"op":"x"},{"field":"last_x"}]},
        {"op":"eq","args":[{"op":"y"},{"field":"last_y"}]}
    ]}]});
    // Remember every move, even if simultaneous entries share a single pulse.
    rules.push(json!({
        "id":"remember","target":residents,"when":[moved],
        "effects":[
            {"op":"set_field","field":"last_x","value":{"op":"x"}},
            {"op":"set_field","field":"last_y","value":{"op":"y"}}
        ]
    }));
    rules.push(json!({
        "id":"enter","priority":2,"target":residents,
        "when":[moved,{"op":"eq","args":[{"op":"cell"},4]}],
        "effects":[{"op":"set_cell","value":9}]
    }));
    rules.push(json!({
        "id":"respond","target":{"scope":"cells"},
        "when":[{"op":"eq","args":[{"op":"cell"},13]},
            {"op":"lt","args":[0,pulses]}],
        "effects":[{"op":"set_cell","value":13 + duration}]
    }));
    rules.push(json!({
        "id":"return","target":{"scope":"cells"},
        "when":[{"op":"lt","args":[13,{"op":"cell"}]},{"op":"lt","args":[{"op":"cell"},21]}],
        "effects":[{"op":"set_cell","value":{"op":"sub","args":[{"op":"cell"},1]}}]
    }));
    json!({
        "width":width,"height":height,"cells":cells,
        "schemas":[{"name":"previous","version":1,"fields":[
            {"name":"last_x","kind":"int"},{"name":"last_y","kind":"int"}
        ]}],
        "program":{"version":1,"conflict":"priority","rules":rules}
    })
}

pub fn sample() -> Result<(Policy, Provider)> {
    let mut cells = vec![0; WIDTH * HEIGHT];
    // A few disconnected samples per site, with open space between sites.
    for &(_, x, y) in SLOTS {
        let i = y as usize * WIDTH + x as usize;
        cells[i - 2..i].fill(4);
        cells[i + 1] = 13;
        cells[i + 2 * WIDTH] = 7;
    }
    let duration = rand::thread_rng().gen_range(4..=7);
    let source = scenario(WIDTH, HEIGHT, cells, duration);
    let policy = serde_json::from_value(json!({
        "brief":"Relay v1. Local interactions in a quiet grid.",
        "max_attempts":1,"max_cells":WIDTH*HEIGHT,"max_rules":7,"trial_steps":16
    }))?;
    Ok((policy, Provider::replay(vec![source.to_string()])))
}
