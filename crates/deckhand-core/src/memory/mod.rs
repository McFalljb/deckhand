//! Notes and chats: files, search, start-up text and forgetting.

mod index;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    id::ProjectId,
    table::Table,
    view::{ProjectRow, SettingsView},
};

use crate::{
    engine::{Cx, Now, command::stubs},
    model::{Domain, rows::state},
    views::See,
};
pub use index::{SignIn, chats_are_in, has_more, indexed, keeps_otherwise, searched, since};

state! {
    pub struct Memory {
        /// See `index`.
        index: Live<(), index::Builds>,
    }
}
#[derive(Debug)]
pub enum News {}
impl Domain for Memory {
    fn next(&self, _: Now) -> Option<Moment> {
        index::next(self)
    }
    fn due(cx: &mut Cx<'_>) {
        index::due(cx);
    }
}

/// Those that it shares its notes with.
pub fn in_projects(_: &See<'_>, _: &mut Table<ProjectId, ProjectRow>) {}
pub fn in_settings(_: &See<'_>, _: &mut SettingsView) {}

stubs! {
    library: MemorySearch MemoryOpen MemoryNote MemoryForget MemoryPin MemoryLock MemoryMove MemorySql MemorySetEnabled MemorySetRetention
        MemoryLinkProjects;
    desk: ConversationSearch;
}
