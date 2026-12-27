//! What the model is made of: tables that know what was changed. From that one record a change is saved, undone and
//! shown, so no domain does any of the three.
//!
//! **A row is small, or shares what is big.** It is copied before it changes and compared afterwards. So a text or a
//! picture in it is an `Arc`, or a tree of shared pieces, and never a `String` that somebody types in.
//!
//! **What a row in the store looks like only grows.** The core before this one can be asked to go on with the same
//! store, just when this one doesn't work. A new field has a `#[serde(default)]`, and an old name stays. `stored/` has
//! an example of every table's rows, which a test reads; lines are added there, and never changed.
//!
//! **A row that this core can't read stays in the store as it is.** Its table names it (`unread`), and nothing is written
//! over it, unless the user decides anew about what it was for (`let_go_of`). Whoever finds no row where one is `unread`
//! allows less for it, never more.

use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    ops::{Deref, DerefMut, RangeBounds},
};

use deckhand_files::sqlite::rows::FAR;
use deckhand_protocol::error::{ErrorCode, Refusal};
use serde::{Serialize, de::DeserializeOwned};

/// Rows by their key.
pub struct Rows<K, V> {
    rows: BTreeMap<K, V>,
    /// What changed since the last `settle`, as it was before.
    before: BTreeMap<K, Option<V>>,
    /// Goes up with every change.
    generation: u64,
    /// The one of the last `take_moved`.
    checked: Cell<u64>,
    /// Somebody has looked since the last `take_seen`.
    seen: Cell<bool>,
}

impl<K, V> Default for Rows<K, V> {
    fn default() -> Self {
        Self { rows: BTreeMap::new(), before: BTreeMap::new(), generation: 0, checked: Cell::new(0), seen: Cell::new(false) }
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
    /// Those with such keys, and it looks at no others.
    pub fn range(&self, keys: impl RangeBounds<K>) -> std::collections::btree_map::Range<'_, K, V> {
        self.all().range(keys)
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
    /// Removes those rows. Their keys.
    pub fn remove_each(&mut self, which: impl Fn(&K, &V) -> bool) -> Vec<K> {
        let gone: Vec<_> = self.iter().filter(|(key, row)| which(key, row)).map(|(key, _)| key.clone()).collect();
        for key in &gone {
            self.remove(key);
        }
        gone
    }
    /// Shows `change` every row. Only those it really changed count as changed.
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
    fn kept(&self) -> Option<&'static str> {
        None
    }
    fn generation(&self) -> u64;
    /// Whether somebody looked since this was last asked.
    fn take_seen(&self) -> bool;
    /// Whether it was changed since this was last asked: for a `check` that takes long.
    fn take_moved(&self) -> bool {
        true
    }
    /// Whether it was changed since the last `settle`.
    fn touched(&self) -> bool;
    /// Whether that can be taken back.
    fn can_undo(&self) -> bool {
        true
    }
    /// What to store. An error: a row that this core can't read would be written over.
    fn changes(&self, _: &mut Vec<Change>) -> Result<(), Refusal> {
        Ok(())
    }
    /// What was changed stays.
    fn settle(&mut self);
    /// The same, and the store lacks it: `owed` has it until `paid`.
    fn owe(&mut self) {
        self.settle();
    }
    fn owed(&self, _: &mut Vec<Change>) {}
    fn paid(&mut self) {}
    /// Everything is as it was at the last `settle`.
    fn undo(&mut self);
    /// Takes in a row of the store. `false`: it can't be read, and is `unread` from now on.
    fn load(&mut self, _key: &str, _row: &str) -> bool {
        unreachable!("it isn't in the store")
    }
    /// Changes it for a test: a row goes. `false`: it has none, and only counts as changed.
    #[cfg(any(test, feature = "testing"))]
    fn loses_a_row(&mut self) -> bool;
    /// Looks at it for a test, so `take_seen` reports it.
    #[cfg(any(test, feature = "testing"))]
    fn read_for_test(&self);
}

/// A table in the store: it is there again after a crash.
pub struct Kept<K, V> {
    name: &'static str,
    rows: Rows<K, V>,
    /// Raw JSON `(key, row)` of rows this core can't read (or quarantined at startup).
    unread: BTreeMap<String, String>,
    /// Of `unread`, since the last `settle`: their rows go.
    let_go: BTreeMap<String, String>,
    /// The keys whose rows the store has otherwise, because it couldn't be written.
    owed: BTreeSet<String>,
}
/// A table that ends with this run of the core.
pub struct Live<K, V>(Rows<K, V>);
/// A table of what can't be copied, like a terminal's screen. It ends with this run of the core, too, and **nothing takes
/// back a change of it**: only news from outside changes it, never a command that can still be refused.
pub struct Loose<K, V> {
    rows: BTreeMap<K, V>,
    generation: u64,
    touched: bool,
    seen: Cell<bool>,
}

