//! What the model is made of: tables that know what a turn changed. From that one record a turn is saved, undone and
//! shown, so no domain does any of the three.

use std::{
    cell::Cell,
    collections::BTreeMap,
    ops::{Deref, DerefMut},
};

use serde::{Serialize, de::DeserializeOwned};

/// Rows by their key.
pub struct Rows<K, V> {
    rows: BTreeMap<K, V>,
    /// What this turn changed, as it was before it.
    before: BTreeMap<K, Option<V>>,
    /// Goes up with every change.
    generation: u64,
    /// Somebody has looked since the last `take_seen`.
    seen: Cell<bool>,
}

impl<K, V> Default for Rows<K, V> {
    fn default() -> Self {
        Self { rows: BTreeMap::new(), before: BTreeMap::new(), generation: 0, seen: Cell::new(false) }
    }
}

impl<K: Ord + Clone, V: Clone + PartialEq> Rows<K, V> {
    fn all(&self) -> &BTreeMap<K, V> {
        self.seen.set(true);
        &self.rows
    }
    pub fn get(&self, key: &K) -> Option<&V> {
        self.all().get(key)
    }
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (&K, &V)> {
        self.all().iter()
    }
    pub fn len(&self) -> usize {
        self.all().len()
    }
    pub fn is_empty(&self) -> bool {
        self.all().is_empty()
    }

    fn remember(&mut self, key: &K) {
        self.generation += 1;
        if !self.before.contains_key(key) {
            self.before.insert(key.clone(), self.rows.get(key).cloned());
        }
    }
    pub fn insert(&mut self, key: K, row: V) -> Option<V> {
        self.remember(&key);
        self.rows.insert(key, row)
    }
    pub fn remove(&mut self, key: &K) -> Option<V> {
        self.remember(key);
        self.rows.remove(key)
    }
    pub fn change(&mut self, key: &K) -> Option<&mut V> {
        if !self.rows.contains_key(key) {
            return None;
        }
        self.remember(key);
        self.rows.get_mut(key)
    }
    /// Shows `change` every row; it says whether it changed it.
    pub fn change_each(&mut self, mut change: impl FnMut(&K, &mut V)) {
        for key in self.rows.keys().cloned().collect::<Vec<_>>() {
            let mut row = self.rows[&key].clone();
            change(&key, &mut row);
            if self.rows[&key] != row {
                self.insert(key, row);
            }
        }
    }

    fn undo(&mut self) {
        for (key, row) in std::mem::take(&mut self.before) {
            match row {
                Some(row) => drop(self.rows.insert(key, row)),
                None => drop(self.rows.remove(&key)),
            }
        }
    }
}

/// A row to be stored, or `None` for one that is gone. Both parts are JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub table: &'static str,
    pub key: String,
    pub row: Option<String>,
}

/// What the engine does with a table, whatever is in it.
pub trait Table {
    /// Its name in the store, if it is kept there.
    fn kept(&self) -> Option<&'static str>;
    fn generation(&self) -> u64;
    /// Whether somebody looked since this was last asked.
    fn take_seen(&self) -> bool;
    /// Whether this turn changed it.
    fn touched(&self) -> bool;
    fn changes(&self, to: &mut Vec<Change>);
    /// The turn is over, and what it did stays.
    fn settle(&mut self);
    /// Everything is as it was before the turn.
    fn undo(&mut self);
    fn load(&mut self, key: &str, row: &str) -> Result<(), serde_json::Error>;
}

/// A table in the store: it is there again after a crash.
pub struct Kept<K, V> {
    name: &'static str,
    rows: Rows<K, V>,
}
/// A table that ends with this run of the core.
pub struct Live<K, V>(Rows<K, V>);

