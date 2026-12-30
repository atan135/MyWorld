//! Local material transitions. The engine never identifies or ticks a machine.
use crate::{
    Operation, Profile, Result,
    isles::{matches, rule},
    lineage::{material_rules, profile_for, pulses},
    relay,
};
use myworld_genesis::{Policy, Provider};
use rand::Rng;
use serde_json::{Value, json};

const WIDTH: usize = 85;
const HEIGHT: usize = 55;
const SLOTS: &[(&str, i32, i32)] = &[
    ("ash", 38, 24),
    ("beech", 46, 24),
    ("cedar", 46, 30),
    ("elm", 38, 30),
    ("fir", 30, 20),
    ("hazel", 54, 20),
    ("oak", 54, 34),
    ("willow", 30, 34),
];

pub fn profile(count: usize) -> Result<Profile> {
    let mut profile = profile_for(count, SLOTS)?;
    profile.operations.push(Operation {
        code: 72,
        priority: 0,
        transitions: vec![[0, 40], [40, 41], [41, 0]],
    });
    Ok(profile)
}

fn rules() -> Vec<Value> {
    let mut rules = material_rules();
    // The same snapshot drives deposition, propagation and dissolution. A new
    // cell cannot trigger its neighbors until the next tick.
    for (id, contacts, signals, state) in [
        ("deposit", 1, 1, 24),
        ("bind", 2, 1, 23),
        ("seed", 1, 2, 40),
    ] {
        rules.push(rule(
            id,
            1,
            vec![
                matches(0),
                json!({"op":"eq","args":[{"op":"count4","args":[40]},contacts]}),
                json!({"op":"eq","args":[pulses("count8"),signals]}),
            ],
            state,
            0,
        ));
    }
    // A final pulse still propagates before the higher priority write wins
    // over the ordinary 24 -> 25 recovery.
    rules.push(rule(
        "dissolve",
        1,
        vec![
            matches(24),
            json!({"op":"lt","args":[0,{"op":"count4","args":[41]}]}),
        ],
        0,
        2,
    ));
    rules
}

pub(crate) fn scenario(width: usize, height: usize, cells: Vec<u8>, duration: u8) -> Value {
    relay::with_materials(width, height, cells, duration, rules(), pulses("count8"))
}

pub fn sample() -> Result<(Policy, Provider)> {
    let mut rng = rand::thread_rng();
    let mut cells = vec![0; WIDTH * HEIGHT];
    // Material density varies across the margins. The local laws are uniform.
    let (west, east) = if rng.gen_bool(0.5) {
        (40, 41)
    } else {
        (41, 40)
    };
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let edge = x.min(WIDTH - 1 - x).min(y.min(HEIGHT - 1 - y));
            if edge < 11 && rng.gen_range(0..20) > edge + 8 {
                cells[y * WIDTH + x] = match (x < WIDTH / 2, rng.gen_ratio(4, 5)) {
                    (true, true) | (false, false) => west,
                    _ => east,
                };
            }
        }
    }
    for &(_, x, y) in SLOTS {
        let i = y as usize * WIDTH + x as usize;
        cells[i - 1] = 4;
        cells[i + 1] = 13;
        cells[i - 2 * WIDTH] = 23;
        cells[i + 2 * WIDTH] = 30;
        cells[i - 3] = 7;
        cells[i - 2 - WIDTH] = 40;
        cells[i + 1 - 2 * WIDTH] = 41;
    }
    let source = scenario(WIDTH, HEIGHT, cells, rng.gen_range(4..=7));
    let policy = serde_json::from_value(json!({
        "brief":"Growth v1. Local interactions on a persistent landscape.",
        "max_attempts":1,"max_cells":WIDTH*HEIGHT,"max_rules":16,"trial_steps":16
    }))?;
    Ok((policy, Provider::replay(vec![source.to_string()])))
}
