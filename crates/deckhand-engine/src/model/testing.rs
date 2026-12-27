//! That no change of a domain's is missed, whichever table it is in.

use super::{Change, Model, TypeId};

impl Model {
    /// Changes each table of each domain through its key, and sees that undone, stored, owed and shown. Which of them had a row to store.
    pub fn follows_each_change(&mut self) -> Vec<&'static str> {
        self.settle();
        let mut stored = vec![];
        for (state, slot) in self.at.clone() {
            let mut kept = vec![];
            self.slots[slot].state.each_of_its(&mut |table| kept.push((table.kept(), table.can_undo())));
            for (nth, (kept, can_undo)) in kept.into_iter().enumerate() {
                let (place, what) = (self.slots[slot].first + nth, format!("{kept:?}, table {nth} of domain {slot}"));
                let before = self.generations[place];
                let had_row = self.changes_one(state, nth);
                let changes = self.changes();
                let is_stored = had_row && kept.is_some();
                assert_eq!((self.is_touched(), self.has_lasting_change(), self.can_undo()), (had_row, is_stored, can_undo), "{what}");
                assert_eq!(changes.iter().map(|it| Some(it.table)).collect::<Vec<_>>(), Vec::from_iter(is_stored.then_some(kept)), "{what}");
                self.undo();
                assert_eq!((self.is_touched(), self.changes()), (!can_undo, vec![]), "{what}: undone, but for what the world did");
                self.settle();
                self.check_tables();
                assert_ne!(self.generations[place], before, "{what}: shown");
                self.take_seen();
                self.reads_one(state, nth);
                assert_eq!(self.take_seen(), [(place, self.generations[place])], "{what}: seen");
                assert!(self.take_seen().is_empty(), "{what}: seen cleared");
                assert_eq!((self.changes_one(state, nth), self.changes()), (had_row, changes.clone()), "{what}: the same row was there again");
                self.owe();
                self.settle();
                self.check_tables();
                assert_eq!((self.owes(), self.owed()), (is_stored, changes), "{what}: owed");
                self.paid();
                self.check_tables();
                assert!(!self.is_touched() && !self.owes(), "{what}: stored");
                stored.extend(kept.filter(|_| is_stored));
            }
        }
        stored
    }
    fn reads_one(&self, state: TypeId, which: usize) {
        let mut at = 0;
        self.slot(state).expect("it is one of them").each_of_its(&mut |table| {
            if at == which {
                table.read_for_test();
            }
            at += 1;
        });
    }
    fn changes_one(&mut self, state: TypeId, which: usize) -> bool {
        let (mut at, mut had_row) = (0, false);
        self.slot_mut(state).expect("it is one of them").each_of_its_mut(&mut |table| {
            had_row |= at == which && table.loses_a_row();
            at += 1;
        });
        had_row
    }
    /// What `Core::store` would store now.
    fn changes(&self) -> Vec<Change> {
        let mut changes = vec![];
        self.each_open(&mut |table| table.changes(&mut changes).expect("it can be read"));
        changes
    }
}
