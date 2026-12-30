//! Observer projections contain no rule sources, credentials or private action tables.
use crate::Result;
use myworld_core::Position;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const BLOCK: usize = 40;

#[derive(Debug, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct History {
    pub first: i64,
    pub frames: Vec<Frame>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub tick: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<u32>,
    pub cells: Vec<u8>,
    pub positions: BTreeMap<String, Position>,
    pub views: BTreeMap<String, Value>,
    #[serde(default)]
    pub last_view: BTreeMap<String, (i64, bool)>,
    pub events: Vec<Value>,
}

impl History {
    pub fn current(&mut self) -> &mut Frame {
        self.frames.last_mut().expect("initialized history")
    }
    pub fn push(
        &mut self,
        tick: i64,
        cells: &[u8],
        positions: BTreeMap<String, Position>,
        events: Vec<Value>,
    ) {
        if self.frames.is_empty() {
            self.first = tick
        }
        self.frames.push(Frame {
            tick,
            generation: None,
            cells: cells.to_owned(),
            positions,
            views: BTreeMap::new(),
            last_view: BTreeMap::new(),
            events,
        });
    }
    pub fn validate(
        &self,
        tick: i64,
        cells: &[u8],
        positions: &BTreeMap<String, Position>,
    ) -> Result<()> {
        let last = self.frames.last().ok_or("missing frames")?;
        if self.first < 0
            || self.first > tick
            || last.tick != tick
            || last.cells != cells
            || &last.positions != positions
            || self.frames.len() != (tick - self.first) as usize % BLOCK + 1
            || self
                .frames
                .iter()
                .rev()
                .enumerate()
                .any(|(offset, f)| f.tick != tick - offset as i64 || f.cells.len() != cells.len())
        {
            return Err("inconsistent observer checkpoint".into());
        }
        Ok(())
    }
    pub fn seal(&mut self) -> Option<Vec<Frame>> {
        (self.frames.len() > BLOCK).then(|| self.frames.drain(..BLOCK).collect())
    }
}
