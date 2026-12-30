use super::{EntityId, Error, Result};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One index per dense store, shared by all columns of the same component.
#[derive(Debug, Default)]
pub(crate) struct Rows {
    pub(crate) ids: Vec<EntityId>,
    pub(crate) slots: BTreeMap<EntityId, usize>,
}

impl Rows {
    pub(crate) fn slot_or_append(&mut self, id: EntityId) -> usize {
        *self.slots.entry(id).or_insert_with(|| {
            self.ids.push(id);
            self.ids.len() - 1
        })
    }

    // Callers must swap_remove this same slot in each value column.
    pub(crate) fn remove(&mut self, id: EntityId) -> Option<usize> {
        let slot = self.slots.remove(&id)?;
        self.ids.swap_remove(slot);
        if let Some(moved) = self.ids.get(slot) {
            self.slots.insert(*moved, slot);
        }
        Some(slot)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Int,
    Bool,
    Text,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub name: String,
    pub kind: Kind,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Schema {
    pub name: String,
    pub version: u32,
    pub fields: Vec<Field>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Value {
    Int(i64),
    Bool(bool),
    Text(String),
}

impl Value {
    pub fn kind(&self) -> Kind {
        match self {
            Self::Int(_) => Kind::Int,
            Self::Bool(_) => Kind::Bool,
            Self::Text(_) => Kind::Text,
        }
    }
}

pub type Record = BTreeMap<String, Value>;

/// Hot reads can borrow a typed slice instead of decoding one record per entity.
#[derive(Debug)]
pub enum Column {
    Int(Vec<i64>),
    Bool(Vec<bool>),
    Text(Vec<String>),
}

fn put<T>(column: &mut Vec<T>, slot: usize, value: T) {
    if slot == column.len() {
        column.push(value);
    } else {
        column[slot] = value;
    }
}

impl Column {
    fn accepts(&self, value: &Value) -> bool {
        match (self, value) {
            (Self::Int(_), Value::Int(_)) | (Self::Bool(_), Value::Bool(_)) => true,
            (Self::Text(_), Value::Text(s)) => !s.contains('\0'),
            _ => false,
        }
    }

    pub(crate) fn store(&mut self, slot: usize, value: Value) {
        match (self, value) {
            (Self::Int(v), Value::Int(n)) => put(v, slot, n),
            (Self::Bool(v), Value::Bool(b)) => put(v, slot, b),
            (Self::Text(v), Value::Text(s)) => put(v, slot, s),
            _ => unreachable!("type checked before insertion"),
        }
    }

    pub(crate) fn read(&self, slot: usize) -> Value {
        match self {
            Self::Int(v) => Value::Int(v[slot]),
            Self::Bool(v) => Value::Bool(v[slot]),
            Self::Text(v) => Value::Text(v[slot].clone()),
        }
    }

    fn remove(&mut self, slot: usize) {
        match self {
            Self::Int(v) => {
                v.swap_remove(slot);
            }
            Self::Bool(v) => {
                v.swap_remove(slot);
            }
            Self::Text(v) => {
                v.swap_remove(slot);
            }
        }
    }
}

#[derive(Debug)]
pub struct Table {
    schema: Schema,
    pub(crate) rows: Rows,
    pub(crate) columns: IndexMap<String, Column>,
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && !name.contains('\0')
}

impl Table {
    pub(crate) fn new(schema: Schema) -> Result<Self> {
        if schema.version == 0
            || !valid_name(&schema.name)
            || matches!(
                schema.name.to_ascii_lowercase().as_str(),
                "position" | "grid" | "tick" | "entity_id"
            )
        {
            return Err(Error::InvalidSchema(schema.name));
        }
        let mut columns = IndexMap::new();
        for field in &schema.fields {
            let column = match field.kind {
                Kind::Int => Column::Int(Vec::new()),
                Kind::Bool => Column::Bool(Vec::new()),
                Kind::Text => Column::Text(Vec::new()),
            };
            if !valid_name(&field.name) || columns.insert(field.name.clone(), column).is_some() {
                return Err(Error::InvalidField(schema.name, field.name.clone()));
            }
        }
        Ok(Self {
            schema,
            rows: Rows::default(),
            columns,
        })
    }

    pub fn schema(&self) -> &Schema {
        &self.schema
    }

    pub fn column(&self, field: &str) -> Option<&Column> {
        self.columns.get(field)
    }

    /// Physical order for column scans. Never use this order for conflict resolution.
    pub fn entities(&self) -> &[EntityId] {
        &self.rows.ids
    }

    pub fn row(&self, id: EntityId) -> Option<Record> {
        let &slot = self.rows.slots.get(&id)?;
        Some(
            self.columns
                .iter()
                .map(|(key, column)| (key.clone(), column.read(slot)))
                .collect(),
        )
    }

    pub(crate) fn write(&mut self, id: EntityId, version: u32, values: Record) -> Result<()> {
        if version != self.schema.version {
            return Err(Error::WrongVersion {
                name: self.schema.name.clone(),
                expected: self.schema.version,
                got: version,
            });
        }
        // Validate the whole record before touching any column or allocating a row.
        for (field, column) in &self.columns {
            if !values.get(field).is_some_and(|v| column.accepts(v)) {
                return Err(Error::InvalidField(self.schema.name.clone(), field.clone()));
            }
        }
        if let Some(extra) = values.keys().find(|key| !self.columns.contains_key(*key)) {
            return Err(Error::InvalidField(self.schema.name.clone(), extra.clone()));
        }
        let slot = self.rows.slot_or_append(id);
        for (field, value) in values {
            self.columns
                .get_mut(&field)
                .expect("field checked above")
                .store(slot, value);
        }
        Ok(())
    }

    pub(crate) fn remove(&mut self, id: EntityId) -> bool {
        let Some(slot) = self.rows.remove(id) else {
            return false;
        };
        for column in self.columns.values_mut() {
            column.remove(slot);
        }
        true
    }
}
