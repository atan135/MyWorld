//! Public, reproducible building experiment. No sources, clocks or prebuilt devices.
use crate::{Profile, Result, isles};
use myworld_genesis::{Policy, Provider};
use serde_json::json;

pub fn profile(count: usize) -> Result<Profile> {
    isles::profile_for(
        count,
        500,
        &[
            ("atlas", 12, 6),
            ("nova", 22, 6),
            ("echo", 22, 16),
            ("lyra", 12, 16),
            ("io", 4, 6),
            ("mira", 30, 6),
            ("vega", 30, 16),
            ("sol", 4, 16),
        ],
    )
}

pub fn sample() -> Result<(Policy, Provider)> {
    let scenario = json!({"width":35,"height":23,"cells":vec![0;35*23],
        "program":{"version":1,"rules":isles::wave_rules("count8")}});
    let policy = serde_json::from_value(json!({
        "brief":"Workshop v1. Start with a quiet, empty grid.",
        "max_attempts":1,"max_cells":35*23,"max_rules":3,"trial_steps":16,
    }))?;
    Ok((policy, Provider::replay(vec![scenario.to_string()])))
}
