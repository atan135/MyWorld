use super::Result;
use myworld_core::{
    Position,
    rules::{Operators, RuleEngine},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub brief: String,
    pub max_attempts: usize,
    pub max_cells: usize,
    pub max_rules: usize,
    pub trial_steps: u32,
    #[serde(default)]
    pub initial: Option<Grid>,
    #[serde(default)]
    pub probes: Vec<Probe>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grid {
    pub width: i32,
    pub height: i32,
    pub cells: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Probe {
    pub name: String,
    #[serde(default)]
    pub writes: Vec<Cell>,
    pub after: u32,
    pub expect: Vec<Cell>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cell {
    pub x: i32,
    pub y: i32,
    pub state: u8,
}

impl Cell {
    fn position(&self) -> Position {
        Position {
            x: self.x,
            y: self.y,
        }
    }
}

impl Policy {
    pub fn validate(&self) -> Result<()> {
        if self.brief.trim().is_empty()
            || self.brief.len() > 8192
            || !(1..=8).contains(&self.max_attempts)
            || !(1..=65536).contains(&self.max_cells)
            || !(1..=256).contains(&self.max_rules)
            || !(1..=64).contains(&self.trial_steps)
            || self.probes.len() > 16
        {
            return Err("invalid creation limits or brief".into());
        }
        if let Some(grid) = &self.initial
            && (grid.width <= 0
                || grid.height <= 0
                || grid.cells.len() > self.max_cells
                || i64::from(grid.width) * i64::from(grid.height) != grid.cells.len() as i64)
        {
            return Err("invalid initial grid".into());
        }
        let mut names = BTreeSet::from(["natural"]);
        let mut steps = self.trial_steps;
        for probe in &self.probes {
            if probe.name.trim().is_empty()
                || probe.name.len() > 128
                || !names.insert(probe.name.as_str())
                || !(1..=64).contains(&probe.after)
                || probe.expect.is_empty()
            {
                return Err("invalid or duplicate probe".into());
            }
            steps += probe.after;
            for cells in [&probe.writes, &probe.expect] {
                let mut seen = BTreeSet::new();
                for cell in cells {
                    if cell.x < 0
                        || cell.y < 0
                        || !seen.insert((cell.x, cell.y))
                        || self
                            .initial
                            .as_ref()
                            .is_some_and(|g| cell.x >= g.width || cell.y >= g.height)
                    {
                        return Err("invalid or duplicate probe coordinate".into());
                    }
                }
            }
        }
        if steps > 256 {
            return Err("trial and probes exceed 256 steps".into());
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trial {
    pub name: String,
    pub steps: u32,
    pub matches: u64,
    pub accepted_writes: u64,
    pub changed_cells: usize,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Review {
    pub trials: Vec<Trial>,
    pub rejection: Option<String>,
}

impl Policy {
    pub(crate) fn screen(&self, source: &str, ops: &Operators) -> Review {
        let mut trials = Vec::new();
        let rejection = self.evaluate(source, ops, &mut trials).err().map(|error| {
            let mut message = error.to_string();
            message.truncate(message.floor_char_boundary(2048));
            message
        });
        Review { trials, rejection }
    }

    fn evaluate(&self, source: &str, ops: &Operators, trials: &mut Vec<Trial>) -> Result<()> {
        super::unique::check(source).map_err(|e| format!("validation: {e}"))?;
        let mut engine =
            RuleEngine::from_json(source, ops).map_err(|e| format!("validation: {e}"))?;
        let world = engine.world();
        if world.cells().len() > self.max_cells || engine.rules().count() > self.max_rules {
            return Err("policy: too many cells or rules".into());
        }
        if let Some(grid) = &self.initial
            && (world.dimensions() != (grid.width, grid.height) || world.cells() != grid.cells)
        {
            return Err("policy: initial grid must match exactly".into());
        }
        trials.push(trial(&mut engine, "natural", self.trial_steps)?);
        for probe in &self.probes {
            // Each intervention starts at the same tick zero, without any earlier trial's writes.
            let mut copy = RuleEngine::from_json(source, ops)?;
            for cell in &probe.writes {
                copy.set_cell(cell.position(), cell.state)
                    .map_err(|e| format!("probe {}: {e}", probe.name))?;
            }
            trials.push(trial(&mut copy, &probe.name, probe.after)?);
            for expected in &probe.expect {
                let actual = copy.world().cell(expected.position());
                if actual != Some(expected.state) {
                    return Err(format!(
                        "probe {} at tick {}: ({},{}) expected {}, got {}",
                        probe.name,
                        probe.after,
                        expected.x,
                        expected.y,
                        expected.state,
                        actual.map_or_else(|| "out of bounds".into(), |s| s.to_string())
                    )
                    .into());
                }
            }
        }
        Ok(())
    }
}

fn trial(engine: &mut RuleEngine, name: &str, steps: u32) -> Result<Trial> {
    let initial = engine.world().cells().to_vec();
    let mut matches = 0;
    let mut accepted_writes = 0;
    for step in 1..=steps {
        let report = engine
            .step()
            .map_err(|e| format!("trial {name}, step {step}: {e}"))?;
        matches += report.matches as u64;
        accepted_writes += report.accepted as u64;
    }
    let changed_cells = initial
        .iter()
        .zip(engine.world().cells())
        .filter(|(a, b)| a != b)
        .count();
    Ok(Trial {
        name: name.into(),
        steps,
        matches,
        accepted_writes,
        changed_cells,
    })
}
