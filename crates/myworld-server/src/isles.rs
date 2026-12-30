//! Public launch preset. The concrete grid and sampled laws are archived on first startup.
use crate::{Profile, Result};
use myworld_genesis::{Policy, Provider};
use rand::{Rng, seq::SliceRandom};
use serde_json::{Value, json};

const WIDTH: i32 = 31;
const HEIGHT: i32 = 19;

pub fn profile(count: usize) -> Result<Profile> {
    let slots = [
        ("atlas", 10, 7),
        ("nova", 20, 7),
        ("echo", 20, 11),
        ("lyra", 10, 11),
        ("io", 6, 4),
        ("mira", 24, 14),
        ("vega", 24, 4),
        ("sol", 6, 14),
    ];
    profile_for(count, 3000, &slots)
}

pub(crate) fn profile_for(
    count: usize,
    tick_ms: u64,
    slots: &[(&str, i32, i32)],
) -> Result<Profile> {
    if !(1..=slots.len()).contains(&count) {
        return Err("choose 1 to 8 explorers".into());
    }
    let mut residents = serde_json::Map::new();
    for (name, x, y) in &slots[..count] {
        residents.insert(name.to_string(), json!({"x":x,"y":y}));
    }
    Ok(serde_json::from_value(json!({
        "tick_ms":tick_ms,"view":3,"hearing":10,"reach":1,"observe_gap":1,
        "action_gap":1,"speech_gap":2,"horizon":240,"residents":residents,
        "operations":[
            {"code":17,"transitions":[[0,4],[4,0],[7,4]]},
            {"code":42,"transitions":[[4,9],[2,9]]},
            {"code":63,"transitions":[[4,7],[9,7],[2,7],[7,0]]},
            {"code":81,"transitions":[[7,13],[13,4]]}
        ]
    }))?)
}

pub(crate) fn matches(state: u8) -> Value {
    json!({"op":"eq","args":[{"op":"cell"},state]})
}
pub(crate) fn rule(
    id: &str,
    every: i32,
    conditions: Vec<Value>,
    value: u8,
    priority: i32,
) -> Value {
    json!({"id":id,"every":every,"priority":priority,"target":{"scope":"cells"},"when":conditions,
        "effects":[{"op":"set_cell","value":value}]})
}

pub(crate) fn wave_rules(count: &str) -> Vec<Value> {
    vec![
        rule(
            "cascade",
            1,
            vec![
                matches(4),
                json!({"op":"eq","args":[{"op":count,"args":[9]},1]}),
            ],
            9,
            1,
        ),
        rule("cool", 1, vec![matches(9)], 2, 0),
        rule("rest", 1, vec![matches(2)], 4, 0),
    ]
}

/// The model adapter is optional. This preset can run locally without a model key.
pub fn sample() -> Result<(Policy, Provider)> {
    let mut rng = rand::thread_rng();
    let mut cells = Vec::new();
    let sources = [(5, 5), (23, 4), (25, 13), (7, 14), (15, 9)];
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let dx = (x - 15).abs();
            let dy = (y - 9).abs();
            let island = sources.iter().any(|(cx, cy)| {
                let (u, v) = (x - cx, y - cy);
                3 * u * u + 5 * v * v < rng.gen_range(49..110)
            });
            let path = (dx < 11 && dy == 2) || (dy <= 4 && dx == 5);
            let cell = if sources.contains(&(x, y)) {
                13
            } else if path {
                4
            } else if island && dx < 15 && dy < 9 {
                *[4, 4, 4, 4, 4, 4, 7, 7, 0].choose(&mut rng).unwrap()
            } else {
                0
            };
            cells.push(cell);
        }
    }
    let count = *["count4", "count8"].choose(&mut rng).unwrap();
    let mut rules = wave_rules(count);
    // Two rhythms keep distant regions active even when nobody is connected.
    for (i, (low, period)) in [(true, rng.gen_range(6..10)), (false, rng.gen_range(10..14))]
        .into_iter()
        .enumerate()
    {
        rules.push(rule(
            &format!("source-{i}"),
            period,
            vec![
                matches(4),
                json!({"op":"lt","args":[0,{"op":"count4","args":[13]}]}),
                json!({"op":"eq","args":[{"op":"lt","args":[{"op":"x"},15]},low]}),
            ],
            9,
            2,
        ));
    }
    let scenario = json!({"width":WIDTH,"height":HEIGHT,"cells":cells,"program":{"version":1,
        "conflict":"priority","rules":rules}});
    let policy = serde_json::from_value(
        json!({"brief":"Islands v1, a public exploration preset with sampled local rhythms.",
        "max_attempts":1,"max_cells":WIDTH*HEIGHT,"max_rules":5,"trial_steps":32}),
    )?;
    Ok((policy, Provider::replay(vec![scenario.to_string()])))
}
