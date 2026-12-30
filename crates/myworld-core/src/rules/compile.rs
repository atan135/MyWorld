//! JSON is consumed here. No AST, borrowed table data or field names survive in the VM.
use super::operators::{Operator, Operators};
use super::{BOOK, RULES, RuleError};
use crate::{Kind, Table, Value, World};
use serde::Deserialize;
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u32,
    #[serde(default)]
    conflict: Conflict,
    seed: Option<u64>,
    rules: Vec<Definition>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Conflict {
    #[default]
    Cancel,
    Priority,
    Merge,
    Random,
}

fn yes() -> bool {
    true
}
fn one() -> i64 {
    1
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Definition {
    id: String,
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default = "yes")]
    atomic: bool,
    #[serde(default)]
    priority: i32,
    #[serde(default = "one")]
    every: i64,
    target: Target,
    when: Vec<Json>,
    effects: Vec<Effect>,
}

#[derive(Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case", deny_unknown_fields)]
enum Target {
    Cells {},
    Entities { component: String, version: u32 },
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Effect {
    SetCell { value: Json },
    SetField { field: String, value: Json },
    AddField { field: String, value: Json },
    SetEnabled { rule: String, value: Json },
}

#[derive(Debug)]
pub(super) enum Instruction {
    Push(Value),
    Read(usize),
    Call(Operator),
}

pub(super) type Code = Vec<Instruction>;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Destination {
    Cell,
    Field(usize),
    Enabled(usize),
}

#[derive(Debug)]
pub(super) struct Write {
    pub to: Destination,
    pub increment: bool,
    pub code: Code,
}

#[derive(Debug)]
pub(super) struct Rule {
    pub id: String,
    pub initial: bool,
    pub every: i64,
    pub priority: i32,
    pub atomic: bool,
    pub table: Option<usize>,
    pub conditions: Vec<Code>,
    pub effects: Vec<Write>,
}

#[derive(Debug)]
pub(super) struct Program {
    pub conflict: Conflict,
    pub seed: u64,
    pub rules: Vec<Rule>,
}

type Result<T> = std::result::Result<T, RuleError>;

fn invalid(path: &str, reason: impl Into<String>) -> RuleError {
    RuleError::Invalid {
        path: path.to_owned(),
        reason: reason.into(),
    }
}

struct Compiler<'a> {
    ops: &'a Operators,
    table: Option<&'a Table>,
    remaining: usize,
}

impl Compiler<'_> {
    fn field(&self, name: &str, path: &str) -> Result<(usize, Kind)> {
        let table = self
            .table
            .ok_or_else(|| invalid(path, "field requires an entity target"))?;
        let slot = table
            .columns
            .get_index_of(name)
            .ok_or_else(|| invalid(path, format!("unknown field {name:?}")))?;
        Ok((slot, table.schema().fields[slot].kind))
    }

    fn expression(&mut self, value: &Json, path: &str, expected: Kind) -> Result<Code> {
        let mut code = Vec::new();
        let kind = self.emit(value, path, 0, &mut code)?;
        if kind != expected {
            return Err(invalid(
                path,
                format!("expected {expected:?}, got {kind:?}"),
            ));
        }
        Ok(code)
    }

    fn emit(&mut self, value: &Json, path: &str, depth: usize, out: &mut Code) -> Result<Kind> {
        if depth >= 32 || self.remaining == 0 {
            return Err(invalid(
                path,
                "expression nesting or instruction budget exceeded",
            ));
        }
        self.remaining -= 1;
        let literal = match value {
            Json::Bool(v) => Value::Bool(*v),
            Json::Number(n) => Value::Int(n.as_i64().ok_or_else(|| invalid(path, "expected i64"))?),
            Json::String(s) if !s.contains('\0') => Value::Text(s.clone()),
            Json::Object(obj) => {
                if let Some(name) = obj.get("field").and_then(Json::as_str)
                    && obj.len() == 1
                {
                    let (slot, kind) = self.field(name, path)?;
                    out.push(Instruction::Read(slot));
                    return Ok(kind);
                }
                let name = obj
                    .get("op")
                    .and_then(Json::as_str)
                    .ok_or_else(|| invalid(path, "expected field or op expression"))?;
                if obj.keys().any(|k| k != "op" && k != "args") {
                    return Err(invalid(path, "unexpected operator property"));
                }
                let args = match obj.get("args") {
                    None => &[][..],
                    Some(Json::Array(args)) => args.as_slice(),
                    _ => return Err(invalid(path, "args must be an array")),
                };
                let overloads = self
                    .ops
                    .entries
                    .get(name)
                    .ok_or_else(|| invalid(path, format!("unknown operator {name:?}")))?;
                let mut kinds = Vec::new();
                for (index, arg) in args.iter().enumerate() {
                    kinds.push(self.emit(arg, &format!("{path}.args[{index}]"), depth + 1, out)?);
                }
                let op = overloads
                    .iter()
                    .find(|op| op.inputs == kinds)
                    .ok_or_else(|| {
                        invalid(path, format!("invalid arguments for {name}: {kinds:?}"))
                    })?;
                if matches!(name, "count4" | "count8") && args.len() == 1 {
                    check_cell_literal(&args[0], path)?;
                }
                out.push(Instruction::Call(op.clone()));
                return Ok(op.output);
            }
            _ => return Err(invalid(path, "invalid literal or operator expression")),
        };
        let kind = literal.kind();
        out.push(Instruction::Push(literal));
        Ok(kind)
    }
}

