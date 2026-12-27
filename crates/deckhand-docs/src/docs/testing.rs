//! Documents, for the tests of this package and of those above it.

use std::time::Duration;

use deckhand_engine::engine::testing::Desk;
use deckhand_protocol::{
    command::files::{LineEnd, OnDisk},
    id::{DocId, TabId},
};

use super::{Doc, Docs, journal::Journal, text::Text};
use crate::model::place::Place;

/// Each core reads first of all which copies of unsaved text there are. No other test is to wait for that.
pub fn finds_copies(desk: &mut Desk) {
    desk.works("Scans(Place");
    desk.turns = 0;
}
/// What workers have begun with the copies of unsaved text is over.
pub fn copies_are_done(desk: &mut Desk) {
    desk.later(Duration::ZERO);
    while let Some(job) = ["Keeps", "Clears"].into_iter().find(|job| desk.is_at_work(job)) {
        desk.works(job);
        desk.later(Duration::ZERO);
    }
}

/// Documents as a test has them.
impl Docs {
    /// This tab shows one whose text isn't saved.
    pub fn put(&mut self, id: DocId, place: Place, text: &str, rev: u32, disk: OnDisk, tab: TabId) {
        let saving = self.open.get(&id).and_then(|doc| doc.saving);
        self.shown.insert(tab, place.clone());
        let doc = Doc::new(place, Text::new(text), rev.into(), LineEnd::Lf, disk);
        self.open.insert(id, Doc { saved: None, saving, journal: Journal::waiting(), ..doc });
    }
}