/// A table in the store of which nothing is in memory: for one that can have millions of rows, like the entries of ten years. **Take it only if
/// `Kept` would be too much,** and you need a few rows at a time, by keys that you know: no more than some hundred in one unit
/// (`limits::FAR_READS_MAX`), whose time that takes. Nobody can go over all of it, and no view can show it. How many there are, and which one
/// is the next, stands in a `Kept` row beside it. A table is one or the other.
///
/// What a unit writes here is stored with it, or not at all, as with `Kept`. It is read with `Cx::read`.
pub struct Far<K, V> {
    name: &'static str,
    /// Since the last `settle`. `None`: it goes.
    now: BTreeMap<K, Option<V>>,
    /// What the store has otherwise, because it couldn't be written.
    owed: BTreeMap<K, Option<V>>,
    generation: u64,
    seen: Cell<bool>,
}
impl<K, V> Far<K, V> {
    pub fn named(name: &'static str) -> Self {
        assert!(name.starts_with(FAR), "{name}: the store would read all of it at the start");
        Self { name, now: BTreeMap::new(), owed: BTreeMap::new(), generation: 0, seen: Cell::new(false) }
    }
    pub(crate) fn name(&self) -> &'static str {
        self.name
    }
}
impl<K: Ord, V: Clone> Far<K, V> {
    fn put(&mut self, key: K, row: Option<V>) {
        self.generation += 1;
        self.now.insert(key, row);
    }
    pub fn insert(&mut self, key: K, row: V) {
        self.put(key, Some(row));
    }
    pub fn remove(&mut self, key: K) {
        self.put(key, None);
    }
    /// `None`: the store has it as it is.
    pub(crate) fn find(&self, key: &K) -> Option<Option<V>> {
        self.seen.set(true);
        self.now.get(key).or_else(|| self.owed.get(key)).cloned()
    }
}
impl<K, V: DeserializeOwned> Far<K, V> {
    pub(crate) fn parsed(&self, row: &str) -> Result<V, Refusal> {
        serde_json::from_str(row).map_err(|_| Refusal::new(ErrorCode::CoreOutdated, format!("A newer Deckhand wrote something of its {}, and this one can't read it.", self.name)))
    }
}
impl<K: Ord + Serialize + DeserializeOwned, V: Clone + Serialize + DeserializeOwned> Table for Far<K, V> {
    fn kept(&self) -> Option<&'static str> {
        Some(self.name)
    }
    fn generation(&self) -> u64 {
        self.generation
    }
    fn take_seen(&self) -> bool {
        self.seen.replace(false)
    }
    fn touched(&self) -> bool {
        !self.now.is_empty()
    }
    fn changes(&self, to: &mut Vec<Change>) -> Result<(), Refusal> {
        to.extend(self.now.iter().map(|(key, row)| Change { table: self.name, key: json(key), row: row.as_ref().map(json) }));
        Ok(())
    }
    fn settle(&mut self) {
        self.now.clear();
    }
    fn owe(&mut self) {
        self.owed.append(&mut self.now);
    }
    fn owed(&self, to: &mut Vec<Change>) {
        to.extend(self.owed.iter().map(|(key, row)| Change { table: self.name, key: json(key), row: row.as_ref().map(json) }));
    }
    fn paid(&mut self) {
        self.owed.clear();
    }
    fn undo(&mut self) {
        self.now.clear();
    }
    /// (Only whether it could be read: no row stays here.)
    fn load(&mut self, key: &str, row: &str) -> bool {
        serde_json::from_str::<K>(key).is_ok() && self.parsed(row).is_ok()
    }
    /// (It knows of none.)
    #[cfg(any(test, feature = "testing"))]
    fn loses_a_row(&mut self) -> bool {
        self.generation += 1;
        false
    }
    #[cfg(any(test, feature = "testing"))]
    fn read_for_test(&self) {
        self.seen.set(true);
    }
}

/// There is a row, and this core can't read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unread;

