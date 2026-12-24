//! The workers' places.

use super::io::Slot;

/// Each place with the job that is in it. A cancelled job keeps its place until it has really ended.
pub(super) struct Slots(Vec<(u64, bool)>);

impl Slots {
    pub fn new(places: usize) -> Self {
        Self(vec![(0, false); places])
    }
    pub fn take(&mut self) -> Option<Slot> {
        let at = self.0.iter().position(|(_, busy)| !busy)?;
        let (generation, busy) = &mut self.0[at];
        (*generation, *busy) = (*generation + 1, true);
        Some(Slot { at, generation: *generation })
    }
    /// `false`: an earlier job of this place, which had ended.
    pub fn free(&mut self, slot: Slot) -> bool {
        let ours = self.0[slot.at] == (slot.generation, true);
        if ours {
            self.0[slot.at].1 = false;
        }
        ours
    }
}
