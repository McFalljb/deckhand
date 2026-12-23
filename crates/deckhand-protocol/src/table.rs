//! What views are made of, and how a change of one is told. A view is either one value, sent whole when it
//! moved, or a table by id, of which only the rows that moved are sent, `null` for one that is gone. A list
//! of a thousand sessions costs one row when one of them changes.
//!
//! The core makes a change with `diff`, and every client, hub and test takes it in with `apply`, so that
//! what a client builds up from changes is what the core would send it afresh.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::DeserializeOwned, de::Error as _};

use crate::id::{BadId, HasIds, Id, Kind, SeeId, as_text};

/// A part of the views.
pub trait Part: Sized + Clone + PartialEq {
    type Delta: Serialize + DeserializeOwned;
    /// What turns `self` into `new`, or `None` if they are the same.
    fn diff(&self, new: &Self) -> Option<Self::Delta>;
    fn apply(&mut self, delta: Self::Delta) -> Result<(), OutOfStep>;
    /// What it is, for someone who had nothing: the other half of `begin`.
    fn whole(&self) -> Self::Delta;
    fn begin(delta: Self::Delta) -> Result<Self, OutOfStep>;
}

/// A change of something the client doesn't have. It subscribes again, and gets everything afresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutOfStep;

/// Makes types a part that is sent whole.
macro_rules! whole {
    ($($t:ty),* $(,)?) => { $(
        impl $crate::table::Part for $t {
            type Delta = Self;
            fn diff(&self, new: &Self) -> Option<Self> { (self != new).then(|| new.clone()) }
            fn apply(&mut self, delta: Self) -> Result<(), $crate::table::OutOfStep> { *self = delta; Ok(()) }
            fn whole(&self) -> Self { self.clone() }
            fn begin(delta: Self) -> Result<Self, $crate::table::OutOfStep> { Ok(delta) }
        }
    )* };
}
pub(crate) use whole;

/// The key of a table: an id, or a word.
pub trait Key: Ord + Clone + Serialize + DeserializeOwned {
    fn each_id(&mut self, see: SeeId<'_>);
}
impl<K: Kind> Key for Id<K> {
    fn each_id(&mut self, see: SeeId<'_>) {
        HasIds::each_id(self, see);
    }
}
impl Key for String {
    fn each_id(&mut self, _: SeeId<'_>) {}
}
impl Key for Place {
    fn each_id(&mut self, _: SeeId<'_>) {}
}

/// A place in a list that only grows, counted from 0. As a key it is a text, like every key in JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Place(pub u32);

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl std::str::FromStr for Place {
    type Err = BadId;
    fn from_str(text: &str) -> Result<Self, BadId> {
        let place = text.parse().ok().map(Self).filter(|place| place.to_string() == text);
        place.ok_or_else(|| BadId(format!("{text:?} isn't a place in a list")))
    }
}
as_text!(Place, "^(0|[1-9][0-9]{0,9})$");

/// Rows by their id. In JSON an object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent, bound(serialize = "K: Key, V: Serialize", deserialize = "K: Key, V: DeserializeOwned"))]
pub struct Table<K: Ord, V>(pub BTreeMap<K, V>);

/// The rows of a table that moved. `None` for one that is gone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent, bound(serialize = "K: Key, D: Serialize", deserialize = "K: Key, D: DeserializeOwned"))]
pub struct TableDelta<K: Ord, D>(pub BTreeMap<K, Option<D>>);

impl<K: Ord, V> Default for Table<K, V> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<K: Key, V: Part> Part for Table<K, V> {
    type Delta = TableDelta<K, V::Delta>;
    fn diff(&self, new: &Self) -> Option<Self::Delta> {
        let gone = self.0.keys().filter(|key| !new.0.contains_key(key)).map(|key| (key.clone(), None));
        let moved = new.0.iter().filter_map(|(key, row)| {
            let delta = match self.0.get(key) {
                Some(old) => old.diff(row)?,
                None => row.whole(),
            };
            Some((key.clone(), Some(delta)))
        });
        let rows: BTreeMap<_, _> = gone.chain(moved).collect();
        (!rows.is_empty()).then_some(TableDelta(rows))
    }
    fn apply(&mut self, delta: Self::Delta) -> Result<(), OutOfStep> {
        for (key, row) in delta.0 {
            match (row, self.0.get_mut(&key)) {
                (Some(delta), Some(old)) => old.apply(delta)?,
                (Some(delta), None) => drop(self.0.insert(key, V::begin(delta)?)),
                (None, _) => drop(self.0.remove(&key)),
            }
        }
        Ok(())
    }
    fn whole(&self) -> Self::Delta {
        TableDelta(self.0.iter().map(|(key, row)| (key.clone(), Some(row.whole()))).collect())
    }
    fn begin(delta: Self::Delta) -> Result<Self, OutOfStep> {
        let mut table = Self::default();
        table.apply(delta)?;
        Ok(table)
    }
}

fn each_id_in<K: Key, V: HasIds>(rows: &mut BTreeMap<K, V>, see: SeeId<'_>) {
    *rows = std::mem::take(rows)
        .into_iter()
        .map(|(mut key, mut row)| {
            key.each_id(see);
            row.each_id(see);
            (key, row)
        })
        .collect();
}
impl<K: Key, V: HasIds> HasIds for Table<K, V> {
    fn each_id(&mut self, see: SeeId<'_>) {
        each_id_in(&mut self.0, see);
    }
}
impl<K: Key, D: HasIds> HasIds for TableDelta<K, D> {
    fn each_id(&mut self, see: SeeId<'_>) {
        each_id_in(&mut self.0, see);
    }
}

#[cfg(feature = "export")]
mod export {
    use super::*;
    use ts_rs::{Config, TS, TypeVisitor};