impl<K: Ord + Clone + Serialize, V: Clone + PartialEq> Kept<K, V> {
    /// What there is under this key, where `get` says only what can be read. **Not there, and there but not readable, are two answers:**
    /// whoever takes the one for the other uses a number twice, or undoes what a newer Deckhand wrote.
    pub fn find(&self, key: &K) -> Option<Result<&V, Unread>> {
        let is_unread = || !self.unread.is_empty() && self.unread.contains_key(&json(key));
        self.rows.get(key).map(Ok).or_else(|| is_unread().then_some(Err(Unread)))
    }
}
impl<K: Ord + Clone + Serialize, V: Clone + PartialEq + Serialize> Kept<K, V> {
    /// Moves a loaded row into `unread` without deleting or modifying it in the store on disk.
    /// Intended for startup validation when a row fails cross-field or cross-row invariants.
    pub fn quarantine_unread(&mut self, key: &K) -> bool {
        debug_assert!(!self.rows.before.contains_key(key), "quarantine_unread is only for settled loaded rows");
        let Some(row) = self.rows.rows.remove(key) else {
            return false;
        };
        self.unread.insert(json(key), json(&row));
        self.rows.generation += 1;
        true
    }
}
impl<K, V> Kept<K, V> {
    pub fn named(name: &'static str) -> Self {
        assert!(!name.starts_with(FAR), "{name}: the store never reads it at the start");
        Self { name, rows: Rows::default(), unread: BTreeMap::new(), let_go: BTreeMap::new(), owed: BTreeSet::new() }
    }
    /// The raw JSON `(key, row)` of every row that this core can't read.
    pub fn unread_rows(&self) -> impl Iterator<Item = (&str, &str)> {
        self.rows.seen.set(true);
        self.unread.iter().map(|(key, row)| (key.as_str(), row.as_str()))
    }
}
impl<K: DeserializeOwned, V> Kept<K, V> {
    /// The keys of the rows that this core can't read. (One whose key it can't read either has none to tell.)
    pub fn unread(&self) -> impl Iterator<Item = K> {
        self.rows.seen.set(true);
        self.unread.keys().filter_map(|key| serde_json::from_str(key).ok())
    }
    /// Whether there is any row that this core can't read.
    pub fn has_unread(&self) -> bool {
        self.rows.seen.set(true);
        !self.unread.is_empty()
    }
    /// Whether there is a row whose very key this core can't read, so nobody can say what it is about.
    pub fn has_unread_key(&self) -> bool {
        self.rows.seen.set(true);
        self.unread.keys().any(|key| serde_json::from_str::<K>(key).is_err())
    }
    /// Takes rows that this core can't read out of the store: the user has decided anew about what they were for. `which`: by
    /// their key, if it can be read.
    pub fn let_go_of(&mut self, which: impl Fn(Option<&K>) -> bool) {
        let gone: Vec<_> = self.unread.extract_if(.., |key, _| which(serde_json::from_str(key).ok().as_ref())).collect();
        self.rows.generation += u64::from(!gone.is_empty());
        self.let_go.extend(gone);
    }
}
impl<K, V> Default for Loose<K, V> {
    fn default() -> Self {
        Self { rows: BTreeMap::new(), generation: 0, touched: false, seen: Cell::new(false) }
    }
}
impl<K, V> Deref for Loose<K, V> {
    type Target = BTreeMap<K, V>;
    fn deref(&self) -> &BTreeMap<K, V> {
        self.seen.set(true);
        &self.rows
    }
}
impl<K, V> DerefMut for Loose<K, V> {
    fn deref_mut(&mut self) -> &mut BTreeMap<K, V> {
        self.generation += 1;
        self.touched = true;
        &mut self.rows
    }
}
impl<K, V> Table for Loose<K, V> {
    fn generation(&self) -> u64 {
        self.generation
    }
    fn take_seen(&self) -> bool {
        self.seen.replace(false)
    }
    fn touched(&self) -> bool {
        self.touched
    }
    fn can_undo(&self) -> bool {
        false
    }
    fn settle(&mut self) {
        self.touched = false;
    }
    /// (It stays: it is what the world did, whether the rest could be stored or not. No refused command gets here.)
    fn undo(&mut self) {}
    #[cfg(any(test, feature = "testing"))]
    fn loses_a_row(&mut self) -> bool {
        _ = self.deref_mut();
        true
    }
    #[cfg(any(test, feature = "testing"))]
    fn read_for_test(&self) {
        _ = self.deref();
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
        fn take_moved(&self) -> bool {
            self.$rows.checked.replace(self.$rows.generation) != self.$rows.generation
        }
        #[cfg(any(test, feature = "testing"))]
        fn read_for_test(&self) {
            _ = self.$rows.len();
        }
        #[cfg(any(test, feature = "testing"))]
        fn loses_a_row(&mut self) -> bool {
            let key = self.$rows.rows.keys().next().cloned();
            self.$rows.generation += u64::from(key.is_none());
            key.is_some_and(|key| self.$rows.remove(&key).is_some())
        }
    };
}

pub(crate) fn json(value: &impl Serialize) -> String {
    serde_json::to_string(value).expect("a row is JSON")
}