fn check_cell_literal(value: &Json, path: &str) -> Result<()> {
    if value.as_i64().is_some_and(|n| u8::try_from(n).is_err()) {
        return Err(invalid(path, "state outside 0..255"));
    }
    Ok(())
}

impl Program {
    pub fn compile(world: &World, source: &str, ops: &Operators) -> Result<Self> {
        if source.len() > 1_048_576 {
            return Err(invalid("$", "rule document exceeds 1 MiB"));
        }
        let Document {
            version,
            conflict,
            seed,
            mut rules,
        } = serde_json::from_str(source)?;
        if version != 1 {
            return Err(invalid("version", "expected DSL version 1"));
        }
        if (conflict == Conflict::Random) != seed.is_some() {
            return Err(invalid(
                "seed",
                "provide a seed exactly when conflict is random",
            ));
        }
        if rules.is_empty() || rules.len() > 256 {
            return Err(invalid("rules", "expected 1..=256 rules"));
        }
        // The same document in another declaration order must compile to the same order.
        rules.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        let mut ids = BTreeMap::new();
        for (i, rule) in rules.iter().enumerate() {
            if rule.id.trim().is_empty()
                || rule.id.contains('\0')
                || ids.insert(rule.id.clone(), i).is_some()
            {
                return Err(invalid(
                    "rules",
                    format!("invalid or duplicate id {:?}", rule.id),
                ));
            }
        }

        let mut compiled = Vec::new();
        let mut compiler = Compiler {
            ops,
            table: None,
            remaining: 4096,
        };
        for def in rules {
            let path = format!("rule[{}]", def.id);
            if def.every <= 0 || def.effects.is_empty() {
                return Err(invalid(&path, "expected every > 0 and at least one effect"));
            }
            let table = match def.target {
                Target::Cells {} => None,
                Target::Entities { component, version } => {
                    if matches!(component.as_str(), RULES | BOOK) {
                        return Err(invalid(&path, "internal components cannot be targeted"));
                    }
                    let slot = world.tables.get_index_of(&component).ok_or_else(|| {
                        invalid(&path, format!("unknown component {component:?}"))
                    })?;
                    if version != world.tables[slot].schema().version {
                        return Err(invalid(&path, format!("wrong version for {component}")));
                    }
                    Some(slot)
                }
            };
            compiler.table = table.map(|idx| &world.tables[idx]);
            let mut conditions = Vec::new();
            for (i, expr) in def.when.iter().enumerate() {
                conditions.push(compiler.expression(
                    expr,
                    &format!("{path}.when[{i}]"),
                    Kind::Bool,
                )?);
            }

            let mut targets = BTreeSet::new();
            let mut effects = Vec::new();
            for (i, effect) in def.effects.iter().enumerate() {
                let at = format!("{path}.effects[{i}]");
                let increment = matches!(effect, Effect::AddField { .. });
                let (to, kind, value) = match effect {
                    Effect::SetCell { value } => {
                        check_cell_literal(value, &at)?;
                        (Destination::Cell, Kind::Int, value)
                    }
                    Effect::SetField { field, value } | Effect::AddField { field, value } => {
                        let (slot, kind) = compiler.field(field, &at)?;
                        if increment && kind != Kind::Int {
                            return Err(invalid(&at, "add_field requires an integer field"));
                        }
                        (Destination::Field(slot), kind, value)
                    }
                    Effect::SetEnabled { rule, value } => {
                        let target = *ids
                            .get(rule)
                            .ok_or_else(|| invalid(&at, format!("unknown rule {rule:?}")))?;
                        (Destination::Enabled(target), Kind::Bool, value)
                    }
                };
                if !targets.insert(to) {
                    return Err(invalid(&at, "duplicate write inside one match"));
                }
                let code = compiler.expression(value, &format!("{at}.value"), kind)?;
                effects.push(Write {
                    to,
                    increment,
                    code,
                });
            }
            compiled.push(Rule {
                id: def.id,
                initial: def.enabled,
                every: def.every,
                priority: def.priority,
                atomic: def.atomic,
                table,
                conditions,
                effects,
            });
        }
        Ok(Self {
            rules: compiled,
            conflict,
            seed: seed.unwrap_or(0),
        })
    }
}