impl<K, V> Kept<K, V> {
    pub fn named(name: &'static str) -> Self {
        Self { name, rows: Rows::default() }
    }
}
impl<K, V> Default for Live<K, V> {
    fn default() -> Self {
        Self(Rows::default())
    }
}
impl<K, V> Deref for Kept<K, V> {
    type Target = Rows<K, V>;
    fn deref(&self) -> &Rows<K, V> {
        &self.rows
    }
}
impl<K, V> DerefMut for Kept<K, V> {
    fn deref_mut(&mut self) -> &mut Rows<K, V> {
        &mut self.rows
    }
}
impl<K, V> Deref for Live<K, V> {
    type Target = Rows<K, V>;
    fn deref(&self) -> &Rows<K, V> {
        &self.0
    }
}
impl<K, V> DerefMut for Live<K, V> {
    fn deref_mut(&mut self) -> &mut Rows<K, V> {
        &mut self.0
    }
}

macro_rules! the_same_for_both {
    ($self:ident.$rows:tt) => {
        fn generation(&self) -> u64 {
            self.$rows.generation
        }
        fn take_seen(&self) -> bool {
            self.$rows.seen.replace(false)
        }
        fn touched(&self) -> bool {
            !self.$rows.before.is_empty()
        }
        fn settle(&mut self) {
            self.$rows.before.clear();
        }
        fn undo(&mut self) {
            self.$rows.undo();
        }
    };
}

fn json(value: &impl Serialize) -> String {
    serde_json::to_string(value).expect("a row is JSON")
}

impl<K: Ord + Clone + Serialize + DeserializeOwned, V: Clone + PartialEq + Serialize + DeserializeOwned> Table for Kept<K, V> {
    the_same_for_both!(self.rows);
    fn kept(&self) -> Option<&'static str> {
        Some(self.name)
    }
    fn changes(&self, to: &mut Vec<Change>) {
        for (key, before) in &self.rows.before {
            let now = self.rows.rows.get(key);
            if now != before.as_ref() {
                to.push(Change { table: self.name, key: json(key), row: now.map(json) });
            }
        }
    }
    fn load(&mut self, key: &str, row: &str) -> Result<(), serde_json::Error> {
        self.rows.rows.insert(serde_json::from_str(key)?, serde_json::from_str(row)?);
        Ok(())
    }
}
impl<K: Ord + Clone, V: Clone + PartialEq> Table for Live<K, V> {
    the_same_for_both!(self.0);
    fn kept(&self) -> Option<&'static str> {
        None
    }
    fn changes(&self, _: &mut Vec<Change>) {}
    fn load(&mut self, _: &str, _: &str) -> Result<(), serde_json::Error> {
        unreachable!("it isn't in the store")
    }
}

/// A domain's part of the model: its tables.
pub trait State {
    fn tables(&self) -> Vec<&dyn Table>;
    fn tables_mut(&mut self) -> Vec<&mut dyn Table>;
}

/// Declares a domain's state. `Kept` tables have a name in the store, which never changes.
macro_rules! state {
    ($(#[$m:meta])* pub struct $state:ident { $( $(#[$fm:meta])* $field:ident : $kind:ident<$($t:ty),*> $(= $name:literal)? ),* $(,)? }) => {
        $(#[$m])*
        pub struct $state { $( $(#[$fm])* $field: $crate::model::rows::$kind<$($t),*> ),* }
        impl Default for $state {
            fn default() -> Self {
                Self { $( $field: $crate::model::rows::state!(@new $kind $($name)?) ),* }
            }
        }
        impl $crate::model::rows::State for $state {
            fn tables(&self) -> Vec<&dyn $crate::model::rows::Table> {
                vec![$( &self.$field ),*]
            }
            fn tables_mut(&mut self) -> Vec<&mut dyn $crate::model::rows::Table> {
                vec![$( &mut self.$field ),*]
            }
        }
    };
    (@new Kept $name:literal) => { $crate::model::rows::Kept::named($name) };
    (@new Live) => { $crate::model::rows::Live::default() };
}
pub(crate) use state;