impl<K: Ord + Clone + Serialize + DeserializeOwned, V: Clone + PartialEq + Serialize + DeserializeOwned> Table for Kept<K, V> {
    the_same_for_both!(self.rows);
    fn kept(&self) -> Option<&'static str> {
        Some(self.name)
    }
    fn touched(&self) -> bool {
        !self.rows.before.is_empty() || !self.let_go.is_empty()
    }
    fn settle(&mut self) {
        self.rows.before.clear();
        self.let_go.clear();
    }
    fn undo(&mut self) {
        self.rows.undo();
        self.unread.append(&mut self.let_go);
    }
    fn changes(&self, to: &mut Vec<Change>) -> Result<(), Refusal> {
        // (first: another row can take the place of one)
        to.extend(self.let_go.keys().map(|key| Change { table: self.name, key: key.clone(), row: None }));
        for (key, before) in &self.rows.before {
            let now = self.rows.rows.get(key);
            if now == before.as_ref() {
                continue;
            }
            let key = json(key);
            if self.unread.contains_key(&key) {
                return Err(Refusal::new(ErrorCode::CoreOutdated, format!("A newer Deckhand wrote {key} of its {}, and this one can't change it.", self.name)));
            }
            to.push(Change { table: self.name, key, row: now.map(json) });
        }
        Ok(())
    }
    fn owe(&mut self) {
        self.owed.extend(std::mem::take(&mut self.rows.before).keys().map(json));
        self.owed.extend(std::mem::take(&mut self.let_go).into_keys());
    }
    fn owed(&self, to: &mut Vec<Change>) {
        let row = |key: &String| self.rows.rows.get(&serde_json::from_str(key).ok()?).map(json);
        to.extend(self.owed.iter().map(|key| Change { table: self.name, key: key.clone(), row: row(key) }));
    }
    fn paid(&mut self) {
        self.owed.clear();
    }
    fn load(&mut self, key: &str, row: &str) -> bool {
        match (serde_json::from_str(key), serde_json::from_str(row)) {
            (Ok(key), Ok(row)) => drop(self.rows.rows.insert(key, row)),
            _ => drop(self.unread.insert(key.into(), row.into())),
        }
        !self.unread.contains_key(key)
    }
}
impl<K: Ord + Clone, V: Clone + PartialEq> Table for Live<K, V> {
    the_same_for_both!(self.0);
    fn touched(&self) -> bool {
        !self.0.before.is_empty()
    }
    fn settle(&mut self) {
        self.0.before.clear();
    }
    fn undo(&mut self) {
        self.0.undo();
    }
}

/// A domain's part of the model: its tables.
pub trait State: Default + 'static {
    /// Shows each of them, always in the same order. (No list of them: every turn goes over all of the model's several times.)
    fn each_table(&self, see: &mut dyn FnMut(&dyn Table));
    fn each_table_mut(&mut self, see: &mut dyn FnMut(&mut dyn Table));
}

/// Declares a domain's state: `Kept`, `Far`, `Live` and `Loose` tables. A `Kept` or a `Far` one has a name in the store, which never changes. Beside it stands
/// the domain's `enum News`, an empty one if it tells nothing: `cx.tell` takes that and nothing else.
#[macro_export]
macro_rules! state {
    ($(#[$m:meta])* pub struct $state:ident { $( $(#[$fm:meta])* $field:ident : $kind:ident<$($t:ty),*> $(= $name:literal)? ),* $(,)? }) => {
        $(#[$m])*
        pub struct $state { $( $(#[$fm])* $field: $crate::model::rows::$kind<$($t),*> ),* }
        /// It in the model: `cx.model[…]`.
        #[allow(non_upper_case_globals, reason = "the name of the state")]
        pub const $state: $crate::model::Key<$state> = $crate::model::Key::new();
        impl $crate::model::IsNews for News {}
        impl Default for $state {
            fn default() -> Self {
                Self { $( $field: $crate::model::rows::state!(@new $kind $($name)?) ),* }
            }
        }
        impl $crate::model::rows::State for $state {
            fn each_table(&self, see: &mut dyn FnMut(&dyn $crate::model::rows::Table)) {
                $( see(&self.$field); )*
            }
            fn each_table_mut(&mut self, see: &mut dyn FnMut(&mut dyn $crate::model::rows::Table)) {
                $( see(&mut self.$field); )*
            }
        }
    };
    (@new Kept $name:literal) => { $crate::model::rows::Kept::named($name) };
    (@new Far $name:literal) => { $crate::model::rows::Far::named($name) };
    (@new Live) => { $crate::model::rows::Live::default() };
    (@new Loose) => { $crate::model::rows::Loose::default() };
}
pub use state;
