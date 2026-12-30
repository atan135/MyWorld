//! Rules contain some dynamic JSON maps. Reject ambiguous keys before a parser can overwrite one.
use serde::{
    Deserialize, Deserializer,
    de::{Error, MapAccess, SeqAccess, Visitor},
};
use std::{collections::BTreeSet, fmt};

struct Unique;

pub fn check(input: &str) -> serde_json::Result<()> {
    serde_json::from_str::<Unique>(input).map(|_| ())
}

impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(Unique)
    }
}

impl<'de> Visitor<'de> for Unique {
    type Value = Unique;
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("JSON with unique keys")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Unique, M::Error> {
        let mut names = BTreeSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if !names.insert(key) {
                return Err(M::Error::custom("duplicate JSON property"));
            }
            map.next_value::<Unique>()?;
        }
        Ok(self)
    }
    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Unique, S::Error> {
        while seq.next_element::<Unique>()?.is_some() {}
        Ok(self)
    }
    fn visit_unit<E>(self) -> Result<Unique, E> {
        Ok(self)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Unique, E> {
        Ok(self)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Unique, E> {
        Ok(self)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Unique, E> {
        Ok(self)
    }
    fn visit_bool<E>(self, _: bool) -> Result<Unique, E> {
        Ok(self)
    }
    fn visit_str<E>(self, _: &str) -> Result<Unique, E> {
        Ok(self)
    }
}
