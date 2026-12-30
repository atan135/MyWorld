//! A bounded, persistent landscape for successive groups of explorers.
use crate::{
    Operation, Profile, Result,
    isles::{matches, rule},
    relay,
};
use myworld_genesis::{Policy, Provider};
use rand::Rng;
use serde_json::{Value, json};

const WIDTH: usize = 81;
const HEIGHT: usize = 51;
const SLOTS: &[(&str, i32, i32)] = &[
    ("iris", 36, 22),
    ("jade", 44, 22),
    ("kite", 44, 28),
    ("lark", 36, 28),
    ("moss", 28, 18),
    ("nest", 52, 18),
    ("opal", 52, 32),
    ("pine", 28, 32),
];

pub fn profile(count: usize) -> Result<Profile> {
    profile_for(count, SLOTS)
}

pub(crate) fn profile_for(count: usize, slots: &[(&str, i32, i32)]) -> Result<Profile> {
    let mut p = relay::profile_for(count, slots)?;
    p.generations = true;
    p.blocked_states.insert(31);
    p.operations
        .iter_mut()
        .find(|o| o.code == 42)
        .ok_or("missing operation")?
        .transitions
        .extend([[23, 24], [25, 24]]);
    p.operations.extend([
        Operation {
            code: 55,
            priority: 0,
            transitions: vec![[0, 23], [23, 0], [24, 0], [25, 0]],
        },
        Operation {
            code: 96,
            priority: 0,
            transitions: vec![[0, 30], [30, 0], [31, 0]],
        },
    ]);
    Ok(p)
}

pub(crate) fn pulses(neighborhood: &str) -> Value {
    json!({"op":"add","args":[
        {"op":neighborhood,"args":[9]}, {"op":neighborhood,"args":[24]}
    ]})
}

pub(crate) fn material_rules() -> Vec<Value> {
    // Both pulse types interact. Only the original substrate responds to footsteps.
    let one = json!({"op":"eq","args":[pulses("count8"),1]});
    let adjacent = json!({"op":"eq","args":[pulses("count4"),1]});
    vec![
        rule("cascade", 1, vec![matches(4), one.clone()], 9, 1),
        rule("cool", 1, vec![matches(9)], 2, 0),
        rule("rest", 1, vec![matches(2)], 4, 0),
        rule("conduct", 1, vec![matches(23), one], 24, 1),
        rule("fade", 1, vec![matches(24)], 25, 0),
        rule("settle", 1, vec![matches(25)], 23, 0),
        rule("change", 1, vec![matches(30), adjacent.clone()], 31, 0),
        rule("revert", 1, vec![matches(31), adjacent], 30, 0),
    ]
}

pub fn sample() -> Result<(Policy, Provider)> {
    let mut cells = vec![0; WIDTH * HEIGHT];
    for &(_, x, y) in SLOTS {
        let i = y as usize * WIDTH + x as usize;
        cells[i - 1] = 4;
        cells[i + 1] = 13;
        cells[i - 2 * WIDTH] = 23;
        cells[i + 2 * WIDTH] = 30;
        cells[i - 3] = 7;
    }
    let rules = material_rules();
    let duration = rand::thread_rng().gen_range(4..=7);
    let source = relay::with_materials(WIDTH, HEIGHT, cells, duration, rules, pulses("count8"));
    let policy = serde_json::from_value(json!({
        "brief":"Lineage v1. A shared landscape with locally mutable materials.",
        "max_attempts":1,"max_cells":WIDTH*HEIGHT,"max_rules":12,"trial_steps":16
    }))?;
    Ok((policy, Provider::replay(vec![source.to_string()])))
}
