use crate::{Kind, Position, Value, World};
use std::collections::BTreeMap;

/// The only context given to a scalar operator. No mutable state or model access.
#[derive(Clone, Copy)]
pub struct Context<'a> {
    pub(super) world: &'a World,
    pub position: Position,
    pub tick: i64,
    pub state: u8,
}

impl Context<'_> {
    pub fn cell(&self, pos: Position) -> Option<u8> {
        self.world.cell(pos)
    }
}

/// Trusted Rust extensions must be deterministic. Use a new name for a new implementation.
pub type Evaluate = fn(Context<'_>, &[Value]) -> Result<Value, &'static str>;

#[derive(Debug, Clone)]
pub(super) struct Operator {
    pub inputs: Vec<Kind>,
    pub output: Kind,
    pub eval: Evaluate,
}

#[derive(Debug)]
pub struct Operators {
    pub(super) entries: BTreeMap<String, Vec<Operator>>,
}

impl Operators {
    pub fn register(
        &mut self,
        name: &str,
        inputs: &[Kind],
        output: Kind,
        eval: Evaluate,
    ) -> Result<(), &'static str> {
        if name.trim().is_empty() || name.contains('\0') {
            return Err("invalid operator name");
        }
        let overloads = self.entries.entry(name.to_owned()).or_default();
        if overloads.iter().any(|op| op.inputs == inputs) {
            return Err("duplicate operator signature");
        }
        overloads.push(Operator {
            inputs: inputs.to_vec(),
            output,
            eval,
        });
        Ok(())
    }

    pub fn signatures(&self) -> impl Iterator<Item = (&str, &[Kind], Kind)> {
        self.entries.iter().flat_map(|(name, ops)| {
            ops.iter()
                .map(move |op| (name.as_str(), op.inputs.as_slice(), op.output))
        })
    }
}

fn count(ctx: Context<'_>, args: &[Value], diagonals: bool) -> Result<Value, &'static str> {
    let [Value::Int(state)] = args else {
        unreachable!()
    };
    let target = u8::try_from(*state).map_err(|_| "neighbor state outside 0..255")?;
    let Position { x, y } = ctx.position;
    let mut n = 0;
    for dy in -1..=1 {
        for dx in -1..=1 {
            if (dx == 0 && dy == 0) || (!diagonals && dx != 0 && dy != 0) {
                continue;
            }
            if ctx.cell(Position {
                x: x + dx,
                y: y + dy,
            }) == Some(target)
            {
                n += 1;
            }
        }
    }
    Ok(Value::Int(n))
}

impl Default for Operators {
    fn default() -> Self {
        use Kind::{Bool, Int, Text};
        let mut registry = Self {
            entries: BTreeMap::new(),
        };
        let mut add = |name: &str, args: &[Kind], out, eval: Evaluate| {
            registry
                .register(name, args, out, eval)
                .expect("unique builtin signature");
        };
        add("cell", &[], Int, |c, _| Ok(Value::Int(c.state.into())));
        add("x", &[], Int, |c, _| Ok(Value::Int(c.position.x.into())));
        add("y", &[], Int, |c, _| Ok(Value::Int(c.position.y.into())));
        add("tick", &[], Int, |c, _| Ok(Value::Int(c.tick)));
        add("count4", &[Int], Int, |c, a| count(c, a, false));
        add("count8", &[Int], Int, |c, a| count(c, a, true));
        for kind in [Int, Bool, Text] {
            add("eq", &[kind, kind], Bool, |_, a| {
                Ok(Value::Bool(a[0] == a[1]))
            });
        }
        add("not", &[Bool], Bool, |_, a| {
            Ok(Value::Bool(a[0] == Value::Bool(false)))
        });
        add("and", &[Bool, Bool], Bool, |_, a| {
            Ok(Value::Bool(a.iter().all(|v| *v == Value::Bool(true))))
        });
        add("or", &[Bool, Bool], Bool, |_, a| {
            Ok(Value::Bool(a.contains(&Value::Bool(true))))
        });
        add("lt", &[Int, Int], Bool, |_, a| {
            let [Value::Int(x), Value::Int(y)] = a else {
                unreachable!()
            };
            Ok(Value::Bool(x < y))
        });
        add("add", &[Int, Int], Int, |_, a| {
            let [Value::Int(x), Value::Int(y)] = a else {
                unreachable!()
            };
            x.checked_add(*y)
                .map(Value::Int)
                .ok_or("integer addition overflow")
        });
        add("sub", &[Int, Int], Int, |_, a| {
            let [Value::Int(x), Value::Int(y)] = a else {
                unreachable!()
            };
            x.checked_sub(*y)
                .map(Value::Int)
                .ok_or("integer subtraction overflow")
        });
        registry
    }
}
