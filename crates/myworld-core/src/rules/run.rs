use super::compile::{Code, Conflict, Destination, Instruction, Rule};
use super::{Context, ENABLED, RuleEngine, RuleError};
use crate::{Column, Position, Value};
use rand::{SeedableRng, seq::SliceRandom};
use rand_chacha::ChaCha8Rng;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

/// Deterministic host quotas for one natural evolution phase.
#[derive(Debug, Clone, Copy)]
pub struct StepBudget {
    pub work: usize,
    pub writes: usize,
}

impl Default for StepBudget {
    fn default() -> Self {
        Self {
            work: 8_000_000,
            writes: 100_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum BudgetKind {
    #[error("step work")]
    Work,
    #[error("step write")]
    Writes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepReport {
    pub tick: i64,
    pub matches: usize,
    pub proposed: usize,
    /// Number of accepted writes, before folding multiple increments.
    pub accepted: usize,
}

#[derive(Debug, Copy, Clone, Eq, Ord, PartialEq, PartialOrd)]
enum Key {
    Cell(usize),
    Field {
        table: usize,
        column: usize,
        row: usize,
    },
}

struct Proposal {
    key: Key,
    value: Value,
    increment: bool,
}

struct Group {
    priority: i32,
    writes: Range<usize>,
}

#[derive(Default)]
struct Pending {
    changes: Vec<Proposal>,
    groups: Vec<Group>,
    matches: usize,
}

struct Vm {
    stack: Vec<Value>,
    remaining: usize,
    writes: usize,
}

enum Failure {
    Budget(BudgetKind),
    Operator(&'static str),
}

type Evaluation<T> = Result<T, Failure>;

impl Vm {
    fn charge(&mut self, n: usize) -> Evaluation<()> {
        self.remaining = self
            .remaining
            .checked_sub(n)
            .ok_or(Failure::Budget(BudgetKind::Work))?;
        Ok(())
    }

    fn eval(
        &mut self,
        code: &Code,
        ctx: Context<'_>,
        rule: &Rule,
        row: usize,
    ) -> Evaluation<Value> {
        self.charge(code.len())?;
        for ins in code {
            let stack = &mut self.stack;
            match ins {
                Instruction::Push(value) => stack.push(value.clone()),
                Instruction::Read(slot) => {
                    let table = &ctx.world.tables[rule.table.expect("compiled entity field")];
                    stack.push(table.columns[*slot].read(row));
                }
                Instruction::Call(op) => {
                    let base = stack.len() - op.inputs.len();
                    let output = (op.eval)(ctx, &stack[base..]).map_err(Failure::Operator)?;
                    if output.kind() != op.output
                        || matches!(&output,Value::Text(s) if s.contains('\0'))
                    {
                        return Err(Failure::Operator("invalid operator output"));
                    }
                    stack.truncate(base);
                    stack.push(output);
                }
            }
            // Charge copied text as well as opcodes so a large literal cannot fan out
            // into an unbounded set of pending string writes.
            if let Some(Value::Text(s)) = stack.last() {
                let bytes = s.len();
                self.charge(bytes)?;
            }
        }
        debug_assert_eq!(self.stack.len(), 1);
        Ok(self.stack.pop().unwrap())
    }
}

impl RuleEngine {
    /// Evaluate one natural evolution phase. No ECS mutation until all writes are checked.
    pub fn step(&mut self) -> Result<StepReport, RuleError> {
        self.step_with_budget(StepBudget::default())
    }

    pub fn step_with_budget(&mut self, budget: StepBudget) -> Result<StepReport, RuleError> {
        let tick = self
            .world
            .tick
            .checked_add(1)
            .ok_or(crate::Error::Overflow)?;
        let mut pending = Pending::default();
        let mut vm = Vm {
            stack: Vec::new(),
            remaining: budget.work,
            writes: budget.writes,
        };
        for (index, rule) in self.program.rules.iter().enumerate() {
            if !self.enabled(index) || tick % rule.every != 0 {
                continue;
            }
            let mut visit = |position: Position, row: usize| {
                let ctx = Context {
                    world: &self.world,
                    position,
                    tick,
                    state: self.world.cell(position).expect("valid world position"),
                };
                self.evaluate(rule, ctx, row, &mut vm, &mut pending)
                    .map_err(|failure| match failure {
                        Failure::Budget(kind) => RuleError::Budget { tick, kind },
                        Failure::Operator(reason) => RuleError::Execution {
                            tick,
                            rule: rule.id.clone(),
                            position,
                            reason,
                        },
                    })
            };
            match rule.table {
                None => {
                    for y in 0..self.world.height {
                        for x in 0..self.world.width {
                            visit(Position { x, y }, 0)?;
                        }
                    }
                }
                Some(table) => {
                    // Sorted logical IDs, independent of swap-removal and snapshot restoration.
                    for (&entity, &row) in &self.world.tables[table].rows.slots {
                        if let Some(pos) = self.world.position(entity) {
                            visit(pos, row)?;
                        }
                    }
                }
            }
        }
        let proposed = pending.changes.len();
        let matches = pending.matches;
        let (writes, accepted) = self.resolve(pending, tick)?;
        for (key, value) in writes {
            match key {
                Key::Cell(index) => {
                    let Value::Int(state) = value else {
                        unreachable!()
                    };
                    self.world.cells[index] = state as u8;
                }
                Key::Field { table, column, row } => {
                    self.world.tables[table].columns[column].store(row, value);
                }
            }
        }
        self.world.tick = tick;
        Ok(StepReport {
            tick,
            matches,
            proposed,
            accepted,
        })
    }

    fn evaluate(
        &self,
        rule: &Rule,
        ctx: Context<'_>,
        row: usize,
        vm: &mut Vm,
        pending: &mut Pending,
    ) -> Evaluation<()> {
        vm.charge(1)?;
        for condition in &rule.conditions {
            if vm.eval(condition, ctx, rule, row)? == Value::Bool(false) {
                return Ok(());
            }
        }
        let start = pending.changes.len();
        if start + rule.effects.len() > vm.writes {
            return Err(Failure::Budget(BudgetKind::Writes));
        }
        pending.matches += 1;
        for effect in &rule.effects {
            let value = vm.eval(&effect.code, ctx, rule, row)?;
            let key = match effect.to {
                Destination::Cell => {
                    if !matches!(value, Value::Int(0..=255)) {
                        return Err(Failure::Operator("state outside 0..255"));
                    }
                    Key::Cell(self.world.index(ctx.position).unwrap())
                }
                Destination::Field(column) => Key::Field {
                    table: rule.table.expect("compiled entity field"),
                    column,
                    row,
                },
                Destination::Enabled(i) => Key::Field {
                    table: self.control_table,
                    column: ENABLED,
                    row: self.controls[i],
                },
            };
            pending.changes.push(Proposal {
                key,
                value,
                increment: effect.increment,
            });
            if !rule.atomic {
                let end = pending.changes.len();
                pending.groups.push(Group {
                    priority: rule.priority,
                    writes: end - 1..end,
                });
            }
        }
        if rule.atomic {
            pending.groups.push(Group {
                priority: rule.priority,
                writes: start..pending.changes.len(),
            });
        }
        Ok(())
    }

    fn resolve(
        &self,
        pending: Pending,
        tick: i64,
    ) -> Result<(BTreeMap<Key, Value>, usize), RuleError> {
        let Pending {
            mut groups,
            changes,
            ..
        } = pending;
        // Cancel/merge consider all original contenders. Priority/random claim whole groups.
        let mut blocked = BTreeSet::new();
        match self.program.conflict {
            Conflict::Priority => groups.sort_by_key(|g| Reverse(g.priority)),
            Conflict::Random => {
                let mut rng = ChaCha8Rng::seed_from_u64(self.program.seed);
                rng.set_stream(tick as u64);
                groups.shuffle(&mut rng);
            }
            Conflict::Cancel | Conflict::Merge => {
                let mut seen = BTreeMap::new();
                for change in &changes {
                    let mergeable = self.program.conflict == Conflict::Merge && change.increment;
                    if let Some(previous) = seen.insert(change.key, mergeable)
                        && !(previous && mergeable)
                    {
                        blocked.insert(change.key);
                    }
                }
            }
        }
        let exclusive = matches!(self.program.conflict, Conflict::Priority | Conflict::Random);
        let mut writes = BTreeMap::new();
        let mut increments: BTreeMap<Key, i128> = BTreeMap::new();
        let mut accepted = 0;
        for group in groups {
            let requests = &changes[group.writes];
            if requests.iter().any(|change| blocked.contains(&change.key)) {
                continue;
            }
            for change in requests {
                if exclusive {
                    blocked.insert(change.key);
                }
                if change.increment {
                    let Value::Int(delta) = change.value else {
                        unreachable!()
                    };
                    *increments.entry(change.key).or_default() += i128::from(delta);
                } else {
                    writes.insert(change.key, change.value.clone());
                }
                accepted += 1;
            }
        }
        for (key, delta) in increments {
            let Key::Field { table, column, row } = key else {
                unreachable!()
            };
            let Column::Int(values) = &self.world.tables[table].columns[column] else {
                unreachable!()
            };
            let n = i64::try_from(i128::from(values[row]) + delta)
                .map_err(|_| RuleError::Overflow(tick))?;
            writes.insert(key, Value::Int(n));
        }
        Ok((writes, accepted))
    }
}
