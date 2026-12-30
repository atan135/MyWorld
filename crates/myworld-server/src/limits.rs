//! Host policy. This is intentionally not part of the immutable world profile.
use crate::Result;
use myworld_core::rules::StepBudget;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    pub max_cells: usize,
    pub max_entities: usize,
    pub max_work: usize,
    pub max_writes: usize,
    pub max_deliveries: usize,
    pub max_plan_edits: usize,
    pub max_view_cells: usize,
    pub max_history_frames: Option<usize>,
}

impl Default for Limits {
    fn default() -> Self {
        let budget = StepBudget::default();
        Self {
            max_cells: 65_536,
            max_entities: 4096,
            max_work: budget.work,
            max_writes: budget.writes,
            max_deliveries: 4096,
            max_plan_edits: 256,
            max_view_cells: 32_768,
            max_history_frames: None,
        }
    }
}

impl Limits {
    pub fn validate(&self) -> Result<()> {
        if [
            self.max_cells,
            self.max_entities,
            self.max_work,
            self.max_writes,
            self.max_deliveries,
            self.max_plan_edits,
            self.max_view_cells,
        ]
        .contains(&0)
            || self.max_history_frames == Some(0)
        {
            return Err("resource limits must be positive".into());
        }
        Ok(())
    }

    pub(crate) fn budget(self) -> StepBudget {
        StepBudget {
            work: self.max_work,
            writes: self.max_writes,
        }
    }

    pub(crate) fn ceiling(self, reason: Resource) -> usize {
        match reason {
            Resource::Work => self.max_work,
            Resource::Writes => self.max_writes,
            Resource::Deliveries => self.max_deliveries,
            Resource::HistoryFrames => self.max_history_frames.unwrap_or(usize::MAX),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Resource {
    Work,
    Writes,
    Deliveries,
    HistoryFrames,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pause {
    pub failed_tick: i64,
    pub reason: Resource,
    pub limit: usize,
}