    macro_rules! table_types {
        ($name:ident $what:literal $or_null:literal |$v:ident| $row:ty) => {
            impl<K: Ord + TS + 'static, $v: TS + 'static> TS for $name<K, $v> {
                type WithoutGenerics = Self;
                type OptionInnerType = Self;
                fn name(cfg: &Config) -> String {
                    // (a number as a key is one in TypeScript too)
                    format!(concat!("{{ readonly [key in {}]?: {}", $or_null, " }}"), K::name(cfg), <$v as TS>::name(cfg))
                }
                fn inline(cfg: &Config) -> String {
                    Self::name(cfg)
                }
                fn visit_dependencies(visitor: &mut impl TypeVisitor) {
                    Self::visit_generics(visitor);
                }
                fn visit_generics(visitor: &mut impl TypeVisitor) {
                    visitor.visit::<K>();
                    K::visit_generics(visitor);
                    visitor.visit::<$v>();
                    <$v as TS>::visit_generics(visitor);
                }
            }
            impl<K: Ord + schemars::JsonSchema, $v: schemars::JsonSchema> schemars::JsonSchema for $name<K, $v> {
                fn schema_name() -> std::borrow::Cow<'static, str> {
                    format!(concat!($what, "_{}_{}"), K::schema_name(), $v::schema_name()).into()
                }
                fn inline_schema() -> bool {
                    true
                }
                fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
                    let row = generator.subschema_for::<$row>();
                    schemars::json_schema!({ "type": "object", "additionalProperties": row })
                }
            }
        };
    }
    table_types!(Table "Table" "" |V| V);
    table_types!(TableDelta "Delta" " | null" |V| Option<V>);
}

#[cfg(test)]
impl<K: Ord + crate::sample::Sample, V: crate::sample::Sample> crate::sample::Sample for Table<K, V> {
    fn sample(from: &mut crate::sample::Source) -> Self {
        Self(crate::sample::Sample::sample(from))
    }
}
